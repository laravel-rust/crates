use std::fmt;
use std::path::Path;
use std::time::Duration;

use laravel::config::Env;
use laravel::time::ExactDuration;

use crate::Error;
use crate::token::Signer;

/// Which Apple app notifications are sent for, and the key that signs them.
///
/// [`ApnServiceProvider`](crate::ApnServiceProvider) reads it from the environment. Change it
/// in your application's `with_config` callback:
///
/// ```
/// use laravel_apn::ApnConfig;
///
/// let mut config = ApnConfig::default();
/// assert_eq!(config.url(), "https://api.push.apple.com");
///
/// config.production = false;
/// assert_eq!(config.url(), "https://api.sandbox.push.apple.com");
/// ```
#[derive(Clone)]
pub struct ApnConfig {
    /// The ID of the key, ten characters, from your Apple Developer account.
    pub key_id: Option<String>,

    /// The ID of your Apple Developer team, ten characters.
    pub team_id: Option<String>,

    /// Your app's bundle ID, such as `com.example.App`.
    pub bundle_id: Option<String>,

    /// The private key: the contents of the `.p8` file, or the path to it. A relative path
    /// starts at your application's base path.
    pub private_key: Option<String>,

    /// Whether to send through APNs's production server. The sandbox server is for apps
    /// installed from Xcode.
    pub production: bool,

    /// Another server to send to, instead of Apple's. Only a test server needs it.
    pub url: Option<String>,

    /// How long to wait for APNs to answer. Zero means no limit.
    pub timeout: ExactDuration,
}

impl Default for ApnConfig {
    fn default() -> Self {
        Self {
            key_id: None,
            team_id: None,
            bundle_id: None,
            private_key: None,
            production: true,
            url: None,
            timeout: Duration::from_secs(Self::DEFAULT_TIMEOUT_SECONDS).into(),
        }
    }
}

impl ApnConfig {
    /// APNs's server for apps from the App Store and TestFlight.
    pub const PRODUCTION_URL: &'static str = "https://api.push.apple.com";

    /// APNs's server for apps installed from Xcode.
    pub const SANDBOX_URL: &'static str = "https://api.sandbox.push.apple.com";

    /// The timeout, in seconds, when `APN_TIMEOUT` isn't set.
    pub const DEFAULT_TIMEOUT_SECONDS: u64 = 10;

    /// Read `APN_KEY_ID`, `APN_TEAM_ID`, `APN_BUNDLE_ID`, `APN_PRIVATE_KEY`, `APN_PRODUCTION`,
    /// `APN_URL` and `APN_TIMEOUT`.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let text = |key: &str| {
            env.get::<String>(key)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let seconds = env
            .get::<u64>("APN_TIMEOUT")
            .unwrap_or(Self::DEFAULT_TIMEOUT_SECONDS);

        Self {
            key_id: text("APN_KEY_ID"),
            team_id: text("APN_TEAM_ID"),
            bundle_id: text("APN_BUNDLE_ID"),
            private_key: text("APN_PRIVATE_KEY"),
            production: env.get::<bool>("APN_PRODUCTION").unwrap_or(true),
            url: text("APN_URL"),
            timeout: Duration::from_secs(seconds).into(),
        }
    }

    /// The server notifications are sent to, without a trailing slash.
    #[must_use]
    pub fn url(&self) -> &str {
        match &self.url {
            Some(url) => url.trim_end_matches('/'),
            None if self.production => Self::PRODUCTION_URL,
            None => Self::SANDBOX_URL,
        }
    }

    /// Check the configuration as far as it has been filled in.
    ///
    /// An application with none of the APNs settings still starts, so local work and tests
    /// don't need them. Once any of them is set, all of them have to be there and the key has
    /// to be one APNs can use, so that a mistake stops a deploy and not the first notification.
    ///
    /// # Errors
    ///
    /// Returns an error when `APN_URL` isn't a URL, a setting is missing next to the others,
    /// or the private key can't be read or used.
    pub fn validate(&self, base_path: &Path) -> Result<(), Error> {
        if let Some(url) = &self.url
            && !is_web_url(url)
        {
            return Err(Error::InvalidUrl(url.clone()));
        }

        let any = self.key_id.is_some()
            || self.team_id.is_some()
            || self.bundle_id.is_some()
            || self.private_key.is_some();

        if any {
            self.credentials(base_path)?;
        }

        Ok(())
    }

    /// Everything a request to APNs needs: the key that signs tokens, and the app's bundle ID.
    pub(crate) fn credentials(&self, base_path: &Path) -> Result<(Signer, String), Error> {
        let key_id = require(&self.key_id, "APN_KEY_ID")?;
        let team_id = require(&self.team_id, "APN_TEAM_ID")?;
        let bundle_id = require(&self.bundle_id, "APN_BUNDLE_ID")?;
        let private_key = require(&self.private_key, "APN_PRIVATE_KEY")?;

        // The setting holds the key itself, or the path of the file Apple gave you.
        let pem = if private_key.contains("-----BEGIN") {
            private_key
        } else {
            std::fs::read_to_string(base_path.join(&private_key))
                .map_err(|_| Error::UnreadableKey(private_key))?
        };

        Ok((Signer::new(key_id, team_id, &pem)?, bundle_id))
    }
}

fn require(setting: &Option<String>, variable: &'static str) -> Result<String, Error> {
    setting.clone().ok_or(Error::MissingCredential(variable))
}

fn is_web_url(url: &str) -> bool {
    ["https://", "http://"].iter().any(|scheme| {
        url.strip_prefix(scheme)
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
    })
}

/// The key is a secret, so it is never printed.
impl fmt::Debug for ApnConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ApnConfig")
            .field("key_id", &self.key_id)
            .field("team_id", &self.team_id)
            .field("bundle_id", &self.bundle_id)
            .field(
                "private_key",
                &self.private_key.as_ref().map(|_| "[redacted]"),
            )
            .field("production", &self.production)
            .field("url", &self.url)
            .field("timeout", &self.timeout)
            .finish()
    }
}
