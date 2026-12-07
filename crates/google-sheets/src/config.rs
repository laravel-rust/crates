//! The configuration, read from the environment.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use laravel::config::Env;
use laravel::time::ExactDuration;

use crate::Error;

/// The scope that reads and writes every spreadsheet the credentials can open.
pub const SPREADSHEETS_SCOPE: &str = "https://www.googleapis.com/auth/spreadsheets";

/// The scope that reads every spreadsheet the credentials can open.
pub const SPREADSHEETS_READONLY_SCOPE: &str =
    "https://www.googleapis.com/auth/spreadsheets.readonly";

/// The scope that reads and writes every file in Google Drive, which listing spreadsheets uses.
pub const DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive";

/// The scope that reads the files' names and other metadata in Google Drive, which is enough to
/// list spreadsheets.
pub const DRIVE_METADATA_READONLY_SCOPE: &str =
    "https://www.googleapis.com/auth/drive.metadata.readonly";

/// Where every Google OAuth scope's address starts.
const SCOPE_PREFIX: &str = "https://www.googleapis.com/auth/";

/// Everything that decides how the application signs in to Google and calls the Sheets and
/// Drive APIs.
///
/// [`SheetsServiceProvider`](crate::SheetsServiceProvider) reads it from the `GOOGLE_*`
/// variables. Change it in your application's `with_config` callback:
///
/// ```
/// use laravel_google_sheets_api::{SPREADSHEETS_SCOPE, SheetsConfig};
///
/// let mut config = SheetsConfig::default();
/// config.retries = 5;
/// config.scopes = vec![SPREADSHEETS_SCOPE.to_owned()];
///
/// assert!(config.validate().is_ok());
/// ```
#[derive(Clone)]
#[non_exhaustive]
pub struct SheetsConfig {
    /// The application's name, which starts the `User-Agent` of every request.
    pub application_name: Option<String>,
    /// The OAuth client's ID, which refreshes users' tokens.
    pub client_id: Option<String>,
    /// The OAuth client's secret, which refreshes users' tokens.
    pub client_secret: Option<String>,
    /// The scopes a service account's token, a token from the metadata server, and
    /// [`authorize`](crate::authorize) ask for.
    pub scopes: Vec<String>,
    /// The `access_type` that [`authorize`](crate::authorize) asks Google for. `offline`, the
    /// default, makes Google issue a refresh token.
    pub access_type: String,
    /// The `prompt` that [`authorize`](crate::authorize) asks Google for. `consent
    /// select_account`, the default, makes Google ask again, so that it issues a refresh token
    /// each time.
    pub prompt: String,
    /// An API key, for spreadsheets anyone with the link can view.
    pub developer_key: Option<String>,
    /// Whether the application signs in as a service account.
    pub service_enabled: bool,
    /// The service account's JSON key: the path of the file, relative to the application's
    /// directory unless it is absolute, or the JSON itself. Left unset, the service account
    /// comes from Google's application default credentials.
    pub service_account: Option<String>,
    /// The user a service account acts as, through domain-wide delegation.
    pub subject: Option<String>,
    /// The key file that Google's application default credentials name with
    /// `GOOGLE_APPLICATION_CREDENTIALS`.
    pub application_credentials: Option<PathBuf>,
    /// The Google Cloud CLI's configuration directory, `CLOUDSDK_CONFIG`, where `gcloud auth
    /// application-default login` keeps its credentials. Left unset, the CLI's default.
    pub gcloud_config: Option<PathBuf>,
    /// Where the Sheets API is, `https://sheets.googleapis.com`. Change it to test against a
    /// stand-in.
    pub sheets_url: String,
    /// Where the Drive API is, `https://www.googleapis.com/drive/v3`. Change it to test against a
    /// stand-in.
    pub drive_url: String,
    /// Google's token endpoint, `https://oauth2.googleapis.com/token`. Change it to test against
    /// a stand-in.
    pub token_url: String,
    /// The host of Google Cloud's metadata server, `metadata.google.internal`, which issues
    /// tokens on Google Cloud. `GCE_METADATA_HOST` changes it, as in Google's own libraries.
    pub metadata_host: String,
    /// How long one attempt may take before it fails with [`Error::TimedOut`]. Zero waits for
    /// ever.
    pub timeout: ExactDuration,
    /// How many times a request is sent again when Google answers `429`, `408`, a `5xx`, or a
    /// rate limit, or can't be reached.
    pub retries: u32,
    /// How long to wait before the first retry. Each retry waits twice as long as the one
    /// before, plus up to a second at random, as Google recommends.
    pub retry_delay: ExactDuration,
    /// The longest wait between two attempts. A `Retry-After` that asks for longer ends the
    /// retries.
    pub max_backoff: ExactDuration,
    /// The cache store that keeps access tokens. Left unset, the default store does.
    pub cache_store: Option<String>,
    /// What every cache key of this crate starts with.
    pub cache_prefix: String,
}

