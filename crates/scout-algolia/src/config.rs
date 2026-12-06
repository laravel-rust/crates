use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use laravel::config::Env;
use laravel::search::{Index, Searchable};
use laravel::time::ExactDuration;

use crate::{Error, IndexSettings};

/// Which Algolia application the engine uses, with which keys, and how it talks to it.
///
/// [`AlgoliaServiceProvider`](crate::AlgoliaServiceProvider) reads it from the environment.
/// Change it in your application's `with_config` callback, which is also where each model's
/// [`IndexSettings`] go:
///
/// ```
/// use laravel_scout_algolia::{AlgoliaConfig, Replicas};
///
/// let mut config = AlgoliaConfig::default();
/// config.app_id = Some("LATENCY".into());
/// config.replicas = Replicas::Virtual;
///
/// assert_eq!(config.write_hosts()[0], "https://LATENCY.algolia.net");
/// assert_eq!(config.read_hosts()[0], "https://LATENCY-dsn.algolia.net");
/// ```
#[derive(Clone)]
pub struct AlgoliaConfig {
    /// The application ID, from `ALGOLIA_APP_ID`.
    pub app_id: Option<String>,

    /// The admin API key, from `ALGOLIA_SECRET`. The engine writes records and settings with it,
    /// and searches with it when there's no search key.
    pub admin_key: Option<String>,

    /// A search-only API key, from `ALGOLIA_SEARCH_KEY`. Searches use it, and
    /// [`search_key`](crate::search_key) makes secured keys for browsers from it.
    pub search_key: Option<String>,

    /// The hosts to send requests to, in order, from `ALGOLIA_HOSTS`. Empty means Algolia's own:
    /// the application's host, then its three fallback hosts in a random order.
    pub hosts: Vec<String>,

    /// How long to wait for a search or another read, from `ALGOLIA_READ_TIMEOUT` in seconds.
    pub read_timeout: ExactDuration,

    /// How long to wait for a write, from `ALGOLIA_WRITE_TIMEOUT` in seconds.
    pub write_timeout: ExactDuration,

    /// How many records go in one batch request, from `ALGOLIA_BATCH_SIZE`.
    pub batch_size: usize,

    /// Whether the replicas that sort a model's results are standard or virtual, from
    /// `ALGOLIA_REPLICAS`.
    pub replicas: Replicas,

    pub(crate) indexes: Vec<Registered>,
}

/// A model's settings, which [`AlgoliaConfig::index`] registered.
#[derive(Clone)]
pub(crate) struct Registered {
    /// The model's type name, which identifies the registration.
    pub(crate) model_type: &'static str,
    /// The model's struct name, such as `Post`.
    pub(crate) model: &'static str,
    /// The model's index, named with the prefix of the application that asks.
    pub(crate) index: fn() -> Index,
    pub(crate) settings: IndexSettings,
}

/// How the replicas that sort a model's results are made.
///
/// Algolia sorts by an attribute through a replica index, which `search:index` creates for each
/// field marked `#[search(sortable)]`, once in each direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Replicas {
    /// Copies of the index with the records sorted by the field, ahead of relevance. Every
    /// result is in order, and each replica's records count toward your plan.
    #[default]
    Standard,
    /// Virtual replicas, which share the index's records and sort the relevant results by the
    /// field. They add no records, but rank relevance ahead of the order, and need a plan that
    /// has them.
    Virtual,
}

impl Replicas {
    /// The variable's value for this kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Virtual => "virtual",
        }
    }
}

impl FromStr for Replicas {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "standard" => Ok(Self::Standard),
            "virtual" => Ok(Self::Virtual),
            _ => Err("use `standard` or `virtual`".to_owned()),
        }
    }
}

