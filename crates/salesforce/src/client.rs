//! The client: signing in, renewing tokens, and sending API requests with them.

use std::fmt;
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use laravel::context::Context;
use laravel::http::Method;
use laravel::http::client::{self, Error as ClientError};
use serde_json::Value;

use crate::Error;
use crate::config::{AuthMethod, SalesforceConfig};
use crate::error::{ApiError, excerpt};
use crate::fake::FakeOrg;
use crate::jwt::{self, PrivateKey};
use crate::raw::ApiResponse;
use crate::refusal::{self, Refusal};
use crate::token::{ApiVersion, Token, TokenResponse};

/// The grant type of the JWT bearer flow.
pub(crate) const JWT_GRANT: &str = "urn:ietf:params:oauth:grant-type:jwt-bearer";

/// Answers to an expired session that aren't one: an org's settings refused the connected app,
/// and signing in again wouldn't change that. Retrying them would loop.
const NOT_EXPIRED: [&str; 2] = [
    "Connected app is not attached to Agent",
    "This session is not valid for use with the REST API",
];

/// Where the application keeps the [`Salesforce`] client the provider made, so that the
/// functions of this crate find it.
#[derive(Debug, Default)]
pub(crate) struct Handle(OnceLock<Salesforce>);

impl Handle {
    pub(crate) fn set(&self, client: Salesforce) {
        let _ = self.0.set(client);
    }
}

/// A connection to a Salesforce org: how to sign in, where the token is kept, and the API.
///
/// [`SalesforceServiceProvider`](crate::SalesforceServiceProvider) makes one from your
/// configuration. The functions of this crate, such as [`query`](crate::query), use it, and a
/// handler can ask for it with `Inject<Salesforce>`. Clones share the same connection.
///
/// To work with a second org, make a client of its own from a configuration of its own:
///
/// ```no_run
/// use laravel_salesforce::{AuthMethod, Salesforce, SalesforceConfig, TokenStorage};
///
/// # async fn example() -> laravel::Result<()> {
/// let mut config = SalesforceConfig::default();
/// config.auth_method = AuthMethod::UserPassword;
/// config.consumer_key = Some("3MVG9...".to_owned());
/// config.consumer_secret = Some("...".to_owned());
/// config.username = Some("integration@europe.example.com".to_owned());
/// config.password = Some("...".to_owned());
/// config.storage = TokenStorage::Memory;
///
/// let europe = Salesforce::new(config);
/// let accounts = europe.query("SELECT Id, Name FROM Account").get::<serde_json::Value>().await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Salesforce(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    pub(crate) config: SalesforceConfig,
    /// The fingerprint of the configured credentials, which a refusal is about.
    fingerprint: String,
    /// The token, with `TokenStorage::Memory`.
    pub(crate) memory: Mutex<Option<Token>>,
    /// A refused sign-in kept with the token, with `TokenStorage::Memory`.
    pub(crate) refusal: Mutex<Option<Refusal>>,
    /// Whether the log said that the cache can't keep refusals of the application's account.
    pub(crate) cache_unusable: AtomicBool,
    /// Held while signing in or renewing the token, so that calls that all need a token get it
    /// from one attempt.
    renewing: tokio::sync::Mutex<()>,
    /// How many sign-in attempts have finished.
    finished: AtomicU64,
    /// The last attempt that failed: its number, its credentials' fingerprint, and its error,
    /// which the calls that waited for it share.
    failed: Mutex<Option<(u64, String, Error)>>,
    /// The fake org that answers instead of Salesforce, while a test fakes it.
    pub(crate) fake: Mutex<Option<Arc<FakeOrg>>>,
}

/// Whose credentials a sign-in uses, which decides where a refusal of them is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Account {
    /// The application's own account, from its settings. A refusal is kept in the cache, so
    /// that every session and every process sees it, or with the token when the cache can't
    /// keep it.
    Application,
    /// A person's own username and password. A refusal is kept with their token.
    Person,
}

impl fmt::Debug for Salesforce {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Salesforce")
            .field("config", &self.0.config)
            .field("faked", &self.fake_org().is_some())
            .finish_non_exhaustive()
    }
}

/// What a request sends.
#[derive(Debug, Clone)]
pub(crate) enum Body {
    Json(Value),
    Bytes(Vec<u8>, String),
}

/// A request to the API, before the token and the address are known.
#[derive(Debug, Clone)]
pub(crate) struct Call {
    pub(crate) method: Method,
    /// A whole URL, a path from the instance such as `/services/apexrest/orders`, or a path
    /// from the API version's resources, such as `sobjects/Account`.
    pub(crate) path: String,
    pub(crate) query: Vec<(String, String)>,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Option<Body>,
}

impl Call {
    pub(crate) fn new(method: Method, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            query: Vec::new(),
            headers: Vec::new(),
            body: None,
        }
    }

    pub(crate) fn get(path: impl Into<String>) -> Self {
        Self::new(Method::GET, path)
    }

    pub(crate) fn query(mut self, name: &str, value: impl Into<String>) -> Self {
        self.query.push((name.to_owned(), value.into()));
        self
    }

    pub(crate) fn json(mut self, body: Value) -> Self {
        self.body = Some(Body::Json(body));
        self
    }
}

