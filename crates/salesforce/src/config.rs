//! The configuration, read from the environment.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use laravel::config::Env;
use laravel::time::ExactDuration;

use crate::Error;

/// How the application signs in to Salesforce. `SF_AUTH_METHOD` picks one, by the name Forrest
/// gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum AuthMethod {
    /// The OAuth 2.0 web server flow, `WebServer`: each person signs in to Salesforce in their
    /// browser, and the application gets a token for them. The default.
    #[default]
    WebServer,
    /// The OAuth 2.0 username-password flow, `UserPassword`: the application signs in with a
    /// username and a password.
    UserPassword,
    /// The OAuth 2.0 JWT bearer flow, `OAuthJWT`: the application signs a token with its private
    /// key and gets an access token for a user who approved the connected app.
    Jwt,
    /// The OAuth 2.0 client credentials flow, `ClientCredentials`: the connected app signs in as
    /// the user it is set to run as.
    ClientCredentials,
}

impl AuthMethod {
    /// The name Forrest and `SF_AUTH_METHOD` give the flow, such as `WebServer`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::WebServer => "WebServer",
            Self::UserPassword => "UserPassword",
            Self::Jwt => "OAuthJWT",
            Self::ClientCredentials => "ClientCredentials",
        }
    }

    /// Whether the application can sign in by itself, without a person in a browser. Every flow
    /// but the web server flow can.
    #[must_use]
    pub const fn signs_in_by_itself(self) -> bool {
        !matches!(self, Self::WebServer)
    }
}

impl fmt::Display for AuthMethod {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// `SF_AUTH_METHOD` names a flow this crate doesn't have.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct UnknownAuthMethod(&'static str);

impl FromStr for AuthMethod {
    type Err = UnknownAuthMethod;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let name: String = name
            .trim()
            .chars()
            .filter(|character| !matches!(character, '_' | '-' | ' '))
            .collect::<String>()
            .to_lowercase();

        match name.as_str() {
            "webserver" => Ok(Self::WebServer),
            "userpassword" | "usernamepassword" | "password" => Ok(Self::UserPassword),
            "oauthjwt" | "jwt" | "jwtbearer" => Ok(Self::Jwt),
            "clientcredentials" => Ok(Self::ClientCredentials),
            "userpasswordsoap" => Err(UnknownAuthMethod(
                "the SOAP login isn't supported: use UserPassword, OAuthJWT or ClientCredentials",
            )),
            _ => Err(UnknownAuthMethod(
                "use WebServer, UserPassword, OAuthJWT or ClientCredentials",
            )),
        }
    }
}

/// Where tokens are kept between requests. `SF_STORAGE` picks one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum TokenStorage {
    /// In the session of the person who signed in, `session`. Each browser has its own token.
    /// Only routes in the `web` group have a session. The default, as in Forrest.
    #[default]
    Session,
    /// In the cache, `cache`. The whole application shares one token, in queued jobs and
    /// commands too.
    Cache,
    /// In the client itself, `memory` (Forrest's `object`). The token lasts as long as the process,
    /// and a client made with [`Salesforce::new`](crate::Salesforce::new) has its own.
    Memory,
}

impl TokenStorage {
    /// The name `SF_STORAGE` gives the storage, such as `session`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Cache => "cache",
            Self::Memory => "memory",
        }
    }
}

/// `SF_STORAGE` names something that isn't a storage.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("use session, cache or memory")]
pub struct UnknownStorage;

impl FromStr for TokenStorage {
    type Err = UnknownStorage;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name.trim().to_lowercase().as_str() {
            "session" => Ok(Self::Session),
            "cache" => Ok(Self::Cache),
            "memory" | "object" => Ok(Self::Memory),
            _ => Err(UnknownStorage),
        }
    }
}

