use laravel::config::Env;

use crate::Error;

/// The alphabet keys are drawn from when `SHORT_URL_ALPHABET` isn't set.
const DEFAULT_ALPHABET: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890";

/// How short URLs are made and served.
///
/// [`ShortUrlServiceProvider`](crate::ShortUrlServiceProvider) reads it from the environment.
/// Change it in your application's `with_config` callback:
///
/// ```
/// use laravel_short_url::ShortUrlConfig;
///
/// let mut config = ShortUrlConfig::default();
/// assert_eq!(config.short_url("https://example.com", "abc12"), "https://example.com/short/abc12");
///
/// config.prefix = "/s".to_owned();
/// config.default_url = Some("https://exm.pl".to_owned());
/// assert_eq!(config.short_url("https://example.com", "abc12"), "https://exm.pl/s/abc12");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortUrlConfig {
    /// What comes before the key in a short URL's path. Empty for nothing.
    pub prefix: String,

    /// Whether the package registers its own route, `GET {prefix}/{key}`.
    pub default_route: bool,

    /// The address short URLs are built on, when it isn't your application's own URL.
    pub default_url: Option<String>,

    /// Whether new short URLs pass a visit's query string on to the destination.
    pub forward_query_params: bool,

    /// Whether a destination that starts with `http://` is stored as `https://`.
    pub enforce_https: bool,

    /// What a destination may start with.
    pub allowed_url_schemes: Vec<String>,

    /// How many characters a generated key has.
    pub key_length: usize,

    /// The characters generated keys are made of.
    pub alphabet: String,

    /// What new short URLs record about their visits.
    pub tracking: Tracking,
}

/// What a short URL records about each visit.
///
/// Nothing but the time is recorded unless `enabled` is set. The other fields choose what is
/// recorded when it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tracking {
    /// Whether anything about the visitor is recorded.
    pub enabled: bool,
    /// The visitor's IP address.
    pub ip_address: bool,
    /// The visitor's operating system.
    pub operating_system: bool,
    /// The version of the operating system.
    pub operating_system_version: bool,
    /// The visitor's browser.
    pub browser: bool,
    /// The version of the browser.
    pub browser_version: bool,
    /// The page the visitor came from.
    pub referer_url: bool,
    /// The kind of device: desktop, mobile, tablet or robot.
    pub device_type: bool,
}

impl Default for Tracking {
    fn default() -> Self {
        Self {
            enabled: true,
            ip_address: true,
            operating_system: true,
            operating_system_version: true,
            browser: true,
            browser_version: true,
            referer_url: true,
            device_type: true,
        }
    }
}

impl Default for ShortUrlConfig {
    fn default() -> Self {
        Self {
            prefix: "/short".to_owned(),
            default_route: true,
            default_url: None,
            forward_query_params: false,
            enforce_https: true,
            allowed_url_schemes: vec!["http://".to_owned(), "https://".to_owned()],
            key_length: 5,
            alphabet: DEFAULT_ALPHABET.to_owned(),
            tracking: Tracking::default(),
        }
    }
}

impl ShortUrlConfig {
    /// Read the `SHORT_URL_*` variables. A variable that isn't set keeps its default.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();
        let text = |key: &str| env.get::<String>(key).map(|value| value.trim().to_owned());
        let flag = |key: &str, default: bool| env.get::<bool>(key).unwrap_or(default);

