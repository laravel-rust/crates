use laravel::config::{Config, Env};
use laravel::container::Container;
use laravel::foundation::ServiceProvider;

use crate::OneSignalConfig;

/// Loads the OneSignal configuration into your application.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_onesignal_channel::OneSignalServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(OneSignalServiceProvider);
/// });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct OneSignalServiceProvider;

impl ServiceProvider for OneSignalServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(OneSignalConfig::from_env(env));
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        Ok(app.config().section::<OneSignalConfig>().validate()?)
    }
}
