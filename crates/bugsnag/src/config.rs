//! The configuration, read from the environment.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use laravel::config::Env;

use crate::event::{Event, FeatureFlag};

/// Where events go.
pub(crate) const NOTIFY_ENDPOINT: &str = "https://notify.bugsnag.com";
/// Where session counts go.
pub(crate) const SESSION_ENDPOINT: &str = "https://sessions.bugsnag.com";
/// Where build notifications go.
pub(crate) const BUILD_ENDPOINT: &str = "https://build.bugsnag.com";

/// The same three for projects on `app.bugsnag.smartbear.com`, whose API keys start with
/// five zeros.
const HUB_NOTIFY_ENDPOINT: &str = "https://notify.bugsnag.smartbear.com";
const HUB_SESSION_ENDPOINT: &str = "https://sessions.bugsnag.smartbear.com";
const HUB_BUILD_ENDPOINT: &str = "https://build.bugsnag.smartbear.com";

/// The keys whose values are never sent, unless you say otherwise.
const REDACTED_KEYS: [&str; 5] = ["password", "cookie", "authorization", "secret", "token"];

/// A callback that every event passes through before it is sent.
pub(crate) type Callback = Arc<dyn Fn(&mut Event) -> bool + Send + Sync>;

/// From which log level a logged message is reported to Bugsnag as an event of its own.
/// Messages below it are kept as breadcrumbs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotifyLevel {
    /// Report `error` messages. The default.
    Error,
    /// Report `warn` and `error` messages.
    Warn,
    /// Report `info`, `warn` and `error` messages.
    Info,
}

impl NotifyLevel {
    /// The least severe `tracing` level that is reported.
    pub(crate) const fn level(self) -> tracing::Level {
        match self {
            Self::Error => tracing::Level::ERROR,
            Self::Warn => tracing::Level::WARN,
            Self::Info => tracing::Level::INFO,
        }
    }
}

/// `BUGSNAG_LOGGER_LEVEL` names something that isn't a level.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("use error, warn, info or off")]
pub struct UnknownLevel;

/// What `BUGSNAG_LOGGER_LEVEL` holds: a level, or `off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LoggerLevel(Option<NotifyLevel>);

impl FromStr for LoggerLevel {
    type Err = UnknownLevel;

    fn from_str(level: &str) -> Result<Self, Self::Err> {
        // The PHP package's levels are accepted too, so a copied `.env` keeps working.
        Ok(Self(match level.trim().to_lowercase().as_str() {
            "error" | "critical" | "alert" | "emergency" => Some(NotifyLevel::Error),
            "warn" | "warning" | "notice" => Some(NotifyLevel::Warn),
            "info" | "debug" => Some(NotifyLevel::Info),
            "off" | "none" | "false" => None,
            _ => return Err(UnknownLevel),
        }))
    }
}