/// Everything that decides how the application signs in to Salesforce and calls its API.
///
/// [`SalesforceServiceProvider`](crate::SalesforceServiceProvider) reads it from the
/// environment. Change it in your application's `with_config` callback:
///
/// ```
/// use laravel_salesforce::{SalesforceConfig, TokenStorage};
///
/// let mut config = SalesforceConfig::default();
/// config.api_version = Some("62.0".to_owned());
/// config.storage = TokenStorage::Cache;
///
/// assert_eq!(config.token_url("https://login.salesforce.com"), "https://login.salesforce.com/services/oauth2/token");
/// ```
#[derive(Clone)]
#[non_exhaustive]
pub struct SalesforceConfig {
    /// How the application signs in.
    pub auth_method: AuthMethod,
    /// The connected app's consumer key, its OAuth client ID.
    pub consumer_key: Option<String>,
    /// The connected app's consumer secret.
    pub consumer_secret: Option<String>,
    /// Where Salesforce sends people back to after they sign in, as registered in the connected
    /// app. A path on its own, such as `/salesforce/callback`, is taken from your application's
    /// URL. Left unset, it is `/salesforce/callback`.
    pub callback_uri: Option<String>,
    /// The Salesforce server to sign in at: `https://login.salesforce.com`, `https://test.salesforce.com`
    /// for a sandbox, or your org's My Domain.
    pub login_url: String,
    /// The user to sign in as, for the username-password and JWT bearer flows.
    pub username: Option<String>,
    /// The user's password, for the username-password flow.
    pub password: Option<String>,
    /// The user's security token, which the username-password flow adds to the password unless
    /// the application's IP address is trusted.
    pub security_token: Option<String>,
    /// The private key that signs the JWT bearer flow's assertions, as PEM text.
    pub private_key: Option<String>,
    /// A file that holds the private key, as PEM text, used when `private_key` is unset.
    pub private_key_path: Option<PathBuf>,
    /// The scopes the web server flow asks for, separated by spaces, such as `api refresh_token`.
    /// Left unset, the connected app's scopes apply.
    pub scope: Option<String>,
    /// The web server flow's `prompt`, such as `login consent`.
    pub prompt: Option<String>,
    /// The web server flow's `display`: `page`, `popup` or `touch`.
    pub display: Option<String>,
    /// Whether the web server flow asks Salesforce not to show any page, and to fail when the
    /// person would have to sign in or approve.
    pub immediate: bool,
    /// Whether the web server flow uses a PKCE code challenge.
    pub pkce: bool,
    /// The API version to call, such as `62.0`. Left unset, the newest version the org offers
    /// is found when signing in.
    pub api_version: Option<String>,
    /// The instance to call in place of the one Salesforce names when signing in, such as
    /// `https://example.my.salesforce.com`. The JWT bearer flow signs in there too.
    pub instance_url: Option<String>,
    /// Where tokens are kept.
    pub storage: TokenStorage,
    /// What every key this crate stores starts with, so that it doesn't collide with others.
    pub storage_path: String,
    /// The cache store that keeps tokens, with `TokenStorage::Cache`, and refused sign-ins of
    /// the application's own account, whatever the storage. Left unset, the default store does.
    pub cache_store: Option<String>,
    /// How long the cache keeps a token, in seconds.
    pub expire_in: u64,
    /// Whether the cache keeps tokens for good, in place of `expire_in`.
    pub store_forever: bool,
    /// How long to wait for Salesforce to answer a request.
    pub timeout: ExactDuration,
    /// How many seconds a refused sign-in isn't tried again with the same credentials. Meanwhile
    /// every call fails with Salesforce's answer at once, so that a wrong password doesn't get
    /// the user locked out. A refusal of the application's own account is kept in the cache, so
    /// that every session waits, and a person's is kept with their token. Zero tries every time.
    pub login_retry_seconds: u64,
    /// Whether the provider adds the web server flow's two routes to the `web` group.
    pub routes: bool,
    /// The path of the route that sends people to Salesforce to sign in.
    pub authenticate_path: String,
    /// Where the callback route sends people after they sign in.
    pub redirect_to: String,
}

