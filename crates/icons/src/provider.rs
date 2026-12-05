use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::IconsConfig;

/// Sets up icons in your application: reads the settings from the environment, registers
/// your own icons in `resources/svg`, and adds the `svg(...)` function to your templates.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_icons::IconsServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(IconsServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// A package that brings an icon set may run this provider's three methods from its own, so
/// that its users register one provider. Running them more than once does no harm.
#[derive(Debug, Clone, Copy, Default)]
pub struct IconsServiceProvider;

impl ServiceProvider for IconsServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        let base_path = config.app.base_path.clone();

        IconsConfig::of(config).load_env(env, &base_path);
    }

    fn register(&self, app: &mut Registrar) {
        app.views().minijinja(|environment| {
            environment.add_function("svg", crate::template::svg);
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let config = app.config();

        Ok(config
            .section::<IconsConfig>()
            .validate(&config.app.base_path)?)
    }
}
