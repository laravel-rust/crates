use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use tracing::Level;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::{FilterExt, filter_fn};

use crate::PailConfig;
use crate::layer::PailLayer;

/// Adds the `pail` command to your application, and lets the application pass its log
/// messages on to it.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_pail::PailServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(PailServiceProvider);
/// });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct PailServiceProvider;

impl ServiceProvider for PailServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(PailConfig::from_env(env));
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));

        let (enabled, directory, levels, asked_again) = {
            let config = app.config();

            (
                config.section::<PailConfig>().enabled,
                config.app.storage_path("pail"),
                tracing_subscriber::EnvFilter::new(config.logging.level.as_str()),
                // The layer asks the same of every message itself: see `PailLayer::on_event`.
                tracing_subscriber::EnvFilter::new(config.logging.level.as_str()),
            )
        };

        if enabled {
            // The messages the application logs at its own level, and the spans that say
            // what it was doing: a request, a command, a job.
            let wanted = levels.or(filter_fn(|metadata| {
                metadata.is_span() && *metadata.level() <= Level::INFO
            }));

            app.logging()
                .layer(PailLayer::new(directory, asked_again).with_filter(wanted));
        }
    }
}
