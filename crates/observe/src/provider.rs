use std::sync::Arc;

use laravel::config::{Config, Env};
use laravel::container::{Container, Inject, Registrar};
use laravel::event::Event;
use laravel::foundation::ServiceProvider;
use laravel::schedule::events::ScheduledTaskFinished;
use laravel::time::ToSpan;
use tracing::level_filters::LevelFilter;
use tracing::{Instrument, Level};
use tracing_subscriber::filter::{FilterExt, filter_fn};
use tracing_subscriber::layer::Filter;
use tracing_subscriber::{Layer, Registry};

use crate::ObserveConfig;
use crate::record::buffer::Recorder;
use crate::record::layer::{ENDED_TARGET, IDENTIFY_TARGET, INTERNAL_TARGET, ObserveLayer};
use crate::store::Observe;
use crate::store::prune;
use crate::store::write::flush;

laravel::db::migrations!(fn migrations = "database/migrations");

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
    if observe.has_tables().await && prune::lease(&observe).await? {
        prune::prune(&observe).await?;
    }

    Ok(())
}

impl ServiceProvider for ObserveServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        let application = config.app.name.clone();

        config.set(ObserveConfig::from_env(env, &application));
    }

    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
        app.discover(env!("CARGO_CRATE_NAME"));

        let (config, lines, inner_lines) = {
            let all = app.config();

            (
                all.section::<ObserveConfig>().clone(),
                all.logging.level.filter(),
                all.logging.level.filter(),
            )
        };

        // Settings that can't work are reported by `boot`.
        if !config.enabled || config.validate().is_err() {
            return;
        }

        let recorder = Arc::new(Recorder::new(config.settings()));
        let seconds = i64::try_from(config.flush_seconds).unwrap_or(5);

        crate::http::register(app, &config);
        app.instance(Observe::new(Arc::clone(&recorder), config));

        app.logging()
            .layer(layer(recorder, lines, inner_lines, true));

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

        if config.enabled {
            config.validate()?;
        }

        Ok(())
    }
}
