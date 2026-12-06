//! The request middleware: it notes which request the application is answering, and who made
//! it.

use std::sync::Arc;

use laravel::context::Context;
use laravel::http::{Middleware, Next, Request, Response};
use laravel::time::ToSpan;

use crate::client::Rollbar;
use crate::item::Person;
use crate::scope::{self, Kind, Scope};

/// How long finding a request's person may take before its items go without one.
const PERSON_SECONDS: i64 = 2;

/// Notes the request the application is answering, so that items are sent with its URL,
/// method, route and client address, and with the person who made it.
///
/// [`RollbarServiceProvider`](crate::RollbarServiceProvider) adds it to the `web` and `api`
/// middleware groups, where the route is known. It reads the request's head, never its body.
/// For routes outside those groups, add it yourself:
///
/// ```no_run
/// use laravel::routing::Router;
/// use laravel_rollbar::CaptureRequest;
///
/// # async fn hook() -> &'static str { "ok" }
/// # fn routes(route: &mut Router) {
/// route.post("/hooks/stripe", hook).middleware(CaptureRequest);
/// # }
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct CaptureRequest;

impl Middleware for CaptureRequest {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let Some(client) = Rollbar::current().filter(Rollbar::enabled) else {
            return Ok(next.run(request).await);
        };

        // The logging layer has made a scope for the request already. Where the layer isn't
        // installed, the request gets one here.
        let scope = scope::current().unwrap_or_else(|| Arc::new(Scope::new(Kind::Request)));
        {
            let mut data = scope.lock();
            data.kind = Kind::Request;
            data.request = Some(client.request_info(&request));
        }

        let Some(resolver) = client.config().person_from.clone() else {
            return Ok(scope::with_request(scope, next.run(request)).await);
        };

        // Who made the request is asked once the handler is done, and only when the request
        // reported something. Until then its items wait, and the request's head is kept to
        // ask with.
        let (parts, body) = request.into_http().into_parts();
        let head = parts.clone();
        let request = Request::from_http(http::Request::from_parts(parts, body));

        scope.lock().holding = true;
        let held = Held {
            client,
            scope: Arc::clone(&scope),
            context: Context::current(),
            released: false,
        };

        let response = scope::with_request(scope, next.run(request)).await;

        // Messages the request logged become items of its own before they are released.
        crate::client::settle();

        let person = if held.waiting() {
            let probe = Request::from_http(http::Request::from_parts(head, Default::default()));

            laravel::task::timeout(PERSON_SECONDS.seconds(), resolver(probe))
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        held.release(person);

        Ok(response)
    }
}

/// The items of a request that wait for its person. Dropped without being released, as when
/// the client goes away mid-request, they are sent without one.
struct Held {
    client: Rollbar,
    scope: Arc<Scope>,
    context: Option<Context>,
    released: bool,
}

impl Held {
    fn waiting(&self) -> bool {
        !self.scope.lock().held.is_empty()
    }

    fn release(mut self, person: Option<Person>) {
        self.released = true;
        self.send(person);
    }

    fn send(&self, person: Option<Person>) {
        let items = {
            let mut data = self.scope.lock();
            data.holding = false;
            std::mem::take(&mut data.held)
        };

        for mut item in items {
            if item.person.is_none() {
                item.person.clone_from(&person);
            }
            self.client.send(item, self.context.clone());
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if !self.released {
            self.send(None);
        }
    }
}
