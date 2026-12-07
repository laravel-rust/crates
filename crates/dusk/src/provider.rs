use laravel::config::app::Environment;
use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

use crate::auth::{login_route, logout_route, user_route};
use crate::config::DuskConfig;
use crate::testing::DuskState;

/// Sets your application up for browser tests.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_dusk::DuskServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(DuskServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// It reads the `DUSK_*` variables, adds the `dusk:chrome-check` and `dusk:purge` commands,
/// and, while the application runs with `APP_ENV=testing`, adds the routes under `/_dusk`
/// that log users in and out for a test. In any other environment those routes don't exist.
#[derive(Debug, Clone, Copy, Default)]
pub struct DuskServiceProvider;

impl ServiceProvider for DuskServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(DuskConfig::from_env(env));
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
        app.instance(DuskState::default());

        let (testing, path) = {
            let config = app.config();
            (
                config.app.env == Environment::Testing,
                config.section::<DuskConfig>().path.clone(),
            )
        };
        if !testing {
            return;
        }

        app.routing().web(move |route| {
            route.get(&format!("/{path}/login/{{token}}"), login_route);
            route.get(&format!("/{path}/logout/{{token}}"), logout_route);
            route.get(&format!("/{path}/user/{{token}}"), user_route);
        });
    }
}