impl Salesforce {
    /// A client for the org the configuration describes.
    #[must_use]
    pub fn new(config: SalesforceConfig) -> Self {
        Self(Arc::new(Inner {
            fingerprint: credentials(&config),
            config,
            memory: Mutex::new(None),
            refusal: Mutex::new(None),
            cache_unusable: AtomicBool::new(false),
            renewing: tokio::sync::Mutex::new(()),
            finished: AtomicU64::new(0),
            failed: Mutex::new(None),
            fake: Mutex::new(None),
        }))
    }

    /// The application's client, which the service provider made. `None` outside an
    /// application, or when the provider isn't registered.
    #[must_use]
    pub fn current() -> Option<Self> {
        Context::current()?;

        laravel::config()
            .get::<Handle>()
            .and_then(|handle| handle.0.get().cloned())
    }

    /// The application's client, or the error that says to register the provider.
    pub(crate) fn require() -> Result<Self, Error> {
        Self::current().ok_or(Error::ProviderNotRegistered)
    }

    /// The configuration the client was made with.
    #[must_use]
    pub fn config(&self) -> &SalesforceConfig {
        &self.0.config
    }

    pub(crate) fn fake_org(&self) -> Option<Arc<FakeOrg>> {
        self.0
            .fake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    // Signing in.

    /// Sign in now with the configured flow, keep the token, and return it.
    ///
    /// The username-password, JWT bearer and client credentials flows sign in by themselves
    /// the first time the API is called, so calling this first isn't needed. It checks the
    /// credentials, such as from a deploy script.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::SignInThroughBrowser`] for the web server flow, with
    /// [`Error::MissingConfig`] when a credential the flow needs isn't set, and with
    /// [`Error::Authentication`] when Salesforce refuses them, or refused them less than
    /// `SF_LOGIN_RETRY_SECONDS` ago.
    pub async fn authenticate(&self) -> Result<Token, Error> {
        if let Some(org) = self.fake_org() {
            return Ok(org.connect(self));
        }
        if !self.config().auth_method.signs_in_by_itself() {
            return Err(Error::SignInThroughBrowser);
        }

        let fingerprint = self.0.fingerprint.clone();
        let seen = self.0.finished.load(Ordering::SeqCst);
        let _one_at_a_time = self.0.renewing.lock().await;
        let token = self
            .attempt(seen, &fingerprint, Account::Application, self.sign_in())
            .await?;
        let token = self.with_version(token).await?;
        self.save(&token).await?;

        Ok(token)
    }

    /// Sign in with the username-password flow as this user, in place of the configured one,
    /// and keep the token. This is how each person of your application can use their own
    /// Salesforce account with session storage.
    ///
    /// A refusal of these credentials is kept with the token, in the person's session with
    /// session storage, and holds there for `SF_LOGIN_RETRY_SECONDS`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::MissingConfig`] without a consumer key and secret, and with
    /// [`Error::Authentication`] when Salesforce refuses the credentials, or refused them less
    /// than `SF_LOGIN_RETRY_SECONDS` ago.
    pub async fn authenticate_user(&self, username: &str, password: &str) -> Result<Token, Error> {
        if let Some(org) = self.fake_org() {
            return Ok(org.connect(self));
        }

        let config = self.config();
        let login_url = config.login_url.clone();
        // A refusal of these credentials doesn't hold for others, such as the right password.
        let fingerprint = refusal::fingerprint(&[
            "authenticate_user",
            &login_url,
            config.consumer_key.as_deref().unwrap_or_default(),
            config.consumer_secret.as_deref().unwrap_or_default(),
            username,
            password,
        ]);

        let seen = self.0.finished.load(Ordering::SeqCst);
        let _one_at_a_time = self.0.renewing.lock().await;
        let token = self
            .attempt(
                seen,
                &fingerprint,
                Account::Person,
                self.password_grant(&login_url, username, password),
            )
            .await?;
        let token = self.with_version(token).await?;
        self.save(&token).await?;

        Ok(token)
    }

    /// Renew the access token now: with the refresh token when there is one, or by signing in
    /// again with a flow that signs in by itself. The application does this by itself when
    /// Salesforce says the session expired.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::NotConnected`] when no token is stored and the flow can't sign in
    /// by itself, and with [`Error::SessionExpired`] when the token can't be renewed.
    pub async fn refresh(&self) -> Result<Token, Error> {
        if let Some(org) = self.fake_org() {
            return org.token(self);
        }

        match self.load().await? {
            Some(token) => self.renew(&token).await,
            None => self.stored_or_signed_in().await,
        }
    }

    /// Revoke the token at Salesforce, and forget it. With a refresh token, the refresh
    /// token is revoked, which revokes the access tokens issued with it too.
    ///
    /// # Errors
    ///
    /// Fails when Salesforce can't be reached. A token Salesforce no longer knows is simply
    /// forgotten.
    pub async fn revoke(&self) -> Result<(), Error> {
        if let Some(org) = self.fake_org() {
            org.disconnect();
            return Ok(());
        }

        let Some(token) = self.load().await? else {
            return Ok(());
        };
        let revoked = token
            .refresh_token
            .as_deref()
            .unwrap_or(&token.access_token);
        let url = self.config().revoke_url(&token.login_url);

        let response = client::post(&url)
            .timeout(self.config().timeout)
            .form([("token", revoked)])
            .send()
            .await
            .map_err(|error| connection_error(&url, &error))?;

        // A `400` says Salesforce doesn't know the token: it is revoked already, or expired.
        if response.server_error() {
            return Err(oauth_error(response.status().as_u16(), &response.text()));
        }

        self.forget().await
    }

    /// Forget the stored token without telling Salesforce, and a refused sign-in kept with it.
    /// The next call signs in again, or for the web server flow, needs the person to sign in
    /// again.
    ///
    /// A refusal of the application's own account that the cache keeps isn't forgotten: it
    /// holds until its cool-down ends or the settings change, so that signing out can't make
    /// Salesforce try a refused password again.
    ///
    /// # Errors
    ///
    /// Fails when the storage can't be reached, such as session storage outside the `web`
    /// group.
    pub async fn forget(&self) -> Result<(), Error> {
        if let Some(org) = self.fake_org() {
            org.disconnect();
            return Ok(());
        }

        self.forget_stored().await?;
        self.forget_refusal().await?;
        *self.0.failed.lock().unwrap_or_else(PoisonError::into_inner) = None;

        Ok(())
    }

    /// The token, signing in first with a flow that signs in by itself when none is stored.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::NotConnected`] when nobody has signed in through the web server
    /// flow, and as [`authenticate`](Self::authenticate) does when signing in fails.
    pub async fn token(&self) -> Result<Token, Error> {
        if let Some(org) = self.fake_org() {
            return org.token(self);
        }

        let token = self.stored_or_signed_in().await?;
        self.with_version(token).await
    }

    /// Whether a token is stored, without signing in.
    ///
    /// # Errors
    ///
    /// Fails when the storage can't be reached, such as session storage outside the `web`
    /// group.
    pub async fn has_token(&self) -> Result<bool, Error> {
        if let Some(org) = self.fake_org() {
            return Ok(org.is_connected());
        }

        Ok(self.load().await?.is_some())
    }

    /// The instance URL the API is called at, such as `https://example.my.salesforce.com`.
    ///
    /// # Errors
    ///
    /// Fails as [`token`](Self::token) does.
    pub async fn instance_url(&self) -> Result<String, Error> {
        let token = self.token().await?;
        Ok(self.instance(&token).to_owned())
    }

    /// The address of the API version's resources, such as
    /// `https://example.my.salesforce.com/services/data/v62.0`.
    ///
    /// # Errors
    ///
    /// Fails as [`token`](Self::token) does.
    pub async fn base_url(&self) -> Result<String, Error> {
        let token = self.token().await?;
        Ok(format!(
            "{}{}",
            self.instance(&token),
            self.version_path(&token)
        ))
    }

    /// The stored token, or a new one from a flow that signs in by itself.
    async fn stored_or_signed_in(&self) -> Result<Token, Error> {
        if let Some(token) = self.load().await? {
            return Ok(token);
        }
        if !self.config().auth_method.signs_in_by_itself() {
            return Err(Error::NotConnected);
        }

        // A refusal that is cooling down answers at once, without waiting for the lock.
        let fingerprint = self.0.fingerprint.clone();
        if let Some(refusal) = self.refusal_for(&fingerprint, Account::Application).await? {
            return Err(refusal.error());
        }

        let seen = self.0.finished.load(Ordering::SeqCst);
        let _one_at_a_time = self.0.renewing.lock().await;
        // Another request may have signed in while this one waited.
        if let Some(token) = self.load().await? {
            return Ok(token);
        }

        let token = self
            .attempt(seen, &fingerprint, Account::Application, self.sign_in())
            .await?;
        let token = self.with_version(token).await?;
        self.save(&token).await?;

        Ok(token)
    }

    /// Sign in once for every call that waited for a sign-in, with the renewing lock held.
    ///
    /// An attempt that failed while this call waited gives this call its error. A refusal of
    /// the same credentials that is cooling down gives its error too. Otherwise `sign_in` runs:
    /// a refusal starts the cool-down, and a success ends it.
    async fn attempt(
        &self,
        seen: u64,
        fingerprint: &str,
        account: Account,
        sign_in: impl Future<Output = Result<Token, Error>>,
    ) -> Result<Token, Error> {
        if let Some(error) = self.failed_since(seen, fingerprint) {
            return Err(error);
        }
        if let Some(refusal) = self.refusal_for(fingerprint, account).await? {
            return Err(refusal.error());
        }

        let result = sign_in.await;
        let number = self.0.finished.fetch_add(1, Ordering::SeqCst) + 1;

        match &result {
            Ok(_) => {
                *self.0.failed.lock().unwrap_or_else(PoisonError::into_inner) = None;
                if account == Account::Application {
                    self.forget_cached_refusal(fingerprint).await;
                }
                self.forget_refusal().await?;
            }
            Err(error) => {
                *self.0.failed.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some((number, fingerprint.to_owned(), error.clone()));

                let seconds = i64::try_from(self.config().login_retry_seconds).unwrap_or(i64::MAX);
                if seconds > 0
                    && let Some(refusal) =
                        Refusal::of(error, fingerprint, now_seconds().saturating_add(seconds))
                {
                    tracing::warn!(
                        target: "laravel_salesforce",
                        %error,
                        seconds,
                        "Salesforce refused to sign in; the same credentials won't be tried again for a while"
                    );
                    let cached = account == Account::Application
                        && self.cache_refusal(fingerprint, &refusal, seconds).await;
                    if !cached {
                        self.save_refusal(&refusal, seconds).await?;
                    }
                }
            }
        }

        result
    }

    /// The error of an attempt with these credentials that finished after `seen` attempts had,
    /// for a call that waited while it ran.
    fn failed_since(&self, seen: u64, fingerprint: &str) -> Option<Error> {
        self.0
            .failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|(number, failed, _)| *number > seen && failed == fingerprint)
            .map(|(_, _, error)| error.clone())
    }

