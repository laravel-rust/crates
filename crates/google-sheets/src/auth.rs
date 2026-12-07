//! Access tokens: getting them from Google for a service account, a refresh token or the
//! metadata server, keeping them until they expire, and refreshing users' tokens.

use std::fmt::Display;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::cache::{self, Repository};
use laravel::config::cache::Cache;
use laravel::context::Context;
use laravel::http::client;
use laravel::time::ToSpan;
use serde_json::Value;

use crate::Error;
use crate::client::{Credential, Inner, Sheets, backoff, connection_error, lock};
use crate::credentials::Configured;
use crate::error::excerpt;
use crate::events::TokenRefreshed;
use crate::jwt::{self, Claims, JWT_GRANT};
use crate::token::{AccessToken, now_seconds};

/// How long the metadata server may take to answer, at most.
const METADATA_TIMEOUT: Duration = Duration::from_secs(5);

impl Sheets {
    /// The credentials for the next attempt. `rejected` is an access token Google just refused,
    /// which isn't used again.
    pub(crate) async fn credential(
        &self,
        inner: &Arc<Inner>,
        rejected: Option<&str>,
    ) -> Result<Credential, Error> {
        if let Some(user) = &self.user {
            let current = lock(user).clone();
            let renewable = current.refresh_token().is_some();
            let token = self.user_token(inner, rejected).await?;
            return Ok(Credential::Bearer {
                token: token.access_token().to_owned(),
                renewable,
            });
        }

        match inner.configured()? {
            Configured::ApiKey(key) => Ok(Credential::Key(key)),
            configured => {
                let token = self.configured_token(inner, &configured, rejected).await?;
                Ok(Credential::Bearer {
                    token: token.access_token().to_owned(),
                    renewable: true,
                })
            }
        }
    }

    /// The token calls use: the user's, refreshed when needed, or the configured credentials'.
    /// `None` with an API key.
    pub(crate) async fn token(
        &self,
        inner: &Arc<Inner>,
        rejected: Option<&str>,
    ) -> Result<Option<AccessToken>, Error> {
        if self.user.is_some() {
            return self.user_token(inner, rejected).await.map(Some);
        }
        match inner.configured()? {
            Configured::ApiKey(_) => Ok(None),
            configured => self
                .configured_token(inner, &configured, rejected)
                .await
                .map(Some),
        }
    }

    // The application's own credentials.

    async fn configured_token(
        &self,
        inner: &Arc<Inner>,
        configured: &Configured,
        rejected: Option<&str>,
    ) -> Result<AccessToken, Error> {
        let config = &inner.config;
        let scopes = config.scope_list();

        match configured {
            Configured::ServiceAccount { key, signer } => {
                let subject = self.subject.as_deref().or(config.subject.as_deref());
                let cache_key = token_key(
                    config,
                    "service_account",
                    &[
                        &key.client_email,
                        &scopes,
                        subject.unwrap_or_default(),
                        &config.token_url,
                    ],
                );

                self.remembered(inner, &cache_key, rejected, async {
                    let now = now_seconds();
                    let assertion = jwt::assertion(
                        signer,
                        key.private_key_id.as_deref(),
                        &Claims {
                            issuer: &key.client_email,
                            scope: &scopes,
                            audience: &config.token_url,
                            subject,
                            now,
                        },
                    )?;
                    let body = self
                        .token_request(
                            inner,
                            &[("grant_type", JWT_GRANT), ("assertion", &assertion)],
                        )
                        .await?;
                    tracing::debug!(
                        target: "laravel_google_sheets_api",
                        service_account = %key.client_email,
                        subject,
                        "Got an access token for the Google service account"
                    );
                    AccessToken::issued(&body, now)
                })
                .await
            }
            Configured::AuthorizedUser(user) => {
                let cache_key = token_key(
                    config,
                    "authorized_user",
                    &[&user.client_id, &user.refresh_token, &config.token_url],
                );

                self.remembered(inner, &cache_key, rejected, async {
                    let now = now_seconds();
                    let body = self
                        .token_request(
                            inner,
                            &[
                                ("grant_type", "refresh_token"),
                                ("refresh_token", &user.refresh_token),
                                ("client_id", &user.client_id),
                                ("client_secret", &user.client_secret),
                            ],
                        )
                        .await?;
                    AccessToken::issued(&body, now)
                })
                .await
            }
            Configured::Metadata => {
                if self.subject.is_some() || config.subject.is_some() {
                    return Err(Error::MissingCredentials(
                        "a service account acts as another user only with its key: set `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION`".to_owned(),
                    ));
                }
                let cache_key = token_key(config, "metadata", &[&config.metadata_host, &scopes]);

                self.remembered(inner, &cache_key, rejected, self.metadata_token(inner))
                    .await
            }
            Configured::ApiKey(_) => unreachable!("an API key has no token"),
        }
    }

