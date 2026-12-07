use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel::http::middleware::Throttle;

use crate::config::SamlConfig;
use crate::http;
use crate::state::{Handle, Saml};

/// Adds SAML single sign-on to your application.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_saml::SamlServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(SamlServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// It reads the `SAML2_*` variables into [`SamlConfig`], reads each identity provider's keys,
/// certificates and metadata file, and adds the routes. Settings that can't work stop the
/// application from starting, with what is wrong.
#[derive(Debug, Clone, Copy, Default)]
pub struct SamlServiceProvider;

impl ServiceProvider for SamlServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(SamlConfig::from_env(env));
        config.set(Handle::default());
    }

    fn register(&self, app: &mut Registrar) {
        let config = {
            let config = app.config();
            let saml_config = config.section::<SamlConfig>().clone();
            let saml = Saml::new(saml_config.clone(), &config.app.url, &config.app.base_path);
            config.section::<Handle>().set(saml);
            saml_config
        };

        if !config.routes.enabled {
            return;
        }

        let prefix = config.routes.normalized_prefix();
        let mut middleware = config.routes.middleware.clone();
        // Each client's requests to every SAML route together, before anything else runs.
        if config.routes.throttle > 0 {
            middleware.prepend(Throttle::per_minute(config.routes.throttle).bucket("saml2"));
        }
        let web_prefix = prefix.clone();
        let web_middleware = middleware.clone();
        app.routing().web(move |route| {
            let path = |action: &str| format!("{web_prefix}/{{idp}}/{action}");
            route.middleware(web_middleware).group(|route| {
                route.get(&path("login"), http::login);
                route.get(&path("logout"), http::logout);
                route.get(&path("acs"), http::acs);
                route.get(&path("sls"), http::sls);
            });
        });
        app.routing().routes(move |route| {
            let path = |action: &str| format!("{prefix}/{{idp}}/{action}");
            route.middleware(middleware).group(|route| {
                route.get(&path("metadata"), http::metadata);
                route.post(&path("acs"), http::acs_post);
                route.post(&path("sls"), http::sls_post);
            });
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let errors = app
            .config()
            .get::<Handle>()
            .and_then(Handle::get)
            .map(|saml| saml.errors())
            .unwrap_or_default();
        match errors.into_iter().next() {
            Some(error) => Err(error.into()),
            None => Ok(()),
        }
    }
}
