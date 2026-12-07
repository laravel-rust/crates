//! The client: who it calls Google as, and sending requests with retries, timeouts and Google's
//! errors.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use laravel::context::Context;
use laravel::http::Method;
use laravel::http::client::{self, Error as ClientError};
use ring::rand::SecureRandom;
use serde_json::Value;

use crate::Error;
use crate::config::SheetsConfig;
use crate::credentials::{self, Configured};
use crate::error::GoogleError;
use crate::fake::FakeGoogle;
use crate::raw::ApiResponse;
use crate::token::AccessToken;

/// What the `User-Agent` of every request ends with.
const USER_AGENT: &str = concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION"));

/// Where the application keeps the [`Sheets`] client the provider made, so that the functions of
/// this crate find it.
#[derive(Debug, Default)]
pub(crate) struct Handle(OnceLock<Sheets>);

impl Handle {
    pub(crate) fn set(&self, client: Sheets) {
        let _ = self.0.set(client);
    }
}

/// A callback that a refreshed user token is given to.
pub(crate) type RefreshCallback = Arc<
    dyn Fn(AccessToken) -> Pin<Box<dyn Future<Output = laravel::Result<()>> + Send>> + Send + Sync,
>;

/// A connection to Google Sheets: the configuration, the credentials calls use, and the cached
/// access tokens.
///
/// [`SheetsServiceProvider`](crate::SheetsServiceProvider) makes one from your configuration.
/// The functions of this crate, such as [`spreadsheet`](crate::spreadsheet), use it, and a
/// handler can ask for it with `Inject<Sheets>`. Clones share the same tokens.
///
/// [`with_token`](Self::with_token) gives a client that calls Google as a user, and
/// [`with_subject`](Self::with_subject) one whose service account acts as a user of your
/// Google Workspace domain. To use other settings, such as another service account, make a
/// client of its own:
///
/// ```no_run
/// use laravel_google_sheets_api::{Sheets, SheetsConfig};
///
/// # async fn example() -> laravel::Result<()> {
/// let mut config = SheetsConfig::default();
/// config.service_enabled = true;
/// config.service_account = Some("storage/app/reports-service-account.json".to_owned());
///
/// let reports = Sheets::new(config);
/// let rows = reports.spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms").sheet("Sheet1").all().await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Sheets {
    /// `None` when the provider isn't registered: every call then fails with
    /// [`Error::ProviderNotRegistered`].
    pub(crate) inner: Option<Arc<Inner>>,
    /// The user's token, with [`with_token`](Self::with_token).
    pub(crate) user: Option<Arc<Mutex<AccessToken>>>,
    /// The user a service account acts as.
    pub(crate) subject: Option<String>,
    /// What is told about a refreshed user token.
    pub(crate) on_refresh: Option<RefreshCallback>,
}

pub(crate) struct Inner {
    pub(crate) config: SheetsConfig,
    /// The credentials the configuration names, once read.
    pub(crate) configured: Mutex<Option<Configured>>,
    /// Access tokens by their cache key, which this process keeps whatever the cache does.
    pub(crate) tokens: Mutex<HashMap<String, AccessToken>>,
    /// Held while getting a token for a key, so that calls that all need one get it from one
    /// request.
    pub(crate) locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Whether the log said that the cache can't keep tokens.
    pub(crate) cache_unusable: AtomicBool,
    /// The fake Google that answers instead, while a test fakes it.
    pub(crate) fake: Mutex<Option<Arc<FakeGoogle>>>,
}

impl fmt::Debug for Sheets {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Sheets")
            .field("config", &self.inner.as_ref().map(|inner| &inner.config))
            .field("user", &self.user.is_some())
            .field("subject", &self.subject)
            .finish_non_exhaustive()
    }
}

/// Which of Google's APIs a request is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Api {
    Sheets,
    Drive,
}

/// A request to Google, before the credentials are known.
#[derive(Debug, Clone)]
pub(crate) struct Call {
    pub(crate) api: Api,
    pub(crate) method: Method,
    /// A path from the API's address, such as `v4/spreadsheets/{id}` or `files`, with its
    /// parameters percent-encoded, or a whole URL.
    pub(crate) path: String,
    pub(crate) query: Vec<(String, String)>,
    pub(crate) body: Option<Value>,
}

impl Call {
    pub(crate) fn new(api: Api, method: Method, path: impl Into<String>) -> Self {
        Self {
            api,
            method,
            path: path.into(),
            query: Vec::new(),
            body: None,
        }
    }