    /// A token from the metadata server of the Google Cloud machine the application runs on.
    async fn metadata_token(&self, inner: &Inner) -> Result<AccessToken, Error> {
        let config = &inner.config;
        let url = format!(
            "http://{}/computeMetadata/v1/instance/service-accounts/default/token",
            config.metadata_host
        );
        let scopes = config.scopes.join(",");
        let timeout = if config.timeout.is_zero() {
            METADATA_TIMEOUT
        } else {
            (*config.timeout).min(METADATA_TIMEOUT)
        };

        let now = now_seconds();
        let response = client::get(&url)
            .header("metadata-flavor", "Google")
            .query([("scopes", scopes.as_str())])
            .timeout(timeout)
            .send()
            .await
            .map_err(|error| {
                Error::MissingCredentials(format!(
                    "`GOOGLE_SERVICE_ENABLED` is true without a key in `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION`, `GOOGLE_APPLICATION_CREDENTIALS` or the Google Cloud CLI, and Google Cloud's metadata server at `{}` can't be reached ({error})",
                    config.metadata_host
                ))
            })?;

        if !response.successful() {
            return Err(Error::Authentication {
                status: response.status().as_u16(),
                error: format!("HTTP {}", response.status().as_u16()),
                description: Some(excerpt(&response.text())).filter(|text| !text.is_empty()),
            });
        }
        let body: Value = response.json().map_err(|error| {
            Error::UnreadableAnswer(format!("the metadata server's token: {error}"))
        })?;

        tracing::debug!(
            target: "laravel_google_sheets_api",
            host = %config.metadata_host,
            "Got an access token from Google Cloud's metadata server"
        );
        AccessToken::issued(&body, now)
    }

    // Users' tokens.

    /// The user's token, refreshed first when it has expired or Google refused it, and a
    /// refresh token can renew it.
    async fn user_token(
        &self,
        inner: &Arc<Inner>,
        rejected: Option<&str>,
    ) -> Result<AccessToken, Error> {
        let user = self.user.as_ref().expect("a user's token");
        let current = lock(user).clone();
        let now = now_seconds();

        let refused = rejected.is_some_and(|rejected| rejected == current.access_token());
        let Some(refresh_token) = current.refresh_token().map(str::to_owned) else {
            // Nothing can renew it: Google decides whether it still works.
            return Ok(current);
        };
        if !refused && !current.is_expired_at(now) {
            return Ok(current);
        }

        let cache_key = token_key(&inner.config, "user", &[&refresh_token]);
        let usable = |token: &AccessToken| {
            token.access_token() != current.access_token()
                && rejected.is_none_or(|rejected| token.access_token() != rejected)
        };

        // A token that this or another request refreshed already, or a new one.
        let (token, refreshed) = match self.cached(inner, &cache_key).await.filter(usable) {
            Some(cached) => (cached.refreshed(&current), false),
            None => {
                let one_at_a_time = inner.lock_for(&cache_key);
                let _guard = one_at_a_time.lock().await;

                match self.cached(inner, &cache_key).await.filter(usable) {
                    Some(cached) => (cached.refreshed(&current), false),
                    None => {
                        let config = &inner.config;
                        let (Some(client_id), Some(client_secret)) =
                            (config.client_id.as_deref(), config.client_secret.as_deref())
                        else {
                            return Err(Error::MissingCredentials(
                                "the user's token has expired, and refreshing it needs `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET`".to_owned(),
                            ));
                        };

                        let body = self
                            .token_request(
                                inner,
                                &[
                                    ("grant_type", "refresh_token"),
                                    ("refresh_token", &refresh_token),
                                    ("client_id", client_id),
                                    ("client_secret", client_secret),
                                ],
                            )
                            .await?;
                        let refreshed =
                            AccessToken::issued(&body, now_seconds())?.refreshed(&current);
                        self.remember(inner, &cache_key, &refreshed).await;
                        tracing::debug!(
                            target: "laravel_google_sheets_api",
                            "Refreshed the user's Google access token"
                        );
                        (refreshed, true)
                    }
                }
            }
        };

        *lock(user) = token.clone();
        self.tell_refreshed(&current, &token, refreshed).await;

        Ok(token)
    }

