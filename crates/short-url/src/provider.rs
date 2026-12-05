use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::{ShortUrlConfig, redirect};

laravel::db::migrations!(fn migrations = "database/migrations");

/// Adds the short URL tables, configuration and route to your application.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_short_url::ShortUrlServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(ShortUrlServiceProvider);
/// });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct ShortUrlServiceProvider;

impl ServiceProvider for ShortUrlServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(ShortUrlConfig::from_env(env));
    }

    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());

        let config = app.config().section::<ShortUrlConfig>().clone();

        // A route can't be made from settings that are wrong. `boot` reports them.
        if config.default_route && config.validate().is_ok() {
            let path = config.route();

            app.routing().web(move |route| {
                route.get(&path, redirect);
            });
        }
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        Ok(app.config().section::<ShortUrlConfig>().validate()?)
    }
}
