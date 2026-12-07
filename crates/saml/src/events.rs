//! The events the routes dispatch: a user logged in, a user logged out.

use std::fmt;

use laravel::auth::{Auth, Authenticatable};
use laravel::axum::extract::FromRequestParts as _;
use laravel::axum::http::request::Parts;
use laravel::event::Event;

use crate::user::SamlUser;

/// The request an event was dispatched in, for [`SamlLogin::auth`] and [`SamlLogout::auth`].
#[derive(Clone)]
pub(crate) struct RequestHandle(Parts);

impl RequestHandle {
    pub(crate) fn new(parts: Parts) -> Self {
        Self(parts)
    }

    async fn auth<U: Authenticatable>(&self) -> laravel::Result<Auth<U>> {
        // The parts share the request's session and cookies, so a login here is the request's.
        let mut parts = self.0.clone();
        Auth::<U>::from_request_parts(&mut parts, &()).await
    }
}

/// A user logged in at an identity provider, and the response passed every check: the PHP
/// package's `Saml2LoginEvent`.
///
/// Listen to it and sign your own user in: find them by [`SamlUser::name_id`] or an attribute,
/// create them if they're new, and call [`auth`](Self::auth)'s `login`. A listener that
/// returns an error refuses the login; the error is the response.
///
/// It is dispatched inside the request, so listen to it directly, not with a queued listener.
#[derive(Event)]
#[non_exhaustive]
pub struct SamlLogin {
    /// The identity provider's name.
    pub idp: String,
    /// The user the identity provider vouched for.
    pub user: SamlUser,
    /// Where the user goes next: the page they asked for, checked to be on this application.
    pub redirect_to: String,
    pub(crate) request: RequestHandle,
}

impl SamlLogin {
    /// The request's authentication for your user type, to log the user in with:
    ///
    /// ```no_run
    /// # use laravel::auth::{Authenticatable, RememberToken};
    /// # #[derive(Clone, Authenticatable)]
    /// # pub struct User { id: i64, password: Option<laravel::hash::PasswordHash>, remember_token: Option<RememberToken> }
    /// # async fn find_or_create(_: &laravel_saml::SamlUser) -> laravel::Result<User> { todo!() }
    /// use laravel::event::Event;
    /// use laravel_saml::SamlLogin;
    ///
    /// async fn log_in(event: Event<SamlLogin>) -> laravel::Result<()> {
    ///     let user = find_or_create(&event.user).await?;
    ///     event.auth::<User>().await?.login(&user).await?;
    ///     Ok(())
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails as the [`Auth`] extractor does, such as when the application registered no
    /// session guard for `U`.
    pub async fn auth<U: Authenticatable>(&self) -> laravel::Result<Auth<U>> {
        self.request.auth().await
    }
}

impl fmt::Debug for SamlLogin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SamlLogin")
            .field("idp", &self.idp)
            .field("user", &self.user)
            .field("redirect_to", &self.redirect_to)
            .finish_non_exhaustive()
    }
}

/// Who started a logout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LogoutOrigin {
    /// The identity provider asked, with a logout request: the user logged out there, or in
    /// another application of the same single sign-on.
    IdentityProvider,
    /// The application asked, through the `logout` route, and the identity provider confirmed
    /// (or has no single logout).
    Application,
}

/// A user logged out of their single sign-on session: the PHP package's `Saml2LogoutEvent`.
///
/// Listen to it and log the user out of the application with [`auth`](Self::auth)'s `logout`.
/// When the identity provider asks, it is only dispatched if the logout request names the user
/// that logged in through it in this browser.
#[derive(Event)]
#[non_exhaustive]
pub struct SamlLogout {
    /// The identity provider's name.
    pub idp: String,
    /// The NameID of the user logging out.
    pub name_id: Option<String>,
    /// The identity provider's sessions that end.
    pub session_indexes: Vec<String>,
    /// Who started it.
    pub origin: LogoutOrigin,
    pub(crate) request: RequestHandle,
}

impl SamlLogout {
    /// The request's authentication for your user type, to log the user out with.
    ///
    /// # Errors
    ///
    /// Fails as the [`Auth`] extractor does.
    pub async fn auth<U: Authenticatable>(&self) -> laravel::Result<Auth<U>> {
        self.request.auth().await
    }
}

impl fmt::Debug for SamlLogout {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SamlLogout")
            .field("idp", &self.idp)
            .field("name_id", &self.name_id)
            .field("session_indexes", &self.session_indexes)
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}
