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

/// What an application does with Observe. `OBSERVE_MODE`.
///
/// One application on its own records what it does and serves the dashboard that shows it.
/// A system of many services splits the two: every process of every service records into
/// a database they share, and one application serves a dashboard that shows them all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Mode {
    /// Record, and serve the dashboard. `standalone`, the default.
    #[default]
    Standalone,
    /// Record only: the dashboard is not served. `record`.
    Record,
    /// Serve the dashboard only: nothing this application does is recorded. `dashboard`.
    Dashboard,
}

impl Mode {
    /// The mode as it is written in the environment.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standalone => "standalone",
            Self::Record => "record",
            Self::Dashboard => "dashboard",
        }
    }

    fn read(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "standalone" => Some(Self::Standalone),
            "record" => Some(Self::Record),
            "dashboard" => Some(Self::Dashboard),
            _ => None,
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Whether a trace goes from one service to the next. `OBSERVE_PROPAGATE`.
///
/// A request this application makes to another service can take its trace along, and a
/// request that arrives with a trace can continue it. Together they put the work of several
/// services on one trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Propagate {
    /// Send the trace along, and continue the one a request arrives with. `true`, the
    /// default.
    #[default]
    Both,
    /// Send the trace along, and start a new one for every request that arrives: for an
    /// application that strangers can call. `outgoing`.
    Outgoing,
    /// Neither. `false`.
    Off,
}

impl Propagate {
    /// The setting as it is written in the environment.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Both => "true",
            Self::Outgoing => "outgoing",
            Self::Off => "false",
        }
    }

    fn read(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "on" | "yes" => Some(Self::Both),
            "outgoing" => Some(Self::Outgoing),
            "false" | "0" | "off" | "no" => Some(Self::Off),
            _ => None,
        }
    }

    /// Whether the trace goes along with the requests this application makes.
    #[must_use]
    pub fn sends(self) -> bool {
        self != Self::Off
    }

    /// Whether a request that arrives with a trace continues it.
    #[must_use]
    pub fn continues(self) -> bool {
        self == Self::Both
    }
}

impl fmt::Display for Propagate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The name of the database connection Observe makes for `OBSERVE_DATABASE_URL`.
pub(crate) const OWN_CONNECTION: &str = "observe";

/// Where Kubernetes tells a container which namespace it runs in.
const NAMESPACE_FILE: &str = "/var/run/secrets/kubernetes.io/serviceaccount/namespace";

/// Where a process runs, among the machines of a system.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) cluster: Option<String>,
    pub(crate) namespace: Option<String>,
    pub(crate) pod: Option<String>,
    pub(crate) container: Option<String>,
    pub(crate) node: Option<String>,
}

