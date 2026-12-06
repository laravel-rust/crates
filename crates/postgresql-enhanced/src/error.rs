//! What can go wrong before PostgreSQL sees a statement.

use laravel::db::Driver;

/// A helper that couldn't build or run its SQL.
///
/// Errors from PostgreSQL itself, such as a missing table, come back as Laravel's own
/// [`QueryError`](laravel::db::QueryError) instead. Returned with `?` from a handler, every error
/// answers `500`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The connection isn't a PostgreSQL connection.
    #[error("{what} runs only on PostgreSQL, and this connection is {driver}.")]
    NotPostgres {
        /// What was asked for, such as `create_view`.
        what: String,
        /// The connection's database.
        driver: String,
    },

    /// The server is older than the feature needs.
    #[error(
        "{feature} needs PostgreSQL {needed} or later, and the server runs PostgreSQL {found}."
    )]
    Version {
        /// What was asked for, such as `nulls_not_distinct`.
        feature: String,
        /// The first major version that has it.
        needed: u32,
        /// The server's version, such as `14.11`.
        found: String,
    },

    /// The statement can't run inside a transaction, and it was given one.
    #[error(
        "{0} can't run inside a transaction. Run it on a connection instead, such as in a migration that takes `&AnyConnection`."
    )]
    InTransaction(String),

    /// An argument can't be written into SQL.
    #[error("{0}")]
    Invalid(String),

    /// Laravel Rust wrote SQL in a shape this crate doesn't recognize, which a newer framework
    /// version might do.
    #[error(
        "Laravel Rust wrote `{0}`, which laravel-postgresql-enhanced doesn't recognize. Please report it with your Laravel Rust version."
    )]
    Unrecognized(String),

    /// A zero-downtime migration ran longer than it may.
    #[error(
        "The zero-downtime migration took longer than {0} ms, so its changes were rolled back."
    )]
    ZeroDowntimeTimeout(u128),
}

impl Error {
    pub(crate) fn not_postgres(what: &str, driver: Driver) -> Self {
        Self::NotPostgres {
            what: what.to_owned(),
            driver: driver_name(driver).to_owned(),
        }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }
}

/// The database's name as people write it.
pub(crate) const fn driver_name(driver: Driver) -> &'static str {
    match driver {
        Driver::Postgres => "PostgreSQL",
        Driver::MySql => "MySQL",
        Driver::MariaDb => "MariaDB",
        Driver::Sqlite => "SQLite",
    }
}
