use laravel::config::search::EngineConfig;
use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::fake::Fakes;
use crate::{AlgoliaConfig, AlgoliaEngine, Error};

/// The driver name the provider registers the engine under, which `SEARCH_ENGINE` chooses.
pub(crate) const DRIVER: &str = "algolia";

/// Adds the `algolia` search engine to your application.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_scout_algolia::AlgoliaServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(AlgoliaServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// It reads the `ALGOLIA_*` variables into [`AlgoliaConfig`], registers the engine as the
/// `algolia` driver, which `SEARCH_ENGINE=algolia` chooses, and adds the `algolia:sync`
/// command.
#[derive(Debug, Clone, Copy, Default)]
pub struct AlgoliaServiceProvider;

impl ServiceProvider for AlgoliaServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(AlgoliaConfig::from_env(env));
        config.set(Fakes::default());
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));

        app.search().extend(DRIVER, |app, definition| async move {
            if let EngineConfig::Custom(engine) = definition.config()
                && engine.settings.is_some()
            {
                return Err(Error::SettingsInEngineConfig.into());
            }
            let config = app
                .config()
                .get::<AlgoliaConfig>()
                .cloned()
                .ok_or(Error::ProviderNotRegistered)?;

            Ok(AlgoliaEngine::new(config)?)
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        Ok(app.config().section::<AlgoliaConfig>().validate()?)
    }
}
