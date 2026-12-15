//! The crate's settings: the connections, and where the log goes.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use laravel::config::Env;

/// The name of the connection the `ELASTICSEARCH_*` variables describe.
pub const DEFAULT_CONNECTION: &str = "default";

/// The crate's settings.
///
/// [`ElasticsearchServiceProvider`](crate::ElasticsearchServiceProvider) reads them from the
/// `ELASTICSEARCH_*` variables. Change them, and add connections, in your application's
/// `with_config`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_elasticsearch::{ConnectionConfig, ElasticsearchConfig, ElasticsearchServiceProvider};
///
/// let app = Application::configure()
///     .with_providers(|providers| {
///         providers.add(ElasticsearchServiceProvider::new());
///     })
///     .with_config(|config, env| {
///         let elasticsearch = config.section_mut::<ElasticsearchConfig>();
///
///         elasticsearch.connections.insert(
///             "analytics".to_owned(),
///             ConnectionConfig::new(["https://analytics-1:9200", "https://analytics-2:9200"])
///                 .api_key(env.get::<String>("ANALYTICS_API_KEY").unwrap_or_default()),
///         );
///     });
/// # let _ = app;
/// ```
#[derive(Clone, Debug)]
pub struct ElasticsearchConfig {
    /// The connection that is used when none is named. `ELASTICSEARCH_CONNECTION`.
    pub default: String,
    /// The connections, by name.
    pub connections: BTreeMap<String, ConnectionConfig>,
    /// Whether, where and how the application's log is written to Elasticsearch.
    pub logs: LogsConfig,
}

impl Default for ElasticsearchConfig {
    fn default() -> Self {
        Self {
            default: DEFAULT_CONNECTION.to_owned(),
            connections: BTreeMap::from([(
                DEFAULT_CONNECTION.to_owned(),
                ConnectionConfig::default(),
            )]),
            logs: LogsConfig::default(),
        }
    }
}

impl ElasticsearchConfig {
    /// The settings the `ELASTICSEARCH_*` variables describe, for an application with this
    /// name in this environment.
    #[must_use]
    pub fn from_env(env: &Env, application: &str, environment: &str) -> Self {
        Self {
            default: env
                .get("ELASTICSEARCH_CONNECTION")
                .unwrap_or_else(|| DEFAULT_CONNECTION.to_owned()),
            connections: BTreeMap::from([(
                DEFAULT_CONNECTION.to_owned(),
                ConnectionConfig::from_env(env),
            )]),
            logs: LogsConfig::from_env(env, application, environment),
        }
    }
}

/// How the application proves who it is to a cluster.
#[derive(Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Credentials {
    /// Nothing is sent: a cluster without security.
    #[default]
    None,
    /// A user and a password.
    Basic {
        /// The user.
        username: String,
        /// The password.
        password: String,
    },
    /// An API key, in the encoded form Kibana and the create API key call hand out.
    ApiKey(String),
    /// A bearer token: a service account token, or a token from the token service.
    Bearer(String),
}

// The secrets stay out of logs and panics.
impl fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => formatter.write_str("None"),
            Self::Basic { username, .. } => formatter
                .debug_struct("Basic")
                .field("username", username)
                .finish_non_exhaustive(),
            Self::ApiKey(_) => formatter.write_str("ApiKey(..)"),
            Self::Bearer(_) => formatter.write_str("Bearer(..)"),
        }
    }
}

/// Whose certificates a connection trusts when a node is reached over HTTPS.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Verification {
    /// The authorities the system trusts.
    #[default]
    System,
    /// Those, and the authorities in this PEM file: the `http_ca.crt` Elasticsearch writes
    /// when it sets up its own security.
    CaFile(PathBuf),
    /// Any certificate, for any host. For a cluster on your own machine only: the
    /// connection is encrypted and nothing says to whom.
    None,
}

/// One connection: the nodes of a cluster, and how to talk to them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionConfig {
    /// The nodes, as `scheme://host:port`, with a path in front of Elasticsearch's own when
    /// the cluster is behind a proxy. A request goes to the next node each time, and to
    /// another one when a node doesn't answer.
    pub hosts: Vec<String>,
    /// Who the application is.
    pub credentials: Credentials,
    /// Whose certificates are trusted.
    pub verification: Verification,
    /// How long a request may take.
    pub timeout: Duration,
    /// How many more times a request is tried when a node doesn't answer or is overloaded
    /// (502, 503, 504). `None` is once more for every other node of the connection.
    pub retries: Option<u32>,
    /// Headers every request carries, such as `X-Opaque-Id`.
    pub headers: BTreeMap<String, String>,
}