impl Default for SalesforceConfig {
    fn default() -> Self {
        Self {
            auth_method: AuthMethod::default(),
            consumer_key: None,
            consumer_secret: None,
            callback_uri: None,
            login_url: Self::DEFAULT_LOGIN_URL.to_owned(),
            username: None,
            password: None,
            security_token: None,
            private_key: None,
            private_key_path: None,
            scope: None,
            prompt: None,
            display: None,
            immediate: false,
            pkce: true,
            api_version: None,
            instance_url: None,
            storage: TokenStorage::default(),
            storage_path: Self::DEFAULT_STORAGE_PATH.to_owned(),
            cache_store: None,
            expire_in: Self::DEFAULT_EXPIRE_IN,
            store_forever: false,
            timeout: Duration::from_secs(Self::DEFAULT_TIMEOUT_SECONDS).into(),
            login_retry_seconds: Self::DEFAULT_LOGIN_RETRY_SECONDS,
            routes: true,
            authenticate_path: Self::DEFAULT_AUTHENTICATE_PATH.to_owned(),
            redirect_to: "/".to_owned(),
        }
    }
}

impl SalesforceConfig {
    /// Where people sign in when `SF_LOGIN_URL` isn't set.
    pub const DEFAULT_LOGIN_URL: &'static str = "https://login.salesforce.com";

    /// The path of the callback route when `SF_CALLBACK_URI` isn't set.
    pub const DEFAULT_CALLBACK_PATH: &'static str = "/salesforce/callback";

    /// The path of the route that sends people to Salesforce, when `SF_AUTHENTICATE_PATH` isn't
    /// set.
    pub const DEFAULT_AUTHENTICATE_PATH: &'static str = "/salesforce/authenticate";

    /// What stored keys start with when `SF_STORAGE_PATH` isn't set.
    pub const DEFAULT_STORAGE_PATH: &'static str = "salesforce_";

    /// How many seconds the cache keeps a token when `SF_STORAGE_EXPIRE_IN` isn't set.
    pub const DEFAULT_EXPIRE_IN: u64 = 3600;

    /// How many seconds to wait for Salesforce when `SF_TIMEOUT` isn't set.
    pub const DEFAULT_TIMEOUT_SECONDS: u64 = 30;

    /// How many seconds a refused sign-in isn't tried again when `SF_LOGIN_RETRY_SECONDS` isn't
    /// set.
    pub const DEFAULT_LOGIN_RETRY_SECONDS: u64 = 60;

