use laravel::config::Env;
use laravel::cookie::Cookie;
use laravel::http::Request;
use laravel::time::ToSpan;
use serde::Serialize;

use crate::{Consent, Error};

/// The longest a browser keeps a cookie, in days.
const LONGEST_LIFETIME_DAYS: u32 = 400;

/// How the cookie banner looks and behaves.
///
/// [`CookieConsentServiceProvider`](crate::CookieConsentServiceProvider) reads it from the
/// environment. Change it in your application's `with_config` callback:
///
/// ```
/// use laravel_cookie_consent::CookieConsentConfig;
///
/// let mut config = CookieConsentConfig::default();
/// assert_eq!(config.cookie_name, "laravel_cookie_consent");
/// assert_eq!(config.lifetime_days, 365);
///
/// config.refuse_button = true;
/// config.policy_url = Some("/privacy".to_owned());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieConsentConfig {
    /// Whether the banner is shown at all.
    pub enabled: bool,

    /// The name of the cookie that holds the visitor's answer.
    pub cookie_name: String,

    /// How many days an answer is kept before the visitor is asked again.
    pub lifetime_days: u32,

    /// The path of the route that stores an answer.
    pub path: String,

    /// What the banner says.
    pub message: String,

    /// The text of the button that allows cookies.
    pub agree: String,

    /// The text of the button that declines them.
    pub refuse: String,

    /// Whether the banner has a button to decline.
    pub refuse_button: bool,

    /// A page about your use of cookies, linked from the banner.
    pub policy_url: Option<String>,

    /// The text of that link.
    pub policy_label: String,
}

impl Default for CookieConsentConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cookie_name: "laravel_cookie_consent".to_owned(),
            lifetime_days: 365,
            path: "/cookie-consent".to_owned(),
            message:
                "This site uses cookies to remember your preferences and to see how it is used."
                    .to_owned(),
            agree: "Allow cookies".to_owned(),
            refuse: "Decline".to_owned(),
            refuse_button: false,
            policy_url: None,
            policy_label: "Learn more".to_owned(),
        }
    }
}

impl CookieConsentConfig {
    /// Read the `COOKIE_CONSENT_*` variables. A variable that isn't set keeps its default.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();
        let text = |key: &str| {
            env.get::<String>(key)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };

        Self {
            enabled: env.get::<bool>("COOKIE_CONSENT_ENABLED").unwrap_or(true),
            cookie_name: text("COOKIE_CONSENT_COOKIE_NAME").unwrap_or(defaults.cookie_name),
            lifetime_days: env
                .get::<u32>("COOKIE_CONSENT_LIFETIME")
                .unwrap_or(defaults.lifetime_days),
            path: text("COOKIE_CONSENT_PATH").unwrap_or(defaults.path),
            message: text("COOKIE_CONSENT_MESSAGE").unwrap_or(defaults.message),
            agree: text("COOKIE_CONSENT_AGREE").unwrap_or(defaults.agree),
            refuse: text("COOKIE_CONSENT_REFUSE").unwrap_or(defaults.refuse),
            refuse_button: env
                .get::<bool>("COOKIE_CONSENT_REFUSE_BUTTON")
                .unwrap_or(false),
            policy_url: text("COOKIE_CONSENT_POLICY_URL"),
            policy_label: text("COOKIE_CONSENT_POLICY_LABEL").unwrap_or(defaults.policy_label),
        }
    }

    /// The path of the route that stores an answer, with a leading slash and without a
    /// trailing one.
    #[must_use]
    pub fn route(&self) -> String {
        format!("/{}", self.path.trim().trim_matches('/'))
    }

    /// What the visitor who made this request answered, read from the consent cookie.
    #[must_use]
    pub fn consent(&self, request: &Request) -> Consent {
        Consent::from_cookie(request.cookie(&self.cookie_name).as_deref())
    }

    /// The cookie that stores an answer. It lasts for the configured number of days, and
    /// scripts can see that it exists, which lets the banner hide itself on a cached page.
    ///
    /// Returns `None` for [`Consent::Unanswered`], which has no cookie.
    #[must_use]
    pub fn cookie(&self, answer: Consent) -> Option<Cookie> {
        let value = answer.cookie_value()?;
        let days = self.lifetime_days.clamp(1, LONGEST_LIFETIME_DAYS);

        Some(
            Cookie::new(self.cookie_name.clone(), value)
                .max_age(i64::from(days).days())
                .path("/")
                .http_only(false),
        )
    }

    /// Check the settings.
    ///
    /// # Errors
    ///
    /// Returns an error that names the first setting the package can't work with.
    pub fn validate(&self) -> Result<(), Error> {
        let invalid = |setting, problem| Error::InvalidSetting { setting, problem };

        // RFC 6265: a cookie's name is a token, so no spaces, quotes or separators.
        let token = !self.cookie_name.is_empty()
            && self.cookie_name.chars().all(|character| {
                character.is_ascii_graphic() && !"()<>@,;:\\\"/[]?={}".contains(character)
            });
        if !token {
            return Err(invalid(
                "COOKIE_CONSENT_COOKIE_NAME",
                "use letters, digits, `_` and `-`",
            ));
        }

        if self.lifetime_days == 0 {
            return Err(invalid(
                "COOKIE_CONSENT_LIFETIME",
                "it must be at least one day",
            ));
        }

        let route = self.route();
        if route == "/"
            || !route
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "/-_.~".contains(character))
        {
            return Err(invalid(
                "COOKIE_CONSENT_PATH",
                "use a path of letters, digits, `-`, `_`, `.`, `~` and `/`, such as `/cookie-consent`",
            ));
        }

        if let Some(url) = &self.policy_url {
            let lowered = url.to_ascii_lowercase();
            let safe = url.starts_with('/')
                || lowered.starts_with("https://")
                || lowered.starts_with("http://");

            if !safe {
                return Err(invalid(
                    "COOKIE_CONSENT_POLICY_URL",
                    "it must start with `/`, `https://` or `http://`",
                ));
            }
        }

        Ok(())
    }

    /// What views get as `cookie_consent` for a visitor with this answer.
    pub(crate) fn view_data(&self, answer: Consent) -> ViewData<'_> {
        ViewData {
            show: self.enabled && !answer.is_answered(),
            enabled: self.enabled,
            answer: answer.as_str(),
            answered: answer.is_answered(),
            agreed: answer.is_agreed(),
            refused: answer.is_refused(),
            message: &self.message,
            agree: &self.agree,
            refuse: &self.refuse,
            refuse_button: self.refuse_button,
            policy_url: self.policy_url.as_deref(),
            policy_label: &self.policy_label,
            action: self.route(),
            cookie_name: &self.cookie_name,
        }
    }
}