    /// The refusal of these credentials, while it is cooling down.
    ///
    /// A refusal of the application's own account is looked for in the cache, and then with the
    /// token, where it is kept when the cache couldn't keep it.
    async fn refusal_for(
        &self,
        fingerprint: &str,
        account: Account,
    ) -> Result<Option<Refusal>, Error> {
        if self.config().login_retry_seconds == 0 {
            return Ok(None);
        }

        let now = now_seconds();
        let holds = |refusal: &Refusal| refusal.holds(fingerprint, now);
        let cached = match account {
            Account::Application => self.cached_refusal(fingerprint).await.filter(holds),
            Account::Person => None,
        };
        let refusal = match cached {
            Some(refusal) => Some(refusal),
            None => self.load_refusal().await?.filter(holds),
        };
        if let Some(refusal) = &refusal {
            tracing::debug!(
                target: "laravel_salesforce",
                seconds_left = refusal.seconds_left(now),
                "Not signing in to Salesforce again yet: the same credentials were refused"
            );
        }

        Ok(refusal)
    }

    /// A new token from the configured flow. It isn't stored yet, and its API version isn't
    /// known yet.
    async fn sign_in(&self) -> Result<Token, Error> {
        let config = self.config();
        let token = match config.auth_method {
            AuthMethod::WebServer => return Err(Error::SignInThroughBrowser),
            AuthMethod::UserPassword => {
                let username = config
                    .username
                    .as_deref()
                    .ok_or(Error::MissingConfig("SF_USERNAME"))?;
                let password = config
                    .password
                    .as_deref()
                    .ok_or(Error::MissingConfig("SF_PASSWORD"))?;
                let password = format!(
                    "{password}{}",
                    config.security_token.as_deref().unwrap_or_default()
                );

                self.password_grant(&config.login_url, username, &password)
                    .await?
            }
            AuthMethod::Jwt => self.jwt_grant().await?,
            AuthMethod::ClientCredentials => {
                let (key, secret) = self.client_credentials()?;
                let response = self
                    .token_request(
                        &config.token_url(&config.login_url),
                        &[
                            ("grant_type", "client_credentials"),
                            ("client_id", key),
                            ("client_secret", secret),
                        ],
                    )
                    .await?;

                Token::issued(response, &config.login_url)?
            }
        };

        tracing::debug!(
            target: "laravel_salesforce",
            flow = %config.auth_method,
            instance = %token.instance_url,
            "Signed in to Salesforce"
        );

        Ok(token)
    }