impl Default for SheetsConfig {
    fn default() -> Self {
        Self {
            application_name: None,
            client_id: None,
            client_secret: None,
            scopes: vec![SPREADSHEETS_SCOPE.to_owned(), DRIVE_SCOPE.to_owned()],
            access_type: "offline".to_owned(),
            prompt: "consent select_account".to_owned(),
            developer_key: None,
            service_enabled: false,
            service_account: None,
            subject: None,
            application_credentials: None,
            gcloud_config: None,
            sheets_url: Self::SHEETS_URL.to_owned(),
            drive_url: Self::DRIVE_URL.to_owned(),
            token_url: Self::TOKEN_URL.to_owned(),
            metadata_host: Self::METADATA_HOST.to_owned(),
            timeout: Duration::from_secs(Self::DEFAULT_TIMEOUT_SECONDS).into(),
            retries: Self::DEFAULT_RETRIES,
            retry_delay: Duration::from_secs(1).into(),
            max_backoff: Duration::from_secs(32).into(),
            cache_store: None,
            cache_prefix: "google_sheets_".to_owned(),
        }
    }
}

impl SheetsConfig {
    /// Where the Sheets API is.
    pub const SHEETS_URL: &'static str = "https://sheets.googleapis.com";

    /// Where the Drive API is.
    pub const DRIVE_URL: &'static str = "https://www.googleapis.com/drive/v3";

    /// Google's token endpoint.
    pub const TOKEN_URL: &'static str = "https://oauth2.googleapis.com/token";

    /// The host of Google Cloud's metadata server.
    pub const METADATA_HOST: &'static str = "metadata.google.internal";

    /// How many seconds an attempt may take when `GOOGLE_TIMEOUT` isn't set.
    pub const DEFAULT_TIMEOUT_SECONDS: u64 = 60;

    /// How many retries there are when `GOOGLE_RETRIES` isn't set.
    pub const DEFAULT_RETRIES: u32 = 3;

