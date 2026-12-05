use laravel::config::{Config, Env};
use laravel::container::Container;
use laravel::foundation::ServiceProvider;

use crate::TeamsConfig;

/// Loads the Teams configuration into your application.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use qasr_laravel_microsoft_teams::TeamsServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(TeamsServiceProvider);
/// });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct TeamsServiceProvider;

impl ServiceProvider for TeamsServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(TeamsConfig::from_env(env));
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        Ok(app.config().section::<TeamsConfig>().validate()?)
    }
}
