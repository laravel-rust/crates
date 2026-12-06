//! The middleware that lets this crate keep tokens in the request's session.

use laravel::http::{Next, Request, Response, middleware};

use crate::storage::with_session;

/// Makes the request's session the one this crate keeps tokens in, for session storage.
///
/// [`SalesforceServiceProvider`](crate::SalesforceServiceProvider) adds it to the `web`
/// group, after the middleware that starts the session. On a route without a session it does
/// nothing.
#[middleware]
pub async fn share_session(request: Request, next: Next) -> Response {
    match request.session() {
        Ok(session) => {
            let session = session.clone();
            with_session(session, next.run(request)).await
        }
        Err(_) => next.run(request).await,
    }
}
