use std::fmt;
use std::time::Duration;

use laravel::config::Env;
use laravel::time::ExactDuration;

use crate::Error;
use crate::message::is_web_url;

/// Which OneSignal app notifications are sent through, and with which key.
///
/// [`OneSignalServiceProvider`](crate::OneSignalServiceProvider) reads it from the
/// environment. Change it in your application's `with_config` callback:
///
/// ```
/// use laravel_onesignal_channel::OneSignalConfig;
///
/// let mut config = OneSignalConfig::default();
/// config.app_id = Some("3beb3078-e0f1-4629-af17-fde833b9f716".into());
///
/// assert_eq!(config.endpoint(), "https://api.onesignal.com/notifications?c=push");
/// ```
#[derive(Clone)]
pub struct OneSignalConfig {
    /// The ID of your OneSignal app.
    pub app_id: Option<String>,

    /// The app's API key, from **Settings > Keys & IDs** in the OneSignal dashboard.
    pub api_key: Option<String>,

    /// Where OneSignal's API is. Only tests and proxies need to change it.
    pub api_url: String,

    /// How long to wait for OneSignal to answer. Zero means no limit.
    pub timeout: ExactDuration,
}

impl Default for OneSignalConfig {
    fn default() -> Self {
        Self {
            app_id: None,
            api_key: None,
            api_url: Self::DEFAULT_API_URL.to_owned(),
            timeout: Duration::from_secs(Self::DEFAULT_TIMEOUT_SECONDS).into(),
        }
    }
}

impl OneSignalConfig {
    /// OneSignal's API, when `ONESIGNAL_REST_API_URL` isn't set.
    pub const DEFAULT_API_URL: &'static str = "https://api.onesignal.com";

    /// The timeout, in seconds, when `ONESIGNAL_TIMEOUT` isn't set.
    pub const DEFAULT_TIMEOUT_SECONDS: u64 = 10;

    /// Read `ONESIGNAL_APP_ID`, `ONESIGNAL_REST_API_KEY`, `ONESIGNAL_REST_API_URL` and
    /// `ONESIGNAL_TIMEOUT`.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let text = |key: &str| {
            env.get::<String>(key)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let seconds = env
            .get::<u64>("ONESIGNAL_TIMEOUT")
            .unwrap_or(Self::DEFAULT_TIMEOUT_SECONDS);

        Self {
            app_id: text("ONESIGNAL_APP_ID"),
            api_key: text("ONESIGNAL_REST_API_KEY"),
            api_url: text("ONESIGNAL_REST_API_URL")
                .unwrap_or_else(|| Self::DEFAULT_API_URL.to_owned()),
            timeout: Duration::from_secs(seconds).into(),
        }
    }

    /// The URL notifications are posted to.
    #[must_use]
    pub fn endpoint(&self) -> String {
        format!(
            "{}/notifications?c=push",
            self.api_url.trim_end_matches('/')
        )
    }

    /// Check the part of the configuration that can be wrong without being missing.
    ///
    /// A missing app ID or key isn't an error here, so that an application without OneSignal
    /// credentials, such as one under test, still starts. Sending without them is.
    ///
    /// # Errors
    ///
    /// Returns an error when the API URL isn't an `http` or `https` URL.
    pub fn validate(&self) -> Result<(), Error> {
        if is_web_url(&self.api_url) {
            Ok(())
        } else {
            Err(Error::InvalidApiUrl(self.api_url.clone()))
        }
    }
}

/// The key is a secret, so it is never printed.
impl fmt::Debug for OneSignalConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OneSignalConfig")
            .field("app_id", &self.app_id)
            .field("api_key", &self.api_key.as_ref().map(|_| "[redacted]"))
            .field("api_url", &self.api_url)
            .field("timeout", &self.timeout)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_endpoint_is_the_push_channel_of_the_api() {
        let mut config = OneSignalConfig::default();
        assert_eq!(
            config.endpoint(),
            "https://api.onesignal.com/notifications?c=push"
        );

        config.api_url = "http://localhost:9000/".into();
        assert_eq!(
            config.endpoint(),
            "http://localhost:9000/notifications?c=push"
        );
    }

    #[test]
    fn the_api_url_must_be_a_web_address() {
        let mut config = OneSignalConfig::default();
        assert!(config.validate().is_ok());

        config.api_url = "api.onesignal.com".into();
        assert_eq!(
            config.validate(),
            Err(Error::InvalidApiUrl("api.onesignal.com".into()))
        );
    }

    #[test]
    fn the_key_stays_out_of_debug_output() {
        let config = OneSignalConfig {
            app_id: Some("app-1".into()),
            api_key: Some("os_v2_app_secret".into()),
            ..OneSignalConfig::default()
        };

        let printed = format!("{config:?}");

        assert!(printed.contains("app-1"));
        assert!(printed.contains("[redacted]"));
        assert!(!printed.contains("os_v2_app_secret"));
    }
}