    /// Read the `GOOGLE_*` variables, and `GCE_METADATA_HOST` and `CLOUDSDK_CONFIG`.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();
        let text = |name: &str| {
            env.get::<String>(name)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let url = |name: &str, default: String| {
            text(name)
                .map(|url| url.trim_end_matches('/').to_owned())
                .unwrap_or(default)
        };

        Self {
            application_name: text("GOOGLE_APPLICATION_NAME"),
            client_id: text("GOOGLE_CLIENT_ID"),
            client_secret: text("GOOGLE_CLIENT_SECRET"),
            scopes: text("GOOGLE_SCOPES")
                .map(|scopes| parse_scopes(&scopes))
                .unwrap_or(defaults.scopes),
            access_type: defaults.access_type,
            prompt: defaults.prompt,
            developer_key: text("GOOGLE_DEVELOPER_KEY"),
            service_enabled: env.get::<bool>("GOOGLE_SERVICE_ENABLED").unwrap_or(false),
            service_account: text("GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION"),
            subject: text("GOOGLE_SERVICE_ACCOUNT_SUBJECT"),
            application_credentials: text("GOOGLE_APPLICATION_CREDENTIALS").map(PathBuf::from),
            gcloud_config: text("CLOUDSDK_CONFIG").map(PathBuf::from),
            sheets_url: url("GOOGLE_SHEETS_URL", defaults.sheets_url),
            drive_url: url("GOOGLE_DRIVE_URL", defaults.drive_url),
            token_url: url("GOOGLE_TOKEN_URL", defaults.token_url),
            metadata_host: text("GCE_METADATA_HOST")
                .map(|host| host.trim_end_matches('/').to_owned())
                .unwrap_or(defaults.metadata_host),
            timeout: Duration::from_secs(
                env.get::<u64>("GOOGLE_TIMEOUT")
                    .unwrap_or(Self::DEFAULT_TIMEOUT_SECONDS),
            )
            .into(),
            retries: env
                .get::<u32>("GOOGLE_RETRIES")
                .unwrap_or(Self::DEFAULT_RETRIES),
            retry_delay: defaults.retry_delay,
            max_backoff: defaults.max_backoff,
            cache_store: text("GOOGLE_CACHE_STORE"),
            cache_prefix: defaults.cache_prefix,
        }
    }

    /// The scopes, separated by spaces, as a token request names them.
    pub(crate) fn scope_list(&self) -> String {
        self.scopes.join(" ")
    }

    /// Check the part of the configuration that can be wrong without being missing.
    ///
    /// Missing credentials aren't an error here, so that an application without them, such as
    /// one under test, still starts. Calling Google without them is.
    ///
    /// # Errors
    ///
    /// Returns an error when an API address isn't an `http` or `https` URL, the metadata host
    /// isn't a host, the service account is enabled without scopes, or the cache prefix is
    /// empty.
    pub fn validate(&self) -> Result<(), Error> {
        let invalid = |message: String| Err(Error::InvalidConfig(message));

        for (variable, url) in [
            ("GOOGLE_SHEETS_URL", &self.sheets_url),
            ("GOOGLE_DRIVE_URL", &self.drive_url),
            ("GOOGLE_TOKEN_URL", &self.token_url),
        ] {
            if !is_web_url(url) {
                return invalid(format!(
                    "`{variable}` must be an http or https URL, and is `{url}`"
                ));
            }
        }
        if self.metadata_host.is_empty()
            || self.metadata_host.contains("://")
            || self.metadata_host.contains('/')
        {
            return invalid(format!(
                "`GCE_METADATA_HOST` must be a host, with a port if needed, such as `localhost:8080`, and is `{}`",
                self.metadata_host
            ));
        }
        if self.service_enabled && self.scopes.is_empty() {
            return invalid(
                "a service account needs at least one scope in `GOOGLE_SCOPES`".to_owned(),
            );
        }
        if let Some(scope) = self.scopes.iter().find(|scope| !is_web_url(scope)) {
            return invalid(format!(
                "`{scope}` isn't a scope; Google's scopes are addresses such as {SPREADSHEETS_SCOPE}"
            ));
        }
        if self.cache_prefix.trim().is_empty() {
            return invalid("the cache prefix can't be empty".to_owned());
        }

        Ok(())
    }

    /// The cache key of a name, such as `google_sheets_token_…`.
    pub(crate) fn cache_key(&self, name: &str) -> String {
        format!("{}{name}", self.cache_prefix)
    }
}

