use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::PostgresConfig;

/// Adds the package's settings and its `postgres:vacuum`, `postgres:analyze` and
/// `postgres:refresh` commands to your application.
///
/// The schema and query helpers work without it, with the default settings. Register it in
/// `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_postgresql_enhanced::PostgresServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(PostgresServiceProvider);
/// });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct PostgresServiceProvider;

impl ServiceProvider for PostgresServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(PostgresConfig::from_env(env));
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        Ok(app.config().section::<PostgresConfig>().validate()?)
    }
}
