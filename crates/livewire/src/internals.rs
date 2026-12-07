//! The parts of Laravel Rust that it doesn't document for applications, all in one place.
//!
//! - The application's route table, which the framework keeps in its `Context` for its own crates
//!   (`Internals::part`, which `laravel-rust-core` exports for them). Persistent middleware needs
//!   the middleware of the route a page was rendered on.
//! - Running a middleware group around a router of our own (`MiddlewareGroup::apply_to_router`,
//!   which is public but hidden from the documentation). Persistent middleware runs that way,
//!   without the page's handler.

use laravel::axum::Router;
use laravel::context::Context;
use laravel::http::MiddlewareGroup;
use laravel::routing::RouteTable;
use laravel_core::context::Internals as _;

/// Calls `read` with the current application's route table, or returns `None` outside an
/// application.
pub(crate) fn with_routes<T>(read: impl FnOnce(&RouteTable) -> T) -> Option<T> {
    let context = Context::current()?;
    Some(read(context.part::<RouteTable>()))
}

/// `router` behind the middleware of `group`, as the framework puts a route behind its group's.
pub(crate) fn behind(group: &MiddlewareGroup, router: Router) -> Router {
    group.apply_to_router(router)
}