    fn client_credentials(&self) -> Result<(&str, &str), Error> {
        let config = self.config();
        let key = config
            .consumer_key
            .as_deref()
            .ok_or(Error::MissingConfig("SF_CONSUMER_KEY"))?;
        let secret = config
            .consumer_secret
            .as_deref()
            .ok_or(Error::MissingConfig("SF_CONSUMER_SECRET"))?;

        Ok((key, secret))
    }

    async fn password_grant(
        &self,
        login_url: &str,
        username: &str,
        password: &str,
    ) -> Result<Token, Error> {
        let (key, secret) = self.client_credentials()?;
        let response = self
            .token_request(
                &self.config().token_url(login_url),
                &[
                    ("grant_type", "password"),
                    ("client_id", key),
                    ("client_secret", secret),
                    ("username", username),
                    ("password", password),
                ],
            )
            .await?;

        Token::issued(response, login_url)
    }

    async fn jwt_grant(&self) -> Result<Token, Error> {
        let config = self.config();
        let key = config
            .consumer_key
            .as_deref()
            .ok_or(Error::MissingConfig("SF_CONSUMER_KEY"))?;
        let username = config
            .username
            .as_deref()
            .ok_or(Error::MissingConfig("SF_USERNAME"))?;
        let private_key = PrivateKey::from_pem(&self.private_key_pem()?)?;
        let now = laravel::now().timestamp().as_second();
        let assertion = jwt::assertion(&private_key, key, username, &config.login_url, now)?;

        // As in Forrest, a configured instance signs in too, which a My Domain needs.
        let server = config.instance_url.as_deref().unwrap_or(&config.login_url);
        let response = self
            .token_request(
                &config.token_url(server),
                &[("grant_type", JWT_GRANT), ("assertion", &assertion)],
            )
            .await?;

        Token::issued(response, &config.login_url)
    }

    fn private_key_pem(&self) -> Result<String, Error> {
        let config = self.config();
        if let Some(pem) = &config.private_key {
            return Ok(pem.clone());
        }
        let path = config
            .private_key_path
            .as_deref()
            .ok_or(Error::MissingConfig("SF_PRIVATE_KEY"))?;

        let resolved = if path.is_relative() && Context::current().is_some() {
            laravel::config().app.base_path.join(path)
        } else {
            path.to_path_buf()
        };

        std::fs::read_to_string(&resolved).map_err(|error| {
            Error::InvalidPrivateKey(format!("`{}` can't be read ({error})", display(path)))
        })
    }

