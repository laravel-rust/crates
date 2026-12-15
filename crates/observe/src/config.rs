use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use laravel::config::Env;
use laravel::http::Request;

use crate::Error;
use crate::record::buffer::Settings;

type GateFuture = Pin<Box<dyn Future<Output = laravel::Result<bool>> + Send>>;

/// Decides who may open the dashboard. See [`ObserveConfig::allow`].
#[derive(Clone)]
pub(crate) struct Gate(Arc<dyn Fn(Request) -> GateFuture + Send + Sync>);

impl Gate {
    pub(crate) fn check(&self, request: Request) -> GateFuture {
        (self.0)(request)
    }
}

/// The package's settings.
///
/// They are read from the environment, and can be changed in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_observe::{ObserveConfig, ObserveServiceProvider};
///
/// let app = Application::configure()
///     .with_providers(|providers| {
///         providers.add(ObserveServiceProvider);
///     })
///     .with_config(|config, _env| {
///         let observe = config.section_mut::<ObserveConfig>();
///         observe.sample_rate = 0.25;
///         observe.ignore_paths.push("/healthz".to_owned());
///     });
/// # let _ = app;
/// ```
#[derive(Clone)]
#[non_exhaustive]
pub struct ObserveConfig {
    /// Whether anything is recorded and the dashboard is served. `OBSERVE_ENABLED`, on by default.
    pub enabled: bool,
    /// Where the dashboard is served. `OBSERVE_PATH`, `/observe` by default.
    pub path: String,
    /// The name this application's data is stored under, so that several applications can
    /// share one database. `OBSERVE_APPLICATION`, the application's name by default.
    pub application: String,
    /// The name of this process in the data. `OBSERVE_INSTANCE`, the host name and process
    /// identifier by default.
    pub instance: Option<String>,
    /// The version of the application that is running. `OBSERVE_RELEASE`.
    pub release: Option<String>,
    /// A secret that opens the dashboard outside the `local` environment. `OBSERVE_TOKEN`.
    pub token: Option<String>,
    /// The share of ordinary executions that are kept one by one, from 0 to 1. Failed and
    /// slow executions are always kept, and every execution is counted in the figures
    /// whatever this says. `OBSERVE_SAMPLE_RATE`, 1 by default.
    pub sample_rate: f64,
    /// Executions that take at least this many milliseconds are always kept.
    /// `OBSERVE_SLOW_MS`, 1000 by default.
    pub slow_after_ms: u64,
    /// A statement is slow when 95% of its runs don't finish within this many milliseconds.
    /// `OBSERVE_SLOW_QUERY_MS`, 100 by default.
    pub slow_query_ms: u64,
    /// A function is slow when 95% of its calls don't finish within this many milliseconds.
    /// `OBSERVE_SLOW_FUNCTION_MS`, 100 by default.
    pub slow_function_ms: u64,
    /// Code that keeps a thread for this many milliseconds in one stretch, without yielding
    /// to the runtime, is counted as blocking it. Zero switches the check off.
    /// `OBSERVE_BLOCKING_MS`, 50 by default.
    pub blocking_ms: u64,
    /// How often what was recorded is written to the database, in seconds.
    /// `OBSERVE_FLUSH_SECONDS`, 5 by default.
    pub flush_seconds: u64,
    /// How many days single executions and log lines are kept, one at least: `0` is read
    /// as `1`. `OBSERVE_KEEP_DAYS`, 7 by default.
    pub keep_days: u32,
    /// How many days the figures behind the charts are kept, one at least: `0` is read as
    /// `1`. `OBSERVE_HISTORY_DAYS`, 90 by default.
    pub history_days: u32,
    /// Whether log lines are recorded. `OBSERVE_LOGS`, on by default.
    pub record_logs: bool,
    /// Requests whose path starts with one of these are not recorded. `OBSERVE_IGNORE_PATHS`,
    /// separated by commas. The dashboard's own path is always ignored.
    pub ignore_paths: Vec<String>,
    /// Console commands that are not recorded. A trailing `*` matches every command that
    /// starts with the text before it. `OBSERVE_IGNORE_COMMANDS`, separated by commas.
    pub ignore_commands: Vec<String>,
    /// How many spans are kept per execution. The rest are counted but not listed.
    pub max_spans: usize,
    /// How many log lines are tied to one execution. The rest are stored on their own.
    pub max_logs: usize,
    gate: Option<Gate>,
}

impl fmt::Debug for ObserveConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ObserveConfig")
            .field("enabled", &self.enabled)
            .field("path", &self.path)
            .field("application", &self.application)
            .field("instance", &self.instance)
            .field("release", &self.release)
            .field("token", &self.token.as_ref().map(|_| "[set]"))
            .field("sample_rate", &self.sample_rate)
            .field("slow_after_ms", &self.slow_after_ms)
            .field("slow_query_ms", &self.slow_query_ms)
            .field("slow_function_ms", &self.slow_function_ms)
            .field("blocking_ms", &self.blocking_ms)
            .field("flush_seconds", &self.flush_seconds)
            .field("keep_days", &self.keep_days)
            .field("history_days", &self.history_days)
            .field("record_logs", &self.record_logs)
            .field("ignore_paths", &self.ignore_paths)
            .field("ignore_commands", &self.ignore_commands)
            .field("max_spans", &self.max_spans)
            .field("max_logs", &self.max_logs)
            .field("allow", &self.gate.as_ref().map(|_| "[set]"))
            .finish()
    }
}

