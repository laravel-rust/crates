use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::event::Event;
use laravel::foundation::ServiceProvider;
use laravel::queue::events::JobFailed;
use laravel::time::ToSpan;
use tracing::Level;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::{FilterExt, filter_fn};

use crate::client::{Bugsnag, Handle, request_info, signature};
use crate::config::{BugsnagConfig, NotifyLevel};
use crate::layer::{self, BugsnagLayer};
use crate::middleware::capture_request;
use crate::pending;

/// How often a server or queue worker sends what is still waiting: session counts, and events
/// that couldn't be handed over as they were reported.
const TICK_SECONDS: i64 = 30;

/// Reports your application's errors to Bugsnag.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_bugsnag::BugsnagServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(BugsnagServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// From then on every server failure is reported: an error a handler returns, a panic, a job
/// that fails for good, a command or scheduled task that fails, and anything you pass to
/// `laravel::report`.
#[derive(Debug, Clone, Copy, Default)]
pub struct BugsnagServiceProvider;

impl ServiceProvider for BugsnagServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(BugsnagConfig::from_env(env));
        config.set(Handle::default());
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));

        let (client, levels) = {
            let config = app.config();
            let client = Bugsnag::new(config.section::<BugsnagConfig>().clone(), config);
            config.section::<Handle>().set(client.clone());

            (
                client,
                tracing_subscriber::EnvFilter::new(config.logging.level.as_str()),
            )
        };
        app.instance(client.clone());

        let errors = app.errors();
        errors.report_all({
            let client = client.clone();
            move |error| client.report(error)
        });
        // The error handler renders an error right after it reports it. That it does so says
        // the error failed the request.
        errors.respond(|response, error, request| {
            pending::rendered(&signature(error), || request_info(request));
            response
        });

        // A job that fails for good is announced before its error is reported.
        app.events().listen(async |event: Event<JobFailed>| {
            Bugsnag::announce_failure(&event.error);
        });

        app.middleware().append(capture_request);

        let reported = client.config().logger_notify_level.map(NotifyLevel::level);
        if let Some(level) = reported {
            layer::reports_from(level);
        }

        // Without a key, or in a release stage that doesn't report, nothing below has
        // anything to do.
        if client.config().api_key.is_none() || !client.stage_notifies() {
            return;
        }

        let queries = client.config().query;

        // The layer wants what the application logs at its own level, the spans that say
        // what it was doing, its queries, and the messages that become events of their own.
        let wanted = levels.or(filter_fn(move |metadata| {
            if metadata.is_span() {
                *metadata.level() <= Level::INFO || (queries && metadata.target() == "laravel::db")
            } else {
                reported.is_some_and(|level| *metadata.level() <= level)
            }
        }));
        app.logging().layer(BugsnagLayer::new().with_filter(wanted));

        app.ticks()
            .every(TICK_SECONDS.seconds(), move || {
                let client = client.clone();

                async move { client.flush().await }
            })
            .name("bugsnag")
            .run_on_shutdown();
    }
}
