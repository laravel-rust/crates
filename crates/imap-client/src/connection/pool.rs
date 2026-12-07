//! Open sessions of one account, kept between operations.

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use rustls::ClientConfig;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::session::RealSession;
use super::stream;
use crate::config::AccountConfig;
use crate::error::Error;

/// A session unused for longer than this is checked with `NOOP` before it is used again, as
/// the PHP package checks before every command: the server may have closed it meanwhile.
const CHECK_AFTER: Duration = Duration::from_secs(1);

/// The sessions of one account: at most `max_connections` at once, kept open between
/// operations.
pub(crate) struct Pool {
    name: Arc<str>,
    config: AccountConfig,
    tls: OnceLock<Result<Arc<ClientConfig>, String>>,
    idle: Mutex<Vec<RealSession>>,
    permits: Arc<Semaphore>,
}

impl Pool {
    pub(crate) fn new(name: Arc<str>, config: AccountConfig) -> Arc<Self> {
        let permits = Arc::new(Semaphore::new(config.max_connections.max(1)));
        Arc::new(Self {
            name,
            config,
            tls: OnceLock::new(),
            idle: Mutex::new(Vec::new()),
            permits,
        })
    }

    fn tls_config(&self) -> Result<Arc<ClientConfig>, String> {
        self.tls
            .get_or_init(|| stream::tls_config(&self.config))
            .clone()
    }

    /// A session for one operation: an open one, or a new one.
    pub(crate) async fn checkout(self: &Arc<Self>) -> Result<PooledSession, Error> {
        let permit = Arc::clone(&self.permits)
            .acquire_owned()
            .await
            .expect("the pool's semaphore is never closed");

        loop {
            let session = self
                .idle
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop();
            let Some(mut session) = session else {
                let session = self.connect().await?;
                return Ok(PooledSession::new(
                    session,
                    Some(Arc::clone(self)),
                    Some(permit),
                ));
            };
            if session.last_used.elapsed() > CHECK_AFTER && session.noop().await.is_err() {
                // The server or a proxy closed it while it waited.
                continue;
            }
            return Ok(PooledSession::new(
                session,
                Some(Arc::clone(self)),
                Some(permit),
            ));
        }
    }

    /// A session of its own, outside the pool and its limit, such as for `IDLE`.
    pub(crate) async fn dedicated(&self) -> Result<PooledSession, Error> {
        Ok(PooledSession::new(self.connect().await?, None, None))
    }

    async fn connect(&self) -> Result<RealSession, Error> {
        RealSession::connect(Arc::clone(&self.name), &self.config, || self.tls_config()).await
    }

    /// Whether a session is open and waiting.
    pub(crate) fn is_connected(&self) -> bool {
        !self
            .idle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    /// Sign out of every session that waits.
    pub(crate) async fn close(&self) {
        let sessions =
            std::mem::take(&mut *self.idle.lock().unwrap_or_else(PoisonError::into_inner));
        for mut session in sessions {
            session.logout().await;
        }
    }

    fn put_back(&self, session: RealSession) {
        self.idle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(session);
    }
}

/// A session checked out of a pool, which goes back when dropped unless it broke.
pub(crate) struct PooledSession {
    session: Option<RealSession>,
    pool: Option<Arc<Pool>>,
    _permit: Option<OwnedSemaphorePermit>,
}

impl PooledSession {
    fn new(
        session: RealSession,
        pool: Option<Arc<Pool>>,
        permit: Option<OwnedSemaphorePermit>,
    ) -> Self {
        Self {
            session: Some(session),
            pool,
            _permit: permit,
        }
    }

    /// Sign out, instead of going back to the pool.
    pub(crate) async fn logout(mut self) {
        if let Some(mut session) = self.session.take() {
            session.logout().await;
        }
    }
}

impl Deref for PooledSession {
    type Target = RealSession;

    fn deref(&self) -> &RealSession {
        self.session
            .as_ref()
            .expect("the session is there until dropped")
    }
}

impl DerefMut for PooledSession {
    fn deref_mut(&mut self) -> &mut RealSession {
        self.session
            .as_mut()
            .expect("the session is there until dropped")
    }
}

impl Drop for PooledSession {
    fn drop(&mut self) {
        if let (Some(mut session), Some(pool)) = (self.session.take(), self.pool.take())
            && !session.broken
        {
            session.last_used = Instant::now();
            pool.put_back(session);
        }
    }
}
