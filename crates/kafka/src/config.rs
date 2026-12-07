//! The configuration, read from the environment.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use laravel::config::Env;

/// The header every published message carries its id in, unless you change it.
pub(crate) const MESSAGE_ID_KEY: &str = "laravel-kafka::message-id";

/// librdkafka options that only producers know. Consumers are given every other option.
const PRODUCER_ONLY: [&str; 20] = [
    "transactional.id",
    "transaction.timeout.ms",
    "enable.idempotence",
    "enable.gapless.guarantee",
    "queue.buffering.max.messages",
    "queue.buffering.max.kbytes",
    "queue.buffering.max.ms",
    "linger.ms",
    "message.send.max.retries",
    "retries",
    "retry.backoff.ms",
    "queue.buffering.backpressure.threshold",
    "compression.codec",
    "compression.type",
    "batch.num.messages",
    "batch.size",
    "delivery.report.only.error",
    "sticky.partitioning.linger.ms",
    "message.timeout.ms",
    "delivery.timeout.ms",
];

/// librdkafka options that only consumers know. Producers are given every other option.
const CONSUMER_ONLY: [&str; 23] = [
    "group.id",
    "group.instance.id",
    "partition.assignment.strategy",
    "session.timeout.ms",
    "heartbeat.interval.ms",
    "group.protocol.type",
    "coordinator.query.interval.ms",
    "max.poll.interval.ms",
    "enable.auto.commit",
    "auto.commit.interval.ms",
    "enable.auto.offset.store",
    "queued.min.messages",
    "queued.max.messages.kbytes",
    "fetch.wait.max.ms",
    "fetch.message.max.bytes",
    "max.partition.fetch.bytes",
    "fetch.max.bytes",
    "fetch.min.bytes",
    "fetch.error.backoff.ms",
    "isolation.level",
    "enable.partition.eof",
    "check.crcs",
    "auto.offset.reset",
];

/// Whether a librdkafka option means something to a producer.
pub(crate) fn applies_to_producers(option: &str) -> bool {
    !CONSUMER_ONLY.contains(&option)
}

/// Whether a librdkafka option means something to a consumer.
pub(crate) fn applies_to_consumers(option: &str) -> bool {
    !PRODUCER_ONLY.contains(&option)
}

/// How clients talk to the brokers: in plain text or over TLS, with or without SASL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SecurityProtocol {
    /// Plain text, without authentication. The default.
    #[default]
    Plaintext,
    /// TLS, without SASL.
    Ssl,
    /// SASL in plain text.
    SaslPlaintext,
    /// SASL over TLS.
    SaslSsl,
}

impl SecurityProtocol {
    /// The protocol as Kafka writes it: `PLAINTEXT`, `SSL`, `SASL_PLAINTEXT` or `SASL_SSL`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plaintext => "PLAINTEXT",
            Self::Ssl => "SSL",
            Self::SaslPlaintext => "SASL_PLAINTEXT",
            Self::SaslSsl => "SASL_SSL",
        }
    }

    /// Whether clients log in with SASL.
    #[must_use]
    pub const fn uses_sasl(self) -> bool {
        matches!(self, Self::SaslPlaintext | Self::SaslSsl)
    }

    /// Whether clients connect over TLS.
    #[must_use]
    pub const fn uses_tls(self) -> bool {
        matches!(self, Self::Ssl | Self::SaslSsl)
    }

    /// The same protocol with SASL: `SSL` becomes `SASL_SSL`, and plain text `SASL_PLAINTEXT`.
    pub(crate) const fn with_sasl(self) -> Self {
        if self.uses_tls() {
            Self::SaslSsl
        } else {
            Self::SaslPlaintext
        }
    }
}

impl fmt::Display for SecurityProtocol {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A security protocol that isn't one of Kafka's.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("use PLAINTEXT, SSL, SASL_PLAINTEXT or SASL_SSL")]
pub struct UnknownSecurityProtocol;