impl fmt::Display for Replicas {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Default for AlgoliaConfig {
    fn default() -> Self {
        Self {
            app_id: None,
            admin_key: None,
            search_key: None,
            hosts: Vec::new(),
            read_timeout: Duration::from_secs(Self::DEFAULT_READ_TIMEOUT_SECONDS).into(),
            write_timeout: Duration::from_secs(Self::DEFAULT_WRITE_TIMEOUT_SECONDS).into(),
            batch_size: Self::DEFAULT_BATCH_SIZE,
            replicas: Replicas::default(),
            indexes: Vec::new(),
        }
    }
}

impl AlgoliaConfig {
    /// The read timeout, in seconds, when `ALGOLIA_READ_TIMEOUT` isn't set.
    pub const DEFAULT_READ_TIMEOUT_SECONDS: u64 = 5;

    /// The write timeout, in seconds, when `ALGOLIA_WRITE_TIMEOUT` isn't set.
    pub const DEFAULT_WRITE_TIMEOUT_SECONDS: u64 = 30;

    /// The batch size when `ALGOLIA_BATCH_SIZE` isn't set, which is what Algolia's own clients
    /// send.
    pub const DEFAULT_BATCH_SIZE: usize = 1000;

    /// Read `ALGOLIA_APP_ID`, `ALGOLIA_SECRET`, `ALGOLIA_SEARCH_KEY`, `ALGOLIA_HOSTS`,
    /// `ALGOLIA_READ_TIMEOUT`, `ALGOLIA_WRITE_TIMEOUT`, `ALGOLIA_BATCH_SIZE` and
    /// `ALGOLIA_REPLICAS`.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let text = |key: &str| {
            env.get::<String>(key)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let seconds = |key: &str, default: u64| -> ExactDuration {
            Duration::from_secs(env.get::<u64>(key).unwrap_or(default)).into()
        };
        let hosts = text("ALGOLIA_HOSTS")
            .map(|hosts| {
                hosts
                    .split(',')
                    .map(|host| host.trim().trim_end_matches('/').to_owned())
                    .filter(|host| !host.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        Self {
            app_id: text("ALGOLIA_APP_ID"),
            admin_key: text("ALGOLIA_SECRET"),
            search_key: text("ALGOLIA_SEARCH_KEY"),
            hosts,
            read_timeout: seconds("ALGOLIA_READ_TIMEOUT", Self::DEFAULT_READ_TIMEOUT_SECONDS),
            write_timeout: seconds("ALGOLIA_WRITE_TIMEOUT", Self::DEFAULT_WRITE_TIMEOUT_SECONDS),
            batch_size: env
                .get::<usize>("ALGOLIA_BATCH_SIZE")
                .unwrap_or(Self::DEFAULT_BATCH_SIZE),
            replicas: env.get::<Replicas>("ALGOLIA_REPLICAS").unwrap_or_default(),
            indexes: Vec::new(),
        }
    }

    /// Give model `M`'s index these settings, on top of the ones its `#[search(..)]` marks
    /// derive. `search:index` and `algolia:sync` send them. Registering a model again replaces
    /// its settings.
    ///
    /// ```
    /// # use laravel::model::model;
    /// # use laravel::search::Searchable;
    /// # #[model(searchable)]
    /// # pub struct Post { pub id: i64, #[search] pub title: String, pub likes: i64 }
    /// # impl Searchable for Post {}
    /// use laravel_scout_algolia::{AlgoliaConfig, IndexSettings};
    ///
    /// let mut config = AlgoliaConfig::default();
    /// config.index::<Post>(IndexSettings::new().custom_ranking(["desc(likes)"]));
    /// ```
    pub fn index<M: Searchable>(&mut self, settings: IndexSettings) -> &mut Self {
        let model_type = std::any::type_name::<M>();
        self.indexes
            .retain(|registered| registered.model_type != model_type);
        self.indexes.push(Registered {
            model_type,
            model: M::META.name,
            index: Index::of::<M>,
            settings,
        });
        self
    }

    /// The settings registered for the model whose index is `index`.
    pub(crate) fn settings_for(&self, index: &Index) -> Option<&IndexSettings> {
        self.indexes
            .iter()
            .find(|registered| {
                registered.model == index.model && (registered.index)().name == index.name
            })
            .map(|registered| &registered.settings)
    }

    /// The models registered with [`index`](Self::index), in the order they were registered.
    pub(crate) fn registered(&self) -> &[Registered] {
        &self.indexes
    }

    /// The hosts that searches and other reads go to, in the order they're tried.
    #[must_use]
    pub fn read_hosts(&self) -> Vec<String> {
        self.hosts_after(|app| format!("https://{app}-dsn.algolia.net"))
    }

    /// The hosts that writes go to, in the order they're tried.
    #[must_use]
    pub fn write_hosts(&self) -> Vec<String> {
        self.hosts_after(|app| format!("https://{app}.algolia.net"))
    }

    /// The configured hosts, or `first` for the application followed by Algolia's fallback
    /// hosts, shuffled so the load spreads over them, as Algolia asks.
    fn hosts_after(&self, first: impl Fn(&str) -> String) -> Vec<String> {
        if !self.hosts.is_empty() {
            return self.hosts.clone();
        }
        let app = self.app_id.as_deref().unwrap_or_default();
        let mut fallbacks: Vec<String> = (1..=3)
            .map(|number| format!("https://{app}-{number}.algolianet.com"))
            .collect();
        fastrand::shuffle(&mut fallbacks);

        let mut hosts = vec![first(app)];
        hosts.extend(fallbacks);
        hosts
    }

    /// Check the part of the configuration that can be wrong without being missing.
    ///
    /// Missing credentials aren't an error here, so an application that doesn't use Algolia
    /// where it runs, such as under test, still starts. Using the engine without them is.
    ///
    /// # Errors
    ///
    /// Returns an error when a host isn't an `http` or `https` URL, or the batch size is zero or
    /// above 1000.
    pub fn validate(&self) -> Result<(), Error> {
        if let Some(host) = self.hosts.iter().find(|host| !is_web_url(host)) {
            return Err(Error::InvalidHost(host.clone()));
        }
        if !(1..=1000).contains(&self.batch_size) {
            return Err(Error::InvalidBatchSize(self.batch_size));
        }

        Ok(())
    }

    /// The configuration of the current application.
    pub(crate) fn current() -> Result<Self, Error> {
        laravel::config()
            .get::<Self>()
            .cloned()
            .ok_or(Error::ProviderNotRegistered)
    }
}

/// Whether `url` is an `http` or `https` URL with a host.
fn is_web_url(url: &str) -> bool {
    ["https://", "http://"].iter().any(|scheme| {
        url.strip_prefix(scheme)
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
    })
}

/// The keys are secrets, so they're never printed.
impl fmt::Debug for AlgoliaConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted = |key: &Option<String>| key.as_ref().map(|_| "[redacted]");
        let models: Vec<&str> = self
            .indexes
            .iter()
            .map(|registered| registered.model)
            .collect();

        formatter
            .debug_struct("AlgoliaConfig")
            .field("app_id", &self.app_id)
            .field("admin_key", &redacted(&self.admin_key))
            .field("search_key", &redacted(&self.search_key))
            .field("hosts", &self.hosts)
            .field("read_timeout", &self.read_timeout)
            .field("write_timeout", &self.write_timeout)
            .field("batch_size", &self.batch_size)
            .field("replicas", &self.replicas)
            .field("indexes", &models)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        Env::from_iter(pairs.iter().copied())
    }