/// What a process can tell about where it runs without being told: what OpenTelemetry's
/// `OTEL_RESOURCE_ATTRIBUTES` says, and inside Kubernetes the pod's name, which is the host
/// name, and the namespace, which Kubernetes writes to a file.
fn surroundings(
    variable: impl Fn(&str) -> Option<String>,
    namespace_file: impl FnOnce() -> Option<String>,
) -> Place {
    let attributes = variable("OTEL_RESOURCE_ATTRIBUTES").unwrap_or_default();
    let attribute = |name: &str| {
        attributes
            .split(',')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| key.trim() == name)
            .map(|(_, value)| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let in_kubernetes = variable("KUBERNETES_SERVICE_HOST").is_some();

    Place {
        cluster: attribute("k8s.cluster.name"),
        namespace: attribute("k8s.namespace.name").or_else(|| {
            in_kubernetes
                .then(namespace_file)
                .flatten()
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty())
        }),
        pod: attribute("k8s.pod.name")
            .or_else(|| in_kubernetes.then(|| variable("HOSTNAME")).flatten()),
        container: attribute("k8s.container.name"),
        node: attribute("k8s.node.name"),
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
    /// Whether this application records, serves the dashboard, or does both. `OBSERVE_MODE`,
    /// `standalone` by default.
    pub mode: Mode,
    /// A database of Observe's own, as a URL. Observe opens a connection named `observe` to
    /// it and keeps its tables there instead of in the application's database.
    /// `OBSERVE_DATABASE_URL`.
    pub database_url: Option<String>,
    /// The name of a database connection the application has defined, to keep Observe's
    /// tables on instead of the default connection. `OBSERVE_DB_CONNECTION`.
    pub connection: Option<String>,
    /// The services whose data the dashboard shows, by the names they record under. A
    /// trailing `*` matches every name that starts with the text before it, and `*` alone
    /// matches all. `OBSERVE_SERVICES`, separated by commas. When nothing is named, an
    /// application that records shows its own data, and a dashboard shows every service.
    pub services: Vec<String>,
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
    /// The cluster this process runs in. `OBSERVE_CLUSTER`, or `k8s.cluster.name` of
    /// `OTEL_RESOURCE_ATTRIBUTES`.
    pub cluster: Option<String>,
    /// The namespace this process runs in. `OBSERVE_NAMESPACE`, or `k8s.namespace.name` of
    /// `OTEL_RESOURCE_ATTRIBUTES`, or inside Kubernetes the namespace of the pod.
    pub namespace: Option<String>,
    /// The pod this process runs in. `OBSERVE_POD`, or `k8s.pod.name` of
    /// `OTEL_RESOURCE_ATTRIBUTES`, or inside Kubernetes the host name.
    pub pod: Option<String>,
    /// The container this process runs in. `OBSERVE_CONTAINER`, or `k8s.container.name` of
    /// `OTEL_RESOURCE_ATTRIBUTES`.
    pub container: Option<String>,
    /// The machine this process runs on. `OBSERVE_NODE`, or `k8s.node.name` of
    /// `OTEL_RESOURCE_ATTRIBUTES`.
    pub node: Option<String>,
    /// Whether a trace goes along with the HTTP requests this application makes, and
    /// whether a request that arrives with a trace continues it. `OBSERVE_PROPAGATE`: `true`
    /// by default, `outgoing` to only send, `false` for neither.
    pub propagate: Propagate,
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
    /// What `OBSERVE_MODE` said when it was none of the modes.
    unknown_mode: Option<String>,
    /// What `OBSERVE_PROPAGATE` said when it was none of its values.
    unknown_propagate: Option<String>,
}

impl fmt::Debug for ObserveConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ObserveConfig")
            .field("enabled", &self.enabled)
            .field("mode", &self.mode)
            .field("database_url", &self.database_url.as_ref().map(|_| "[set]"))
            .field("connection", &self.connection)
            .field("services", &self.services)
            .field("path", &self.path)
            .field("application", &self.application)
            .field("instance", &self.instance)
            .field("release", &self.release)
            .field("cluster", &self.cluster)
            .field("namespace", &self.namespace)
            .field("pod", &self.pod)
            .field("container", &self.container)
            .field("node", &self.node)
            .field("propagate", &self.propagate)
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
            mode: Mode::Standalone,
            database_url: None,
            connection: None,
            services: Vec::new(),
            path: "/observe".to_owned(),
            application: "Laravel".to_owned(),
            instance: None,
            release: None,
            cluster: None,
            namespace: None,
            pod: None,
            container: None,
            node: None,
            propagate: Propagate::Both,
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
            unknown_mode: None,
            unknown_propagate: None,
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

        let mode = env.get::<String>("OBSERVE_MODE");
        let read = mode.as_deref().map(Mode::read);
        let propagate = env.get::<String>("OBSERVE_PROPAGATE");
        let propagated = propagate.as_deref().map(Propagate::read);
        let around = surroundings(
            |name| env.get::<String>(name),
            || std::fs::read_to_string(NAMESPACE_FILE).ok(),
        );

        Self {
            enabled: env.get("OBSERVE_ENABLED").unwrap_or(defaults.enabled),
            mode: read.flatten().unwrap_or(defaults.mode),
            database_url: env.get("OBSERVE_DATABASE_URL"),
            connection: env.get("OBSERVE_DB_CONNECTION"),
            services: list(env.get::<String>("OBSERVE_SERVICES")),
            path: env.get("OBSERVE_PATH").unwrap_or(defaults.path),
            application: env
                .get("OBSERVE_APPLICATION")
                .unwrap_or_else(|| application.to_owned()),
            instance: env.get("OBSERVE_INSTANCE"),
            release: env.get("OBSERVE_RELEASE"),
            cluster: env.get("OBSERVE_CLUSTER").or(around.cluster),
            namespace: env.get("OBSERVE_NAMESPACE").or(around.namespace),
            pod: env.get("OBSERVE_POD").or(around.pod),
            container: env.get("OBSERVE_CONTAINER").or(around.container),
            node: env.get("OBSERVE_NODE").or(around.node),
            propagate: propagated.flatten().unwrap_or(defaults.propagate),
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
            unknown_mode: match read {
                Some(None) => mode,
                _ => None,
            },
            unknown_propagate: match propagated {
                Some(None) => propagate,
                _ => None,
            },
        }
    }

    /// Whether this application records what it does.
    #[must_use]
    pub fn records(&self) -> bool {
        self.enabled && self.mode != Mode::Dashboard
    }

    /// Whether this application serves the dashboard.
    #[must_use]
    pub fn serves(&self) -> bool {
        self.enabled && self.mode != Mode::Record
    }

    /// The database connection the data is kept on, when it is not the application's
    /// default: `observe` for `OBSERVE_DATABASE_URL`, or the one named by
    /// `OBSERVE_DB_CONNECTION`.
    #[must_use]
    pub fn store(&self) -> Option<&str> {
        if self.database_url.is_some() {
            Some(OWN_CONNECTION)
        } else {
            self.connection.as_deref().filter(|name| !name.is_empty())
        }
    }

    /// Whether the dashboard shows the data of a service.
    #[must_use]
    pub fn shows(&self, service: &str) -> bool {
        if self.services.is_empty() {
            return self.mode == Mode::Dashboard || service == self.application;
        }

        self.services
            .iter()
            .any(|pattern| match pattern.strip_suffix('*') {
                Some(start) => service.starts_with(start),
                None => pattern == service,
            })
    }

    /// Whether the dashboard may show more than this application's own data.
    #[must_use]
    pub fn shows_others(&self) -> bool {
        self.mode == Mode::Dashboard
            || self
                .services
                .iter()
                .any(|pattern| pattern != &self.application)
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

        if let Some(mode) = &self.unknown_mode {
            return Err(Error::InvalidMode(mode.clone()));
        }

        if let Some(propagate) = &self.unknown_propagate {
            return Err(Error::InvalidPropagate(propagate.clone()));
        }

        if self.database_url.is_some()
            && self
                .connection
                .as_ref()
                .is_some_and(|name| !name.is_empty())
        {
            return Err(Error::TwoStores);
        }

        if self
            .database_url
            .as_ref()
            .is_some_and(|url| url.trim().is_empty())
        {
            return Err(Error::InvalidDatabaseUrl);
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
            place: Place {
                cluster: self.cluster.clone(),
                namespace: self.namespace.clone(),
                pod: self.pod.clone(),
                container: self.container.clone(),
                node: self.node.clone(),
            },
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

/// The name of the machine, or of the container, the process runs on.
pub(crate) fn host_name() -> Option<String> {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

/// The host's name and the process's identifier.
fn default_instance() -> String {
    let host = host_name().unwrap_or_else(|| "host".to_owned());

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
    fn a_process_learns_where_it_runs_from_its_surroundings() {
        let nowhere = surroundings(|_| None, || None);
        assert_eq!(nowhere, Place::default());

        // Inside Kubernetes the host name is the pod's, and the namespace is in a file.
        let kubernetes = |name: &str| match name {
            "KUBERNETES_SERVICE_HOST" => Some("10.96.0.1".to_owned()),
            "HOSTNAME" => Some("checkout-7d9f8b6c5-x2x4q".to_owned()),
            _ => None,
        };
        assert_eq!(
            surroundings(kubernetes, || Some("shop\n".to_owned())),
            Place {
                namespace: Some("shop".to_owned()),
                pod: Some("checkout-7d9f8b6c5-x2x4q".to_owned()),
                ..Place::default()
            }
        );

        // Outside Kubernetes a host name is no pod, and the file is not looked for.
        assert_eq!(
            surroundings(
                |name| (name == "HOSTNAME").then(|| "laptop".to_owned()),
                || unreachable!("the file is only read inside Kubernetes"),
            ),
            Place::default()
        );

        // What OpenTelemetry was told is read first.
        let told = |name: &str| {
            match name {
            "OTEL_RESOURCE_ATTRIBUTES" => Some(
                "service.namespace=shop, k8s.cluster.name=eu-1,k8s.namespace.name=payments,k8s.pod.name=billing-0,k8s.container.name=app,k8s.node.name=node-3,empty="
                    .to_owned(),
            ),
            "KUBERNETES_SERVICE_HOST" => Some("10.96.0.1".to_owned()),
            "HOSTNAME" => Some("ignored".to_owned()),
            _ => None,
        }
        };
        assert_eq!(
            surroundings(told, || Some("ignored".to_owned())),
            Place {
                cluster: Some("eu-1".to_owned()),
                namespace: Some("payments".to_owned()),
                pod: Some("billing-0".to_owned()),
                container: Some("app".to_owned()),
                node: Some("node-3".to_owned()),
            }
        );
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
