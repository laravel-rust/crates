//! The `web` middleware that mounts components which ordinary views ask for with `livewire(..)`.

use std::sync::Arc;

use laravel::axum::body::Body;
use laravel::http::{IntoResponse, Middleware, Next, Redirect, Request, Response, header};

use crate::config::LivewireConfig;
use crate::frame::Scope;
use crate::lifecycle::{self, Origin, Previous, redirect_of};
use crate::page::inject_assets;

/// Lets any view in a `web` route mount components with `{{ livewire("name") }}`, and adds
/// Livewire's styles and script to pages that render a component without them.
///
/// [`LivewireServiceProvider`](crate::LivewireServiceProvider) adds it to the `web` group. Views
/// render synchronously while components mount asynchronously, so `livewire(..)` leaves a marker
/// in the HTML, and the middleware mounts the component in its place once the handler returns.
#[derive(Debug, Clone, Copy, Default)]
pub struct HandleComponents;

impl Middleware for HandleComponents {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let (parts, body) = request.into_http().into_parts();
        let saved = parts.clone();
        let request = Request::from_http(laravel::axum::http::Request::from_parts(parts, body));

        let scope = Scope::new(false);
        scope.set_session(request.session().ok().cloned());
        let response = Arc::clone(&scope).run(next.run(request)).await;

        let config = LivewireConfig::current();
        let needs_assets =
            config.inject_assets && scope.rendered_component() && !scope.rendered_scripts();
        if !scope.has_loose() && !needs_assets {
            return Ok(response);
        }
        let is_html = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("text/html"));
        if !is_html || !response.status().is_success() {
            return Ok(response);
        }

        let (mut head, body) = response.into_http().into_parts();
        let bytes = laravel::axum::body::to_bytes(body, usize::MAX)
            .await
            .map_err(|error| laravel::Error::msg(format!("the page couldn't be read: {error}")))?;
        let Ok(page) = String::from_utf8(bytes.to_vec()) else {
            return Ok(Response::from_http(
                laravel::axum::http::Response::from_parts(head, Body::from(bytes)),
            ));
        };

        scope.set_request(Arc::new(Request::from_http(
            laravel::axum::http::Request::from_parts(saved, Body::empty()),
        )));
        let pending = scope.take_loose();
        let origin = Origin::of(&scope);
        let resolved = Arc::clone(&scope)
            .run(async {
                lifecycle::resolve_children(
                    page,
                    pending,
                    None,
                    &Previous::default(),
                    &scope,
                    &origin,
                )
                .await
            })
            .await;
        let page = match resolved {
            Ok((page, _, _)) => page,
            Err(error) => {
                return match redirect_of(&error) {
                    Some(url) => Ok(Redirect::to(url).into_response()),
                    None => Err(error),
                };
            }
        };
        let page = Arc::clone(&scope)
            .run(async { inject_assets(page, &scope, &config) })
            .await;

        head.headers.remove(header::CONTENT_LENGTH);
        Ok(Response::from_http(
            laravel::axum::http::Response::from_parts(head, Body::from(page)),
        ))
    }
}