    pub(crate) fn sheets(method: Method, path: impl Into<String>) -> Self {
        Self::new(Api::Sheets, method, path)
    }

    pub(crate) fn query(mut self, name: &str, value: impl Into<String>) -> Self {
        self.query.push((name.to_owned(), value.into()));
        self
    }

    pub(crate) fn query_if(self, name: &str, value: Option<impl Into<String>>) -> Self {
        match value {
            Some(value) => self.query(name, value),
            None => self,
        }
    }

    pub(crate) fn json(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }
}

/// The credentials one attempt sends.
#[derive(Clone)]
pub(crate) enum Credential {
    /// An access token, and whether a `401` may be answered by getting another.
    Bearer { token: String, renewable: bool },
    /// An API key.
    Key(String),
}

impl Sheets {
    /// A client for the settings of the configuration.
    #[must_use]
    pub fn new(config: SheetsConfig) -> Self {
        Self {
            inner: Some(Arc::new(Inner {
                config,
                configured: Mutex::new(None),
                tokens: Mutex::new(HashMap::new()),
                locks: Mutex::new(HashMap::new()),
                cache_unusable: AtomicBool::new(false),
                fake: Mutex::new(None),
            })),
            user: None,
            subject: None,
            on_refresh: None,
        }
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

    /// The application's client, or one whose calls fail with
    /// [`Error::ProviderNotRegistered`].
    pub(crate) fn current_or_unregistered() -> Self {
        Self::current().unwrap_or(Self {
            inner: None,
            user: None,
            subject: None,
            on_refresh: None,
        })
    }

    pub(crate) fn inner(&self) -> Result<&Arc<Inner>, Error> {
        self.inner.as_ref().ok_or(Error::ProviderNotRegistered)
    }

    /// The configuration the client was made with, `None` when the provider isn't registered.
    #[must_use]
    pub fn config(&self) -> Option<&SheetsConfig> {
        self.inner.as_ref().map(|inner| &inner.config)
    }

    /// The same client, calling Google as the user whose token this is, as the PHP package's
    /// `Sheets::setAccessToken($token)`.
    ///
    /// The token is refreshed with its refresh token, and `GOOGLE_CLIENT_ID` and
    /// `GOOGLE_CLIENT_SECRET`, when it has expired or Google says it is no longer valid. Give
    /// [`on_refresh`](Self::on_refresh) a callback to store the new one.
    #[must_use]
    pub fn with_token(&self, token: impl Into<AccessToken>) -> Self {
        Self {
            user: Some(Arc::new(Mutex::new(token.into()))),
            ..self.clone()
        }
    }

    /// The same client, with a callback that gets the user's new token whenever it replaces the
    /// token given with [`with_token`](Self::with_token), so that you can store it in place of
    /// the old one: when the token is refreshed, and when an earlier refresh of the same refresh
    /// token is still in the cache.
    ///
    /// An error the callback returns is reported, and the call goes on. A refresh also dispatches
    /// a [`TokenRefreshed`](crate::TokenRefreshed) event.
    #[must_use]
    pub fn on_refresh<F, Fut>(&self, callback: F) -> Self
    where
        F: Fn(AccessToken) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<()>> + Send + 'static,
    {
        let callback: RefreshCallback = Arc::new(move |token| Box::pin(callback(token)));
        Self {
            on_refresh: Some(callback),
            ..self.clone()
        }
    }

    /// The same client, with its service account acting as this user of your Google Workspace
    /// domain, through domain-wide delegation. `GOOGLE_SERVICE_ACCOUNT_SUBJECT` sets one for
    /// every call.
    #[must_use]
    pub fn with_subject(&self, email: impl Into<String>) -> Self {
        Self {
            subject: Some(email.into()),
            ..self.clone()
        }
    }

    /// The access token calls use, getting or refreshing it first when needed, as the PHP
    /// package's `Sheets::getAccessToken()`: the user's, after a refresh the new one, or the
    /// service account's. `None` with an API key.
    ///
    /// # Errors
    ///
    /// Fails as getting a token does: [`Error::MissingCredentials`],
    /// [`Error::InvalidServiceAccount`] or [`Error::Authentication`].
    pub async fn access_token(&self) -> Result<Option<AccessToken>, Error> {
        let inner = self.inner()?;
        if inner.fake().is_some() {
            return Ok(Some(match &self.user {
                Some(user) => lock(user).clone(),
                None => AccessToken::new("fake-access-token").with_expires_in(3600),
            }));
        }

        self.token(inner, None).await
    }

    // Sending.

    /// Send a request, with the credentials, the retries and the timeout of the configuration,
    /// and turn an error status into Google's error.
    pub(crate) async fn send(&self, call: &Call) -> Result<ApiResponse, Error> {
        let inner = self.inner()?;
        let config = &inner.config;
        let fake = inner.fake();

        let mut retries = 0_u32;
        let mut renewed = false;
        let mut rejected: Option<String> = None;

        loop {
            let (outcome, renewable) = match &fake {
                Some(fake) => (Ok(fake.respond(call)), false),
                None => {
                    let credential = self.credential(inner, rejected.as_deref()).await?;
                    let renewable = matches!(
                        credential,
                        Credential::Bearer {
                            renewable: true,
                            ..
                        }
                    );
                    let bearer = match &credential {
                        Credential::Bearer { token, .. } => Some(token.clone()),
                        Credential::Key(_) => None,
                    };
                    let outcome = self.dispatch(inner, call, &credential).await;
                    if matches!(&outcome, Ok(response) if response.status() == 401) {
                        rejected = bearer;
                    }
                    (outcome, renewable)
                }
            };

            let wait = match outcome {
                Ok(response) if response.status() < 400 => return Ok(response),
                Ok(response) => {
                    if response.status() == 401 && renewable && !renewed {
                        tracing::debug!(
                            target: "laravel_google_sheets_api",
                            "Google said the access token isn't valid; getting another"
                        );
                        renewed = true;
                        continue;
                    }

                    let error = GoogleError::from_body(response.status(), &response.text());
                    let wait = (error.is_retryable() && retries < config.retries)
                        .then(|| backoff(config, retries, retry_after(&response)))
                        .flatten();
                    let Some(wait) = wait else {
                        return Err(Error::Google(Box::new(error)));
                    };
                    tracing::warn!(
                        target: "laravel_google_sheets_api",
                        status = error.code,
                        reason = error.reason.as_deref().unwrap_or_default(),
                        retry = retries + 1,
                        wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
                        "Google asked to try again later; retrying"
                    );
                    wait
                }
                Err(error) => {
                    // A request that timed out may still be running at Google, so only a read
                    // is sent again.
                    let retryable = !error.is_timeout() || call.method == Method::GET;
                    let wait = (retryable && retries < config.retries)
                        .then(|| backoff(config, retries, None))
                        .flatten();
                    let Some(wait) = wait else {
                        return Err(connection_error(&inner.url(call), &error));
                    };
                    tracing::warn!(
                        target: "laravel_google_sheets_api",
                        %error,
                        retry = retries + 1,
                        wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
                        "Google couldn't be reached; retrying"
                    );
                    wait
                }
            };

            // A fake answers at once, so a test doesn't wait for retries.
            if fake.is_none() {
                laravel::task::sleep(wait).await;
            }
            retries += 1;
        }
    }

    /// Send a request once, with these credentials.
    async fn dispatch(
        &self,
        inner: &Inner,
        call: &Call,
        credential: &Credential,
    ) -> Result<ApiResponse, ClientError> {
        let url = inner.url(call);
        let config = &inner.config;

        let mut request = client::request(call.method.clone(), &url)
            .accept_json()
            .timeout(config.timeout)
            .user_agent(user_agent(config));
        if !call.query.is_empty() {
            request = request.query(&call.query);
        }
        request = match credential {
            Credential::Bearer { token, .. } => request.token(token),
            Credential::Key(key) => request.query([("key", key)]),
        };
        if let Some(body) = &call.body {
            request = request.json(body);
        }

        let response = request.send().await?;
        Ok(ApiResponse::from_client(&response))
    }
}

impl Inner {
    /// The address of a request, without its query string.
    pub(crate) fn url(&self, call: &Call) -> String {
        if call.path.starts_with("http://") || call.path.starts_with("https://") {
            return call.path.clone();
        }
        let base = match call.api {
            Api::Sheets => &self.config.sheets_url,
            Api::Drive => &self.config.drive_url,
        };
        format!(
            "{}/{}",
            base.trim_end_matches('/'),
            call.path.trim_start_matches('/')
        )
    }

