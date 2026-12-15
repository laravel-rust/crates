//! What can go wrong between the application and a cluster.

use serde_json::Value;

/// An error from this crate.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The application doesn't register
    /// [`ElasticsearchServiceProvider`](crate::ElasticsearchServiceProvider).
    #[error(
        "Elasticsearch isn't set up: add `ElasticsearchServiceProvider` to the application's `with_providers`"
    )]
    NotRegistered,

    /// No connection has this name.
    #[error(
        "the Elasticsearch connection `{0}` isn't defined: the connections are in `ElasticsearchConfig::connections`"
    )]
    UnknownConnection(String),

    /// A connection's settings can't work.
    #[error("the Elasticsearch connection `{connection}` can't be used: {reason}")]
    Config {
        /// The connection.
        connection: String,
        /// What is wrong with its settings.
        reason: String,
    },

    /// No node of the connection answered.
    #[error("Elasticsearch didn't answer at {url}: {reason}")]
    Unreachable {
        /// The address of the last node that was tried.
        url: String,
        /// What happened to the request.
        reason: String,
    },

    /// Elasticsearch answered with an error.
    #[error("Elasticsearch answered {status} to {method} {path}: {reason}")]
    Response {
        /// The HTTP method of the request.
        method: String,
        /// The path of the request.
        path: String,
        /// The HTTP status of the answer.
        status: u16,
        /// Elasticsearch's name for the error, such as `index_not_found_exception`. Empty
        /// when the answer didn't have one.
        kind: String,
        /// What Elasticsearch says happened.
        reason: String,
        /// The whole answer, when it was JSON.
        body: Box<Value>,
    },

    /// An answer wasn't what the call expects.
    #[error("Elasticsearch's answer to {method} {path} couldn't be read: {reason}")]
    Decode {
        /// The HTTP method of the request.
        method: String,
        /// The path of the request.
        path: String,
        /// What was wrong with it.
        reason: String,
    },

    /// A document or a request body couldn't be written as JSON.
    #[error("the request to Elasticsearch couldn't be written as JSON: {0}")]
    Encode(#[source] serde_json::Error),

    /// Some of the actions of a bulk request failed. The others were carried out.
    #[error("{failed} of {total} bulk actions failed, the first with: {first}")]
    Bulk {
        /// How many actions failed.
        failed: usize,
        /// How many actions were sent.
        total: usize,
        /// The reason the first of them failed.
        first: String,
    },

    /// A file a command was given couldn't be read.
    #[error("`{path}` couldn't be read: {reason}")]
    File {
        /// The file.
        path: String,
        /// Why not.
        reason: String,
    },
}

impl Error {
    /// The HTTP status Elasticsearch answered with, when it answered.
    #[must_use]
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Response { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// Elasticsearch's name for the error, such as `index_not_found_exception` or
    /// `version_conflict_engine_exception`.
    #[must_use]
    pub fn kind(&self) -> Option<&str> {
        match self {
            Self::Response { kind, .. } if !kind.is_empty() => Some(kind),
            _ => None,
        }
    }

    /// Whether Elasticsearch said that what was asked for doesn't exist: an index, a
    /// document, an alias.
    #[must_use]
    pub fn is_not_found(&self) -> bool {
        self.status() == Some(404)
    }

    /// Whether Elasticsearch refused a write because of what is already there: a document
    /// that exists, or a version that has moved on.
    #[must_use]
    pub fn is_conflict(&self) -> bool {
        self.status() == Some(409)
    }

    /// Whether the credentials were refused, or allow less than the request asks for.
    #[must_use]
    pub fn is_unauthorized(&self) -> bool {
        matches!(self.status(), Some(401 | 403))
    }
}