impl Default for ConnectionConfig {
    fn default() -> Self {
        Self {
            hosts: vec!["http://localhost:9200".to_owned()],
            credentials: Credentials::None,
            verification: Verification::System,
            timeout: Duration::from_secs(30),
            retries: None,
            headers: BTreeMap::new(),
        }
    }
}

impl ConnectionConfig {
    /// A connection to these nodes. An address without a scheme is taken as `http://`, and
    /// one without a port as port 9200.
    pub fn new<S: Into<String>>(hosts: impl IntoIterator<Item = S>) -> Self {
        Self {
            hosts: hosts
                .into_iter()
                .map(|host| normalize(&host.into(), None, None))
                .collect(),
            ..Self::default()
        }
    }

    /// Sign in with a user and a password.
    #[must_use]
    pub fn basic_auth(mut self, username: impl Into<String>, password: impl Into<String>) -> Self {
        self.credentials = Credentials::Basic {
            username: username.into(),
            password: password.into(),
        };
        self
    }

    /// Sign in with an API key in its encoded form.
    #[must_use]
    pub fn api_key(mut self, encoded: impl Into<String>) -> Self {
        self.credentials = Credentials::ApiKey(encoded.into());
        self
    }

    /// Sign in with an API key given as its id and its secret.
    #[must_use]
    pub fn api_key_pair(mut self, id: &str, key: &str) -> Self {
        self.credentials = Credentials::ApiKey(STANDARD.encode(format!("{id}:{key}")));
        self
    }

    /// Sign in with a bearer token.
    #[must_use]
    pub fn bearer(mut self, token: impl Into<String>) -> Self {
        self.credentials = Credentials::Bearer(token.into());
        self
    }

    /// Trust the certificate authorities in this PEM file as well as the system's.
    #[must_use]
    pub fn ca_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.verification = Verification::CaFile(path.into());
        self
    }

    /// Accept any certificate. For a cluster on your own machine only.
    #[must_use]
    pub fn without_verification(mut self) -> Self {
        self.verification = Verification::None;
        self
    }

    /// How long a request may take.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// How many more times a request is tried when a node doesn't answer or is overloaded.
    #[must_use]
    pub fn retries(mut self, retries: u32) -> Self {
        self.retries = Some(retries);
        self
    }

    /// A header every request carries.
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// The connection the `ELASTICSEARCH_*` variables describe.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();
        let scheme = env.get::<String>("ELASTICSEARCH_SCHEME");
        let port = env.get::<u16>("ELASTICSEARCH_PORT");

        let hosts = if let Some(cloud) = env
            .get::<String>("ELASTICSEARCH_CLOUD_ID")
            .and_then(|id| cloud_host(&id))
        {
            vec![cloud]
        } else {
            let listed = env
                .get::<String>("ELASTICSEARCH_HOSTS")
                .or_else(|| env.get::<String>("ELASTICSEARCH_HOST"))
                .unwrap_or_default();
            let hosts: Vec<String> = listed
                .split(',')
                .map(str::trim)
                .filter(|host| !host.is_empty())
                .map(|host| normalize(host, scheme.as_deref(), port))
                .collect();

            if hosts.is_empty() {
                vec![normalize("localhost", scheme.as_deref(), port)]
            } else {
                hosts
            }
        };

        let key = env.get::<String>("ELASTICSEARCH_API_KEY");
        let credentials = match (key, env.get::<String>("ELASTICSEARCH_API_ID")) {
            (Some(key), Some(id)) => Credentials::ApiKey(STANDARD.encode(format!("{id}:{key}"))),
            (Some(key), None) => Credentials::ApiKey(key),
            (None, _) => match env.get::<String>("ELASTICSEARCH_USER") {
                Some(username) => Credentials::Basic {
                    username,
                    password: env
                        .get::<String>("ELASTICSEARCH_PASS")
                        .or_else(|| env.get::<String>("ELASTICSEARCH_PASSWORD"))
                        .unwrap_or_default(),
                },
                None => env
                    .get::<String>("ELASTICSEARCH_TOKEN")
                    .map_or(Credentials::None, Credentials::Bearer),
            },
        };

        // `true`, `false`, or the path of a file of certificate authorities.
        let verification = match env.get::<String>("ELASTICSEARCH_SSL_VERIFICATION") {
            None => Verification::System,
            Some(value) => match value.trim().to_ascii_lowercase().as_str() {
                "" | "true" | "1" | "yes" | "on" => Verification::System,
                "false" | "0" | "no" | "off" => Verification::None,
                _ => Verification::CaFile(PathBuf::from(value.trim())),
            },
        };

        Self {
            hosts,
            credentials,
            verification,
            timeout: env
                .get::<u64>("ELASTICSEARCH_TIMEOUT")
                .map_or(defaults.timeout, Duration::from_secs),
            retries: env.get("ELASTICSEARCH_RETRIES"),
            headers: BTreeMap::new(),
        }
    }
}

