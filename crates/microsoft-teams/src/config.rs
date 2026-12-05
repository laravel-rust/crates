use std::collections::BTreeMap;
use std::fmt;

use laravel::config::Env;

use crate::message::is_web_url;
use crate::{Error, Webhook};

/// Where the Teams channel posts.
///
/// [`TeamsServiceProvider`](crate::TeamsServiceProvider) reads the default webhook from
/// `TEAMS_WEBHOOK_URL`. Add named webhooks in your application's `with_config` callback:
///
/// ```
/// use qasr_laravel_microsoft_teams::TeamsConfig;
///
/// let mut config = TeamsConfig::default();
/// config.webhook("sales", "https://example.com/workflows/sales");
///
/// assert!(config.has("sales"));
/// ```
#[derive(Clone, Default, PartialEq, Eq)]
pub struct TeamsConfig {
    /// The webhook that [`Webhook::Default`] posts to.
    pub webhook_url: Option<String>,

    /// Webhooks that [`Webhook::Named`] posts to, by name.
    pub webhooks: BTreeMap<String, String>,
}

impl TeamsConfig {
    /// Read the default webhook from `TEAMS_WEBHOOK_URL`.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        Self {
            webhook_url: env
                .get::<String>("TEAMS_WEBHOOK_URL")
                .map(|url| url.trim().to_owned())
                .filter(|url| !url.is_empty()),
            webhooks: BTreeMap::new(),
        }
    }

    /// Add a named webhook, or replace the one with that name.
    pub fn webhook(&mut self, name: impl Into<String>, url: impl Into<String>) -> &mut Self {
        self.webhooks.insert(name.into(), url.into());
        self
    }

    /// Whether a webhook with this name is configured.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.webhooks.contains_key(name)
    }

    /// The URL a route posts to.
    ///
    /// # Errors
    ///
    /// Returns an error when the route's webhook isn't configured or isn't an `http` or
    /// `https` URL.
    pub fn resolve(&self, webhook: &Webhook) -> Result<String, Error> {
        let (label, url) = match webhook {
            Webhook::Default => (
                "default",
                self.webhook_url
                    .as_deref()
                    .ok_or(Error::MissingDefaultWebhook)?,
            ),
            Webhook::Named(name) => (
                name.as_str(),
                self.webhooks
                    .get(name)
                    .map(String::as_str)
                    .ok_or_else(|| Error::UnknownWebhook(name.clone()))?,
            ),
            Webhook::Url(url) => ("url", url.as_str()),
        };

        if is_web_url(url) {
            Ok(url.to_owned())
        } else {
            Err(Error::InvalidWebhook(label.to_owned()))
        }
    }

    /// Check every configured webhook, as the service provider does when the application boots.
    ///
    /// # Errors
    ///
    /// Returns the first webhook whose URL isn't an `http` or `https` URL.
    pub fn validate(&self) -> Result<(), Error> {
        if self.webhook_url.is_some() {
            self.resolve(&Webhook::Default)?;
        }

        for name in self.webhooks.keys() {
            self.resolve(&Webhook::Named(name.clone()))?;
        }

        Ok(())
    }
}

/// Webhook URLs are secrets, so `Debug` shows which webhooks exist without their URLs.
impl fmt::Debug for TeamsConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TeamsConfig")
            .field(
                "webhook_url",
                &self.webhook_url.as_ref().map(|_| "[redacted]"),
            )
            .field("webhooks", &self.webhooks.keys().collect::<Vec<_>>())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_resolve_to_their_urls() {
        let mut config = TeamsConfig {
            webhook_url: Some("https://example.com/default".into()),
            ..TeamsConfig::default()
        };
        config.webhook("sales", "https://example.com/sales");

        assert_eq!(
            config.resolve(&Webhook::Default).unwrap(),
            "https://example.com/default"
        );
        assert_eq!(
            config.resolve(&Webhook::named("sales")).unwrap(),
            "https://example.com/sales"
        );
        assert_eq!(
            config
                .resolve(&Webhook::url("http://127.0.0.1:9000/hook"))
                .unwrap(),
            "http://127.0.0.1:9000/hook"
        );
    }

    #[test]
    fn missing_and_invalid_webhooks_are_named_without_their_urls() {
        let mut config = TeamsConfig::default();

        assert_eq!(
            config.resolve(&Webhook::Default),
            Err(Error::MissingDefaultWebhook)
        );
        assert_eq!(
            config.resolve(&Webhook::named("ops")),
            Err(Error::UnknownWebhook("ops".into()))
        );

        config.webhook("ops", "secret-token-not-a-url");
        assert_eq!(config.validate(), Err(Error::InvalidWebhook("ops".into())));
        assert!(
            !config
                .validate()
                .unwrap_err()
                .to_string()
                .contains("secret-token")
        );
    }

    #[test]
    fn debug_output_never_shows_a_webhook_url() {
        let mut config = TeamsConfig {
            webhook_url: Some("https://example.com/secret-default".into()),
            ..TeamsConfig::default()
        };
        config.webhook("sales", "https://example.com/secret-sales");

        let debug = format!("{config:?}");

        assert!(debug.contains("sales"));
        assert!(!debug.contains("secret"));
    }
}