    /// Renew an expired token: refresh it, or sign in again. When another request renewed it
    /// meanwhile, that token is used.
    pub(crate) async fn renew(&self, stale: &Token) -> Result<Token, Error> {
        let seen = self.0.finished.load(Ordering::SeqCst);
        let _one_at_a_time = self.0.renewing.lock().await;

        if let Some(stored) = self.load().await?
            && stored.access_token != stale.access_token
        {
            return Ok(stored);
        }

        let signs_in = self.config().auth_method.signs_in_by_itself();
        let renewed = if stale.refresh_token.is_some() {
            match self.refresh_grant(stale).await {
                Ok(token) => token,
                Err(Error::Authentication { .. }) if signs_in => {
                    self.sign_in_again(stale, seen).await?
                }
                Err(Error::Authentication { error, .. }) => {
                    tracing::debug!(
                        target: "laravel_salesforce",
                        %error,
                        "Salesforce refused the refresh token"
                    );
                    self.forget_stored().await?;
                    return Err(Error::SessionExpired);
                }
                Err(other) => return Err(other),
            }
        } else if signs_in {
            self.sign_in_again(stale, seen).await?
        } else {
            self.forget_stored().await?;
            return Err(Error::SessionExpired);
        };

        let renewed = self.with_version(renewed).await?;
        self.save(&renewed).await?;

        Ok(renewed)
    }

    /// A new token in place of an expired one. On the same instance, it calls the same API
    /// version, so the version isn't looked up again.
    ///
    /// When Salesforce refuses the credentials, the expired token is forgotten, so that later
    /// calls wait out the cool-down without calling the API with it.
    async fn sign_in_again(&self, stale: &Token, seen: u64) -> Result<Token, Error> {
        let fingerprint = self.0.fingerprint.clone();
        let attempt = self.attempt(seen, &fingerprint, Account::Application, self.sign_in());
        let mut token = match attempt.await {
            Ok(token) => token,
            Err(error) => {
                if error.is_refused_sign_in() {
                    self.forget_stored().await?;
                }
                return Err(error);
            }
        };

        if token.instance_url == stale.instance_url {
            token.version.clone_from(&stale.version);
            token.resources.clone_from(&stale.resources);
        }
        Ok(token)
    }

    async fn refresh_grant(&self, token: &Token) -> Result<Token, Error> {
        let config = self.config();
        let key = config
            .consumer_key
            .as_deref()
            .ok_or(Error::MissingConfig("SF_CONSUMER_KEY"))?;
        let refresh_token = token.refresh_token.as_deref().unwrap_or_default();

        let mut form = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", key),
        ];
        if let Some(secret) = config.consumer_secret.as_deref() {
            form.push(("client_secret", secret));
        }

        let response = self
            .token_request(&config.token_url(&token.login_url), &form)
            .await?;

        tracing::debug!(target: "laravel_salesforce", "Refreshed the Salesforce access token");

        token.renewed(response)
    }

    /// Post a form to a token endpoint, and read the token it answers with.
    pub(crate) async fn token_request(
        &self,
        url: &str,
        form: &[(&str, &str)],
    ) -> Result<TokenResponse, Error> {
        let response = client::post(url)
            .accept_json()
            .timeout(self.config().timeout)
            .form(form)
            .send()
            .await
            .map_err(|error| connection_error(url, &error))?;

        let status = response.status().as_u16();
        let body: Value = response.json().unwrap_or(Value::Null);

        if !response.successful() || body.get("error").is_some() {
            return Err(oauth_error(status, &response.text()));
        }

        TokenResponse::read(&body)
    }

    /// The token with the API version it calls: the configured one, or the newest one the
    /// instance offers, which is then stored with it.
    pub(crate) async fn with_version(&self, mut token: Token) -> Result<Token, Error> {
        // A version in the configuration is the one calls use, so the token says so too.
        if let Some(configured) = self.config().version() {
            if token.api_version() != Some(configured.as_str()) {
                token.version = Some(ApiVersion::new(&configured));
            }
            return Ok(token);
        }
        if token.version.is_some() {
            return Ok(token);
        }

        let response = self.dispatch(&Call::get("/services/data"), &token).await?;
        let response = checked(response)?;
        let versions: Vec<ApiVersion> = response.json()?;

        token.version = Some(ApiVersion::newest(versions).ok_or_else(|| {
            Error::UnreadableAnswer("the instance lists no API versions".to_owned())
        })?);

        Ok(token)
    }

    // Calling the API.

    /// Send a request with the token, renewing the token once when the session expired.
    pub(crate) async fn send(&self, call: Call) -> Result<ApiResponse, Error> {
        if let Some(org) = self.fake_org() {
            return org.answer(self, &call);
        }

        let stored = self.stored_or_signed_in().await?;
        let token = self.with_version(stored.clone()).await?;
        if token != stored {
            self.save(&token).await?;
        }

        let response = self.dispatch(&call, &token).await?;
        if !session_expired(&response) {
            return checked(response);
        }

        tracing::debug!(
            target: "laravel_salesforce",
            status = response.status(),
            "The Salesforce session expired; renewing the token"
        );
        let token = self.renew(&token).await?;

        checked(self.dispatch(&call, &token).await?)
    }

    /// Send a request with this token, once.
    async fn dispatch(&self, call: &Call, token: &Token) -> Result<ApiResponse, Error> {
        let url = self.url(&call.path, token);

        let mut request = client::request(call.method.clone(), &url)
            .header(
                "authorization",
                format!("{} {}", token.token_type, token.access_token),
            )
            .accept_json()
            .timeout(self.config().timeout);
        if !call.query.is_empty() {
            request = request.query(&call.query);
        }
        for (name, value) in &call.headers {
            request = request.header(name, value);
        }
        request = match &call.body {
            Some(Body::Json(body)) => request.json(body),
            Some(Body::Bytes(bytes, content_type)) => request.body(bytes.clone(), content_type),
            None => request,
        };

        let response = request
            .send()
            .await
            .map_err(|error| connection_error(&url, &error))?;

        Ok(ApiResponse::from_client(&response))
    }

    /// The address of a request's path.
    pub(crate) fn url(&self, path: &str, token: &Token) -> String {
        if path.starts_with("http://") || path.starts_with("https://") {
            return path.to_owned();
        }

        let instance = self.instance(token);
        if path.starts_with('/') {
            return format!("{instance}{path}");
        }

        let base = format!("{instance}{}", self.version_path(token));
        if path.is_empty() {
            base
        } else {
            format!("{base}/{path}")
        }
    }

    /// The instance the API is called at: the configured one, or the token's.
    pub(crate) fn instance<'a>(&'a self, token: &'a Token) -> &'a str {
        self.config()
            .instance_url
            .as_deref()
            .unwrap_or(&token.instance_url)
            .trim_end_matches('/')
    }

    /// The path of the API version's resources, such as `/services/data/v62.0`.
    pub(crate) fn version_path(&self, token: &Token) -> String {
        format!("/services/data/v{}", self.version(token))
    }

    /// The API version calls use, such as `62.0`.
    pub(crate) fn version(&self, token: &Token) -> String {
        self.config()
            .version()
            .or_else(|| {
                token
                    .version
                    .as_ref()
                    .map(|version| version.version.clone())
            })
            .unwrap_or_else(|| crate::fake::DEFAULT_VERSION.to_owned())
    }
}