        Self {
            prefix: text("SHORT_URL_PREFIX").unwrap_or(defaults.prefix),
            default_route: flag("SHORT_URL_DEFAULT_ROUTE", true),
            default_url: text("SHORT_URL_DEFAULT_URL").filter(|url| !url.is_empty()),
            forward_query_params: flag("SHORT_URL_FORWARD_QUERY_PARAMS", false),
            enforce_https: flag("SHORT_URL_ENFORCE_HTTPS", true),
            allowed_url_schemes: defaults.allowed_url_schemes,
            key_length: env
                .get::<usize>("SHORT_URL_KEY_LENGTH")
                .unwrap_or(defaults.key_length),
            alphabet: text("SHORT_URL_ALPHABET")
                .filter(|alphabet| !alphabet.is_empty())
                .unwrap_or(defaults.alphabet),
            tracking: Tracking {
                enabled: flag("SHORT_URL_TRACK_VISITS", true),
                ip_address: flag("SHORT_URL_TRACK_IP_ADDRESS", true),
                operating_system: flag("SHORT_URL_TRACK_OPERATING_SYSTEM", true),
                operating_system_version: flag("SHORT_URL_TRACK_OPERATING_SYSTEM_VERSION", true),
                browser: flag("SHORT_URL_TRACK_BROWSER", true),
                browser_version: flag("SHORT_URL_TRACK_BROWSER_VERSION", true),
                referer_url: flag("SHORT_URL_TRACK_REFERER_URL", true),
                device_type: flag("SHORT_URL_TRACK_DEVICE_TYPE", true),
            },
        }
    }

    /// The prefix as it appears in a path: with a leading slash and without a trailing one, or
    /// empty when there is none.
    #[must_use]
    pub fn path_prefix(&self) -> String {
        let prefix = self.prefix.trim().trim_matches('/');

        if prefix.is_empty() {
            String::new()
        } else {
            format!("/{prefix}")
        }
    }

    /// The pattern of the route that serves short URLs, such as `/short/{key}`.
    #[must_use]
    pub fn route(&self) -> String {
        format!("{}/{{key}}", self.path_prefix())
    }

    /// The short URL for a key. It is built on [`default_url`](Self::default_url) when that is
    /// set, and on your application's URL otherwise.
    #[must_use]
    pub fn short_url(&self, app_url: &str, key: &str) -> String {
        let base = self.default_url.as_deref().unwrap_or(app_url);

        format!("{}{}/{key}", base.trim_end_matches('/'), self.path_prefix())
    }

    /// Check the settings.
    ///
    /// # Errors
    ///
    /// Returns an error that names the first setting the package can't work with.
    pub fn validate(&self) -> Result<(), Error> {
        let invalid = |setting, problem: &str| Error::InvalidSetting {
            setting,
            problem: problem.to_owned(),
        };

        let prefix = self.path_prefix();
        if !prefix
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "/-_.~".contains(character))
        {
            return Err(invalid(
                "SHORT_URL_PREFIX",
                "use letters, digits, `-`, `_`, `.`, `~` and `/`",
            ));
        }

        if let Some(url) = &self.default_url
            && !is_web_url(url)
        {
            return Err(invalid(
                "SHORT_URL_DEFAULT_URL",
                "it must be an `http` or `https` URL",
            ));
        }

        if !(3..=64).contains(&self.key_length) {
            return Err(invalid(
                "SHORT_URL_KEY_LENGTH",
                "it must be between 3 and 64",
            ));
        }

        let characters: Vec<char> = self.alphabet.chars().collect();
        let mut distinct = characters.clone();
        distinct.sort_unstable();
        distinct.dedup();

        if distinct.len() < 10 {
            return Err(invalid(
                "SHORT_URL_ALPHABET",
                "it needs at least 10 different characters",
            ));
        }
        if distinct.len() != characters.len() {
            return Err(invalid("SHORT_URL_ALPHABET", "a character is in it twice"));
        }
        if !characters
            .iter()
            .all(|character| character.is_ascii_alphanumeric() || "-_".contains(*character))
        {
            return Err(invalid(
                "SHORT_URL_ALPHABET",
                "use letters, digits, `-` and `_`",
            ));
        }

        if self.allowed_url_schemes.is_empty()
            || self
                .allowed_url_schemes
                .iter()
                .any(|scheme| !scheme.ends_with("://") || scheme.len() < 4)
        {
            return Err(invalid(
                "allowed_url_schemes",
                "each entry must be a scheme such as `https://`",
            ));
        }

        Ok(())
    }
}

fn is_web_url(url: &str) -> bool {
    ["https://", "http://"].iter().any(|scheme| {
        url.strip_prefix(scheme)
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prefix_is_tidied_for_paths() {
        let mut config = ShortUrlConfig::default();
        assert_eq!(config.path_prefix(), "/short");
        assert_eq!(config.route(), "/short/{key}");

        for (prefix, path, route) in [
            ("s", "/s", "/s/{key}"),
            ("/s/", "/s", "/s/{key}"),
            (" /go/to/ ", "/go/to", "/go/to/{key}"),
            ("", "", "/{key}"),
            ("/", "", "/{key}"),
        ] {
            config.prefix = prefix.to_owned();
            assert_eq!(config.path_prefix(), path);
            assert_eq!(config.route(), route);
        }
    }

    #[test]
    fn a_short_url_is_built_on_the_default_url_or_the_applications() {
        let mut config = ShortUrlConfig::default();
        assert_eq!(
            config.short_url("https://example.com/", "abc12"),
            "https://example.com/short/abc12"
        );

        config.default_url = Some("https://exm.pl/".to_owned());
        config.prefix = String::new();
        assert_eq!(
            config.short_url("https://example.com", "abc12"),
            "https://exm.pl/abc12"
        );
    }

    #[test]
    fn the_defaults_are_valid() {
        assert_eq!(ShortUrlConfig::default().validate(), Ok(()));
    }

    #[test]
    fn each_bad_setting_is_named() {
        let setting = |change: fn(&mut ShortUrlConfig)| {
            let mut config = ShortUrlConfig::default();
            change(&mut config);

            match config.validate() {
                Err(Error::InvalidSetting { setting, .. }) => setting,
                other => panic!("expected an invalid setting, got {other:?}"),
            }
        };

        assert_eq!(
            setting(|config| config.prefix = "/a b".into()),
            "SHORT_URL_PREFIX"
        );
        assert_eq!(
            setting(|config| config.prefix = "/{key}".into()),
            "SHORT_URL_PREFIX"
        );
        assert_eq!(
            setting(|config| config.default_url = Some("exm.pl".into())),
            "SHORT_URL_DEFAULT_URL"
        );
        assert_eq!(
            setting(|config| config.key_length = 2),
            "SHORT_URL_KEY_LENGTH"
        );
        assert_eq!(
            setting(|config| config.key_length = 65),
            "SHORT_URL_KEY_LENGTH"
        );
        assert_eq!(
            setting(|config| config.alphabet = "abc".into()),
            "SHORT_URL_ALPHABET"
        );
        assert_eq!(
            setting(|config| config.alphabet = "abcdefghijka".into()),
            "SHORT_URL_ALPHABET"
        );
        assert_eq!(
            setting(|config| config.alphabet = "abcdefghij/".into()),
            "SHORT_URL_ALPHABET"
        );
        assert_eq!(
            setting(|config| config.allowed_url_schemes = vec!["https".into()]),
            "allowed_url_schemes"
        );
        assert_eq!(
            setting(|config| config.allowed_url_schemes.clear()),
            "allowed_url_schemes"
        );
    }
}