impl FromStr for SecurityProtocol {
    type Err = UnknownSecurityProtocol;

    fn from_str(protocol: &str) -> Result<Self, Self::Err> {
        match protocol.trim().to_ascii_uppercase().as_str() {
            "PLAINTEXT" => Ok(Self::Plaintext),
            "SSL" => Ok(Self::Ssl),
            "SASL_PLAINTEXT" => Ok(Self::SaslPlaintext),
            "SASL_SSL" => Ok(Self::SaslSsl),
            _ => Err(UnknownSecurityProtocol),
        }
    }
}

/// SASL credentials: a user name, a password, and the mechanism to log in with.
///
/// ```
/// use laravel_kafka::Sasl;
///
/// let sasl = Sasl::new("orders-service", "secret", "SCRAM-SHA-512");
/// # assert_eq!(sasl.mechanisms, "SCRAM-SHA-512");
/// ```
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Sasl {
    /// The user name.
    pub username: String,
    /// The password.
    pub password: String,
    /// The mechanism: `PLAIN`, `SCRAM-SHA-256`, `SCRAM-SHA-512`, `GSSAPI` or `OAUTHBEARER`.
    pub mechanisms: String,
}

impl Sasl {
    /// Credentials for the given mechanism.
    #[must_use]
    pub fn new(
        username: impl Into<String>,
        password: impl Into<String>,
        mechanisms: impl Into<String>,
    ) -> Self {
        Self {
            username: username.into(),
            password: password.into(),
            mechanisms: mechanisms.into(),
        }
    }
}

impl fmt::Debug for Sasl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Sasl")
            .field("username", &self.username)
            .field("password", &"[FILTERED]")
            .field("mechanisms", &self.mechanisms)
            .finish()
    }
}

/// The TLS settings used with the `SSL` and `SASL_SSL` protocols.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Tls {
    /// A file with the certificates of the authorities that sign the brokers' certificates.
    /// Left unset, the system's are trusted.
    pub ca_location: Option<String>,
    /// The client's certificate, for brokers that ask for one.
    pub certificate_location: Option<String>,
    /// The client certificate's private key.
    pub key_location: Option<String>,
    /// The private key's password, when it has one.
    pub key_password: Option<String>,
    /// Whether the broker's certificate must be for the host the client connects to.
    pub verify_hostname: bool,
}

impl Default for Tls {
    fn default() -> Self {
        Self {
            ca_location: None,
            certificate_location: None,
            key_location: None,
            key_password: None,
            verify_hostname: true,
        }
    }
}

impl fmt::Debug for Tls {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Tls")
            .field("ca_location", &self.ca_location)
            .field("certificate_location", &self.certificate_location)
            .field("key_location", &self.key_location)
            .field(
                "key_password",
                &self.key_password.as_ref().map(|_| "[FILTERED]"),
            )
            .field("verify_hostname", &self.verify_hostname)
            .finish()
    }
}

/// Where a consumer group starts reading a partition it has no committed offset for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OffsetReset {
    /// From the oldest message the broker still has.
    Earliest,
    /// From the next message published. The default.
    #[default]
    Latest,
    /// Nowhere: consuming fails.
    None,
}

impl OffsetReset {
    /// The value of librdkafka's `auto.offset.reset`.
    pub(crate) const fn as_option(self) -> &'static str {
        match self {
            Self::Earliest => "earliest",
            Self::Latest => "latest",
            Self::None => "error",
        }
    }
}

/// An offset reset that is none of `earliest`, `latest` and `none`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("use earliest, latest or none")]
pub struct UnknownOffsetReset;

impl FromStr for OffsetReset {
    type Err = UnknownOffsetReset;

