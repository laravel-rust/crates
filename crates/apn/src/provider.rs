use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::ApnConfig;
use crate::channel::Gateway;

/// Loads the APNs configuration into your application and sets up the connection to APNs.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_apn::ApnServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(ApnServiceProvider);
/// });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct ApnServiceProvider;

impl ServiceProvider for ApnServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(ApnConfig::from_env(env));
    }

    fn register(&self, app: &mut Registrar) {
        app.singleton(async |app| {
            let config = app.config();

            Ok(Gateway::connect(
                config.section::<ApnConfig>(),
                &config.app.base_path,
            )?)
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let config = app.config();

        Ok(config
            .section::<ApnConfig>()
            .validate(&config.app.base_path)?)
    }
}
