use std::sync::Arc;

use laravel::config::database::ConnectionConfig;
use laravel::config::{Config, Env};
use laravel::container::{Container, Inject, Registrar};
use laravel::db::DatabaseManager;
use laravel::event::Event;
use laravel::foundation::ServiceProvider;
use laravel::http::client::Client;
use laravel::schedule::events::ScheduledTaskFinished;
use laravel::time::ToSpan;
use tracing::level_filters::LevelFilter;
use tracing::{Instrument, Level};
use tracing_subscriber::filter::{FilterExt, filter_fn};
use tracing_subscriber::layer::Filter;
use tracing_subscriber::{Layer, Registry};

use crate::config::OWN_CONNECTION;
use crate::record::buffer::Recorder;
use crate::record::layer::{
    CONTINUE_TARGET, ENDED_TARGET, IDENTIFY_TARGET, INTERNAL_TARGET, ObserveLayer, TIE_TARGET,
};
use crate::record::trace;
use crate::store::Observe;
use crate::store::prune;
use crate::store::write::flush;
use crate::{Error, ObserveConfig};

laravel::db::migrations!(pub(crate) fn migrations = "database/migrations");

/// Records what your application does and serves the dashboard.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_observe::ObserveServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(ObserveServiceProvider);
/// });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct ObserveServiceProvider;

/// A span that hides this package's own work from itself: nothing under it is recorded.
pub(crate) fn own_work() -> tracing::Span {
    tracing::debug_span!(target: INTERNAL_TARGET, "observe")
}

/// The recorder as a layer that sees exactly what it needs: the lines the application logs
/// at its own level, the spans that say what it is doing, and Laravel's own lines that say
/// a request, command or job has ended.
pub(crate) fn layer<F>(
    recorder: Arc<Recorder>,
    lines: F,
    inner_lines: F,
    writes_after_commands: bool,
) -> impl Layer<Registry> + Send + Sync + 'static
where
    F: Filter<Registry> + Send + Sync + 'static,
{
    let mut layer = ObserveLayer::new(recorder, inner_lines);

    if writes_after_commands {
        // A console command ends before the next tick would run, so what it recorded is
        // written as it finishes. Laravel waits for background work before the process ends.
        layer = layer.on_command_finished(|| {
            // Laravel opens a span of its own for a task in the background, and such a span
            // is an execution. Opened under this package's span it is this package's work:
            // without that, the write a queue worker makes as it stops was listed among the
            // application's background tasks.
            let own = own_work();
            let _within = own.enter();
            let written = laravel::task::background(
                async {
                    let observe = laravel::resolve::<Observe>().await?;
                    // A command must not hang at its end because the database is away.
                    let _ = laravel::task::timeout(3.seconds(), flush(&observe)).await;

                    Ok(())
                }
                .instrument(own_work()),
            );

            drop(written);
        });
    }

    let spans = filter_fn(|metadata| metadata.is_span() && *metadata.level() <= Level::DEBUG)
        .with_max_level_hint(LevelFilter::DEBUG);
    let markers = filter_fn(|metadata| {
        metadata.is_event()
            && *metadata.level() <= Level::DEBUG
            && matches!(
                metadata.target(),
                "laravel::request"
                    | "laravel::console"
                    | "laravel::queue"
                    | "laravel::view"
                    | IDENTIFY_TARGET
                    | CONTINUE_TARGET
                    | TIE_TARGET
                    | ENDED_TARGET
            )
    })
    .with_max_level_hint(LevelFilter::DEBUG);

    layer.with_filter(lines.or(spans).or(markers))
}

async fn flush_tick(observe: Inject<Observe>) -> laravel::Result<()> {
    flush(&observe).await;

    Ok(())
}

/// Clear out old data, in whichever process gets to it first this hour.
async fn prune_tick(observe: Inject<Observe>) -> laravel::Result<()> {
    observe
        .stored(async {
            if !observe.has_tables().await {
                return Ok(());
            }

            for service in prune::cleared(&observe).await? {
                if prune::lease(&observe, &service).await? {
                    prune::prune_service(&observe, &service).await?;
                }
            }

            Ok(())
        })
        .await
}