/// `host`, `host:port` or a whole address, as `scheme://host:port` with no slash at the end.
fn normalize(host: &str, scheme: Option<&str>, port: Option<u16>) -> String {
    let host = host.trim().trim_end_matches('/');

    if host.contains("://") {
        return host.to_owned();
    }

    let scheme = scheme.unwrap_or("http");
    // An IPv6 address in brackets has colons of its own.
    let after_brackets = host.rsplit(']').next().unwrap_or(host);
    let has_port = after_brackets.contains(':')
        || host.split_once('/').is_some_and(|(authority, _)| {
            authority
                .rsplit(']')
                .next()
                .unwrap_or(authority)
                .contains(':')
        });

    if has_port {
        format!("{scheme}://{host}")
    } else if let Some((authority, path)) = host.split_once('/') {
        format!("{scheme}://{authority}:{}/{path}", port.unwrap_or(9200))
    } else {
        format!("{scheme}://{host}:{}", port.unwrap_or(9200))
    }
}

/// The address of an Elastic Cloud deployment, from its Cloud ID: a name, a colon, and the
/// base64 of `host$elasticsearch-id$kibana-id`.
fn cloud_host(id: &str) -> Option<String> {
    let encoded = id.rsplit_once(':').map_or(id, |(_, encoded)| encoded);
    let decoded = String::from_utf8(STANDARD.decode(encoded.trim()).ok()?).ok()?;
    let mut parts = decoded.split('$');
    let host = parts.next().filter(|host| !host.is_empty())?;
    let elasticsearch = parts.next().filter(|id| !id.is_empty())?;

    // The host may name its port: `region.cloud.es.io:9243`.
    Some(match host.rsplit_once(':') {
        Some((host, port)) => format!("https://{elasticsearch}.{host}:{port}"),
        None => format!("https://{elasticsearch}.{host}"),
    })
}

/// Whether, where and how the application's log is written to Elasticsearch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogsConfig {
    /// Whether the log is written to Elasticsearch at all. `ELASTICSEARCH_LOGS`.
    pub enabled: bool,
    /// The connection the log goes to. `ELASTICSEARCH_LOGS_CONNECTION`.
    pub connection: Option<String>,
    /// The data stream, or the index, the lines are written to. `ELASTICSEARCH_LOGS_INDEX`.
    pub index: String,
    /// What is written, as `LOG_LEVEL` says it: a level such as `warn`, or a filter such as
    /// `info,my_app=debug`. `None` is whatever the application's own `LOG_LEVEL` is.
    /// `ELASTICSEARCH_LOGS_LEVEL`.
    pub level: Option<String>,
    /// How many lines are sent in one request at most. `ELASTICSEARCH_LOGS_BATCH`.
    pub batch: usize,
    /// How many lines wait at most while the cluster is slow or away. When it is full the
    /// newest lines are left out, and counted. `ELASTICSEARCH_LOGS_BUFFER`.
    pub buffer: usize,
    /// How often the lines that wait are sent. `ELASTICSEARCH_LOGS_FLUSH_SECONDS`.
    pub flush: Duration,
    /// The name of the application in every line: `service.name`.
    pub service: String,
    /// The environment in every line: `service.environment`.
    pub environment: String,
    /// The version of the application in every line: `service.version`.
    /// `ELASTICSEARCH_LOGS_SERVICE_VERSION`.
    pub version: Option<String>,
}

impl Default for LogsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            connection: None,
            index: "logs-laravel-default".to_owned(),
            level: None,
            batch: 500,
            buffer: 10_000,
            flush: Duration::from_secs(2),
            service: "Laravel".to_owned(),
            environment: "production".to_owned(),
            version: None,
        }
    }
}