/// Everything that decides what is reported to Bugsnag, and how.
///
/// [`BugsnagServiceProvider`](crate::BugsnagServiceProvider) reads it from the environment.
/// Change it in your application's `with_config` callback:
///
/// ```
/// use laravel_bugsnag::BugsnagConfig;
///
/// let mut config = BugsnagConfig::default();
/// config.notify_release_stages = Some(vec!["production".to_owned(), "staging".to_owned()]);
/// config.redacted_keys.push("iban".to_owned());
/// config.on_error(|event| {
///     event.add_metadata("build", "commit", "4f9c2e1");
///     true
/// });
/// ```
#[derive(Clone)]
#[non_exhaustive]
pub struct BugsnagConfig {
    /// The project's notifier API key. Without it, nothing is sent.
    pub api_key: Option<String>,
    /// What kind of work the process does, shown on every event. Left unset, it is `HTTP`,
    /// `Queue` or `Console`, whichever the error happened in.
    pub app_type: Option<String>,
    /// The application's version, which Bugsnag ties events and releases to.
    pub app_version: Option<String>,
    /// Where events are sent. Change it for Bugsnag On-premise.
    pub endpoint: String,
    /// Where session counts are sent.
    pub session_endpoint: String,
    /// Where build notifications are sent.
    pub build_endpoint: String,
    /// The machine's name on every event. Left unset, the operating system is asked.
    pub hostname: Option<String>,
    /// Files under this directory count as your application's own. Left unset, it is the
    /// application's base path.
    pub project_root: Option<PathBuf>,
    /// The directory taken off the front of file paths. Left unset, it is the project root.
    pub strip_path: Option<PathBuf>,
    /// The release stage on every event. Left unset, it is `APP_ENV`.
    pub release_stage: Option<String>,
    /// The release stages that report. Left unset, every stage reports.
    pub notify_release_stages: Option<Vec<String>>,
    /// Whether a few lines of code around each of your application's stack frames are sent,
    /// when the source files are on the machine.
    pub send_code: bool,
    /// Keys whose values are replaced with `[FILTERED]` in request headers, query strings,
    /// metadata and breadcrumbs. Plain text matches anywhere in a key, in any letter case, and
    /// text between slashes is a regular expression, as in `/^card_/i`.
    pub redacted_keys: Vec<String>,
    /// Error types that are never reported: full type names, or regular expressions between
    /// slashes.
    pub discard_classes: Vec<String>,
    /// Whether database queries are kept as breadcrumbs.
    pub query: bool,
    /// How many breadcrumbs an event carries at most, from 0 to 100.
    pub max_breadcrumbs: usize,
    /// From which level a logged message becomes an event of its own, or `None` to keep every
    /// logged message as a breadcrumb only.
    pub logger_notify_level: Option<NotifyLevel>,
    /// Whether every request is counted as a session, for stability scores.
    pub auto_capture_sessions: bool,
    /// Whether a user is added to events that have none: the `user.id` of the context when
    /// there is one, and the client's IP address otherwise.
    pub user: bool,
    /// Whether request details, the context's values, and the job or command are added to
    /// events as metadata.
    pub callbacks: bool,
    /// Feature flags added to every event.
    pub feature_flags: Vec<FeatureFlag>,
    /// How long one delivery to Bugsnag may take.
    pub timeout: Duration,
    /// How many times a delivery is tried before its events are dropped.
    pub tries: u32,
    /// How many events may wait to be sent. Events beyond that are dropped.
    pub queue_size: usize,
    pub(crate) on_error: Vec<Callback>,
}

impl Default for BugsnagConfig {
    fn default() -> Self {
        Self {
            api_key: None,
            app_type: None,
            app_version: None,
            endpoint: NOTIFY_ENDPOINT.to_owned(),
            session_endpoint: SESSION_ENDPOINT.to_owned(),
            build_endpoint: BUILD_ENDPOINT.to_owned(),
            hostname: None,
            project_root: None,
            strip_path: None,
            release_stage: None,
            notify_release_stages: None,
            send_code: true,
            redacted_keys: REDACTED_KEYS.iter().map(|key| (*key).to_owned()).collect(),
            discard_classes: Vec::new(),
            query: true,
            max_breadcrumbs: 50,
            logger_notify_level: Some(NotifyLevel::Error),
            auto_capture_sessions: false,
            user: true,
            callbacks: true,
            feature_flags: Vec::new(),
            timeout: Duration::from_secs(10),
            tries: 3,
            queue_size: 100,
            on_error: Vec::new(),
        }
    }
}

impl fmt::Debug for BugsnagConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BugsnagConfig")
            .field("api_key", &self.api_key.as_ref().map(|_| "[FILTERED]"))
            .field("app_type", &self.app_type)
            .field("app_version", &self.app_version)
            .field("endpoint", &self.endpoint)
            .field("session_endpoint", &self.session_endpoint)
            .field("build_endpoint", &self.build_endpoint)
            .field("hostname", &self.hostname)
            .field("project_root", &self.project_root)
            .field("strip_path", &self.strip_path)
            .field("release_stage", &self.release_stage)
            .field("notify_release_stages", &self.notify_release_stages)
            .field("send_code", &self.send_code)
            .field("redacted_keys", &self.redacted_keys)
            .field("discard_classes", &self.discard_classes)
            .field("query", &self.query)
            .field("max_breadcrumbs", &self.max_breadcrumbs)
            .field("logger_notify_level", &self.logger_notify_level)
            .field("auto_capture_sessions", &self.auto_capture_sessions)
            .field("user", &self.user)
            .field("callbacks", &self.callbacks)
            .field("feature_flags", &self.feature_flags)
            .field("timeout", &self.timeout)
            .field("tries", &self.tries)
            .field("queue_size", &self.queue_size)
            .field("on_error", &self.on_error.len())
            .finish()
    }
}

