//! Where tokens are kept between requests: the session, the cache, or the client itself. Refused
//! sign-ins are kept with the token, or in the cache for the application's own account.

use std::fmt::Display;
use std::future::Future;
use std::sync::PoisonError;
use std::sync::atomic::Ordering;

use laravel::cache::{self, Repository};
use laravel::config::cache::{Cache, StoreConfig};
use laravel::context::Context;
use laravel::session::Session;
use laravel::time::ToSpan;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::client::Salesforce;
use crate::config::TokenStorage;
use crate::refusal::Refusal;
use crate::token::Token;

/// How long the cache keeps a token "for good": ten years, which every cache store's
/// expiration column can hold.
const FOREVER_DAYS: i64 = 3650;

tokio::task_local! {
    /// The session of the request being answered, set by the `web` group's middleware.
    static SESSION: Session;
}

/// Run `future` with `session` as the session this crate keeps tokens in.
pub(crate) async fn with_session<F: Future>(session: Session, future: F) -> F::Output {
    SESSION.scope(session, future).await
}

/// The session of the request being answered.
pub(crate) fn current_session() -> Result<Session, Error> {
    SESSION
        .try_with(Session::clone)
        .map_err(|_| Error::NoSession)
}

/// A web server sign-in waiting for its callback, kept in the session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct PendingLogin {
    pub(crate) state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) verifier: Option<String>,
    pub(crate) login_url: String,
    pub(crate) callback_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) redirect: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) data: Option<serde_json::Value>,
}

impl Salesforce {
    /// The stored token, when there is one.
    ///
    /// A token that can't be decrypted, such as one encrypted with a key the application no
    /// longer has, counts as none.
    pub(crate) async fn load(&self) -> Result<Option<Token>, Error> {
        let key = self.config().key("token");

        let encrypted: Option<String> = match self.config().storage {
            TokenStorage::Memory => {
                return Ok(self
                    .0
                    .memory
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone());
            }
            TokenStorage::Session => current_session()?.get(&key),
            TokenStorage::Cache => self.cache_get(&key).await?,
        };

        let Some(encrypted) = encrypted else {
            return Ok(None);
        };

        match laravel::crypt::decrypt::<Token>(&encrypted) {
            Ok(token) => Ok(Some(token)),
            Err(error) => {
                tracing::debug!(
                    target: "laravel_salesforce",
                    %error,
                    "The stored Salesforce token can't be decrypted, so it is forgotten"
                );
                self.forget_stored().await?;
                Ok(None)
            }
        }
    }

    /// Keep the token, encrypted with the application's key unless it stays in memory.
    pub(crate) async fn save(&self, token: &Token) -> Result<(), Error> {
        let key = self.config().key("token");

        if self.config().storage == TokenStorage::Memory {
            *self.0.memory.lock().unwrap_or_else(PoisonError::into_inner) = Some(token.clone());
            return Ok(());
        }

        let encrypted =
            laravel::crypt::encrypt(token).map_err(|error| Error::Storage(error.to_string()))?;

        match self.config().storage {
            TokenStorage::Session => current_session()?.put(&key, encrypted),
            TokenStorage::Cache => {
                self.cache_put(&key, encrypted, self.token_seconds())
                    .await?;
            }
            TokenStorage::Memory => unreachable!("kept above"),
        }

        Ok(())
    }

    /// How long the cache keeps a token.
    fn token_seconds(&self) -> i64 {
        let config = self.config();
        if config.store_forever {
            FOREVER_DAYS * 24 * 60 * 60
        } else {
            i64::try_from(config.expire_in).unwrap_or(i64::MAX).max(1)
        }
    }

    /// Forget the stored token.
    pub(crate) async fn forget_stored(&self) -> Result<(), Error> {
        let key = self.config().key("token");

        match self.config().storage {
            TokenStorage::Memory => {
                *self.0.memory.lock().unwrap_or_else(PoisonError::into_inner) = None;
            }
            TokenStorage::Session => current_session()?.forget(&key),
            TokenStorage::Cache => self.cache_forget(&key).await?,
        }

        Ok(())
    }

    /// The refusal kept with the token, whichever credentials it is about.
    pub(crate) async fn load_refusal(&self) -> Result<Option<Refusal>, Error> {
        let key = self.config().key("refusal");

        let encrypted: Option<String> = match self.config().storage {
            TokenStorage::Memory => {
                return Ok(self
                    .0
                    .refusal
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone());
            }
            TokenStorage::Session => current_session()?.get(&key),
            TokenStorage::Cache => self.cache_get(&key).await?,
        };

        // A refusal that can't be decrypted is no reason not to sign in.
        Ok(encrypted.and_then(|encrypted| laravel::crypt::decrypt::<Refusal>(&encrypted).ok()))
    }

    /// Keep a refusal with the token for `seconds`, encrypted unless it stays in memory.
    pub(crate) async fn save_refusal(&self, refusal: &Refusal, seconds: i64) -> Result<(), Error> {
        let key = self.config().key("refusal");

        if self.config().storage == TokenStorage::Memory {
            *self
                .0
                .refusal
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(refusal.clone());
            return Ok(());
        }

        let encrypted =
            laravel::crypt::encrypt(refusal).map_err(|error| Error::Storage(error.to_string()))?;

        match self.config().storage {
            TokenStorage::Session => current_session()?.put(&key, encrypted),
            TokenStorage::Cache => self.cache_put(&key, encrypted, seconds.max(1)).await?,
            TokenStorage::Memory => unreachable!("kept above"),
        }

        Ok(())
    }

