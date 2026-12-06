use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::client::{Handle, Salesforce};
use crate::config::{AuthMethod, SalesforceConfig};
use crate::middleware::share_session;
use crate::web::routes;

/// Connects your application to Salesforce.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_salesforce::SalesforceServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(SalesforceServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// The provider reads the `SF_*` variables, binds the [`Salesforce`] client, lets this crate
/// keep tokens in the session of `web` routes, and, for the web server flow, adds the routes
/// that send people to Salesforce and take them back.
#[derive(Debug, Clone, Copy, Default)]
pub struct SalesforceServiceProvider;

impl ServiceProvider for SalesforceServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(SalesforceConfig::from_env(env));
        config.set(Handle::default());
    }

    fn register(&self, app: &mut Registrar) {
        let config = app.config().section::<SalesforceConfig>().clone();
        let client = Salesforce::new(config.clone());

        app.config().section::<Handle>().set(client.clone());
        app.instance(client);

        app.middleware().web(|web| {
            web.append(share_session);
        });

        // Routes can't be made from settings that are wrong. `boot` reports them.
        if config.routes && config.auth_method == AuthMethod::WebServer && config.validate().is_ok()
        {
            let authenticate = config.authenticate_path.clone();
            let callback = config.callback_path();

            app.routing().web(move |route| {
                route.get(&authenticate, routes::authenticate);
                route.get(&callback, routes::callback);
            });
        }
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        Ok(app.config().section::<SalesforceConfig>().validate()?)
    }
}
