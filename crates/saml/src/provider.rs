use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel::http::MiddlewareGroup;
use laravel::http::middleware::{PreventRequestForgery, Throttle};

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
        // Each kind of route counts each client's requests apart, before anything else of
        // the group runs, so fetching the metadata can't use up the logins of everyone behind
        // the same address.
        let group = |bucket: &str| {
            let mut middleware: MiddlewareGroup = config.routes.middleware.clone();
            if config.routes.throttle > 0 {
                middleware.prepend(
                    Throttle::per_minute(config.routes.throttle).bucket(format!("saml2:{bucket}")),
                );
            }
            middleware
        };
        let (login, acs, sls, metadata) = (
            group("login"),
            group("acs"),
            group("sls"),
            group("metadata"),
        );

        // With the session: the user's own requests, and the identity provider's posts sent
        // again from the application's page (`PUT`, by method spoofing), which carry the
        // session cookie but no CSRF token, like the `GET` they replace.
        let web_prefix = prefix.clone();
        let (web_acs, web_sls) = (acs.clone(), sls.clone());
        app.routing().web(move |route| {
            let path = |action: &str| format!("{web_prefix}/{{idp}}/{action}");
            route.middleware(login).group(|route| {
                route.get(&path("login"), http::login);
                route.get(&path("logout"), http::logout);
            });
            route.middleware(web_acs).group(|route| {
                route.get(&path("acs"), http::acs);
                route
                    .put(&path("acs"), http::acs)
                    .without_middleware::<PreventRequestForgery>();
            });
            route.middleware(web_sls).group(|route| {
                route.get(&path("sls"), http::sls);
                route
                    .put(&path("sls"), http::sls)
                    .without_middleware::<PreventRequestForgery>();
            });
        });
        // Without the session: the metadata, and the identity provider's posts from its own
        // site, which carry no `SameSite=Lax` cookie (starting a session there would replace
        // the user's).
        app.routing().routes(move |route| {
            let path = |action: &str| format!("{prefix}/{{idp}}/{action}");
            route.middleware(metadata).group(|route| {
                route.get(&path("metadata"), http::metadata);
            });
            route.middleware(acs).group(|route| {
                route.post(&path("acs"), http::acs_post);
            });
            route.middleware(sls).group(|route| {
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