    /// Read the `SF_*` variables. Each may also be written with the `SALESFORCE_` prefix, as in
    /// `SALESFORCE_CONSUMER_KEY`; when both are set, the `SF_` one is used.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();
        let text = |name: &str| {
            variable::<String>(env, name)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let flag = |name: &str, default: bool| variable::<bool>(env, name).unwrap_or(default);

        Self {
            auth_method: variable(env, "AUTH_METHOD").unwrap_or_default(),
            consumer_key: text("CONSUMER_KEY"),
            consumer_secret: text("CONSUMER_SECRET"),
            callback_uri: text("CALLBACK_URI"),
            login_url: text("LOGIN_URL")
                .map(|url| url.trim_end_matches('/').to_owned())
                .unwrap_or(defaults.login_url),
            username: text("USERNAME"),
            // A password may start or end with a space.
            password: variable::<String>(env, "PASSWORD").filter(|value| !value.is_empty()),
            security_token: text("SECURITY_TOKEN"),
            // `.env` files often hold a PEM key on one line, with `\n` in place of line breaks.
            private_key: text("PRIVATE_KEY").map(|key| key.replace("\\n", "\n")),
            private_key_path: text("PRIVATE_KEY_PATH").map(PathBuf::from),
            scope: text("SCOPE"),
            prompt: text("PROMPT"),
            display: text("DISPLAY"),
            immediate: flag("IMMEDIATE", false),
            pkce: flag("PKCE", true),
            api_version: text("API_VERSION"),
            instance_url: text("INSTANCE_URL").map(|url| url.trim_end_matches('/').to_owned()),
            storage: variable(env, "STORAGE").unwrap_or_default(),
            storage_path: text("STORAGE_PATH").unwrap_or(defaults.storage_path),
            cache_store: text("CACHE_STORE"),
            expire_in: variable(env, "STORAGE_EXPIRE_IN").unwrap_or(defaults.expire_in),
            store_forever: flag("STORAGE_STORE_FOREVER", false),
            timeout: Duration::from_secs(
                variable(env, "TIMEOUT").unwrap_or(Self::DEFAULT_TIMEOUT_SECONDS),
            )
            .into(),
            login_retry_seconds: variable(env, "LOGIN_RETRY_SECONDS")
                .unwrap_or(Self::DEFAULT_LOGIN_RETRY_SECONDS),
            routes: flag("ROUTES", true),
            authenticate_path: text("AUTHENTICATE_PATH").unwrap_or(defaults.authenticate_path),
            redirect_to: text("REDIRECT_TO").unwrap_or(defaults.redirect_to),
        }
    }

    /// The token endpoint of a Salesforce server, such as
    /// `https://login.salesforce.com/services/oauth2/token`.
    #[must_use]
    pub fn token_url(&self, server: &str) -> String {
        format!("{}/services/oauth2/token", server.trim_end_matches('/'))
    }

    /// The authorization endpoint of a Salesforce server, where the web server flow sends people.
    #[must_use]
    pub fn authorize_url(&self, server: &str) -> String {
        format!("{}/services/oauth2/authorize", server.trim_end_matches('/'))
    }

    /// The endpoint that revokes tokens on a Salesforce server.
    #[must_use]
    pub fn revoke_url(&self, server: &str) -> String {
        format!("{}/services/oauth2/revoke", server.trim_end_matches('/'))
    }

    /// The path of the callback route: the path of `callback_uri`, or `/salesforce/callback`.
    #[must_use]
    pub fn callback_path(&self) -> String {
        let Some(uri) = self.callback_uri.as_deref() else {
            return Self::DEFAULT_CALLBACK_PATH.to_owned();
        };

        if uri.starts_with('/') {
            return uri.split(['?', '#']).next().unwrap_or(uri).to_owned();
        }

        url::Url::parse(uri)
            .map(|url| url.path().to_owned())
            .unwrap_or_else(|_| Self::DEFAULT_CALLBACK_PATH.to_owned())
    }

    /// The callback URL the web server flow gives Salesforce. A path is taken from your
    /// application's URL.
    ///
    /// # Panics
    ///
    /// Panics outside an application context when the callback URI is a path, or unset.
    #[must_use]
    pub fn callback_url(&self) -> String {
        match self.callback_uri.as_deref() {
            Some(uri) if is_web_url(uri) => uri.to_owned(),
            Some(path) => laravel::url::to(path),
            None => laravel::url::to(Self::DEFAULT_CALLBACK_PATH),
        }
    }

    /// The configured API version as Salesforce writes it, such as `62.0`, from `62.0`, `v62.0`
    /// or `62`.
    #[must_use]
    pub fn version(&self) -> Option<String> {
        self.api_version.as_deref().and_then(normalize_version)
    }

