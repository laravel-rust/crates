//! Persistent middleware: the middleware of a page's route that every update of the page's
//! components passes again, as Livewire's `addPersistentMiddleware` does in PHP.

use std::any::TypeId;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::auth::{Authenticate, RedirectIfAuthenticated, RequireVerifiedEmail};
use laravel::axum::Router;
use laravel::axum::body::Body;
use laravel::axum::extract::{MatchedPath, OriginalUri};
use laravel::axum::http::{self, Method, StatusCode, Uri, header};
use laravel::axum::response::IntoResponse as _;
use laravel::container::Registrar;
use laravel::http::{IntoMiddleware, MiddlewareGroup, Response};
use laravel::routing::CurrentRoute;
use tower::ServiceExt as _;

use crate::errors::refused;
use crate::frame::Scope;
use crate::lifecycle::Origin;

/// The middleware that updates pass again when the route of their page has it, set with
/// [`LivewireServiceProvider::persistent_middleware`](crate::LivewireServiceProvider::persistent_middleware).
///
/// An application has one list, which its Livewire provider puts in the configuration and
/// which other providers add to while they register, with [`persistent_middleware`].
#[derive(Clone)]
pub(crate) struct PersistentMiddleware {
    /// Each middleware with its type, which tells two registrations of one type from two types
    /// that share a name.
    entries: Arc<Mutex<Vec<(TypeId, MiddlewareGroup)>>>,
}

impl Default for PersistentMiddleware {
    fn default() -> Self {
        Self {
            entries: Arc::new(Mutex::new(vec![
                (TypeId::of::<Authenticate>(), Authenticate.into_group()),
                (
                    TypeId::of::<RequireVerifiedEmail>(),
                    RequireVerifiedEmail.into_group(),
                ),
                (
                    TypeId::of::<RedirectIfAuthenticated>(),
                    RedirectIfAuthenticated.into_group(),
                ),
            ])),
        }
    }
}

impl fmt::Debug for PersistentMiddleware {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.entries().iter().flat_map(|entry| entry.names()))
            .finish()
    }
}

/// Makes `middleware` persistent from a service provider of your own, such as a package's: call
/// it in the provider's `register`. It does what
/// [`LivewireServiceProvider::persistent_middleware`](crate::LivewireServiceProvider::persistent_middleware)
/// does, for the same kind of middleware: a type without fields.
///
/// ```no_run
/// use laravel::container::Registrar;
/// use laravel::foundation::ServiceProvider;
/// use laravel::http::{Next, Request, Response, middleware};
///
/// #[middleware]
/// pub async fn panel_access(request: Request, next: Next) -> laravel::Result<Response> {
///     let role = request.session()?.get::<String>("role");
///     laravel::abort_unless(role.as_deref() == Some("admin"), 403)?;
///     Ok(next.run(request).await)
/// }
///
/// pub struct PanelServiceProvider;
///
/// impl ServiceProvider for PanelServiceProvider {
///     fn register(&self, app: &mut Registrar) {
///         laravel_livewire::persistent_middleware(app, panel_access);
///     }
/// }
/// ```
///
/// # Panics
///
/// Panics when the application has no [`LivewireServiceProvider`](crate::LivewireServiceProvider),
/// and for a middleware type with fields, as the provider's method does.
pub fn persistent_middleware(app: &Registrar, middleware: impl IntoMiddleware + 'static) {
    let Some(persistent) = app.config().get::<PersistentMiddleware>() else {
        panic!(
            "`laravel_livewire::persistent_middleware` needs `LivewireServiceProvider` among the application's providers"
        );
    };
    persistent.add(middleware);
}

impl PersistentMiddleware {
    /// Adds a middleware type without fields.
    ///
    /// # Panics
    ///
    /// Panics when the middleware has fields: an update would run the copy given here with its
    /// settings, not the copy on the page's route with its own.
    pub(crate) fn add<M: IntoMiddleware + 'static>(&self, middleware: M) {
        assert!(
            std::mem::size_of::<M>() == 0,
            "`{}` can't be persistent middleware, because it has fields: an update runs the copy \
             given to `persistent_middleware`, which may be set up differently from the copy on \
             the page's route. Use a middleware type without fields, or check what depends on \
             the route in the component's `authorize` hook.",
            std::any::type_name::<M>()
        );
        let group = middleware.into_group();
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        // The same type twice is the same middleware twice. Two types may share a name, as two
        // closures of one function do, and a route only has the name: both stay, so that both
        // run where a route has either...
        let id = TypeId::of::<M>();
        if !entries.iter().any(|(known, _)| *known == id) {
            entries.push((id, group));
        }
    }

    fn entries(&self) -> Vec<MiddlewareGroup> {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(_, group)| group.clone())
            .collect()
    }

    /// The persistent middleware among `names`, the route's middleware, in the route's order.
    fn applicable(&self, names: &[String]) -> MiddlewareGroup {
        let entries = self.entries();
        let mut group = MiddlewareGroup::new();
        let mut taken = vec![false; entries.len()];
        for name in names {
            for (index, entry) in entries.iter().enumerate() {
                if !taken[index] && entry.names().any(|entry_name| name.as_str() == entry_name) {
                    taken[index] = true;
                    group.append(entry.clone());
                }
            }
        }
        group
    }
}