    /// Forget the refusal kept with the token.
    pub(crate) async fn forget_refusal(&self) -> Result<(), Error> {
        let key = self.config().key("refusal");

        match self.config().storage {
            TokenStorage::Memory => {
                *self
                    .0
                    .refusal
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = None;
            }
            TokenStorage::Session => current_session()?.forget(&key),
            TokenStorage::Cache => self.cache_forget(&key).await?,
        }

        Ok(())
    }

    /// The refusal of the application's own account with these settings that the cache keeps.
    /// `None` too when the cache can't be used, which the log says once.
    pub(crate) async fn cached_refusal(&self, fingerprint: &str) -> Option<Refusal> {
        let cache = self.refusal_cache()?;

        match cache.get::<String>(&self.refusal_key(fingerprint)).await {
            // A refusal that can't be decrypted is no reason not to sign in.
            Ok(encrypted) => {
                encrypted.and_then(|encrypted| laravel::crypt::decrypt::<Refusal>(&encrypted).ok())
            }
            Err(error) => {
                self.cache_unusable(&error);
                None
            }
        }
    }

    /// Keep a refusal of the application's own account in the cache for `seconds`, under the
    /// fingerprint of its settings, so that every session and every process that uses the
    /// store sees it. Whether the cache kept it.
    pub(crate) async fn cache_refusal(
        &self,
        fingerprint: &str,
        refusal: &Refusal,
        seconds: i64,
    ) -> bool {
        let Some(cache) = self.refusal_cache() else {
            return false;
        };

        let kept = match laravel::crypt::encrypt(refusal) {
            Ok(encrypted) => {
                cache
                    .put(
                        &self.refusal_key(fingerprint),
                        encrypted,
                        seconds.max(1).seconds(),
                    )
                    .await
            }
            Err(error) => Err(error),
        };

        match kept {
            Ok(()) => true,
            Err(error) => {
                self.cache_unusable(&error);
                false
            }
        }
    }

    /// Forget the refusal of the application's own account with these settings that the
    /// cache keeps.
    pub(crate) async fn forget_cached_refusal(&self, fingerprint: &str) {
        if let Some(cache) = self.refusal_cache()
            && let Err(error) = cache.forget(&self.refusal_key(fingerprint)).await
        {
            self.cache_unusable(&error);
        }
    }

    /// The store that keeps refusals of the application's own account: `SF_CACHE_STORE`, or
    /// the default store. `None` outside an application, and when the store isn't defined or
    /// keeps nothing.
    fn refusal_cache(&self) -> Option<Repository> {
        Context::current()?;

        let config = laravel::config();
        let cache = config.section::<Cache>();
        let name = self
            .config()
            .cache_store
            .as_deref()
            .unwrap_or(&cache.default);

        let problem = match cache.stores.get(name) {
            None => format!("the cache store `{name}` isn't defined"),
            Some(StoreConfig::Discard) => format!("the cache store `{name}` keeps nothing"),
            Some(_) => match cache::store(name) {
                Ok(store) => return Some(store),
                Err(error) => error.to_string(),
            },
        };

        self.cache_unusable(&problem);
        None
    }

    /// Say, once, that refusals of the application's own account are kept with the token,
    /// since the cache can't keep them.
    fn cache_unusable(&self, problem: &dyn Display) {
        if self.0.cache_unusable.swap(true, Ordering::Relaxed) {
            tracing::debug!(
                target: "laravel_salesforce",
                %problem,
                "A refused sign-in can't be kept in the cache"
            );
        } else {
            tracing::warn!(
                target: "laravel_salesforce",
                %problem,
                "A refused sign-in can't be kept in the cache, so it is kept with the token, where \
                 only the same session or process finds it; set SF_CACHE_STORE to a store that works"
            );
        }
    }

    /// The cache key of a refusal of the application's own account with these settings.
    fn refusal_key(&self, fingerprint: &str) -> String {
        self.config().key(&format!("refusal_{fingerprint}"))
    }

    /// Keep a web server sign-in for its callback.
    pub(crate) fn put_pending(&self, session: &Session, login: &PendingLogin) {
        session.put(&self.config().key("login"), login);
    }

    /// Take the web server sign-in the callback belongs to, so that each works once.
    pub(crate) fn pull_pending(&self, session: &Session) -> Option<PendingLogin> {
        session.pull(&self.config().key("login"))
    }

    async fn cache_get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, Error> {
        let result = match self.config().cache_store.as_deref() {
            Some(store) => cache::store(store).map_err(storage)?.get(key).await,
            None => cache::get(key).await,
        };

        result.map_err(storage)
    }

    async fn cache_put(&self, key: &str, value: String, seconds: i64) -> Result<(), Error> {
        let ttl = seconds.seconds();

        let result = match self.config().cache_store.as_deref() {
            Some(store) => {
                cache::store(store)
                    .map_err(storage)?
                    .put(key, value, ttl)
                    .await
            }
            None => cache::put(key, value, ttl).await,
        };

        result.map_err(storage)
    }

    async fn cache_forget(&self, key: &str) -> Result<(), Error> {
        let result = match self.config().cache_store.as_deref() {
            Some(store) => cache::store(store).map_err(storage)?.forget(key).await,
            None => cache::forget(key).await,
        };

        result.map(|_| ()).map_err(storage)
    }
}

fn storage(error: laravel::Error) -> Error {
    Error::Storage(error.to_string())
}
