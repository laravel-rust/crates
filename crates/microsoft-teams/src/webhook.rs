use std::fmt;

use serde::{Deserialize, Serialize};

use crate::message::is_web_url;

/// Where one notifiable receives Teams messages.
///
/// Return it from [`Receives<Teams>`](laravel::notification::Receives):
///
/// ```
/// use qasr_laravel_microsoft_teams::Webhook;
///
/// // The webhook in `TEAMS_WEBHOOK_URL`.
/// let default = Webhook::Default;
///
/// // A webhook your configuration names.
/// let sales = Webhook::named("sales");
///
/// // A webhook URL stored with the notifiable, such as a column on a `teams` table.
/// let custom = Webhook::url("https://example.com/workflows/123");
///
/// // A string converts to a URL when it looks like one, and to a name otherwise.
/// assert_eq!(Webhook::from("sales"), sales);
/// assert_eq!(Webhook::from("https://example.com/workflows/123"), custom);
/// # let _ = default;
/// ```
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Webhook {
    /// The webhook in `TEAMS_WEBHOOK_URL`.
    #[default]
    Default,
    /// A webhook from the configuration's named webhooks.
    Named(String),
    /// A webhook URL.
    Url(String),
}

impl Webhook {
    /// A webhook from the configuration's named webhooks.
    pub fn named(name: impl Into<String>) -> Self {
        Self::Named(name.into())
    }

    /// A webhook URL.
    pub fn url(url: impl Into<String>) -> Self {
        Self::Url(url.into())
    }
}

impl From<&str> for Webhook {
    fn from(value: &str) -> Self {
        if is_web_url(value) {
            Self::Url(value.to_owned())
        } else {
            Self::Named(value.to_owned())
        }
    }
}

impl From<String> for Webhook {
    fn from(value: String) -> Self {
        if is_web_url(&value) {
            Self::Url(value)
        } else {
            Self::Named(value)
        }
    }
}

/// A webhook URL is a secret, so `Debug` doesn't show it.
impl fmt::Debug for Webhook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("Default"),
            Self::Named(name) => f.debug_tuple("Named").field(name).finish(),
            Self::Url(_) => f.write_str("Url([redacted])"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_convert_by_what_they_look_like() {
        assert_eq!(Webhook::from("ops"), Webhook::named("ops"));
        assert_eq!(
            Webhook::from(String::from("https://example.com/a")),
            Webhook::url("https://example.com/a")
        );
        assert_eq!(Webhook::default(), Webhook::Default);
    }

    #[test]
    fn debug_output_hides_urls() {
        assert_eq!(
            format!("{:?}", Webhook::url("https://example.com/secret")),
            "Url([redacted])"
        );
        assert_eq!(format!("{:?}", Webhook::named("ops")), "Named(\"ops\")");
    }

    #[test]
    fn a_route_survives_the_queue() {
        for webhook in [
            Webhook::Default,
            Webhook::named("ops"),
            Webhook::url("https://example.com/a"),
        ] {
            let stored = serde_json::to_string(&webhook).unwrap();
            assert_eq!(serde_json::from_str::<Webhook>(&stored).unwrap(), webhook);
        }
    }
}