impl Default for ObserveConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            path: "/observe".to_owned(),
            application: "Laravel".to_owned(),
            instance: None,
            release: None,
            token: None,
            sample_rate: 1.0,
            slow_after_ms: 1_000,
            slow_query_ms: 100,
            slow_function_ms: 100,
            blocking_ms: 50,
            flush_seconds: 5,
            keep_days: 7,
            history_days: 90,
            record_logs: true,
            ignore_paths: Vec::new(),
            ignore_commands: default_ignored_commands(),
            max_spans: 500,
            max_logs: 200,
            gate: None,
        }
    }
}

/// Commands that say nothing about how the application behaves: they set it up.
fn default_ignored_commands() -> Vec<String> {
    ["migrate*", "db:*", "observe:*", "make:*", "key:generate"]
        .map(str::to_owned)
        .to_vec()
}

fn list(text: Option<String>) -> Vec<String> {
    text.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

impl ObserveConfig {
    /// Read the settings from the environment. `application` is the application's name,
    /// used when `OBSERVE_APPLICATION` isn't set.
    #[must_use]
    pub fn from_env(env: &Env, application: &str) -> Self {
        let defaults = Self::default();
        let mut ignore_commands = defaults.ignore_commands;
        ignore_commands.extend(list(env.get::<String>("OBSERVE_IGNORE_COMMANDS")));

        Self {
            enabled: env.get("OBSERVE_ENABLED").unwrap_or(defaults.enabled),
            path: env.get("OBSERVE_PATH").unwrap_or(defaults.path),
            application: env
                .get("OBSERVE_APPLICATION")
                .unwrap_or_else(|| application.to_owned()),
            instance: env.get("OBSERVE_INSTANCE"),
            release: env.get("OBSERVE_RELEASE"),
            token: env.get("OBSERVE_TOKEN"),
            sample_rate: env
                .get("OBSERVE_SAMPLE_RATE")
                .unwrap_or(defaults.sample_rate),
            slow_after_ms: env.get("OBSERVE_SLOW_MS").unwrap_or(defaults.slow_after_ms),
            slow_query_ms: env
                .get("OBSERVE_SLOW_QUERY_MS")
                .unwrap_or(defaults.slow_query_ms),
            slow_function_ms: env
                .get("OBSERVE_SLOW_FUNCTION_MS")
                .unwrap_or(defaults.slow_function_ms),
            blocking_ms: env
                .get("OBSERVE_BLOCKING_MS")
                .unwrap_or(defaults.blocking_ms),
            flush_seconds: env
                .get("OBSERVE_FLUSH_SECONDS")
                .unwrap_or(defaults.flush_seconds),
            keep_days: env.get("OBSERVE_KEEP_DAYS").unwrap_or(defaults.keep_days),
            history_days: env
                .get("OBSERVE_HISTORY_DAYS")
                .unwrap_or(defaults.history_days),
            record_logs: env.get("OBSERVE_LOGS").unwrap_or(defaults.record_logs),
            ignore_paths: list(env.get::<String>("OBSERVE_IGNORE_PATHS")),
            ignore_commands,
            max_spans: defaults.max_spans,
            max_logs: defaults.max_logs,
            gate: None,
        }
    }

    /// Decide who may open the dashboard.
    ///
    /// Without this, the dashboard is open in the `local` environment and closed everywhere
    /// else, except to visitors who signed in with the access token (`OBSERVE_TOKEN`).
    /// With it, the rule is asked in every environment, `local` too: set it only outside
    /// `local` to keep the dashboard open to everyone on your own machine.
    /// The closure gets the request and answers whether it may see the dashboard:
    ///
    /// ```no_run
    /// use laravel::Application;
    /// use laravel_observe::{ObserveConfig, ObserveServiceProvider};
    ///
    /// let app = Application::configure()
    ///     .with_providers(|providers| {
    ///         providers.add(ObserveServiceProvider);
    ///     })
    ///     .with_config(|config, _env| {
    ///         config.section_mut::<ObserveConfig>().allow(|request| async move {
    ///             Ok(request.ip().is_loopback())
    ///         });
    ///     });
    /// # let _ = app;
    /// ```
    pub fn allow<G, Answer>(&mut self, gate: G) -> &mut Self
    where
        G: Fn(Request) -> Answer + Send + Sync + 'static,
        Answer: Future<Output = laravel::Result<bool>> + Send + 'static,
    {
        self.gate = Some(Gate(Arc::new(move |request| Box::pin(gate(request)))));
        self
    }

    pub(crate) fn gate(&self) -> Option<&Gate> {
        self.gate.as_ref()
    }

    /// How many days single executions and log lines are kept: a day at least, so a setting
    /// of `0` keeps them for one.
    pub(crate) fn kept_days(&self) -> u32 {
        self.keep_days.max(1)
    }

    /// How many days the figures are kept: a day at least.
    pub(crate) fn history_kept_days(&self) -> u32 {
        self.history_days.max(1)
    }

    /// The dashboard's path without a trailing slash.
    pub(crate) fn base(&self) -> &str {
        self.path.trim_end_matches('/')
    }

    /// Check the settings.
    ///
    /// # Errors
    ///
    /// Returns the first setting that can't be used.
    pub fn validate(&self) -> Result<(), Error> {
        let path = self.base();
        let plain = |character: char| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '/')
        };

        if !path.starts_with('/')
            || path.len() < 2
            || path.contains("//")
            || !path.chars().all(plain)
        {
            return Err(Error::InvalidPath(self.path.clone()));
        }

        if !(0.0..=1.0).contains(&self.sample_rate) {
            return Err(Error::InvalidSampleRate(self.sample_rate.to_string()));
        }

        if !(1..=300).contains(&self.flush_seconds) {
            return Err(Error::InvalidFlushInterval(self.flush_seconds));
        }

        if self.application.trim().is_empty() || self.application.chars().count() > 64 {
            return Err(Error::InvalidApplication(self.application.clone()));
        }

        if self.token.as_ref().is_some_and(|token| token.len() < 16) {
            return Err(Error::WeakToken);
        }

        Ok(())
    }

    /// What the recorder needs to know.
    pub(crate) fn settings(&self) -> Settings {
        let mut ignored_paths = vec![self.base().to_owned()];
        ignored_paths.extend(
            self.ignore_paths
                .iter()
                .map(|path| path.trim_end_matches('/').to_owned())
                .filter(|path| !path.is_empty()),
        );

        Settings {
            application: self.application.clone(),
            instance: self.instance.clone().unwrap_or_else(default_instance),
            release: self.release.clone(),
            sample_rate: self.sample_rate,
            slow: self.slow_after_ms.saturating_mul(1_000),
            blocking: self.blocking_ms.saturating_mul(1_000),
            max_spans: self.max_spans,
            max_logs: self.max_logs,
            record_logs: self.record_logs,
            ignored_paths,
            ignored_commands: self.ignore_commands.clone(),
        }
    }
}