impl BugsnagConfig {
    /// Read the configuration from the `BUGSNAG_*` variables. Anything that isn't set keeps
    /// its default.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();
        let api_key = env.get::<String>("BUGSNAG_API_KEY");

        // Projects on app.bugsnag.smartbear.com have keys that start with five zeros, and
        // their own addresses.
        let hub = api_key
            .as_deref()
            .is_some_and(|key| key.starts_with("00000"));
        let endpoints = if hub {
            (
                HUB_NOTIFY_ENDPOINT,
                HUB_SESSION_ENDPOINT,
                HUB_BUILD_ENDPOINT,
            )
        } else {
            (NOTIFY_ENDPOINT, SESSION_ENDPOINT, BUILD_ENDPOINT)
        };

        let mut redacted_keys = list(env, "BUGSNAG_REDACTED_KEYS");
        // The PHP package's older name for the same list.
        redacted_keys.extend(list(env, "BUGSNAG_FILTERS"));

        Self {
            api_key,
            app_type: env.get("BUGSNAG_APP_TYPE"),
            app_version: env.get("BUGSNAG_APP_VERSION"),
            endpoint: env
                .get("BUGSNAG_ENDPOINT")
                .unwrap_or_else(|| endpoints.0.to_owned()),
            session_endpoint: env
                .get("BUGSNAG_SESSION_ENDPOINT")
                .unwrap_or_else(|| endpoints.1.to_owned()),
            build_endpoint: env
                .get("BUGSNAG_BUILD_ENDPOINT")
                .unwrap_or_else(|| endpoints.2.to_owned()),
            hostname: env.get("BUGSNAG_HOSTNAME"),
            project_root: env.get::<String>("BUGSNAG_PROJECT_ROOT").map(PathBuf::from),
            strip_path: env.get::<String>("BUGSNAG_STRIP_PATH").map(PathBuf::from),
            release_stage: env.get("BUGSNAG_RELEASE_STAGE"),
            notify_release_stages: Some(list(env, "BUGSNAG_NOTIFY_RELEASE_STAGES"))
                .filter(|stages| !stages.is_empty()),
            send_code: env.get("BUGSNAG_SEND_CODE").unwrap_or(defaults.send_code),
            redacted_keys: if redacted_keys.is_empty() {
                defaults.redacted_keys
            } else {
                redacted_keys
            },
            discard_classes: list(env, "BUGSNAG_DISCARD_CLASSES"),
            query: env.get("BUGSNAG_QUERY").unwrap_or(defaults.query),
            max_breadcrumbs: env
                .get::<usize>("BUGSNAG_MAX_BREADCRUMBS")
                .map_or(defaults.max_breadcrumbs, |max| max.min(100)),
            logger_notify_level: env
                .get::<LoggerLevel>("BUGSNAG_LOGGER_LEVEL")
                .map_or(defaults.logger_notify_level, |LoggerLevel(level)| level),
            auto_capture_sessions: env
                .get("BUGSNAG_CAPTURE_SESSIONS")
                .unwrap_or(defaults.auto_capture_sessions),
            user: env.get("BUGSNAG_USER").unwrap_or(defaults.user),
            callbacks: env.get("BUGSNAG_CALLBACKS").unwrap_or(defaults.callbacks),
            feature_flags: Vec::new(),
            timeout: env
                .get::<u64>("BUGSNAG_TIMEOUT")
                .filter(|seconds| *seconds > 0)
                .map_or(defaults.timeout, Duration::from_secs),
            tries: env
                .get::<u32>("BUGSNAG_TRIES")
                .map_or(defaults.tries, |tries| tries.clamp(1, 10)),
            queue_size: env
                .get::<usize>("BUGSNAG_QUEUE_SIZE")
                .filter(|size| *size > 0)
                .unwrap_or(defaults.queue_size),
            on_error: Vec::new(),
        }
    }

    /// Add a callback that every event passes through before it is sent, after the callbacks
    /// added before it. It may change the event, and it discards the event by returning
    /// `false`.
    ///
    /// ```
    /// use laravel_bugsnag::{BugsnagConfig, Severity};
    ///
    /// let mut config = BugsnagConfig::default();
    /// config.on_error(|event| {
    ///     if event.error_class().ends_with("::RateLimited") {
    ///         return false;
    ///     }
    ///     if event.context.as_deref() == Some("reports:nightly") {
    ///         event.set_severity(Severity::Info);
    ///     }
    ///     true
    /// });
    /// ```
    pub fn on_error(
        &mut self,
        callback: impl Fn(&mut Event) -> bool + Send + Sync + 'static,
    ) -> &mut Self {
        self.on_error.push(Arc::new(callback));
        self
    }
}