    pub(crate) fn fake(&self) -> Option<Arc<FakeGoogle>> {
        lock(&self.fake).clone()
    }

    /// The credentials the configuration names, read once.
    pub(crate) fn configured(&self) -> Result<Configured, Error> {
        let mut configured = lock(&self.configured);
        if let Some(credentials) = configured.as_ref() {
            return Ok(credentials.clone());
        }
        let credentials = credentials::resolve(&self.config)?;
        *configured = Some(credentials.clone());
        Ok(credentials)
    }
}

/// How long to wait before retry number `retry` (from zero): the delay, doubled for each retry
/// before, plus up to one more delay at random, at most `max_backoff`. With the default second,
/// that is Google's 1, 2, 4… seconds plus up to a second. A `Retry-After` that asks for longer
/// is waited for, unless it is longer than `max_backoff`, which ends the retries.
pub(crate) fn backoff(
    config: &SheetsConfig,
    retry: u32,
    asked: Option<Duration>,
) -> Option<Duration> {
    let max = *config.max_backoff;
    if asked.is_some_and(|asked| asked > max) {
        return None;
    }

    let delay = *config.retry_delay;
    let doubled = delay.saturating_mul(2_u32.saturating_pow(retry.min(30)));
    let wait = doubled
        .saturating_add(delay.mul_f64(random_fraction()))
        .min(max);

    Some(asked.map_or(wait, |asked| asked.max(wait)))
}

/// A number from 0 to 1, at random.
fn random_fraction() -> f64 {
    let mut bytes = [0_u8; 2];
    if ring::rand::SystemRandom::new().fill(&mut bytes).is_err() {
        return 0.5;
    }
    f64::from(u16::from_le_bytes(bytes)) / f64::from(u16::MAX)
}

/// The wait a `Retry-After` header asks for, in seconds.
fn retry_after(response: &ApiResponse) -> Option<Duration> {
    let seconds: u64 = response.header("retry-after")?.trim().parse().ok()?;
    Some(Duration::from_secs(seconds))
}

fn user_agent(config: &SheetsConfig) -> String {
    match config.application_name.as_deref() {
        Some(name) => format!("{name} {USER_AGENT}"),
        None => USER_AGENT.to_owned(),
    }
}

/// The error for a request that got no answer. The address loses its query string.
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

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(retry_delay_ms: u64, max_backoff_ms: u64) -> SheetsConfig {
        SheetsConfig {
            retry_delay: Duration::from_millis(retry_delay_ms).into(),
            max_backoff: Duration::from_millis(max_backoff_ms).into(),
            ..SheetsConfig::default()
        }
    }

