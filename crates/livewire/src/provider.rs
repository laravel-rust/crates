//! The service provider.

use std::sync::{Mutex, PoisonError};

use laravel::axum::http::StatusCode;
use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel::http::middleware::{LimitBody, TokenMismatch};
use laravel::http::{IntoMiddleware, IntoResponse, MiddlewareGroup};

use crate::assets::NAMESPACE;
use crate::config::LivewireConfig;
use crate::middleware::HandleComponents;
use crate::persistent::PersistentMiddleware;
use crate::registry::Registry;

/// Registers Livewire with an application: the update endpoint, livewire.js, the template
/// functions, the middleware that mounts components in views, and the `make:livewire` command.
///
/// ```no_run
/// use laravel::Application;
/// use laravel::foundation::ApplicationBuilder;
/// use laravel_livewire::LivewireServiceProvider;
///
/// pub fn configure() -> ApplicationBuilder {
///     Application::configure().with_providers(|providers| {
///         providers.add(LivewireServiceProvider::new());
///     })
/// }
/// ```
#[derive(Debug, Default)]
pub struct LivewireServiceProvider {
    update_middleware: Mutex<Option<MiddlewareGroup>>,
    persistent: PersistentMiddleware,
}

impl LivewireServiceProvider {
    /// The provider, with the update endpoint in the `web` group and nothing more.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds persistent middleware: when the route of a component's page has this middleware,
    /// every update of the component passes it again, with the page's method and path, before
    /// the component does anything. `Authenticate`, `RequireVerifiedEmail` and
    /// `RedirectIfAuthenticated` are persistent already. Call it more than once to add more.
    ///
    /// The update runs the middleware given here, not the route's own copy, so it takes a
    /// middleware type without fields, such as a `#[middleware]` function or a unit struct: its
    /// copies can't differ. It gets the page's method and path, as `request.method()`,
    /// `request.path()` and `request.url()` give them, without the page's query string, and the
    /// update request's headers. The route it reads, with `current_route`, `route` and
    /// `route_is`, is the update endpoint's, not the page's: check what depends on the page's
    /// route or its parameters in the component's `authorize` hook.
    ///
    /// # Panics
    ///
    /// Panics for a middleware type with fields, such as `RequireRole("admin")`: the route's
    /// copy could be set up differently from the one given here.
    #[must_use]
    pub fn persistent_middleware(self, middleware: impl IntoMiddleware + 'static) -> Self {
        self.persistent.add(middleware);
        self
    }

    /// Adds middleware to the update endpoint, such as `Authenticate` for an application whose
    /// components are all behind a login. Call it more than once to add more.
    #[must_use]
    pub fn update_middleware(self, middleware: impl IntoMiddleware) -> Self {
        {
            let mut group = self
                .update_middleware
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let current = group.take().unwrap_or_default();
            *group = Some(current.with(middleware));
        }
        self
    }
}

impl ServiceProvider for LivewireServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(LivewireConfig::from_env(env));
        config.set(self.persistent.clone());
    }

    fn register(&self, app: &mut Registrar) {
        let config = app
            .config()
            .get::<LivewireConfig>()
            .cloned()
            .unwrap_or_default();
        let testing = app.config().app.env.as_str() == "testing";
        let middleware = self
            .update_middleware
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let limit = config.max_payload_kilobytes.saturating_mul(1024);

        // Laravel answers a request whose CSRF token is missing or isn't the session's with a
        // `403` and the header `X-CSRF-Error: token-mismatch`. On the update endpoint that is a
        // page whose session has ended, which livewire.js offers to reload when the answer is
        // a `419`, as PHP's Laravel gives it, and shows as an error with any other status.
        let update_uri = config.update_uri.clone();
        app.errors().render(move |_: &TokenMismatch, request, _| {
            (request.path() == update_uri).then(|| {
                (
                    StatusCode::from_u16(419).unwrap_or(StatusCode::FORBIDDEN),
                    [("X-CSRF-Error", "token-mismatch")],
                    "The page has expired.",
                )
                    .into_response()
            })
        });

        app.views().minijinja(crate::assets::register);
        app.views()
            .namespace(NAMESPACE, laravel::embed!("resources/views"));
        app.routing().assets(NAMESPACE, laravel::embed!("dist"));
        app.routing().web(move |route| {
            let update = route.post(&config.update_uri, crate::endpoint::update);
            update.middleware(LimitBody::bytes(limit));
            if let Some(middleware) = middleware {
                update.middleware(middleware);
            }
            if testing {
                route.get(crate::testing::MOUNT_URI, crate::testing::mount);
            }
        });
        app.middleware().web(|web| {
            web.append(HandleComponents);
        });
        app.discover(env!("CARGO_CRATE_NAME"));
    }

    async fn boot(&self, _app: &Container) -> laravel::Result<()> {
        let problems = Registry::get().problems();
        if problems.is_empty() {
            Ok(())
        } else {
            Err(laravel::Error::msg(format!(
                "Livewire: {}",
                problems.join("; ")
            )))
        }
    }
}