/// A comma-separated variable as a list, without empty entries.
fn list(env: &Env, key: &str) -> Vec<String> {
    env.get::<String>(key)
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> Env {
        let mut env = Env::default();
        env.set(
            vars.iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        );
        env
    }

    #[test]
    fn nothing_set_gives_the_defaults() {
        let config = BugsnagConfig::from_env(&env(&[]));

        assert_eq!(config.api_key, None);
        assert_eq!(config.endpoint, "https://notify.bugsnag.com");
        assert_eq!(config.session_endpoint, "https://sessions.bugsnag.com");
        assert_eq!(config.build_endpoint, "https://build.bugsnag.com");
        assert_eq!(config.notify_release_stages, None);
        assert!(config.send_code);
        assert_eq!(
            config.redacted_keys,
            ["password", "cookie", "authorization", "secret", "token"]
        );
        assert!(config.discard_classes.is_empty());
        assert!(config.query);
        assert_eq!(config.max_breadcrumbs, 50);
        assert_eq!(config.logger_notify_level, Some(NotifyLevel::Error));
        assert!(!config.auto_capture_sessions);
        assert!(config.user);
        assert!(config.callbacks);
        assert_eq!(config.timeout, Duration::from_secs(10));
        assert_eq!(config.tries, 3);
        assert_eq!(config.queue_size, 100);
    }

    #[test]
    fn every_variable_is_read() {
        let config = BugsnagConfig::from_env(&env(&[
            ("BUGSNAG_API_KEY", "0123456789abcdef0123456789abcdef"),
            ("BUGSNAG_APP_TYPE", "worker"),
            ("BUGSNAG_APP_VERSION", "1.4.0"),
            ("BUGSNAG_ENDPOINT", "https://bugsnag.internal/notify"),
            (
                "BUGSNAG_SESSION_ENDPOINT",
                "https://bugsnag.internal/sessions",
            ),
            ("BUGSNAG_BUILD_ENDPOINT", "https://bugsnag.internal/build"),
            ("BUGSNAG_HOSTNAME", "web-1"),
            ("BUGSNAG_PROJECT_ROOT", "/srv/app"),
            ("BUGSNAG_STRIP_PATH", "/srv"),
            ("BUGSNAG_RELEASE_STAGE", "canary"),
            (
                "BUGSNAG_NOTIFY_RELEASE_STAGES",
                "production, staging,canary",
            ),
            ("BUGSNAG_SEND_CODE", "false"),
            ("BUGSNAG_REDACTED_KEYS", "password,/^card_/i"),
            ("BUGSNAG_FILTERS", "iban"),
            ("BUGSNAG_DISCARD_CLASSES", "app::RateLimited, /Timeout$/"),
            ("BUGSNAG_QUERY", "false"),
            ("BUGSNAG_MAX_BREADCRUMBS", "250"),
            ("BUGSNAG_LOGGER_LEVEL", "warn"),
            ("BUGSNAG_CAPTURE_SESSIONS", "true"),
            ("BUGSNAG_USER", "false"),
            ("BUGSNAG_CALLBACKS", "false"),
            ("BUGSNAG_TIMEOUT", "4"),
            ("BUGSNAG_TRIES", "5"),
            ("BUGSNAG_QUEUE_SIZE", "20"),
        ]));

        assert_eq!(
            config.api_key.as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert_eq!(config.app_type.as_deref(), Some("worker"));
        assert_eq!(config.app_version.as_deref(), Some("1.4.0"));
        assert_eq!(config.endpoint, "https://bugsnag.internal/notify");
        assert_eq!(config.session_endpoint, "https://bugsnag.internal/sessions");
        assert_eq!(config.build_endpoint, "https://bugsnag.internal/build");
        assert_eq!(config.hostname.as_deref(), Some("web-1"));
        assert_eq!(config.project_root, Some(PathBuf::from("/srv/app")));
        assert_eq!(config.strip_path, Some(PathBuf::from("/srv")));
        assert_eq!(config.release_stage.as_deref(), Some("canary"));
        assert_eq!(
            config.notify_release_stages,
            Some(vec![
                "production".to_owned(),
                "staging".to_owned(),
                "canary".to_owned()
            ])
        );
        assert!(!config.send_code);
        assert_eq!(config.redacted_keys, ["password", "/^card_/i", "iban"]);
        assert_eq!(config.discard_classes, ["app::RateLimited", "/Timeout$/"]);
        assert!(!config.query);
        assert_eq!(config.max_breadcrumbs, 100);
        assert_eq!(config.logger_notify_level, Some(NotifyLevel::Warn));
        assert!(config.auto_capture_sessions);
        assert!(!config.user);
        assert!(!config.callbacks);
        assert_eq!(config.timeout, Duration::from_secs(4));
        assert_eq!(config.tries, 5);
        assert_eq!(config.queue_size, 20);
    }

    #[test]
    fn a_hub_key_uses_the_hub_addresses() {
        let config = BugsnagConfig::from_env(&env(&[(
            "BUGSNAG_API_KEY",
            "00000abcdef0123456789abcdef01234",
        )]));

        assert_eq!(config.endpoint, "https://notify.bugsnag.smartbear.com");
        assert_eq!(
            config.session_endpoint,
            "https://sessions.bugsnag.smartbear.com"
        );
        assert_eq!(config.build_endpoint, "https://build.bugsnag.smartbear.com");
    }

    #[test]
    fn the_logger_level_may_be_switched_off_or_written_as_in_php() {
        let level = |value: &str| {
            BugsnagConfig::from_env(&env(&[("BUGSNAG_LOGGER_LEVEL", value)])).logger_notify_level
        };

        assert_eq!(level("off"), None);
        assert_eq!(level("info"), Some(NotifyLevel::Info));
        assert_eq!(level("notice"), Some(NotifyLevel::Warn));
        assert_eq!(level("critical"), Some(NotifyLevel::Error));
        // Something that isn't a level keeps the default.
        assert_eq!(level("loud"), Some(NotifyLevel::Error));
    }

    #[test]
    fn the_api_key_stays_out_of_debug_output() {
        let config = BugsnagConfig {
            api_key: Some("0123456789abcdef0123456789abcdef".to_owned()),
            ..BugsnagConfig::default()
        };

        let debug = format!("{config:?}");
        assert!(!debug.contains("0123456789abcdef"));
        assert!(debug.contains("[FILTERED]"));
    }

    #[test]
    fn callbacks_are_kept_in_the_order_they_were_added() {
        let mut config = BugsnagConfig::default();
        config.on_error(|_| true).on_error(|_| false);

        assert_eq!(config.on_error.len(), 2);
    }
}