    #[test]
    fn the_backoff_doubles_with_up_to_a_delay_at_random_as_google_recommends() {
        let config = config(1_000, 32_000);

        for (retry, low, high) in [(0, 1_000, 2_000), (1, 2_000, 3_000), (2, 4_000, 5_000)] {
            for _ in 0..20 {
                let wait = backoff(&config, retry, None).unwrap().as_millis();
                assert!((low..=high).contains(&wait), "retry {retry}: {wait} ms");
            }
        }

        // Never longer than the maximum.
        assert_eq!(
            backoff(&config, 10, None).unwrap(),
            Duration::from_millis(32_000)
        );
    }

    #[test]
    fn a_retry_after_is_waited_for_unless_it_is_too_long() {
        let config = config(1_000, 32_000);

        assert_eq!(
            backoff(&config, 0, Some(Duration::from_secs(20))),
            Some(Duration::from_secs(20))
        );
        assert_eq!(backoff(&config, 0, Some(Duration::from_secs(60))), None);
    }

    #[test]
    fn addresses_are_taken_from_the_api() {
        let client = Sheets::new(SheetsConfig {
            sheets_url: "http://127.0.0.1:8891/".to_owned(),
            ..SheetsConfig::default()
        });
        let inner = client.inner().unwrap();

        assert_eq!(
            inner.url(&Call::sheets(Method::GET, "v4/spreadsheets/abc")),
            "http://127.0.0.1:8891/v4/spreadsheets/abc"
        );
        assert_eq!(
            inner.url(&Call::new(Api::Drive, Method::GET, "files")),
            "https://www.googleapis.com/drive/v3/files"
        );
        assert_eq!(
            inner.url(&Call::sheets(Method::GET, "https://example.com/x")),
            "https://example.com/x"
        );
    }

    #[test]
    fn without_the_provider_every_call_says_to_register_it() {
        let client = Sheets::current_or_unregistered();
        assert!(matches!(client.inner(), Err(Error::ProviderNotRegistered)));
        assert!(client.config().is_none());
    }

    #[test]
    fn the_user_agent_starts_with_the_applications_name() {
        assert!(user_agent(&SheetsConfig::default()).starts_with("laravel-google-sheets-api/"));
        let named = SheetsConfig {
            application_name: Some("Reports".to_owned()),
            ..SheetsConfig::default()
        };
        assert!(user_agent(&named).starts_with("Reports laravel-google-sheets-api/"));
    }
}
