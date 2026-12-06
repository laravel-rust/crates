//! The request middleware: it notes which request the application is answering.

use std::sync::Arc;

use laravel::http::{Next, Request, Response, middleware};

use crate::client::{Bugsnag, request_info};
use crate::scope::{self, Kind, Scope};

/// Notes the request the application is answering, so that errors are reported with its URL,
/// method, headers and client address, and counts it as a session when sessions are captured.
///
/// [`BugsnagServiceProvider`](crate::BugsnagServiceProvider) adds it to every request. It
/// reads the request's headers and query string, never its body.
#[middleware]
pub async fn capture_request(request: Request, next: Next) -> Response {
    let Some(client) = Bugsnag::current().filter(Bugsnag::should_notify) else {
        return next.run(request).await;
    };

    // The logging layer has made a scope for the request already. Where the layer isn't
    // installed, as in tests, the request gets one here.
    let scope = scope::current().unwrap_or_else(|| Arc::new(Scope::new(Kind::Request)));
    {
        let mut data = scope.lock();
        data.kind = Kind::Request;
        data.request = Some(request_info(&request));
    }
    if client.config().auto_capture_sessions {
        client.start_session_in(&scope);
    }

    let response = scope::with_request(Arc::clone(&scope), next.run(request)).await;

    // An error that was reported without failing the request has waited long enough.
    if let Some(pending) = scope.take_pending() {
        pending.finish();
    }

    response
}