/// The fingerprint of the settings a flow that signs in by itself uses, which a refusal is
/// about.
fn credentials(config: &SalesforceConfig) -> String {
    let key_path = config
        .private_key_path
        .as_deref()
        .map(display)
        .unwrap_or_default();

    refusal::fingerprint(&[
        config.auth_method.name(),
        &config.login_url,
        config.instance_url.as_deref().unwrap_or_default(),
        config.consumer_key.as_deref().unwrap_or_default(),
        config.consumer_secret.as_deref().unwrap_or_default(),
        config.username.as_deref().unwrap_or_default(),
        config.password.as_deref().unwrap_or_default(),
        config.security_token.as_deref().unwrap_or_default(),
        config.private_key.as_deref().unwrap_or_default(),
        &key_path,
    ])
}

/// Now, in seconds since the epoch: the application's clock, which tests can move, or the
/// system's outside an application.
pub(crate) fn now_seconds() -> i64 {
    if Context::current().is_some() {
        return laravel::now().timestamp().as_second();
    }

    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Whether Salesforce said the session expired, so that renewing the token may help.
fn session_expired(response: &ApiResponse) -> bool {
    match response.status() {
        401 => {
            let body = response.text();
            !NOT_EXPIRED.iter().any(|message| body.contains(message))
        }
        403 => response.text().trim() == "Bad_OAuth_Token",
        _ => false,
    }
}

/// The response, or the error Salesforce answered with.
pub(crate) fn checked(response: ApiResponse) -> Result<ApiResponse, Error> {
    if response.status() < 400 {
        return Ok(response);
    }

    let text = response.text();
    let errors = serde_json::from_str::<Value>(&text)
        .map(|body| ApiError::list(&body))
        .unwrap_or_default();

    Err(Error::Api {
        status: response.status(),
        body: if errors.is_empty() {
            excerpt(&text)
        } else {
            String::new()
        },
        errors,
    })
}

/// The error an OAuth endpoint answered with: JSON, or a form-encoded body.
pub(crate) fn oauth_error(status: u16, body: &str) -> Error {
    let (error, description) = match serde_json::from_str::<Value>(body) {
        Ok(json) => (
            json["error"].as_str().map(str::to_owned),
            json["error_description"].as_str().map(str::to_owned),
        ),
        Err(_) => {
            let pairs: Vec<(String, String)> = url::form_urlencoded::parse(body.trim().as_bytes())
                .into_owned()
                .collect();
            let find = |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.clone())
            };
            (find("error"), find("error_description"))
        }
    };

    Error::Authentication {
        status,
        error: error.unwrap_or_else(|| format!("HTTP {status}")),
        description: description.or_else(|| {
            let body = excerpt(body);
            (!body.is_empty() && !body.starts_with('{')).then_some(body)
        }),
    }
}

/// The error for a request that got no answer. The address loses its query string, which may
/// hold a query's text.
pub(crate) fn connection_error(url: &str, error: &ClientError) -> Error {
    let url = url.split('?').next().unwrap_or(url).to_owned();

    if error.is_timeout() {
        Error::TimedOut { url }
    } else {
        Error::Unreachable {
            url,
            reason: error.to_string(),
        }
    }
}

