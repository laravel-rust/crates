#![doc = include_str!("../README.md")]

mod command;
mod config;
mod error;
mod http;
mod provider;
mod record;
mod store;

pub use config::ObserveConfig;
pub use error::Error;
pub use provider::ObserveServiceProvider;

/// Name who is using the application, for the request or job that is running.
///
/// The name can be anything that tells your users apart: an identifier, an email address.
/// Call it wherever the user is known, for example in a middleware after the session
/// starts:
///
/// ```
/// laravel_observe::identify(42);
/// laravel_observe::identify("taylor@example.com");
/// ```
///
/// Without it, the dashboard looks for the user under the keys `user.id`, `user_id`,
/// `auth.id` and `auth_id` of Laravel's context.
pub fn identify(user: impl std::fmt::Display) {
    tracing::debug!(target: "laravel_observe::identify", user = %user);
}

/// Helpers for this package's own tests.
#[doc(hidden)]
pub mod testing {
    use std::sync::Arc;

    use tracing_subscriber::layer::SubscriberExt;

    use crate::store::Observe;

    /// What the access cookie holds for a visitor who signed in with `token`.
    #[must_use]
    pub fn access_cookie(token: &str) -> String {
        crate::http::gate::pass(token)
    }

    /// Record what the application does on the current thread, until the returned guard
    /// is dropped. Laravel installs no log layers in tests, so a test that wants to see
    /// what would be recorded installs the recorder itself.
    ///
    /// # Errors
    ///
    /// Fails when the package is disabled, so that there is no recorder.
    pub async fn record(
        app: &laravel::Application,
    ) -> laravel::Result<tracing::subscriber::DefaultGuard> {
        let observe = app
            .scope(async || laravel::resolve::<Observe>().await)
            .await?;
        let level = &app.config().logging.level;
        let layer = crate::provider::layer(
            Arc::clone(&observe.recorder),
            level.filter(),
            level.filter(),
            false,
        );

        Ok(tracing::subscriber::set_default(
            tracing_subscriber::registry().with(layer),
        ))
    }
}
