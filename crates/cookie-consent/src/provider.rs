use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::CookieConsentConfig;
use crate::http::{answer, share_cookie_consent};

/// Adds the cookie banner's view, configuration and route to your application.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_cookie_consent::CookieConsentServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(CookieConsentServiceProvider);
/// });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct CookieConsentServiceProvider;

impl ServiceProvider for CookieConsentServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(CookieConsentConfig::from_env(env));
    }

    fn register(&self, app: &mut Registrar) {
        app.views()
            .namespace("cookie-consent", laravel::embed!("resources/views"));

        app.middleware().web(|web| {
            web.append(share_cookie_consent);
        });

        let config = app.config().section::<CookieConsentConfig>().clone();

        // A route can't be made from settings that are wrong. `boot` reports them.
        if config.validate().is_ok() {
            let path = config.route();

            app.routing().web(move |route| {
                route.post(&path, answer);
            });
        }
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        Ok(app.config().section::<CookieConsentConfig>().validate()?)
    }
}