    /// Give the token that replaces the one the application gave to the callback: a token just
    /// refreshed, or one an earlier refresh of the same refresh token left in the cache. A token
    /// just refreshed is dispatched as the event too. Their errors are reported, and don't stop
    /// the call.
    async fn tell_refreshed(&self, previous: &AccessToken, token: &AccessToken, refreshed: bool) {
        if let Some(callback) = &self.on_refresh
            && let Err(error) = callback(token.clone()).await
        {
            report(error);
        }

        if refreshed
            && Context::current().is_some()
            && let Err(error) = laravel::event::dispatch(TokenRefreshed {
                token: token.clone(),
                previous: previous.clone(),
            })
            .await
        {
            report(error);
        }
    }

    // The token endpoint.

    /// Post a form to Google's token endpoint, and read the token it answers with. A `429`, a
    /// `5xx` or a lost connection is tried again, as other requests are.
    async fn token_request(&self, inner: &Inner, form: &[(&str, &str)]) -> Result<Value, Error> {
        let config = &inner.config;
        let url = &config.token_url;
        let mut retries = 0;

        loop {
            let outcome = client::post(url)
                .accept_json()
                .timeout(config.timeout)
                .header("cache-control", "no-store")
                .form(form)
                .send()
                .await;

            let wait = match outcome {
                Ok(response) if response.successful() => {
                    return response.json::<Value>().map_err(|error| {
                        Error::UnreadableAnswer(format!("the token endpoint's answer: {error}"))
                    });
                }
                Ok(response) => {
                    let status = response.status().as_u16();
                    let retryable = matches!(status, 408 | 429 | 500..=599);
                    match (retryable && retries < config.retries)
                        .then(|| backoff(config, retries, None))
                        .flatten()
                    {
                        Some(wait) => wait,
                        None => return Err(oauth_error(status, &response.text())),
                    }
                }
                Err(error) => match (retries < config.retries)
                    .then(|| backoff(config, retries, None))
                    .flatten()
                {
                    Some(wait) => wait,
                    None => return Err(connection_error(url, &error)),
                },
            };

            tracing::warn!(
                target: "laravel_google_sheets_api",
                retry = retries + 1,
                "Google's token endpoint didn't answer with a token; retrying"
            );
            laravel::task::sleep(wait).await;
            retries += 1;
        }
    }

    // Keeping tokens.

    /// The token cached under `key`, or a new one from `fetch`, which is then cached. Calls that
    /// need the same token at once wait for one `fetch`.
    async fn remembered(
        &self,
        inner: &Arc<Inner>,
        key: &str,
        rejected: Option<&str>,
        fetch: impl Future<Output = Result<AccessToken, Error>>,
    ) -> Result<AccessToken, Error> {
        let usable =
            |token: &AccessToken| rejected.is_none_or(|rejected| token.access_token() != rejected);

        if let Some(token) = self.cached(inner, key).await.filter(usable) {
            return Ok(token);
        }

        let one_at_a_time = inner.lock_for(key);
        let _guard = one_at_a_time.lock().await;
        if let Some(token) = self.cached(inner, key).await.filter(usable) {
            return Ok(token);
        }
        if rejected.is_some() {
            self.forget(inner, key).await;
        }

        let token = fetch.await?;
        self.remember(inner, key, &token).await;
        Ok(token)
    }

    /// The token kept under `key` while it is valid: this process's copy, or the cache's, which
    /// other processes may have put there.
    async fn cached(&self, inner: &Inner, key: &str) -> Option<AccessToken> {
        let now = now_seconds();
        {
            let mut tokens = lock(&inner.tokens);
            match tokens.get(key) {
                Some(token) if token.seconds_left(now) > 0 => return Some(token.clone()),
                Some(_) => {
                    tokens.remove(key);
                }
                None => {}
            }
        }

        let store = self.store(inner)?;
        let token = match store.get::<String>(key).await {
            Ok(encrypted) => encrypted
                .and_then(|encrypted| laravel::crypt::decrypt::<AccessToken>(&encrypted).ok())
                .filter(|token| token.seconds_left(now) > 0)?,
            Err(error) => {
                cache_unusable(inner, &error);
                return None;
            }
        };

        lock(&inner.tokens).insert(key.to_owned(), token.clone());
        Some(token)
    }

    /// Keep a token until 30 seconds before it expires: in this process, and in the cache,
    /// encrypted with the application's key.
    async fn remember(&self, inner: &Inner, key: &str, token: &AccessToken) {
        let seconds = token.seconds_left(now_seconds());
        if seconds <= 0 {
            return;
        }
        lock(&inner.tokens).insert(key.to_owned(), token.clone());

        let Some(store) = self.store(inner) else {
            return;
        };
        let kept = match laravel::crypt::encrypt(token) {
            Ok(encrypted) => store.put(key, encrypted, seconds.seconds()).await,
            Err(error) => Err(error),
        };
        if let Err(error) = kept {
            cache_unusable(inner, &error);
        }
    }

