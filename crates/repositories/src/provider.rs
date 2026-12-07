use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::RepositoryConfig;

/// Reads the `REPOSITORY_*` settings and adds the `make:repository`, `make:entity`,
/// `make:criteria`, `make:presenter`, `make:transformer`, `make:validator`,
/// `make:rest-controller` and `make:bindings` commands.
///
/// A setting the package can't use, such as an unknown cache method in `REPOSITORY_CACHE_ONLY`,
/// stops the application when it starts, with an error that names it.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_repositories::RepositoryServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(RepositoryServiceProvider);
/// });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct RepositoryServiceProvider;

/// The problem with the environment's settings, which `boot` reports.
#[derive(Debug, Clone)]
struct EnvProblem(String);

impl ServiceProvider for RepositoryServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        match RepositoryConfig::from_env(env) {
            Ok(settings) => {
                config.set(settings);
            }
            Err(error) => {
                config.set(RepositoryConfig::default());
                config.set(EnvProblem(error.to_string()));
            }
        }
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let config = app.config();
        if let Some(EnvProblem(problem)) = config.get::<EnvProblem>() {
            return Err(laravel::Error::msg(problem.clone()));
        }
        if let Some(settings) = config.get::<RepositoryConfig>() {
            settings.validate()?;
        }
        Ok(())
    }
}
