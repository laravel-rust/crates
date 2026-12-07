//! A stand-in for the identity providers, for your application's tests.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use crate::state::Saml;
use crate::user::SamlUser;

/// What the fake does and saw.
#[derive(Debug, Default)]
pub(crate) struct FakeState {
    users: Mutex<BTreeMap<String, SamlUser>>,
    redirects: Mutex<Vec<String>>,
    logouts: Mutex<Vec<String>>,
}

impl FakeState {
    pub(crate) fn user(&self, idp: &str) -> Option<SamlUser> {
        self.users
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(idp)
            .cloned()
    }

    pub(crate) fn record_redirect(&self, idp: &str) {
        self.redirects
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(idp.to_owned());
    }

    pub(crate) fn record_logout(&self, idp: &str) {
        self.logouts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(idp.to_owned());
    }
}

/// Stand in for every identity provider of the application, until the returned [`SamlFake`]
/// is dropped.
///
/// While it is held, `GET {prefix}/{idp}/acs` logs in the user you gave with
/// [`login_as`](SamlFake::login_as), without a response or any check, and dispatches
/// [`SamlLogin`](crate::SamlLogin) as a real login does. The `logout` and `sls` routes log the
/// user out of the application and dispatch [`SamlLogout`](crate::SamlLogout) without asking
/// the identity provider. The `login` route still redirects to the identity provider's URL, and
/// [`assert_redirected`](SamlFake::assert_redirected) checks that it did.
///
/// # Panics
///
/// Panics outside an application, or when [`SamlServiceProvider`](crate::SamlServiceProvider)
/// isn't registered.
pub fn fake() -> SamlFake {
    let saml = Saml::current().expect(
        "`laravel_saml::fake()` needs `SamlServiceProvider` in the application's `with_providers`",
    );
    let state = Arc::new(FakeState::default());
    saml.set_fake(Some(Arc::clone(&state)));
    SamlFake { saml, state }
}

/// The fake identity providers, made by [`fake`]. Dropping it puts the real ones back.
#[must_use = "bind the fake to a name, as in `let saml = laravel_saml::fake();`, because dropping it ends it"]
pub struct SamlFake {
    saml: Saml,
    state: Arc<FakeState>,
}

impl fmt::Debug for SamlFake {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SamlFake")
            .field("state", &self.state)
            .finish()
    }
}

impl SamlFake {
    /// Log in as this user when the browser comes back from the identity provider `idp`.
    pub fn login_as(self, idp: &str, user: impl Into<SamlUser>) -> Self {
        let mut user = user.into();
        user.idp = idp.to_owned();
        self.state
            .users
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(idp.to_owned(), user);
        self
    }

    /// Assert that a login was sent to the identity provider `idp`.
    ///
    /// # Panics
    ///
    /// Panics when none was.
    #[track_caller]
    pub fn assert_redirected(&self, idp: &str) {
        let redirects = self
            .state
            .redirects
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        assert!(
            redirects.iter().any(|redirect| redirect == idp),
            "expected a login sent to `{idp}`, but logins went to {redirects:?}"
        );
    }

    /// Assert that a user logged out through the identity provider `idp`.
    ///
    /// # Panics
    ///
    /// Panics when none did.
    #[track_caller]
    pub fn assert_logged_out(&self, idp: &str) {
        let logouts = self
            .state
            .logouts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        assert!(
            logouts.iter().any(|logout| logout == idp),
            "expected a logout through `{idp}`, but logouts went through {logouts:?}"
        );
    }
}

impl Drop for SamlFake {
    fn drop(&mut self) {
        self.saml.set_fake(None);
    }
}
