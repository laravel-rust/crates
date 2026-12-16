//! The `Elasticsearch` facade.

use laravel::http::Method;
use serde::Serialize;
use serde_json::Value;

use crate::bulk::Bulk;
use crate::connection::{Connection, Info, Request};
use crate::error::Error;
use crate::index::{Index, Via};
use crate::manager::Manager;
use crate::response::Response;
use crate::search::SearchResponse;

/// The way in: indices, documents, searches and bulk writes on the application's default
/// connection, and the other connections by name.
///
/// It finds the connections of the application the code runs in, which
/// [`ElasticsearchServiceProvider`](crate::ElasticsearchServiceProvider) sets up.
///
/// ```no_run
/// use laravel_elasticsearch::Elasticsearch;
/// use serde_json::json;
///
/// # async fn example() -> Result<(), laravel_elasticsearch::Error> {
/// Elasticsearch::index("posts").put("1", &json!({ "title": "Hello" })).await?;
///
/// let found = Elasticsearch::index("posts")
///     .search(json!({ "query": { "match": { "title": "hello" } } }))
///     .await?;
///
/// let elsewhere = Elasticsearch::connection("analytics")?.index("events").count().await?;
/// # let _ = (found, elsewhere);
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct Elasticsearch(());

impl Elasticsearch {
    /// The connection with this name.
    ///
    /// # Errors
    ///
    /// [`Error::NotRegistered`] without the provider, [`Error::UnknownConnection`] when no
    /// connection has the name, and [`Error::Config`] when its settings can't work.
    pub fn connection(name: &str) -> Result<Connection, Error> {
        Manager::current()?.connection(name)
    }

    /// The connection that is used when none is named.
    ///
    /// # Errors
    ///
    /// As [`connection`](Self::connection).
    pub fn default_connection() -> Result<Connection, Error> {
        Manager::current()?.default_connection()
    }

    /// An index, a data stream, or several of them, on the default connection.
    #[must_use]
    pub fn index(name: impl Into<String>) -> Index {
        Index::of_default(name.into())
    }

    /// Start a bulk request on the default connection.
    pub fn bulk() -> Bulk {
        Bulk::via(Via::Default, None)
    }

    /// Search every index the default connection can read.
    ///
    /// # Errors
    ///
    /// See [`Connection::search`].
    pub async fn search(body: impl Serialize) -> Result<SearchResponse, Error> {
        Self::default_connection()?.search(body).await
    }

    /// Start a request to any of Elasticsearch's APIs on the default connection.
    ///
    /// # Errors
    ///
    /// As [`connection`](Self::connection).
    pub fn request(method: Method, path: impl Into<String>) -> Result<Request, Error> {
        Ok(Self::default_connection()?.request(method, path))
    }

    /// `GET` a path on the default connection.
    ///
    /// # Errors
    ///
    /// See [`Connection::get`].
    pub async fn get(path: impl Into<String>) -> Result<Response, Error> {
        Self::default_connection()?.get(path).await
    }

    /// `POST` a JSON body to a path on the default connection.
    ///
    /// # Errors
    ///
    /// See [`Connection::post`].
    pub async fn post(path: impl Into<String>, body: impl Serialize) -> Result<Response, Error> {
        Self::default_connection()?.post(path, body).await
    }

    /// `PUT` a JSON body to a path on the default connection.
    ///
    /// # Errors
    ///
    /// See [`Connection::put`].
    pub async fn put(path: impl Into<String>, body: impl Serialize) -> Result<Response, Error> {
        Self::default_connection()?.put(path, body).await
    }

    /// `DELETE` a path on the default connection.
    ///
    /// # Errors
    ///
    /// See [`Connection::delete`].
    pub async fn delete(path: impl Into<String>) -> Result<Response, Error> {
        Self::default_connection()?.delete(path).await
    }

    /// Close a point in time on the default connection.
    ///
    /// # Errors
    ///
    /// See [`Connection::close_point_in_time`].
    pub async fn close_point_in_time(id: &str) -> Result<bool, Error> {
        Self::default_connection()?.close_point_in_time(id).await
    }

    /// What the default connection's cluster says about itself.
    ///
    /// # Errors
    ///
    /// See [`Connection::info`].
    pub async fn info() -> Result<Info, Error> {
        Self::default_connection()?.info().await
    }

    /// Whether the default connection's cluster answers and takes its credentials.
    pub async fn ping() -> bool {
        match Self::default_connection() {
            Ok(connection) => connection.ping().await,
            Err(_) => false,
        }
    }

    /// The health of the default connection's cluster.
    ///
    /// # Errors
    ///
    /// See [`Connection::health`].
    pub async fn health() -> Result<Value, Error> {
        Self::default_connection()?.health().await
    }
}
