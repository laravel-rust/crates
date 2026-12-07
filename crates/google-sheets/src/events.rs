//! The event this crate dispatches.

use crate::token::AccessToken;

/// A user's access token was refreshed.
///
/// Dispatched with Laravel Rust's events whenever a token given with
/// [`with_token`](crate::Sheets::with_token) is refreshed, after the
/// [`on_refresh`](crate::Sheets::on_refresh) callback, if there is one. Listen for it to store the
/// new token, or to log refreshes:
///
/// ```no_run
/// use laravel::event::Event;
/// use laravel_google_sheets_api::TokenRefreshed;
///
/// pub async fn log_refresh(event: Event<TokenRefreshed>) {
///     tracing::info!(expires_at = ?event.token.expires_at(), "Refreshed a Google token");
/// }
/// ```
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct TokenRefreshed {
    /// The new token, with the refresh token, ready to store.
    pub token: AccessToken,
    /// The token it replaces, as it was given.
    pub previous: AccessToken,
}