fn display(path: &Path) -> String {
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use laravel::stream::StreamExt;
    use serde_json::json;

    use super::*;
    use crate::config::TokenStorage;

    fn refused() -> Error {
        Error::Authentication {
            status: 400,
            error: "invalid_grant".to_owned(),
            description: Some("authentication failure".to_owned()),
        }
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime")
            .block_on(future)
    }

    /// A client whose token and refusals stay in memory, so that no application is needed.
    fn in_memory(login_retry_seconds: u64) -> Salesforce {
        Salesforce::new(SalesforceConfig {
            auth_method: AuthMethod::UserPassword,
            storage: TokenStorage::Memory,
            login_retry_seconds,
            ..SalesforceConfig::default()
        })
    }

    /// `calls` calls at once, each of which signs in with the application's credentials as the
    /// client does: it waits for the lock, then tries a sign-in that gives way to the others
    /// before Salesforce answers.
    async fn sign_in_at_once(
        client: &Salesforce,
        fingerprint: &str,
        calls: usize,
        tried: &AtomicUsize,
        answer: fn() -> Result<Token, Error>,
    ) -> Vec<Result<Token, Error>> {
        sign_in_at_once_as(
            Account::Application,
            client,
            fingerprint,
            calls,
            tried,
            answer,
        )
        .await
    }

    /// [`sign_in_at_once`] with the credentials of this account.
    async fn sign_in_at_once_as(
        account: Account,
        client: &Salesforce,
        fingerprint: &str,
        calls: usize,
        tried: &AtomicUsize,
        answer: fn() -> Result<Token, Error>,
    ) -> Vec<Result<Token, Error>> {
        let call = || async {
            let seen = client.0.finished.load(Ordering::SeqCst);
            let _one_at_a_time = client.0.renewing.lock().await;

            client
                .attempt(seen, fingerprint, account, async {
                    tried.fetch_add(1, Ordering::SeqCst);
                    tokio::task::yield_now().await;
                    answer()
                })
                .await
        };

        laravel::stream::iter(0..calls)
            .map(|_| call())
            .buffer_unordered(calls)
            .collect()
            .await
    }

    fn token() -> Result<Token, Error> {
        Ok(Token {
            access_token: "token".to_owned(),
            refresh_token: None,
            instance_url: "https://example.my.salesforce.com".to_owned(),
            id: None,
            token_type: "Bearer".to_owned(),
            issued_at: None,
            signature: None,
            scope: None,
            login_url: "https://login.salesforce.com".to_owned(),
            version: None,
            resources: None,
        })
    }

    #[test]
    fn calls_that_wait_for_a_sign_in_share_its_failure() {
        // With the cool-down off too, calls that wait together make one attempt.
        for seconds in [60, 0] {
            let client = in_memory(seconds);
            let tried = AtomicUsize::new(0);

            let results = block_on(sign_in_at_once(&client, "credentials", 6, &tried, || {
                Err(refused())
            }));

            assert_eq!(
                tried.load(Ordering::SeqCst),
                1,
                "cool-down of {seconds} seconds"
            );
            assert_eq!(results.len(), 6);
            assert!(
                results
                    .iter()
                    .all(|result| result.as_ref().err() == Some(&refused()))
            );
        }
    }

    #[test]
    fn a_refusal_cools_down_for_the_same_credentials_only() {
        let client = in_memory(60);
        let tried = AtomicUsize::new(0);

        block_on(sign_in_at_once(&client, "credentials", 1, &tried, || {
            Err(refused())
        }));
        // Later calls with the same credentials get Salesforce's answer without asking again.
        let later = block_on(sign_in_at_once(&client, "credentials", 3, &tried, || {
            Err(refused())
        }));
        assert_eq!(tried.load(Ordering::SeqCst), 1);
        assert!(
            later
                .iter()
                .all(|result| result.as_ref().err() == Some(&refused()))
        );

        // Other credentials, such as after the configuration changed, are tried at once, and
        // their success ends the cool-down.
        block_on(sign_in_at_once(
            &client,
            "fixed credentials",
            1,
            &tried,
            token,
        ));
        assert_eq!(tried.load(Ordering::SeqCst), 2);
        assert!(client.0.refusal.lock().unwrap().is_none());
        block_on(sign_in_at_once(&client, "credentials", 1, &tried, || {
            Err(refused())
        }));
        assert_eq!(tried.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn outside_an_application_every_refusal_is_kept_with_the_client() {
        // Without an application there is no cache, so the application's refusal is kept where
        // its token is, as a person's is, and there is nothing to warn about.
        for account in [Account::Application, Account::Person] {
            let client = in_memory(60);
            let tried = AtomicUsize::new(0);

            for _ in 0..3 {
                block_on(sign_in_at_once_as(
                    account,
                    &client,
                    "credentials",
                    1,
                    &tried,
                    || Err(refused()),
                ));
            }

            assert_eq!(tried.load(Ordering::SeqCst), 1, "{account:?}");
            assert!(client.0.refusal.lock().unwrap().is_some(), "{account:?}");
            assert!(
                !client.0.cache_unusable.load(Ordering::SeqCst),
                "{account:?}"
            );
        }
    }

    #[test]
    fn a_failure_that_isnt_a_refusal_doesnt_cool_down() {
        let client = in_memory(60);
        let tried = AtomicUsize::new(0);
        let unreachable = || {
            Err(Error::Unreachable {
                url: "https://login.salesforce.com/services/oauth2/token".to_owned(),
                reason: "connection refused".to_owned(),
            })
        };

        for _ in 0..3 {
            block_on(sign_in_at_once(
                &client,
                "credentials",
                1,
                &tried,
                unreachable,
            ));
        }
        assert_eq!(tried.load(Ordering::SeqCst), 3);
        assert!(client.0.refusal.lock().unwrap().is_none());
    }

    #[test]
    fn without_a_cool_down_every_call_tries_again() {
        let client = in_memory(0);
        let tried = AtomicUsize::new(0);

        for _ in 0..3 {
            block_on(sign_in_at_once(&client, "credentials", 1, &tried, || {
                Err(refused())
            }));
        }
        assert_eq!(tried.load(Ordering::SeqCst), 3);
        assert!(client.0.refusal.lock().unwrap().is_none());
    }

    #[test]
    fn a_change_of_credentials_changes_the_fingerprint() {
        let config = |password: &str| SalesforceConfig {
            auth_method: AuthMethod::UserPassword,
            username: Some("ops@example.com".to_owned()),
            password: Some(password.to_owned()),
            ..SalesforceConfig::default()
        };

        assert_eq!(credentials(&config("wrong")), credentials(&config("wrong")));
        assert_ne!(credentials(&config("wrong")), credentials(&config("right")));
        assert_ne!(
            credentials(&config("wrong")),
            credentials(&SalesforceConfig {
                login_url: "https://test.salesforce.com".to_owned(),
                ..config("wrong")
            })
        );
    }

    #[test]
    fn oauth_errors_are_read_from_json_and_from_forms() {
        let json = oauth_error(
            400,
            r#"{"error":"invalid_grant","error_description":"authentication failure"}"#,
        );
        assert!(matches!(
            json,
            Error::Authentication { status: 400, ref error, ref description }
                if error == "invalid_grant" && description.as_deref() == Some("authentication failure")
        ));

        let form = oauth_error(
            400,
            "error=unsupported_token_type&error_description=this+token+type+is+not+supported",
        );
        assert!(matches!(
            form,
            Error::Authentication { ref error, ref description, .. }
                if error == "unsupported_token_type" && description.as_deref() == Some("this token type is not supported")
        ));

        let bare = oauth_error(503, "");
        assert_eq!(bare.to_string(), "Salesforce refused to sign in: HTTP 503");
    }

    #[test]
    fn an_error_status_becomes_an_error_with_salesforces_codes() {
        let response = ApiResponse::new(
            400,
            json!([{ "message": "unexpected token: FORM", "errorCode": "MALFORMED_QUERY" }])
                .to_string(),
        );

        let error = checked(response).unwrap_err();
        assert!(error.has_code("MALFORMED_QUERY"));
        assert_eq!(error.status(), Some(400));

        assert!(checked(ApiResponse::new(204, String::new())).is_ok());
        assert!(checked(ApiResponse::new(300, "[]".to_owned())).is_ok());
    }

    #[test]
    fn an_expired_session_is_told_from_other_refusals() {
        let expired = ApiResponse::new(
            401,
            json!([{ "message": "Session expired or invalid", "errorCode": "INVALID_SESSION_ID" }])
                .to_string(),
        );
        assert!(session_expired(&expired));
        assert!(session_expired(&ApiResponse::new(
            403,
            "Bad_OAuth_Token".to_owned()
        )));

        let blocked = ApiResponse::new(
            401,
            json!([{ "message": "This session is not valid for use with the REST API", "errorCode": "INVALID_SESSION_ID" }])
                .to_string(),
        );
        assert!(!session_expired(&blocked));
        assert!(!session_expired(&ApiResponse::new(
            403,
            json!([{ "message": "The REST API is not enabled for this Organization.", "errorCode": "API_DISABLED_FOR_ORG" }]).to_string()
        )));
    }

    #[test]
    fn a_configured_version_is_the_tokens_without_looking_it_up() {
        let client = Salesforce::new(SalesforceConfig {
            api_version: Some("61.0".to_owned()),
            ..SalesforceConfig::default()
        });

        // Nothing could answer a request here, so none is sent.
        let signed_in = block_on(client.with_version(token().unwrap())).unwrap();
        assert_eq!(signed_in.api_version(), Some("61.0"));

        // A token from before the version was configured says the configured one too.
        let mut stored = token().unwrap();
        stored.version = Some(ApiVersion::new("62.0"));
        let stored = block_on(client.with_version(stored)).unwrap();
        assert_eq!(stored.api_version(), Some("61.0"));
        assert_eq!(client.version(&stored), "61.0");
    }

    #[test]
    fn paths_are_taken_from_the_instance_or_the_version() {
        let client = Salesforce::new(SalesforceConfig {
            api_version: Some("61.0".to_owned()),
            ..SalesforceConfig::default()
        });
        let token = Token {
            access_token: "token".to_owned(),
            refresh_token: None,
            instance_url: "https://example.my.salesforce.com".to_owned(),
            id: None,
            token_type: "Bearer".to_owned(),
            issued_at: None,
            signature: None,
            scope: None,
            login_url: "https://login.salesforce.com".to_owned(),
            version: Some(ApiVersion::new("62.0")),
            resources: None,
        };

        assert_eq!(
            client.url("sobjects/Account", &token),
            "https://example.my.salesforce.com/services/data/v61.0/sobjects/Account"
        );
        assert_eq!(
            client.url("", &token),
            "https://example.my.salesforce.com/services/data/v61.0"
        );
        assert_eq!(
            client.url("/services/apexrest/orders", &token),
            "https://example.my.salesforce.com/services/apexrest/orders"
        );
        assert_eq!(
            client.url("https://login.salesforce.com/id/00D/005", &token),
            "https://login.salesforce.com/id/00D/005"
        );

        let client = Salesforce::new(SalesforceConfig {
            instance_url: Some("https://other.my.salesforce.com/".to_owned()),
            ..SalesforceConfig::default()
        });
        assert_eq!(
            client.url("limits", &token),
            "https://other.my.salesforce.com/services/data/v62.0/limits"
        );
    }
}