/// A persistent middleware's own answer to an update, such as a redirect to the login page,
/// which the update endpoint answers with.
pub(crate) struct Refusal(Mutex<Option<Response>>);

impl fmt::Debug for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Refusal")
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the middleware of the component's page refused the update")
    }
}

impl std::error::Error for Refusal {}

/// The response a persistent middleware answered an update with, if that is what `error` is.
pub(crate) fn take_refusal(error: &laravel::Error) -> Option<Response> {
    error
        .downcast_ref::<Refusal>()?
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

/// What the end of the probe answers, which the middleware passes on when it lets the request
/// through.
#[derive(Clone)]
struct Passed(String);

/// Runs the persistent middleware of the route `origin` names on a copy of the update request
/// with the page's method and path, once for each page in a request.
///
/// # Errors
///
/// Fails with the middleware's own response when it doesn't let the request through, and with a
/// `419` when the page's route no longer exists.
pub(crate) async fn pass(origin: &Origin, scope: &Arc<Scope>) -> laravel::Result<()> {
    let Some((uri, domain)) = &origin.route else {
        // Rendered where no route matched: no route middleware ran then, so none runs now...
        return Ok(());
    };
    let page = origin.page_key();
    if scope.passed(&page) {
        return Ok(());
    }
    let persistent = laravel::config()
        .get::<PersistentMiddleware>()
        .cloned()
        .unwrap_or_default();
    let names = crate::internals::with_routes(|routes| {
        routes
            .iter()
            .find(|route| {
                route.uri == *uri
                    && route.domain == *domain
                    && route
                        .methods
                        .iter()
                        .any(|method| *method == origin.method || method == "ANY")
            })
            .map(|route| route.middleware.clone())
    })
    .flatten();
    let Some(names) = names else {
        return Err(refused(419, "the route of the component's page is gone"));
    };
    let group = persistent.applicable(&names);
    if group.is_empty() {
        scope.mark_passed(page);
        return Ok(());
    }

    let probe = probe(origin, scope)?;
    let token = laravel::str::random(32);
    let answer = token.clone();
    let end = Router::new().fallback(move || {
        let answer = answer.clone();
        async move {
            let mut response = StatusCode::NO_CONTENT.into_response();
            response.extensions_mut().insert(Passed(answer));
            response
        }
    });
    let response = crate::internals::behind(&group, end)
        .oneshot(probe)
        .await
        .unwrap_or_else(|never| match never {});
    // The middleware let the request through to the end, and didn't turn the end's answer into
    // a refusal on the way back...
    let reached_the_end = response
        .extensions()
        .get::<Passed>()
        .is_some_and(|passed| passed.0 == token);
    if reached_the_end && response.status().is_success() {
        scope.mark_passed(page);
        return Ok(());
    }
    let status = response.status().as_u16();
    Err(laravel::Error::new(
        status,
        Refusal(Mutex::new(Some(Response::from_http(response)))),
    ))
}

/// A copy of the update request, with the page's method and path, and without a body.
///
/// The framework reads a request's path and URLs from axum's `OriginalUri`, which the update
/// request has for the update endpoint: the page's path takes its place, so that `path()`,
/// `url()` and `full_url()` name the page. axum's `MatchedPath` names the update endpoint's
/// route, and can't be made for the page's, so it goes. The route that `current_route` finds
/// stays the update endpoint's: the framework reads it from the request's context when the
/// request has none, and has no way to make the page's.
fn probe(origin: &Origin, scope: &Scope) -> laravel::Result<http::Request<Body>> {
    let mut parts = scope
        .parts()
        .ok_or_else(|| laravel::Error::msg("the update request's parts weren't kept"))?;
    parts.method = Method::from_bytes(origin.method.as_bytes())
        .map_err(|_| refused(419, "the snapshot names no HTTP method"))?;
    let page = origin
        .path
        .parse::<Uri>()
        .map_err(|_| refused(419, "the snapshot names no path"))?;
    parts.extensions.insert(OriginalUri(page.clone()));
    parts.extensions.remove::<MatchedPath>();
    parts.uri = page;
    parts.extensions.remove::<CurrentRoute>();
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::CONTENT_TYPE);
    Ok(http::Request::from_parts(parts, Body::empty()))
}