impl LogsConfig {
    /// The settings the `ELASTICSEARCH_LOGS_*` variables describe.
    #[must_use]
    pub fn from_env(env: &Env, application: &str, environment: &str) -> Self {
        let defaults = Self::default();

        Self {
            enabled: env.get("ELASTICSEARCH_LOGS").unwrap_or(false),
            connection: env.get("ELASTICSEARCH_LOGS_CONNECTION"),
            index: env
                .get("ELASTICSEARCH_LOGS_INDEX")
                .unwrap_or_else(|| format!("logs-laravel-{}", namespace(environment))),
            level: env
                .get::<String>("ELASTICSEARCH_LOGS_LEVEL")
                .filter(|level| !level.trim().is_empty()),
            batch: env
                .get::<usize>("ELASTICSEARCH_LOGS_BATCH")
                .map_or(defaults.batch, |batch| batch.clamp(1, 5_000)),
            buffer: env
                .get::<usize>("ELASTICSEARCH_LOGS_BUFFER")
                .map_or(defaults.buffer, |buffer| buffer.max(100)),
            flush: env
                .get::<u64>("ELASTICSEARCH_LOGS_FLUSH_SECONDS")
                .map_or(defaults.flush, |seconds| {
                    Duration::from_secs(seconds.max(1))
                }),
            service: application.to_owned(),
            environment: environment.to_owned(),
            version: env
                .get("ELASTICSEARCH_LOGS_SERVICE_VERSION")
                .or_else(|| env.get("APP_VERSION")),
        }
    }
}

/// The last part of a data stream's name: lowercase, and without the characters a data
/// stream's namespace can't have.
fn namespace(environment: &str) -> String {
    let cleaned: String = environment
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();

    if cleaned.is_empty() {
        "default".to_owned()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_gets_the_scheme_and_the_port_it_leaves_out() {
        assert_eq!(normalize("localhost", None, None), "http://localhost:9200");
        assert_eq!(
            normalize("search.internal", Some("https"), Some(9243)),
            "https://search.internal:9243"
        );
        assert_eq!(
            normalize("search.internal:9201", Some("https"), Some(9243)),
            "https://search.internal:9201"
        );
        assert_eq!(
            normalize("https://search.internal:9200/", None, None),
            "https://search.internal:9200"
        );
        assert_eq!(
            normalize("https://search.internal/es", None, Some(1)),
            "https://search.internal/es"
        );
        assert_eq!(
            normalize("proxy.internal/es", None, None),
            "http://proxy.internal:9200/es"
        );
        assert_eq!(normalize("[::1]", None, None), "http://[::1]:9200");
        assert_eq!(normalize("[::1]:9201", None, None), "http://[::1]:9201");
    }

    #[test]
    fn a_cloud_id_names_the_deployment_s_address() {
        // "us-east-1.aws.found.io$abc123$def456"
        let id = format!(
            "my-deployment:{}",
            STANDARD.encode("us-east-1.aws.found.io$abc123$def456")
        );
        assert_eq!(
            cloud_host(&id).as_deref(),
            Some("https://abc123.us-east-1.aws.found.io")
        );

        let with_port = STANDARD.encode("eu-west-1.aws.found.io:9243$abc$def");
        assert_eq!(
            cloud_host(&with_port).as_deref(),
            Some("https://abc.eu-west-1.aws.found.io:9243")
        );

        assert_eq!(cloud_host("not base64 at all"), None);
        assert_eq!(cloud_host(&STANDARD.encode("only-a-host")), None);
    }

    #[test]
    fn the_secrets_of_a_connection_stay_out_of_its_debug_output() {
        let config =
            ConnectionConfig::new(["https://es:9200"]).basic_auth("elastic", "s3cret-pass");
        let shown = format!("{config:?}");
        assert!(shown.contains("elastic"), "{shown}");
        assert!(!shown.contains("s3cret-pass"), "{shown}");

        let shown = format!(
            "{:?}",
            ConnectionConfig::default().api_key("a2V5LXNlY3JldA==")
        );
        assert!(!shown.contains("a2V5"), "{shown}");
        let shown = format!("{:?}", ConnectionConfig::default().bearer("tok-en"));
        assert!(!shown.contains("tok-en"), "{shown}");
    }

    #[test]
    fn an_api_key_given_as_id_and_secret_is_encoded() {
        let config = ConnectionConfig::default()
            .api_key_pair("VuaCfGcBCdbkQm-e5aOx", "ui2lp2axTNmsyakw9tvNnw");
        assert_eq!(
            config.credentials,
            Credentials::ApiKey(
                "VnVhQ2ZHY0JDZGJrUW0tZTVhT3g6dWkybHAyYXhUTm1zeWFrdzl0dk5udw==".to_owned()
            )
        );
    }

    #[test]
    fn a_data_stream_s_namespace_is_made_from_the_environment() {
        assert_eq!(namespace("production"), "production");
        assert_eq!(namespace("Staging EU"), "staging_eu");
        assert_eq!(namespace("qa-2"), "qa_2");
        assert_eq!(namespace(""), "default");
    }
}
