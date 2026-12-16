use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel::time::ToSpan;
use tracing::Level as LogLevel;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::{FilterExt, LevelFilter, filter_fn};

use crate::client::{Handle, Rollbar};
use crate::config::RollbarConfig;
use crate::layer::{self, RollbarLayer};
use crate::middleware::CaptureRequest;

/// How often a server or queue worker sends what couldn't be handed over as it was reported.
const TICK_SECONDS: i64 = 30;

/// Reports your application's errors to Rollbar.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_rollbar::RollbarServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(RollbarServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// From then on every server failure is reported: an error a handler returns, a panic, a job
/// that fails for good, a command or scheduled task that fails, and anything you pass to
/// `laravel::report`. So are the messages your application logs at `ROLLBAR_LEVEL` and above.
#[derive(Debug, Clone, Copy, Default)]
pub struct RollbarServiceProvider;

impl ServiceProvider for RollbarServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(RollbarConfig::from_env(env));
        config.set(Handle::default());
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));

        let (client, levels) = {
            let config = app.config();
            let client = Rollbar::new(config.section::<RollbarConfig>().clone(), config);
            config.section::<Handle>().set(client.clone());

            (
                client,
                tracing_subscriber::EnvFilter::new(config.logging.level.as_str()),
            )
        };
        app.instance(client.clone());

        app.errors().report_all({
            let client = client.clone();
            move |error| client.report_reported(error)
        });

        // The route is known inside the groups, and so is the session that says who is
        // signed in.
        app.middleware()
            .web(|web| {
                web.append(CaptureRequest);
            })
            .api(|api| {
                api.append(CaptureRequest);
            });

        let reported = client.config().level;
        if let Some(level) = reported {
            layer::reports_from(level);
        }

        // Without a token, switched off, or at the level `none`, nothing below has anything
        // to do. A test's fake follows the application by itself.
        let config = client.config();
        if config.access_token.is_none() || !config.enabled || reported.is_none() {
            return;
        }

        let queries = config.telemetry && config.telemetry_queries;

        // The most verbose level the layer wants beyond the application's own, so that
        // nothing more verbose is even looked at: the spans of the work at `info`, the queries'
        // spans at `debug`, and the messages that are sent as items.
        let hint = [
            Some(LogLevel::INFO),
            queries.then_some(LogLevel::DEBUG),
            reported.map(|level| level.as_log()),
        ]
        .into_iter()
        .flatten()
        .max()
        .map_or(LevelFilter::INFO, LevelFilter::from_level);

        // The layer wants what the application logs at its own level, the spans that say what
        // it is doing, its queries, and the messages that are sent as items.
        let wanted = levels.or(filter_fn(move |metadata| {
            if metadata.is_span() {
                *metadata.level() <= LogLevel::INFO
                    || (queries && metadata.target() == "laravel::db")
            } else {
                reported.is_some_and(|level| *metadata.level() <= level.as_log())
            }
        })
        .with_max_level_hint(hint));
        app.logging().layer(RollbarLayer::new().with_filter(wanted));

        app.ticks()
            .every(TICK_SECONDS.seconds(), move || {
                let client = client.clone();

                async move { client.flush().await }
            })
            .name("rollbar")
            .run_on_shutdown();
    }
}