    async fn forget(&self, inner: &Inner, key: &str) {
        lock(&inner.tokens).remove(key);
        if let Some(store) = self.store(inner)
            && let Err(error) = store.forget(key).await
        {
            cache_unusable(inner, &error);
        }
    }

    /// The cache store that keeps tokens: `GOOGLE_CACHE_STORE`, or the default one. `None`
    /// outside an application, or when the store isn't defined.
    fn store(&self, inner: &Inner) -> Option<Repository> {
        Context::current()?;

        let config = laravel::config();
        let name = inner
            .config
            .cache_store
            .clone()
            .unwrap_or_else(|| config.section::<Cache>().default.clone());

        if !config.section::<Cache>().stores.contains_key(&name) {
            cache_unusable(inner, &format!("the cache store `{name}` isn't defined"));
            return None;
        }
        match cache::store(&name) {
            Ok(store) => Some(store),
            Err(error) => {
                cache_unusable(inner, &error);
                None
            }
        }
    }
}

impl Inner {
    /// The lock that one request for the token under `key` holds.
    pub(crate) fn lock_for(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(
            lock(&self.locks)
                .entry(key.to_owned())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }
}

/// Say, once, that the cache can't keep tokens, so that each process gets its own.
fn cache_unusable(inner: &Inner, problem: &dyn Display) {
    if inner.cache_unusable.swap(true, Ordering::Relaxed) {
        tracing::debug!(
            target: "laravel_google_sheets_api",
            %problem,
            "Google access tokens can't be kept in the cache"
        );
    } else {
        tracing::warn!(
            target: "laravel_google_sheets_api",
            %problem,
            "Google access tokens can't be kept in the cache, so each process keeps its own; set GOOGLE_CACHE_STORE to a store that works, and APP_KEY"
        );
    }
}

/// The cache key of a token: a hash of what the token is for, so that no secret is in the key.
fn token_key(config: &crate::SheetsConfig, kind: &str, parts: &[&str]) -> String {
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    for part in parts {
        context.update(part.as_bytes());
        context.update(&[0]);
    }
    let digest = URL_SAFE_NO_PAD.encode(&context.finish().as_ref()[..18]);
    config.cache_key(&format!("token_{kind}_{digest}"))
}

/// The error the token endpoint answered with: `{"error": "invalid_grant",
/// "error_description": "..."}`.
fn oauth_error(status: u16, body: &str) -> Error {
    let json = serde_json::from_str::<Value>(body).unwrap_or(Value::Null);
    let error = json["error"]
        .as_str()
        .map(str::to_owned)
        // Some answers wrap a Google API error instead.
        .or_else(|| json["error"]["status"].as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("HTTP {status}"));
    let description = json["error_description"]
        .as_str()
        .or_else(|| json["error"]["message"].as_str())
        .map(str::to_owned)
        .or_else(|| {
            let text = excerpt(body);
            (!text.is_empty() && !text.starts_with('{')).then_some(text)
        });

    Error::Authentication {
        status,
        error,
        description,
    }
}

/// Report an error of the application's callback or listener, as the framework reports errors.
fn report(error: laravel::Error) {
    if Context::current().is_some() {
        laravel::report(error);
    } else {
        tracing::error!(target: "laravel_google_sheets_api", %error, "A token refresh callback failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_endpoint_errors_say_googles_code_and_description() {
        let refused = oauth_error(
            400,
            r#"{"error":"invalid_grant","error_description":"Invalid JWT Signature."}"#,
        );
        assert_eq!(
            refused,
            Error::Authentication {
                status: 400,
                error: "invalid_grant".to_owned(),
                description: Some("Invalid JWT Signature.".to_owned()),
            }
        );

        let bare = oauth_error(503, "Service Unavailable");
        assert_eq!(
            bare.to_string(),
            "Google refused to issue an access token: HTTP 503 (Service Unavailable)"
        );
    }

    #[test]
    fn token_keys_hold_no_secret_and_differ_by_what_they_are_for() {
        let config = crate::SheetsConfig::default();
        let one = token_key(&config, "user", &["test-refresh-token-one"]);
        let two = token_key(&config, "user", &["test-refresh-token-two"]);

        assert!(one.starts_with("google_sheets_token_user_"));
        assert!(!one.contains("refresh"));
        assert_ne!(one, two);
        assert_eq!(one, token_key(&config, "user", &["test-refresh-token-one"]));
    }
}