impl ServiceProvider for ObserveServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        let application = config.app.name.clone();

        config.set(ObserveConfig::from_env(env, &application));
    }

    fn register(&self, app: &mut Registrar) {
        let (config, lines, inner_lines) = {
            let all = app.config();

            (
                all.section::<ObserveConfig>().clone(),
                // A `LogLevel` has been read as a filter once already, so it reads as one here.
                tracing_subscriber::EnvFilter::new(all.logging.level.as_str()),
                tracing_subscriber::EnvFilter::new(all.logging.level.as_str()),
            )
        };

        // Tables on the application's own database are created by its `migrate` command,
        // with its other tables. On a database of their own they are created by
        // `observe:migrate`: the application's migrations have no business there.
        if config.store().is_none() {
            app.migrations().add(migrations());
        }

        app.discover(env!("CARGO_CRATE_NAME"));

        // Settings that can't work are reported by `boot`.
        if !config.enabled || config.validate().is_err() {
            return;
        }

        let recorder = Arc::new(Recorder::new(config.settings()));
        let seconds = i64::try_from(config.flush_seconds).unwrap_or(5);
        let records = config.records();
        let propagate = config.propagate;

        if config.serves() {
            crate::http::register(app, &config);
        }

        app.instance(Observe::new(Arc::clone(&recorder), config));

        // An application that only serves the dashboard records nothing of its own: no
        // layer listens, and there is nothing to write. It still clears out, once an hour,
        // what services left behind that record no more.
        if !records {
            app.ticks()
                .every(1.hour(), prune_tick)
                .name("observe:prune")
                .jitter(5.minutes());

            return;
        }

        app.logging()
            .layer(layer(recorder, lines, inner_lines, true));

        // A trace crosses to another service with the requests Laravel's HTTP client
        // makes, and comes in with the requests that arrive. The client is Laravel's own
        // with nothing changed but this: an application that registers a client of its
        // own replaces it, and adds `laravel_observe::propagate` to that one.
        if propagate.sends() {
            app.instance(Client::new().before_sending(trace::propagate));
        }

        if propagate.continues() {
            app.middleware().prepend(trace::continue_trace);
        }

        // Laravel's scheduler says that a task has finished to the application's listeners,
        // and not in its log. The recorder hears it from here, from inside the task: without
        // it a task is only over once its span has closed, which waits for every span under
        // it.
        app.events()
            .listen(async |event: Event<ScheduledTaskFinished>| {
                let result = &event.result;
                let duration = std::time::Duration::from(result.duration);
                let failed = result.error.is_some() || result.exit_code != Some(0);

                tracing::debug!(
                    target: ENDED_TARGET,
                    duration_ms = duration.as_secs_f64() * 1_000.0,
                    failed,
                    "Scheduled task finished"
                );
            });

        app.ticks()
            .every(seconds.seconds(), flush_tick)
            .name("observe:flush")
            .run_on_shutdown();
        app.ticks()
            .every(1.hour(), prune_tick)
            .name("observe:prune")
            .jitter(5.minutes());
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let config = app.config().section::<ObserveConfig>();

        if !config.enabled {
            return Ok(());
        }

        config.validate()?;

        // A database of Observe's own gets a connection of its own. It is opened when it
        // is first used, so an address that leads nowhere stops nothing here. An address
        // that no driver of this application takes is another matter: it can never work,
        // and that is said now, by name, and not later by a dashboard that asks for a
        // migration which cannot run either.
        if let Some(url) = &config.database_url {
            let databases = app.resolve::<DatabaseManager>().await?;

            databases.add_connection(OWN_CONNECTION, ConnectionConfig::new(url.clone()));

            if databases.connection(OWN_CONNECTION).is_err() {
                // The application stops with this error. The write that a command makes as
                // it ends would say the same in Laravel's words right after it.
                if let Ok(observe) = app.resolve::<Observe>().await {
                    observe.hush();
                }

                return Err(Error::undriven(url).into());
            }
        }

        Ok(())
    }
}