    /// Check the part of the configuration that can be wrong without being missing.
    ///
    /// Missing credentials aren't an error here, so that an application without Salesforce
    /// credentials, such as one under test, still starts. Signing in without them is.
    ///
    /// # Errors
    ///
    /// Returns an error when a URL isn't an `http` or `https` URL, the API version isn't a
    /// version, or a path doesn't start with `/`.
    pub fn validate(&self) -> Result<(), Error> {
        let invalid = |message: String| Err(Error::InvalidConfig(message));

        if !is_web_url(&self.login_url) {
            return invalid(format!(
                "`SF_LOGIN_URL` must be an http or https URL, such as https://login.salesforce.com, and is `{}`",
                self.login_url
            ));
        }
        if let Some(url) = self.instance_url.as_deref().filter(|url| !is_web_url(url)) {
            return invalid(format!(
                "`SF_INSTANCE_URL` must be an http or https URL, and is `{url}`"
            ));
        }
        if let Some(uri) = self
            .callback_uri
            .as_deref()
            .filter(|uri| !uri.starts_with('/') && !is_web_url(uri))
        {
            return invalid(format!(
                "`SF_CALLBACK_URI` must be an http or https URL or a path, and is `{uri}`"
            ));
        }
        if let Some(version) = self
            .api_version
            .as_deref()
            .filter(|version| normalize_version(version).is_none())
        {
            return invalid(format!(
                "`SF_API_VERSION` must be a version such as 62.0, and is `{version}`"
            ));
        }
        if !self.authenticate_path.starts_with('/') {
            return invalid(format!(
                "`SF_AUTHENTICATE_PATH` must start with `/`, and is `{}`",
                self.authenticate_path
            ));
        }
        if !self.redirect_to.starts_with('/') && !is_web_url(&self.redirect_to) {
            return invalid(format!(
                "`SF_REDIRECT_TO` must be a path or an http or https URL, and is `{}`",
                self.redirect_to
            ));
        }
        if self.storage_path.trim().is_empty() {
            return invalid("`SF_STORAGE_PATH` can't be empty".to_owned());
        }

        Ok(())
    }

    /// The key a value is stored under, such as `salesforce_token`.
    pub(crate) fn key(&self, name: &str) -> String {
        format!("{}{name}", self.storage_path)
    }
}

/// Secrets are never printed.
impl fmt::Debug for SalesforceConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hidden = |value: &Option<String>| value.as_ref().map(|_| "[redacted]");

        formatter
            .debug_struct("SalesforceConfig")
            .field("auth_method", &self.auth_method)
            .field("consumer_key", &self.consumer_key)
            .field("consumer_secret", &hidden(&self.consumer_secret))
            .field("callback_uri", &self.callback_uri)
            .field("login_url", &self.login_url)
            .field("username", &self.username)
            .field("password", &hidden(&self.password))
            .field("security_token", &hidden(&self.security_token))
            .field("private_key", &hidden(&self.private_key))
            .field("private_key_path", &self.private_key_path)
            .field("scope", &self.scope)
            .field("prompt", &self.prompt)
            .field("display", &self.display)
            .field("immediate", &self.immediate)
            .field("pkce", &self.pkce)
            .field("api_version", &self.api_version)
            .field("instance_url", &self.instance_url)
            .field("storage", &self.storage)
            .field("storage_path", &self.storage_path)
            .field("cache_store", &self.cache_store)
            .field("expire_in", &self.expire_in)
            .field("store_forever", &self.store_forever)
            .field("timeout", &self.timeout)
            .field("login_retry_seconds", &self.login_retry_seconds)
            .field("routes", &self.routes)
            .field("authenticate_path", &self.authenticate_path)
            .field("redirect_to", &self.redirect_to)
            .finish()
    }
}

/// A variable by its name after the prefix: `SF_{name}`, or else `SALESFORCE_{name}`.
fn variable<T>(env: &Env, name: &str) -> Option<T>
where
    T: FromStr,
    T::Err: fmt::Display,
{
    env.get::<T>(&format!("SF_{name}"))
        .or_else(|| env.get::<T>(&format!("SALESFORCE_{name}")))
}

pub(crate) fn is_web_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|parsed| {
        matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some()
    })
}

