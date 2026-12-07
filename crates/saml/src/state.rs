//! The application's SAML state, and what the session remembers between requests.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use laravel::context::Context;
use laravel::session::Session;
use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::config::SamlConfig;
use crate::error::Error;
use crate::idp::Idp;
use crate::messages::NameId;
use crate::testing::FakeState;

/// Where the provider leaves the state, in the application's configuration.
#[derive(Debug, Default, Clone)]
pub(crate) struct Handle(Arc<OnceLock<Saml>>);

impl Handle {
    pub(crate) fn set(&self, saml: Saml) {
        let _ = self.0.set(saml);
    }

    pub(crate) fn get(&self) -> Option<Saml> {
        self.0.get().cloned()
    }
}

/// The identity providers, made ready, and the fake that may stand in for them.
#[derive(Clone)]
pub(crate) struct Saml(Arc<Inner>);

struct Inner {
    config: SamlConfig,
    idps: BTreeMap<String, Result<Idp, Error>>,
    fake: Mutex<Option<Arc<FakeState>>>,
    /// Turns to check a message: `max_concurrent_checks` of them.
    checks: Arc<Semaphore>,
}

impl std::fmt::Debug for Saml {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Saml")
            .field("idps", &self.0.idps.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl Saml {
    pub(crate) fn new(config: SamlConfig, app_url: &str, base_path: &std::path::Path) -> Self {
        let prefix = config.routes.normalized_prefix();
        let idps = config
            .idps
            .iter()
            .map(|(name, idp)| {
                (
                    name.clone(),
                    Idp::prepare(name, idp, app_url, &prefix, base_path, config.limits()),
                )
            })
            .collect();
        let checks = config
            .max_concurrent_checks
            .clamp(1, Semaphore::MAX_PERMITS);
        Self(Arc::new(Inner {
            config,
            idps,
            fake: Mutex::new(None),
            checks: Arc::new(Semaphore::new(checks)),
        }))
    }

    /// Wait for a turn to check a message from an identity provider. At most
    /// `max_concurrent_checks` are checked at once, each on a blocking thread, so a flood of
    /// large messages takes a bounded share of the CPU and memory however many arrive.
    pub(crate) async fn check_permit(&self) -> laravel::Result<OwnedSemaphorePermit> {
        Arc::clone(&self.0.checks)
            .acquire_owned()
            .await
            .map_err(|_| laravel::abort(503))
    }

    /// The state of the application this code runs in.
    pub(crate) fn current() -> Result<Self, Error> {
        if Context::current().is_none() {
            return Err(Error::NotRegistered);
        }
        laravel::config()
            .get::<Handle>()
            .and_then(|handle| handle.0.get().cloned())
            .ok_or(Error::NotRegistered)
    }

    pub(crate) fn config(&self) -> &SamlConfig {
        &self.0.config
    }

    pub(crate) fn idp(&self, name: &str) -> Result<Idp, Error> {
        match self.0.idps.get(name) {
            Some(Ok(idp)) => Ok(idp.clone()),
            Some(Err(error)) => Err(error.clone()),
            None => Err(Error::UnknownIdp(name.to_owned())),
        }
    }

    pub(crate) fn idps(&self) -> Vec<Idp> {
        self.0
            .idps
            .values()
            .filter_map(|idp| idp.as_ref().ok().cloned())
            .collect()
    }

    /// The settings that are wrong, for `boot` to report.
    pub(crate) fn errors(&self) -> Vec<Error> {
        self.0
            .idps
            .values()
            .filter_map(|idp| idp.as_ref().err().cloned())
            .collect()
    }

    pub(crate) fn fake(&self) -> Option<Arc<FakeState>> {
        self.0
            .fake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn set_fake(&self, fake: Option<Arc<FakeState>>) {
        *self.0.fake.lock().unwrap_or_else(PoisonError::into_inner) = fake;
    }
}

/// The session keys.
const REQUESTS: &str = "saml2_requests";
const LOGOUTS: &str = "saml2_logouts";
pub(crate) const LOGIN: &str = "saml2_login";
pub(crate) const FAILURE: &str = "saml2_error";
/// The framework's key for the page a guest asked for before logging in.
pub(crate) const INTENDED: &str = "url.intended";

/// How many login requests a session waits for at once, such as from several tabs.
const MAX_PENDING: usize = 8;

/// A request sent to the identity provider and waiting for its answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Pending {
    id: String,
    expires: i64,
}

/// The SAML login of this session, for logging out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredLogin {
    pub(crate) idp: String,
    pub(crate) name_id: NameId,
    pub(crate) session_index: Option<String>,
}

/// Remember a login request sent to `idp`.
pub(crate) fn remember_request(session: &Session, idp: &str, id: &str, expires: i64, now: i64) {
    let mut all: BTreeMap<String, Vec<Pending>> = session.get(REQUESTS).unwrap_or_default();
    let pending = all.entry(idp.to_owned()).or_default();
    pending.retain(|request| request.expires > now);
    pending.push(Pending {
        id: id.to_owned(),
        expires,
    });
    if pending.len() > MAX_PENDING {
        let excess = pending.len() - MAX_PENDING;
        pending.drain(..excess);
    }
    session.put(REQUESTS, all);
}

/// The login requests sent to `idp` that are still waiting.
pub(crate) fn pending_requests(session: &Session, idp: &str, now: i64) -> Vec<String> {
    let all: BTreeMap<String, Vec<Pending>> = session.get(REQUESTS).unwrap_or_default();
    all.get(idp)
        .map(|pending| {
            pending
                .iter()
                .filter(|request| request.expires > now)
                .map(|request| request.id.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Forget a login request once it was answered: each is answered once.
pub(crate) fn forget_request(session: &Session, idp: &str, id: &str) {
    let mut all: BTreeMap<String, Vec<Pending>> = session.get(REQUESTS).unwrap_or_default();
    if let Some(pending) = all.get_mut(idp) {
        pending.retain(|request| request.id != id);
        if pending.is_empty() {
            all.remove(idp);
        }
    }
    if all.is_empty() {
        session.forget(REQUESTS);
    } else {
        session.put(REQUESTS, all);
    }
}

/// Remember the logout request sent to `idp`.
pub(crate) fn remember_logout(session: &Session, idp: &str, id: &str, expires: i64) {
    let mut all: BTreeMap<String, Pending> = session.get(LOGOUTS).unwrap_or_default();
    all.insert(
        idp.to_owned(),
        Pending {
            id: id.to_owned(),
            expires,
        },
    );
    session.put(LOGOUTS, all);
}

/// Take the logout request sent to `idp`, if it is still waiting.
pub(crate) fn take_logout(session: &Session, idp: &str, now: i64) -> Option<String> {
    let mut all: BTreeMap<String, Pending> = session.get(LOGOUTS).unwrap_or_default();
    let pending = all.remove(idp);
    if all.is_empty() {
        session.forget(LOGOUTS);
    } else {
        session.put(LOGOUTS, all);
    }
    pending
        .filter(|request| request.expires > now)
        .map(|request| request.id)
}

/// The SAML login of this session.
pub(crate) fn stored_login(session: &Session) -> Option<StoredLogin> {
    session.get(LOGIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_checked_a_few_at_a_time() {
        let saml = |checks: usize| {
            let config = SamlConfig {
                max_concurrent_checks: checks,
                ..SamlConfig::default()
            };
            Saml::new(config, "http://localhost", std::path::Path::new("."))
        };

        let two = saml(2);
        let first = Arc::clone(&two.0.checks).try_acquire_owned().unwrap();
        let second = Arc::clone(&two.0.checks).try_acquire_owned().unwrap();
        assert!(Arc::clone(&two.0.checks).try_acquire_owned().is_err());
        drop(first);
        let third = Arc::clone(&two.0.checks).try_acquire_owned().unwrap();
        drop((second, third));

        // At least one, whatever the setting says.
        assert_eq!(saml(0).0.checks.available_permits(), 1);
        assert!(SamlConfig::default().max_concurrent_checks >= 1);
    }
}