    fn from_str(reset: &str) -> Result<Self, Self::Err> {
        match reset.trim().to_ascii_lowercase().as_str() {
            "earliest" | "smallest" | "beginning" => Ok(Self::Earliest),
            "latest" | "largest" | "end" => Ok(Self::Latest),
            "none" | "error" => Ok(Self::None),
            _ => Err(UnknownOffsetReset),
        }
    }
}

/// How producers compress the messages they send.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Compression {
    /// No compression.
    None,
    /// gzip.
    Gzip,
    /// Snappy. The default, as in the PHP package.
    #[default]
    Snappy,
    /// LZ4.
    Lz4,
    /// zstd. Needs the crate's `zstd` feature.
    Zstd,
}

impl Compression {
    /// The value of librdkafka's `compression.codec`.
    pub(crate) const fn as_option(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Gzip => "gzip",
            Self::Snappy => "snappy",
            Self::Lz4 => "lz4",
            Self::Zstd => "zstd",
        }
    }
}

/// A compression codec Kafka doesn't know.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("use none, gzip, snappy, lz4 or zstd")]
pub struct UnknownCompression;

impl FromStr for Compression {
    type Err = UnknownCompression;

    fn from_str(codec: &str) -> Result<Self, Self::Err> {
        match codec.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "gzip" => Ok(Self::Gzip),
            "snappy" => Ok(Self::Snappy),
            "lz4" => Ok(Self::Lz4),
            "zstd" => Ok(Self::Zstd),
            _ => Err(UnknownCompression),
        }
    }
}

/// How a consumer group shares the partitions of its topics among its consumers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RebalanceStrategy {
    /// Each consumer gets a range of each topic's partitions. Kafka's default.
    Range,
    /// The partitions of all topics are dealt out one by one.
    RoundRobin,
    /// Consumers keep the partitions they have when the group changes, and hand over only
    /// the ones that move.
    CooperativeSticky,
}

impl RebalanceStrategy {
    /// The value of librdkafka's `partition.assignment.strategy`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Range => "range",
            Self::RoundRobin => "roundrobin",
            Self::CooperativeSticky => "cooperative-sticky",
        }
    }
}

impl fmt::Display for RebalanceStrategy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A rebalance strategy librdkafka doesn't know.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("use range, roundrobin or cooperative-sticky")]
pub struct UnknownRebalanceStrategy;

impl FromStr for RebalanceStrategy {
    type Err = UnknownRebalanceStrategy;

    fn from_str(strategy: &str) -> Result<Self, Self::Err> {
        match strategy.trim().to_ascii_lowercase().as_str() {
            "range" => Ok(Self::Range),
            "roundrobin" | "round-robin" | "round_robin" => Ok(Self::RoundRobin),
            "cooperative-sticky" | "cooperative_sticky" => Ok(Self::CooperativeSticky),
            _ => Err(UnknownRebalanceStrategy),
        }
    }
}

/// Everything that decides how the application talks to Kafka.
///
/// [`KafkaServiceProvider`](crate::KafkaServiceProvider) reads it from the `KAFKA_*`
/// variables. Change it in your application's `with_config` callback:
///
/// ```
/// use laravel_kafka::{KafkaConfig, OffsetReset};
///
/// let mut config = KafkaConfig::default();
/// config.brokers = "kafka-1:9092,kafka-2:9092".to_owned();
/// config.offset_reset = OffsetReset::Earliest;
/// config.options.insert("client.id".to_owned(), "billing".to_owned());
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct KafkaConfig {
    /// The brokers to connect to, separated by commas.
    pub brokers: String,
    /// How clients talk to the brokers.
    pub security_protocol: SecurityProtocol,
    /// The SASL credentials, used with the `SASL_PLAINTEXT` and `SASL_SSL` protocols.
    pub sasl: Option<Sasl>,
    /// The TLS settings, used with the `SSL` and `SASL_SSL` protocols.
    pub tls: Tls,
    /// The consumer group of consumers that don't name one.
    pub consumer_group_id: String,
    /// How long a consumer waits for a message before it checks whether it should stop.
    pub consumer_timeout: Duration,
    /// Where a consumer group starts reading a partition it has no committed offset for.
    pub offset_reset: OffsetReset,
    /// Whether consumers commit the offset of each message they have handled. Without it,
    /// handlers commit for themselves.
    pub auto_commit: bool,
    /// How producers compress messages.
    pub compression: Compression,
    /// Whether librdkafka logs everything it does, for every client.
    pub debug: bool,
    /// How long a synchronous send waits for the broker each time it looks.
    pub flush_timeout: Duration,
    /// How many times a synchronous send looks before it gives up.
    pub flush_retries: u32,
    /// How long a synchronous send pauses between two looks.
    pub flush_retry_sleep: Duration,
    /// The cache store `kafka:restart-consumers` leaves its signal in. Left unset, it is the
    /// application's default store.
    pub cache_store: Option<String>,
    /// The header that carries each published message's id, or `None` to publish messages
    /// without one.
    pub message_id_key: Option<String>,
    /// More librdkafka options for every producer and consumer, such as `client.id`. Options
    /// that only producers or only consumers know are given only to those.
    pub options: BTreeMap<String, String>,
}