/// `62.0` from `62.0`, `v62.0` or `62`.
pub(crate) fn normalize_version(version: &str) -> Option<String> {
    let version = version.trim();
    let version = version
        .strip_prefix('v')
        .or_else(|| version.strip_prefix('V'))
        .unwrap_or(version);
    let (major, minor) = version.split_once('.').unwrap_or((version, "0"));

    let digits = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    if !digits(major) || !digits(minor) {
        return None;
    }

    // An all-zero number, such as `00`, is trimmed to nothing and reads as `0`.
    let major = major.trim_start_matches('0');
    let major = if major.is_empty() { "0" } else { major };

    Some(format!("{major}.{minor}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        let mut env = Env::default();
        env.set(
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        );
        env
    }

    #[test]
    fn forrest_names_and_salesforce_names_are_read() {
        let config = SalesforceConfig::from_env(&env(&[
            ("SF_AUTH_METHOD", "UserPassword"),
            ("SF_CONSUMER_KEY", "3MVG9key"),
            ("SALESFORCE_CONSUMER_SECRET", "secret"),
            ("SF_LOGIN_URL", "https://test.salesforce.com/"),
            ("SF_USERNAME", "ops@example.com"),
            ("SF_PASSWORD", " pass word "),
            ("SALESFORCE_SECURITY_TOKEN", "tok"),
            ("SF_STORAGE", "object"),
            ("SF_API_VERSION", "v61.0"),
            ("SALESFORCE_LOGIN_RETRY_SECONDS", "0"),
        ]));

        assert_eq!(config.auth_method, AuthMethod::UserPassword);
        assert_eq!(config.consumer_key.as_deref(), Some("3MVG9key"));
        assert_eq!(config.consumer_secret.as_deref(), Some("secret"));
        assert_eq!(config.login_url, "https://test.salesforce.com");
        assert_eq!(config.password.as_deref(), Some(" pass word "));
        assert_eq!(config.security_token.as_deref(), Some("tok"));
        assert_eq!(config.storage, TokenStorage::Memory);
        assert_eq!(config.version().as_deref(), Some("61.0"));
        assert_eq!(config.login_retry_seconds, 0);
    }

    #[test]
    fn the_sf_name_wins_over_the_salesforce_name() {
        let config = SalesforceConfig::from_env(&env(&[
            ("SF_CONSUMER_KEY", "from-sf"),
            ("SALESFORCE_CONSUMER_KEY", "from-salesforce"),
        ]));

        assert_eq!(config.consumer_key.as_deref(), Some("from-sf"));
    }

    #[test]
    fn defaults_follow_forrest() {
        let config = SalesforceConfig::from_env(&env(&[]));

        assert_eq!(config.auth_method, AuthMethod::WebServer);
        assert_eq!(config.login_url, "https://login.salesforce.com");
        assert_eq!(config.storage, TokenStorage::Session);
        assert_eq!(config.storage_path, "salesforce_");
        assert_eq!(config.expire_in, 3600);
        assert_eq!(config.login_retry_seconds, 60);
        assert!(config.pkce);
        assert!(config.routes);
        assert_eq!(config.callback_path(), "/salesforce/callback");
        assert_eq!(config.authenticate_path, "/salesforce/authenticate");
        assert!(config.validate().is_ok());
    }

    #[test]
    fn every_flow_has_its_forrest_name() {
        for (name, method) in [
            ("WebServer", AuthMethod::WebServer),
            ("web_server", AuthMethod::WebServer),
            ("UserPassword", AuthMethod::UserPassword),
            ("password", AuthMethod::UserPassword),
            ("OAuthJWT", AuthMethod::Jwt),
            ("jwt-bearer", AuthMethod::Jwt),
            ("ClientCredentials", AuthMethod::ClientCredentials),
            ("client_credentials", AuthMethod::ClientCredentials),
        ] {
            assert_eq!(name.parse::<AuthMethod>(), Ok(method), "{name}");
        }

        assert!(
            "UserPasswordSoap"
                .parse::<AuthMethod>()
                .unwrap_err()
                .to_string()
                .contains("SOAP")
        );
        assert!("Kerberos".parse::<AuthMethod>().is_err());
    }

    #[test]
    fn an_invalid_value_is_recorded_for_the_boot_check() {
        let env = env(&[("SF_AUTH_METHOD", "Kerberos"), ("SF_STORAGE", "disk")]);
        let config = SalesforceConfig::from_env(&env);

        assert_eq!(config.auth_method, AuthMethod::WebServer);
        let problems = env.validate().unwrap_err().to_string();
        assert!(problems.contains("SF_AUTH_METHOD"), "{problems}");
        assert!(problems.contains("SF_STORAGE"), "{problems}");
    }

    #[test]
    fn a_private_key_on_one_line_gets_its_line_breaks_back() {
        let config = SalesforceConfig::from_env(&env(&[(
            "SF_PRIVATE_KEY",
            "-----BEGIN PRIVATE KEY-----\\nMIIB\\n-----END PRIVATE KEY-----",
        )]));

        assert_eq!(
            config.private_key.as_deref(),
            Some("-----BEGIN PRIVATE KEY-----\nMIIB\n-----END PRIVATE KEY-----")
        );
    }

    #[test]
    fn the_callback_path_comes_from_the_callback_uri() {
        let mut config = SalesforceConfig {
            callback_uri: Some("https://app.test/auth/salesforce/done?x=1".to_owned()),
            ..SalesforceConfig::default()
        };

        assert_eq!(config.callback_path(), "/auth/salesforce/done");
        assert_eq!(
            config.callback_url(),
            "https://app.test/auth/salesforce/done?x=1"
        );

        config.callback_uri = Some("/sf/callback".to_owned());
        assert_eq!(config.callback_path(), "/sf/callback");
    }

    #[test]
    fn versions_are_written_the_way_salesforce_writes_them() {
        for (given, expected) in [
            ("62.0", Some("62.0")),
            ("v62.0", Some("62.0")),
            ("62", Some("62.0")),
            (" 59.0 ", Some("59.0")),
            ("latest", None),
            ("62.x", None),
            ("", None),
        ] {
            assert_eq!(normalize_version(given).as_deref(), expected, "{given}");
        }
    }

    #[test]
    fn wrong_values_are_refused_at_boot() {
        let config = SalesforceConfig {
            login_url: "login.salesforce.com".to_owned(),
            ..SalesforceConfig::default()
        };
        assert!(
            matches!(config.validate(), Err(Error::InvalidConfig(message)) if message.contains("SF_LOGIN_URL"))
        );

        let config = SalesforceConfig {
            api_version: Some("latest".to_owned()),
            ..SalesforceConfig::default()
        };
        assert!(
            matches!(config.validate(), Err(Error::InvalidConfig(message)) if message.contains("SF_API_VERSION"))
        );

        let config = SalesforceConfig {
            callback_uri: Some("app.test/callback".to_owned()),
            ..SalesforceConfig::default()
        };
        assert!(config.validate().is_err());

        let config = SalesforceConfig {
            authenticate_path: "salesforce".to_owned(),
            ..SalesforceConfig::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn secrets_stay_out_of_debug_output() {
        let config = SalesforceConfig {
            consumer_secret: Some("consumer-secret-value".to_owned()),
            password: Some("password-value".to_owned()),
            security_token: Some("security-token-value".to_owned()),
            private_key: Some("-----BEGIN PRIVATE KEY-----".to_owned()),
            ..SalesforceConfig::default()
        };

        let printed = format!("{config:?}");

        for secret in [
            "consumer-secret-value",
            "password-value",
            "security-token-value",
            "BEGIN PRIVATE KEY",
        ] {
            assert!(!printed.contains(secret), "{secret} was printed");
        }
        assert!(printed.contains("[redacted]"));
    }
}
