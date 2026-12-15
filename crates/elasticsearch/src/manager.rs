//! The application's connections.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, Weak};

use laravel::context::Context;

use crate::config::ElasticsearchConfig;
use crate::connection::Connection;
use crate::error::Error;

/// The manager of the application that registered the provider last, for code that runs
/// outside any application: a thread of its own, a task that outlives its request.
static LATEST: RwLock<Weak<Inner>> = RwLock::new(Weak::new());

/// Where an application keeps its manager, so that code anywhere in it can find it.
#[derive(Debug, Default)]
pub(crate) struct Handle(OnceLock<Manager>);

impl Handle {
    pub(crate) fn set(&self, manager: Manager) {
        *LATEST.write().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(&manager.0);
        let _ = self.0.set(manager);
    }
}

/// The application's connections to Elasticsearch, by name.
///
/// The [`Elasticsearch`](crate::Elasticsearch) facade is the usual way in. Take the
/// manager from the container where you would rather have it handed to you:
///
/// ```no_run
/// use laravel_elasticsearch::Manager;
///
/// # async fn example() -> laravel::Result<()> {
/// let elasticsearch = laravel::resolve::<Manager>().await?;
/// let green = elasticsearch.connection("default")?.ping().await;
/// # let _ = green;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Manager(Arc<Inner>);

struct Inner {
    config: ElasticsearchConfig,
    connections: Mutex<HashMap<String, Connection>>,
}

impl std::fmt::Debug for Manager {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Manager")
            .field("default", &self.0.config.default)
            .field(
                "connections",
                &self.0.config.connections.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl Manager {
    /// A manager of these connections.
    #[must_use]
    pub fn new(config: ElasticsearchConfig) -> Self {
        Self(Arc::new(Inner {
            config,
            connections: Mutex::new(HashMap::new()),
        }))
    }

    /// The manager of the application the code runs in.
    pub(crate) fn current() -> Result<Self, Error> {
        if Context::current().is_some() {
            return laravel::config()
                .get::<Handle>()
                .and_then(|handle| handle.0.get().cloned())
                .ok_or(Error::NotRegistered);
        }

        LATEST
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .upgrade()
            .map(Self)
            .ok_or(Error::NotRegistered)
    }

    /// The settings the connections are made from.
    #[must_use]
    pub fn config(&self) -> &ElasticsearchConfig {
        &self.0.config
    }

    /// The name of the connection that is used when none is named.
    #[must_use]
    pub fn default_name(&self) -> &str {
        &self.0.config.default
    }

    /// The connection with this name. It is made the first time it is asked for, and kept.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownConnection`] when no connection has the name, and [`Error::Config`]
    /// when its settings can't work.
    pub fn connection(&self, name: &str) -> Result<Connection, Error> {
        let mut made = self
            .0
            .connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner);

        if let Some(connection) = made.get(name) {
            return Ok(connection.clone());
        }

        let config = self
            .0
            .config
            .connections
            .get(name)
            .ok_or_else(|| Error::UnknownConnection(name.to_owned()))?;
        let connection = Connection::new(name, config.clone())?;

        made.insert(name.to_owned(), connection.clone());
        Ok(connection)
    }

    /// The connection that is used when none is named.
    ///
    /// # Errors
    ///
    /// As [`connection`](Self::connection).
    pub fn default_connection(&self) -> Result<Connection, Error> {
        self.connection(&self.0.config.default)
    }

    /// The names of the connections.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.config.connections.keys().map(String::as_str)
    }
}