    #[test]
    fn the_variables_fill_the_configuration() {
        let config = AlgoliaConfig::from_env(&env(&[
            ("ALGOLIA_APP_ID", "LATENCY"),
            ("ALGOLIA_SECRET", "admin-secret"),
            ("ALGOLIA_SEARCH_KEY", "search-secret"),
            (
                "ALGOLIA_HOSTS",
                " http://127.0.0.1:8841/ , http://127.0.0.1:8842",
            ),
            ("ALGOLIA_READ_TIMEOUT", "2"),
            ("ALGOLIA_WRITE_TIMEOUT", "60"),
            ("ALGOLIA_BATCH_SIZE", "250"),
            ("ALGOLIA_REPLICAS", "Virtual"),
        ]));

        assert_eq!(config.app_id.as_deref(), Some("LATENCY"));
        assert_eq!(config.admin_key.as_deref(), Some("admin-secret"));
        assert_eq!(config.search_key.as_deref(), Some("search-secret"));
        assert_eq!(
            config.hosts,
            ["http://127.0.0.1:8841", "http://127.0.0.1:8842"]
        );
        assert_eq!(*config.read_timeout, Duration::from_secs(2));
        assert_eq!(*config.write_timeout, Duration::from_secs(60));
        assert_eq!(config.batch_size, 250);
        assert_eq!(config.replicas, Replicas::Virtual);
        assert_eq!(config.validate(), Ok(()));
    }

