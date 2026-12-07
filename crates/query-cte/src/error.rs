//! What can go wrong before the database sees a statement.

/// A statement with common table expressions that couldn't be written.
///
/// Errors from the database itself, such as a missing table, come back as Laravel's own
/// [`QueryError`](laravel::db::QueryError) instead. Returned with `?` from a handler, every error
/// answers `500`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The connection's database doesn't have the feature.
    #[error("{feature} runs only on {supported}, and this connection is {driver}.")]
    Unsupported {
        /// What was asked for, such as `cycle detection`.
        feature: String,
        /// The databases that have it.
        supported: String,
        /// The connection's database.
        driver: String,
    },

    /// An argument can't be written into SQL.
    #[error("{0}")]
    Invalid(String),

    /// Laravel Rust wrote SQL in a shape this crate doesn't recognize, which a newer framework
    /// version might do.
    #[error(
        "Laravel Rust wrote `{0}`, which laravel-query-cte doesn't recognize. Please report it with your Laravel Rust version."
    )]
    Unrecognized(String),
}

impl Error {
    pub(crate) fn unsupported(feature: &str, supported: &str, driver: laravel::db::Driver) -> Self {
        Self::Unsupported {
            feature: feature.to_owned(),
            supported: supported.to_owned(),
            driver: driver.to_string(),
        }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }
}
