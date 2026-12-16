#![doc = include_str!("../README.md")]

mod bulk;
mod command;
mod config;
mod connection;
mod error;
mod facade;
mod index;
mod logs;
mod manager;
mod provider;
mod response;
mod search;

pub use bulk::{Bulk, BulkItem, BulkResponse};
pub use config::{
    ConnectionConfig, Credentials, DEFAULT_CONNECTION, ElasticsearchConfig, LogsConfig,
    Verification,
};
pub use connection::{Connection, Info, Request, Version};
pub use error::Error;
pub use facade::Elasticsearch;
pub use index::Index;
pub use logs::TraceContext;
pub use manager::Manager;
pub use provider::ElasticsearchServiceProvider;
pub use response::Response;
pub use search::{Hit, SearchResponse};

/// What the crate's own tests need to see of its insides. Not part of its API.
#[doc(hidden)]
pub mod testing {
    use tracing_subscriber::Layer;
    use tracing_subscriber::registry::Registry;

    use crate::logs::Shipper;

    /// The layer that writes the application's log to Elasticsearch, which Laravel installs
    /// when the application runs and a test has to install itself.
    ///
    /// # Errors
    ///
    /// When the log isn't written to Elasticsearch: `ELASTICSEARCH_LOGS` is off.
    pub async fn log_layer() -> laravel::Result<impl Layer<Registry> + Send + Sync + 'static> {
        let shipper = (*laravel::resolve::<Shipper>().await?).clone();
        let (lines, inner) = crate::provider::filters(&laravel::config(), shipper.level());

        Ok(crate::logs::layer(shipper, lines, inner))
    }

    /// Send the lines that wait, as the tick does. Returns how many Elasticsearch took.
    ///
    /// # Errors
    ///
    /// When the log isn't written to Elasticsearch.
    pub async fn flush_logs() -> laravel::Result<usize> {
        Ok(laravel::resolve::<Shipper>().await?.flush().await)
    }

    /// Send the lines that wait, as a process does when it ends: one try, for three
    /// seconds at most. Returns how many Elasticsearch took.
    ///
    /// # Errors
    ///
    /// When the log isn't written to Elasticsearch.
    pub async fn flush_last_logs() -> laravel::Result<usize> {
        Ok(laravel::resolve::<Shipper>().await?.last_flush().await)
    }

    /// How many lines wait to be sent.
    ///
    /// # Errors
    ///
    /// When the log isn't written to Elasticsearch.
    pub async fn waiting_logs() -> laravel::Result<usize> {
        Ok(laravel::resolve::<Shipper>().await?.waiting())
    }
}