/// The `cookie_consent` variable every view of a request gets.
#[derive(Debug, Serialize)]
pub(crate) struct ViewData<'a> {
    show: bool,
    enabled: bool,
    answer: &'static str,
    answered: bool,
    agreed: bool,
    refused: bool,
    message: &'a str,
    agree: &'a str,
    refuse: &'a str,
    refuse_button: bool,
    policy_url: Option<&'a str>,
    policy_label: &'a str,
    action: String,
    cookie_name: &'a str,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_valid() {
        assert_eq!(CookieConsentConfig::default().validate(), Ok(()));
        assert_eq!(CookieConsentConfig::default().route(), "/cookie-consent");
    }

    #[test]
    fn the_route_is_tidied() {
        let mut config = CookieConsentConfig::default();

        for (path, route) in [
            ("consent", "/consent"),
            ("/legal/cookies/", "/legal/cookies"),
            (" /c ", "/c"),
        ] {
            config.path = path.to_owned();
            assert_eq!(config.route(), route);
            assert_eq!(config.validate(), Ok(()));
        }
    }

    #[test]
    fn each_bad_setting_is_named() {
        let setting = |change: fn(&mut CookieConsentConfig)| {
            let mut config = CookieConsentConfig::default();
            change(&mut config);

            match config.validate() {
                Err(Error::InvalidSetting { setting, .. }) => setting,
                Ok(()) => panic!("expected an invalid setting"),
            }
        };

        assert_eq!(
            setting(|config| config.cookie_name = "my cookie".into()),
            "COOKIE_CONSENT_COOKIE_NAME"
        );
        assert_eq!(
            setting(|config| config.cookie_name = "a=b".into()),
            "COOKIE_CONSENT_COOKIE_NAME"
        );
        assert_eq!(
            setting(|config| config.cookie_name = "a;b".into()),
            "COOKIE_CONSENT_COOKIE_NAME"
        );
        assert_eq!(
            setting(|config| config.cookie_name = String::new()),
            "COOKIE_CONSENT_COOKIE_NAME"
        );
        assert_eq!(
            setting(|config| config.lifetime_days = 0),
            "COOKIE_CONSENT_LIFETIME"
        );
        assert_eq!(
            setting(|config| config.path = "/".into()),
            "COOKIE_CONSENT_PATH"
        );
        assert_eq!(
            setting(|config| config.path = "/{id}".into()),
            "COOKIE_CONSENT_PATH"
        );
        assert_eq!(
            setting(|config| config.path = "/a b".into()),
            "COOKIE_CONSENT_PATH"
        );
        assert_eq!(
            setting(|config| config.policy_url = Some("javascript:alert(1)".into())),
            "COOKIE_CONSENT_POLICY_URL"
        );
        assert_eq!(
            setting(|config| config.policy_url = Some("privacy".into())),
            "COOKIE_CONSENT_POLICY_URL"
        );
    }

    #[test]
    fn a_policy_page_may_be_a_path_or_a_web_address() {
        let mut config = CookieConsentConfig::default();

        for url in [
            "/privacy",
            "https://example.com/privacy",
            "HTTP://example.com/p",
        ] {
            config.policy_url = Some(url.to_owned());
            assert_eq!(config.validate(), Ok(()), "{url}");
        }
    }

    #[test]
    fn the_banner_shows_until_there_is_an_answer() {
        let mut config = CookieConsentConfig::default();

        assert!(config.view_data(Consent::Unanswered).show);
        assert!(!config.view_data(Consent::Agreed).show);
        assert!(!config.view_data(Consent::Refused).show);

        config.enabled = false;
        assert!(!config.view_data(Consent::Unanswered).show);
    }

    #[test]
    fn there_is_no_cookie_for_no_answer() {
        let config = CookieConsentConfig::default();

        assert!(config.cookie(Consent::Unanswered).is_none());
        assert!(config.cookie(Consent::Agreed).is_some());
        assert!(config.cookie(Consent::Refused).is_some());
    }
}
