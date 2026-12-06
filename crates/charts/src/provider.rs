use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::ChartsConfig;

/// Adds the view functions, the `make:chart` command and the settings of the package to your
/// application.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_charts::ChartsServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(ChartsServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// Building and rendering a chart in Rust needs no provider. The provider is what makes
/// `{{ render_chart(..) }}`, `{{ chart_container(..) }}` and `{{ chart_script(..) }}` work in
/// templates.
#[derive(Debug, Clone, Copy, Default)]
pub struct ChartsServiceProvider;

impl ServiceProvider for ChartsServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(ChartsConfig::from_env(env));
    }

    fn register(&self, app: &mut Registrar) {
        app.views().minijinja(|environment| {
            environment.add_function("render_chart", crate::template::render_chart);
            environment.add_function("chart_container", crate::template::chart_container);
            environment.add_function("chart_script", crate::template::chart_script);
        });

        app.discover(env!("CARGO_CRATE_NAME"));
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.config().section::<ChartsConfig>().library()?;

        Ok(())
    }
}