/// Secrets are never printed.
impl fmt::Debug for SheetsConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hidden = |value: &Option<String>| value.as_ref().map(|_| "[redacted]");
        // A path is shown, the key itself isn't.
        let service_account = self.service_account.as_deref().map(|value| {
            if value.trim_start().starts_with('{') {
                "[redacted JSON key]"
            } else {
                value
            }
        });

        formatter
            .debug_struct("SheetsConfig")
            .field("application_name", &self.application_name)
            .field("client_id", &self.client_id)
            .field("client_secret", &hidden(&self.client_secret))
            .field("scopes", &self.scopes)
            .field("access_type", &self.access_type)
            .field("prompt", &self.prompt)
            .field("developer_key", &hidden(&self.developer_key))
            .field("service_enabled", &self.service_enabled)
            .field("service_account", &service_account)
            .field("subject", &self.subject)
            .field("application_credentials", &self.application_credentials)
            .field("gcloud_config", &self.gcloud_config)
            .field("sheets_url", &self.sheets_url)
            .field("drive_url", &self.drive_url)
            .field("token_url", &self.token_url)
            .field("metadata_host", &self.metadata_host)
            .field("timeout", &self.timeout)
            .field("retries", &self.retries)
            .field("retry_delay", &self.retry_delay)
            .field("max_backoff", &self.max_backoff)
            .field("cache_store", &self.cache_store)
            .field("cache_prefix", &self.cache_prefix)
            .finish()
    }
}

/// The scopes in `GOOGLE_SCOPES`: full addresses, or names such as `spreadsheets` or
/// `drive.readonly`, separated by commas or spaces.
pub(crate) fn parse_scopes(text: &str) -> Vec<String> {
    let mut scopes: Vec<String> = Vec::new();
    for scope in text
        .split([',', ' ', '\t', '\n'])
        .map(str::trim)
        .filter(|scope| !scope.is_empty())
    {
        let scope = if scope.contains("://") {
            scope.to_owned()
        } else {
            format!("{SCOPE_PREFIX}{scope}")
        };
        if !scopes.contains(&scope) {
            scopes.push(scope);
        }
    }
    scopes
}