impl Default for KafkaConfig {
    fn default() -> Self {
        Self {
            brokers: "localhost:9092".to_owned(),
            security_protocol: SecurityProtocol::Plaintext,
            sasl: None,
            tls: Tls::default(),
            consumer_group_id: "group".to_owned(),
            consumer_timeout: Duration::from_millis(2000),
            offset_reset: OffsetReset::Latest,
            auto_commit: true,
            compression: Compression::Snappy,
            debug: false,
            flush_timeout: Duration::from_millis(1000),
            flush_retries: 10,
            flush_retry_sleep: Duration::from_millis(100),
            cache_store: None,
            message_id_key: Some(MESSAGE_ID_KEY.to_owned()),
            options: BTreeMap::new(),
        }
    }
}

impl KafkaConfig {
    /// Read the configuration from the `KAFKA_*` variables.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();

        let username = env.get::<String>("KAFKA_USERNAME");
        let sasl = username.map(|username| {
            let mechanisms = env
                .get::<String>("KAFKA_MECHANISMS")
                // The PHP package's default, `PLAINTEXT`, names no mechanism.
                .filter(|mechanism| !mechanism.eq_ignore_ascii_case("PLAINTEXT"))
                .unwrap_or_else(|| "PLAIN".to_owned());

            Sasl::new(
                username,
                env.get::<String>("KAFKA_PASSWORD").unwrap_or_default(),
                mechanisms,
            )
        });

        Self {
            brokers: env.get("KAFKA_BROKERS").unwrap_or(defaults.brokers),
            security_protocol: env
                .get("KAFKA_SECURITY_PROTOCOL")
                .unwrap_or(defaults.security_protocol),
            sasl,
            tls: Tls {
                ca_location: env.get("KAFKA_SSL_CA_LOCATION"),
                certificate_location: env.get("KAFKA_SSL_CERTIFICATE_LOCATION"),
                key_location: env.get("KAFKA_SSL_KEY_LOCATION"),
                key_password: env.get("KAFKA_SSL_KEY_PASSWORD"),
                verify_hostname: env
                    .get("KAFKA_SSL_VERIFY_HOSTNAME")
                    .unwrap_or(defaults.tls.verify_hostname),
            },
            consumer_group_id: env
                .get("KAFKA_CONSUMER_GROUP_ID")
                .unwrap_or(defaults.consumer_group_id),
            consumer_timeout: env
                .get::<u64>("KAFKA_CONSUMER_DEFAULT_TIMEOUT")
                .map_or(defaults.consumer_timeout, Duration::from_millis),
            offset_reset: env
                .get("KAFKA_OFFSET_RESET")
                .unwrap_or(defaults.offset_reset),
            auto_commit: env.get("KAFKA_AUTO_COMMIT").unwrap_or(defaults.auto_commit),
            compression: env
                .get("KAFKA_COMPRESSION_TYPE")
                .unwrap_or(defaults.compression),
            debug: env.get("KAFKA_DEBUG").unwrap_or(defaults.debug),
            flush_timeout: defaults.flush_timeout,
            flush_retries: defaults.flush_retries,
            flush_retry_sleep: defaults.flush_retry_sleep,
            cache_store: env
                .get("KAFKA_CACHE_STORE")
                // The PHP package's name for the same setting.
                .or_else(|| env.get("KAFKA_CACHE_DRIVER")),
            message_id_key: env
                .get("KAFKA_MESSAGE_ID_KEY")
                .or_else(|| env.get("MESSAGE_ID_KEY"))
                .or(defaults.message_id_key),
            options: BTreeMap::new(),
        }
    }

    /// The longest a synchronous send waits for the broker to confirm a message.
    pub(crate) fn send_timeout(&self, retries: Option<u32>, timeout: Option<Duration>) -> Duration {
        let retries = retries.unwrap_or(self.flush_retries).max(1);
        let timeout = timeout.unwrap_or(self.flush_timeout);

        timeout * retries + self.flush_retry_sleep * (retries - 1)
    }
}