    #[test]
    fn the_defaults_are_algolias() {
        let config = AlgoliaConfig::from_env(&env(&[]));

        assert_eq!(config.app_id, None);
        assert_eq!(config.admin_key, None);
        assert!(config.hosts.is_empty());
        assert_eq!(*config.read_timeout, Duration::from_secs(5));
        assert_eq!(*config.write_timeout, Duration::from_secs(30));
        assert_eq!(config.batch_size, 1000);
        assert_eq!(config.replicas, Replicas::Standard);
        assert_eq!(config.validate(), Ok(()));
    }

    #[test]
    fn reads_go_to_the_dsn_host_and_writes_to_the_main_one_then_the_fallbacks() {
        let config = AlgoliaConfig {
            app_id: Some("APP".into()),
            ..AlgoliaConfig::default()
        };

        let reads = config.read_hosts();
        assert_eq!(reads[0], "https://APP-dsn.algolia.net");
        let writes = config.write_hosts();
        assert_eq!(writes[0], "https://APP.algolia.net");

        for hosts in [reads, writes] {
            let mut fallbacks = hosts[1..].to_vec();
            fallbacks.sort();
            assert_eq!(
                fallbacks,
                [
                    "https://APP-1.algolianet.com",
                    "https://APP-2.algolianet.com",
                    "https://APP-3.algolianet.com",
                ]
            );
        }
    }

    #[test]
    fn configured_hosts_replace_algolias() {
        let config = AlgoliaConfig {
            app_id: Some("APP".into()),
            hosts: vec!["http://localhost:8841".into()],
            ..AlgoliaConfig::default()
        };

        assert_eq!(config.read_hosts(), ["http://localhost:8841"]);
        assert_eq!(config.write_hosts(), ["http://localhost:8841"]);
    }

    #[test]
    fn hosts_and_batch_sizes_are_checked() {
        let mut config = AlgoliaConfig {
            hosts: vec!["localhost:8841".into()],
            ..AlgoliaConfig::default()
        };
        assert_eq!(
            config.validate(),
            Err(Error::InvalidHost("localhost:8841".into()))
        );

        config.hosts = vec!["https://".into()];
        assert!(config.validate().is_err());

        config.hosts.clear();
        config.batch_size = 0;
        assert_eq!(config.validate(), Err(Error::InvalidBatchSize(0)));
        config.batch_size = 1001;
        assert_eq!(config.validate(), Err(Error::InvalidBatchSize(1001)));
    }

    #[test]
    fn an_unknown_kind_of_replica_is_refused() {
        assert_eq!("standard".parse(), Ok(Replicas::Standard));
        assert_eq!(" VIRTUAL ".parse(), Ok(Replicas::Virtual));
        assert!("shared".parse::<Replicas>().is_err());
    }

    #[test]
    fn the_keys_stay_out_of_debug_output() {
        let config = AlgoliaConfig {
            app_id: Some("APP".into()),
            admin_key: Some("admin-secret".into()),
            search_key: Some("search-secret".into()),
            ..AlgoliaConfig::default()
        };

        let printed = format!("{config:?}");

        assert!(printed.contains("APP"));
        assert!(printed.contains("[redacted]"));
        assert!(!printed.contains("admin-secret"));
        assert!(!printed.contains("search-secret"));
    }
}