/// The host's name and the process's identifier.
fn default_instance() -> String {
    let host = std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "host".to_owned());

    format!("{host}:{}", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_valid() {
        assert_eq!(ObserveConfig::default().validate(), Ok(()));
    }

    #[test]
    fn data_is_kept_for_a_day_at_least() {
        let mut config = ObserveConfig::default();
        assert_eq!((config.kept_days(), config.history_kept_days()), (7, 90));

        config.keep_days = 0;
        config.history_days = 0;
        assert_eq!(config.validate(), Ok(()));
        assert_eq!((config.kept_days(), config.history_kept_days()), (1, 1));
    }

    #[test]
    fn settings_that_cannot_work_are_named() {
        let with = |change: fn(&mut ObserveConfig)| {
            let mut config = ObserveConfig::default();
            change(&mut config);
            config.validate()
        };

        assert_eq!(
            with(|config| config.path = "observe".to_owned()),
            Err(Error::InvalidPath("observe".to_owned()))
        );
        assert_eq!(
            with(|config| config.path = "/".to_owned()),
            Err(Error::InvalidPath("/".to_owned()))
        );
        assert_eq!(
            with(|config| config.path = "/a b".to_owned()),
            Err(Error::InvalidPath("/a b".to_owned()))
        );
        assert_eq!(
            with(|config| config.path = "/admin/observe/".to_owned()),
            Ok(())
        );
        assert_eq!(
            with(|config| config.sample_rate = 1.5),
            Err(Error::InvalidSampleRate("1.5".to_owned()))
        );
        assert_eq!(
            with(|config| config.flush_seconds = 0),
            Err(Error::InvalidFlushInterval(0))
        );
        assert_eq!(
            with(|config| config.application = " ".to_owned()),
            Err(Error::InvalidApplication(" ".to_owned()))
        );
        assert_eq!(
            with(|config| config.token = Some("short".to_owned())),
            Err(Error::WeakToken)
        );
        assert_eq!(
            with(|config| config.token = Some("a-long-enough-token".to_owned())),
            Ok(())
        );
    }

    #[test]
    fn the_dashboard_never_records_itself() {
        let config = ObserveConfig {
            path: "/admin/observe/".to_owned(),
            ignore_paths: vec!["/healthz/".to_owned(), String::new()],
            ..ObserveConfig::default()
        };

        let settings = config.settings();
        assert_eq!(settings.ignored_paths, ["/admin/observe", "/healthz"]);
        assert_eq!(settings.slow, 1_000_000);
        assert!(settings.instance.contains(':'));
    }

    #[test]
    fn the_token_is_not_printed() {
        let config = ObserveConfig {
            token: Some("a-long-enough-token".to_owned()),
            ..ObserveConfig::default()
        };

        assert!(!format!("{config:?}").contains("a-long-enough-token"));
    }
}