/// What a single producer or consumer connects with: the brokers, and how it logs in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Connection {
    pub(crate) brokers: Option<String>,
    pub(crate) security_protocol: Option<SecurityProtocol>,
    pub(crate) sasl: Option<Sasl>,
    pub(crate) debug: Option<bool>,
}

impl Connection {
    /// Log in with these credentials. A protocol without SASL becomes its SASL counterpart.
    pub(crate) fn sasl(&mut self, sasl: Sasl, config: &KafkaConfig) {
        let protocol = self.security_protocol.unwrap_or(config.security_protocol);
        self.security_protocol = Some(protocol.with_sasl());
        self.sasl = Some(sasl);
    }

    /// The librdkafka options every client of this connection starts from.
    pub(crate) fn options(&self, config: &KafkaConfig) -> BTreeMap<String, String> {
        let mut options = BTreeMap::new();
        let mut set = |name: &str, value: &str| {
            options.insert(name.to_owned(), value.to_owned());
        };

        set(
            "bootstrap.servers",
            self.brokers.as_deref().unwrap_or(&config.brokers),
        );

        let protocol = self.security_protocol.unwrap_or(config.security_protocol);
        set("security.protocol", &protocol.as_str().to_ascii_lowercase());

        if protocol.uses_sasl()
            && let Some(sasl) = self.sasl.as_ref().or(config.sasl.as_ref())
        {
            set("sasl.mechanisms", &sasl.mechanisms);
            set("sasl.username", &sasl.username);
            set("sasl.password", &sasl.password);
        }

        if protocol.uses_tls() {
            let tls = &config.tls;
            let files = [
                ("ssl.ca.location", &tls.ca_location),
                ("ssl.certificate.location", &tls.certificate_location),
                ("ssl.key.location", &tls.key_location),
                ("ssl.key.password", &tls.key_password),
            ];
            for (name, value) in files {
                if let Some(value) = value {
                    set(name, value);
                }
            }
            if !tls.verify_hostname {
                set("ssl.endpoint.identification.algorithm", "none");
            }
        }

        if self.debug.unwrap_or(config.debug) {
            set("debug", "all");
        }

        options
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(variables: &[(&str, &str)]) -> Env {
        variables.iter().copied().collect()
    }

    #[test]
    fn the_defaults_are_the_php_packages() {
        let config = KafkaConfig::from_env(&env(&[]));

        assert_eq!(config.brokers, "localhost:9092");
        assert_eq!(config.security_protocol, SecurityProtocol::Plaintext);
        assert_eq!(config.sasl, None);
        assert_eq!(config.consumer_group_id, "group");
        assert_eq!(config.consumer_timeout, Duration::from_millis(2000));
        assert_eq!(config.offset_reset, OffsetReset::Latest);
        assert!(config.auto_commit);
        assert_eq!(config.compression, Compression::Snappy);
        assert!(!config.debug);
        assert_eq!(config.message_id_key.as_deref(), Some(MESSAGE_ID_KEY));
        assert_eq!(config.cache_store, None);
        assert!(config.tls.verify_hostname);
    }

    #[test]
    fn every_variable_is_read() {
        let config = KafkaConfig::from_env(&env(&[
            ("KAFKA_BROKERS", "kafka-1:9092,kafka-2:9092"),
            ("KAFKA_SECURITY_PROTOCOL", "sasl_ssl"),
            ("KAFKA_MECHANISMS", "SCRAM-SHA-512"),
            ("KAFKA_USERNAME", "billing"),
            ("KAFKA_PASSWORD", "secret"),
            ("KAFKA_SSL_CA_LOCATION", "/etc/kafka/ca.pem"),
            ("KAFKA_SSL_CERTIFICATE_LOCATION", "/etc/kafka/client.pem"),
            ("KAFKA_SSL_KEY_LOCATION", "/etc/kafka/client.key"),
            ("KAFKA_SSL_KEY_PASSWORD", "key-secret"),
            ("KAFKA_SSL_VERIFY_HOSTNAME", "false"),
            ("KAFKA_CONSUMER_GROUP_ID", "billing"),
            ("KAFKA_CONSUMER_DEFAULT_TIMEOUT", "500"),
            ("KAFKA_OFFSET_RESET", "earliest"),
            ("KAFKA_AUTO_COMMIT", "false"),
            ("KAFKA_COMPRESSION_TYPE", "lz4"),
            ("KAFKA_DEBUG", "true"),
            ("KAFKA_CACHE_DRIVER", "redis"),
            ("MESSAGE_ID_KEY", "x-message-id"),
        ]));

        assert_eq!(config.brokers, "kafka-1:9092,kafka-2:9092");
        assert_eq!(config.security_protocol, SecurityProtocol::SaslSsl);
        assert_eq!(
            config.sasl,
            Some(Sasl::new("billing", "secret", "SCRAM-SHA-512"))
        );
        assert_eq!(config.tls.ca_location.as_deref(), Some("/etc/kafka/ca.pem"));
        assert_eq!(
            config.tls.certificate_location.as_deref(),
            Some("/etc/kafka/client.pem")
        );
        assert_eq!(
            config.tls.key_location.as_deref(),
            Some("/etc/kafka/client.key")
        );
        assert_eq!(config.tls.key_password.as_deref(), Some("key-secret"));
        assert!(!config.tls.verify_hostname);
        assert_eq!(config.consumer_group_id, "billing");
        assert_eq!(config.consumer_timeout, Duration::from_millis(500));
        assert_eq!(config.offset_reset, OffsetReset::Earliest);
        assert!(!config.auto_commit);
        assert_eq!(config.compression, Compression::Lz4);
        assert!(config.debug);
        assert_eq!(config.cache_store.as_deref(), Some("redis"));
        assert_eq!(config.message_id_key.as_deref(), Some("x-message-id"));
    }

    #[test]
    fn the_rust_names_win_over_the_php_names() {
        let config = KafkaConfig::from_env(&env(&[
            ("KAFKA_CACHE_STORE", "database"),
            ("KAFKA_CACHE_DRIVER", "redis"),
            ("KAFKA_MESSAGE_ID_KEY", "x-id"),
            ("MESSAGE_ID_KEY", "x-message-id"),
        ]));

        assert_eq!(config.cache_store.as_deref(), Some("database"));
        assert_eq!(config.message_id_key.as_deref(), Some("x-id"));
    }

    #[test]
    fn the_php_packages_default_mechanism_means_plain() {
        let config = KafkaConfig::from_env(&env(&[
            ("KAFKA_USERNAME", "billing"),
            ("KAFKA_MECHANISMS", "PLAINTEXT"),
        ]));

        assert_eq!(
            config.sasl.map(|sasl| sasl.mechanisms).as_deref(),
            Some("PLAIN")
        );
    }

    #[test]
    fn a_wrong_value_is_refused() {
        let env = env(&[("KAFKA_SECURITY_PROTOCOL", "TLS")]);
        let config = KafkaConfig::from_env(&env);

        assert_eq!(config.security_protocol, SecurityProtocol::Plaintext);
        let error = env.validate().expect_err("the value is invalid");
        assert!(error.to_string().contains("KAFKA_SECURITY_PROTOCOL"));
    }

    #[test]
    fn values_are_read_in_any_letter_case() {
        assert_eq!(
            "sasl_plaintext".parse(),
            Ok(SecurityProtocol::SaslPlaintext)
        );
        assert_eq!("Earliest".parse(), Ok(OffsetReset::Earliest));
        assert_eq!(
            "none".parse::<OffsetReset>().map(OffsetReset::as_option),
            Ok("error")
        );
        assert_eq!("GZIP".parse(), Ok(Compression::Gzip));
        assert_eq!("roundrobin".parse(), Ok(RebalanceStrategy::RoundRobin));
        assert!("sticky".parse::<RebalanceStrategy>().is_err());
    }

    #[test]
    fn a_connection_logs_in_and_uses_tls_as_its_protocol_says() {
        let mut config = KafkaConfig {
            sasl: Some(Sasl::new("billing", "secret", "PLAIN")),
            ..KafkaConfig::default()
        };
        config.tls.ca_location = Some("/ca.pem".to_owned());
        config.tls.verify_hostname = false;

        let plain = Connection::default().options(&config);
        assert_eq!(plain["security.protocol"], "plaintext");
        assert!(!plain.contains_key("sasl.username"));
        assert!(!plain.contains_key("ssl.ca.location"));

        let mut connection = Connection::default();
        connection.sasl(Sasl::new("orders", "other", "SCRAM-SHA-256"), &config);
        let sasl = connection.options(&config);
        assert_eq!(sasl["security.protocol"], "sasl_plaintext");
        assert_eq!(sasl["sasl.username"], "orders");
        assert_eq!(sasl["sasl.mechanisms"], "SCRAM-SHA-256");
        assert!(!sasl.contains_key("ssl.ca.location"));

        config.security_protocol = SecurityProtocol::SaslSsl;
        let secure = Connection::default().options(&config);
        assert_eq!(secure["security.protocol"], "sasl_ssl");
        assert_eq!(secure["sasl.username"], "billing");
        assert_eq!(secure["ssl.ca.location"], "/ca.pem");
        assert_eq!(secure["ssl.endpoint.identification.algorithm"], "none");
    }

    #[test]
    fn options_are_given_to_the_clients_that_know_them() {
        assert!(applies_to_producers("linger.ms"));
        assert!(!applies_to_consumers("linger.ms"));
        assert!(applies_to_consumers("session.timeout.ms"));
        assert!(!applies_to_producers("session.timeout.ms"));
        assert!(applies_to_producers("client.id"));
        assert!(applies_to_consumers("client.id"));
    }

    #[test]
    fn a_send_waits_as_long_as_the_php_packages_flush() {
        let config = KafkaConfig::default();

        assert_eq!(
            config.send_timeout(None, None),
            Duration::from_millis(10_900)
        );
        assert_eq!(
            config.send_timeout(Some(1), Some(Duration::from_secs(5))),
            Duration::from_secs(5)
        );
    }

    #[test]
    fn secrets_are_not_printed() {
        let sasl = format!("{:?}", Sasl::new("billing", "secret", "PLAIN"));
        assert!(!sasl.contains("secret"));
    }
}