pub(crate) fn is_web_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|parsed| {
        matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some()
    })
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
    fn the_php_packages_names_are_read() {
        let config = SheetsConfig::from_env(&env(&[
            ("GOOGLE_APPLICATION_NAME", "Reports"),
            ("GOOGLE_CLIENT_ID", "test-client-id"),
            ("GOOGLE_CLIENT_SECRET", "secret"),
            ("GOOGLE_DEVELOPER_KEY", "test-api-key"),
            ("GOOGLE_SERVICE_ENABLED", "true"),
            (
                "GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION",
                "storage/app/google-service-account.json",
            ),
        ]));

        assert_eq!(config.application_name.as_deref(), Some("Reports"));
        assert_eq!(config.client_id.as_deref(), Some("test-client-id"));
        assert_eq!(config.client_secret.as_deref(), Some("secret"));
        assert_eq!(config.developer_key.as_deref(), Some("test-api-key"));
        assert!(config.service_enabled);
        assert_eq!(
            config.service_account.as_deref(),
            Some("storage/app/google-service-account.json")
        );
        assert!(config.validate().is_ok());
    }

    #[test]
    fn defaults_follow_the_php_package() {
        let config = SheetsConfig::from_env(&env(&[]));

        assert!(!config.service_enabled);
        assert_eq!(config.scopes, [SPREADSHEETS_SCOPE, DRIVE_SCOPE]);
        assert_eq!(config.access_type, "offline");
        assert_eq!(config.prompt, "consent select_account");
        assert_eq!(config.sheets_url, "https://sheets.googleapis.com");
        assert_eq!(config.drive_url, "https://www.googleapis.com/drive/v3");
        assert_eq!(config.token_url, "https://oauth2.googleapis.com/token");
        assert_eq!(config.metadata_host, "metadata.google.internal");
        assert_eq!(config.retries, 3);
        assert_eq!(*config.timeout, Duration::from_secs(60));
        assert!(config.validate().is_ok());
    }

    #[test]
    fn scopes_are_read_by_name_or_address() {
        assert_eq!(
            parse_scopes(
                "spreadsheets, drive.metadata.readonly https://www.googleapis.com/auth/spreadsheets"
            ),
            [SPREADSHEETS_SCOPE, DRIVE_METADATA_READONLY_SCOPE]
        );

        let config = SheetsConfig::from_env(&env(&[("GOOGLE_SCOPES", "spreadsheets.readonly")]));
        assert_eq!(config.scopes, [SPREADSHEETS_READONLY_SCOPE]);
    }

    #[test]
    fn addresses_for_testing_are_read() {
        let config = SheetsConfig::from_env(&env(&[
            ("GOOGLE_SHEETS_URL", "http://127.0.0.1:8891/"),
            ("GOOGLE_DRIVE_URL", "http://127.0.0.1:8891/drive/v3"),
            ("GOOGLE_TOKEN_URL", "http://127.0.0.1:8890/token"),
            ("GCE_METADATA_HOST", "127.0.0.1:8890"),
            ("GOOGLE_TIMEOUT", "5"),
            ("GOOGLE_RETRIES", "0"),
        ]));

        assert_eq!(config.sheets_url, "http://127.0.0.1:8891");
        assert_eq!(config.drive_url, "http://127.0.0.1:8891/drive/v3");
        assert_eq!(config.token_url, "http://127.0.0.1:8890/token");
        assert_eq!(config.metadata_host, "127.0.0.1:8890");
        assert_eq!(*config.timeout, Duration::from_secs(5));
        assert_eq!(config.retries, 0);
        assert!(config.validate().is_ok());
    }

    #[test]
    fn wrong_values_are_refused_at_boot() {
        let refused = |config: SheetsConfig, variable: &str| {
            assert!(
                matches!(config.validate(), Err(Error::InvalidConfig(ref message)) if message.contains(variable)),
                "{variable}"
            );
        };

        refused(
            SheetsConfig {
                sheets_url: "sheets.googleapis.com".to_owned(),
                ..SheetsConfig::default()
            },
            "GOOGLE_SHEETS_URL",
        );
        refused(
            SheetsConfig {
                metadata_host: "http://metadata.google.internal".to_owned(),
                ..SheetsConfig::default()
            },
            "GCE_METADATA_HOST",
        );
        refused(
            SheetsConfig {
                service_enabled: true,
                scopes: Vec::new(),
                ..SheetsConfig::default()
            },
            "GOOGLE_SCOPES",
        );
    }

    #[test]
    fn an_invalid_value_is_recorded_for_the_boot_check() {
        let env = env(&[
            ("GOOGLE_SERVICE_ENABLED", "maybe"),
            ("GOOGLE_RETRIES", "-1"),
        ]);
        let config = SheetsConfig::from_env(&env);

        assert!(!config.service_enabled);
        assert_eq!(config.retries, 3);
        let problems = env.validate().unwrap_err().to_string();
        assert!(problems.contains("GOOGLE_SERVICE_ENABLED"), "{problems}");
        assert!(problems.contains("GOOGLE_RETRIES"), "{problems}");
    }

    #[test]
    fn secrets_stay_out_of_debug_output() {
        let config = SheetsConfig {
            client_secret: Some("client-secret-value".to_owned()),
            developer_key: Some("test-developer-key".to_owned()),
            service_account: Some(
                r#"{"type":"service_account","private_key":"-----BEGIN PRIVATE KEY-----"}"#
                    .to_owned(),
            ),
            ..SheetsConfig::default()
        };

        let printed = format!("{config:?}");
        for secret in [
            "client-secret-value",
            "test-developer-key",
            "BEGIN PRIVATE KEY",
        ] {
            assert!(!printed.contains(secret), "{secret} was printed");
        }

        let path = SheetsConfig {
            service_account: Some("storage/app/key.json".to_owned()),
            ..SheetsConfig::default()
        };
        assert!(format!("{path:?}").contains("storage/app/key.json"));
    }
}
