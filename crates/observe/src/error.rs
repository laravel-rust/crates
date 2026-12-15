use thiserror::Error;

/// What can be wrong with the package's settings.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum Error {
    /// `OBSERVE_PATH` is not a path the dashboard can be served at.
    #[error(
        "the dashboard path `{0}` isn't valid: it must start with `/`, name at least one segment, and contain only letters, digits, `-`, `_` and `/`"
    )]
    InvalidPath(String),

    /// `OBSERVE_SAMPLE_RATE` is outside the range from 0 to 1.
    #[error("the sample rate `{0}` isn't valid: it must be between 0 and 1")]
    InvalidSampleRate(String),

    /// `OBSERVE_FLUSH_SECONDS` is zero or too large.
    #[error("the flush interval of {0} seconds isn't valid: it must be between 1 and 300")]
    InvalidFlushInterval(u64),

    /// `OBSERVE_APPLICATION` is empty or too long.
    #[error("the application name `{0}` isn't valid: it must have between 1 and 64 characters")]
    InvalidApplication(String),

    /// `OBSERVE_TOKEN` is too short to protect the dashboard.
    #[error("the access token is too short: use at least 16 characters")]
    WeakToken,

    /// `OBSERVE_MODE` is none of the modes.
    #[error("`OBSERVE_MODE` is `{0}`: it must be `standalone`, `record` or `dashboard`")]
    InvalidMode(String),

    /// `OBSERVE_PROPAGATE` is none of its values.
    #[error("`OBSERVE_PROPAGATE` is `{0}`: it must be `true`, `false` or `outgoing`")]
    InvalidPropagate(String),

    /// Both `OBSERVE_DATABASE_URL` and `OBSERVE_DB_CONNECTION` are set.
    #[error(
        "`OBSERVE_DATABASE_URL` and `OBSERVE_DB_CONNECTION` both say where the data is kept: set one of them"
    )]
    TwoStores,

    /// `OBSERVE_DATABASE_URL` is set to nothing.
    #[error("`OBSERVE_DATABASE_URL` is empty: give it the URL of a database, or remove it")]
    InvalidDatabaseUrl,

    /// `OBSERVE_DATABASE_URL` is the address of a database whose driver the application was
    /// built without.
    #[error(
        "`OBSERVE_DATABASE_URL` is the address of {database} database, and this application was built without Laravel's driver for it: add the `{feature}` feature of `laravel-rust` to its `Cargo.toml`"
    )]
    NoDriver {
        /// The kind of database, with its article: `a PostgreSQL`.
        database: &'static str,
        /// The feature of `laravel-rust` that brings the driver.
        feature: &'static str,
    },

    /// `OBSERVE_DATABASE_URL` is not the address of a database Laravel opens.
    #[error(
        "`OBSERVE_DATABASE_URL` isn't the address of a database Laravel opens: it must start with `postgres:`, `mysql:`, `mariadb:` or `sqlite:`"
    )]
    UnknownDatabase,
}

impl Error {
    /// What is wrong with an `OBSERVE_DATABASE_URL` that no driver of the application
    /// takes: its driver is missing, or it is no database's address at all.
    pub(crate) fn undriven(url: &str) -> Self {
        let scheme = url.trim().split(':').next().unwrap_or_default();

        match scheme.to_ascii_lowercase().as_str() {
            "postgres" | "postgresql" => Self::NoDriver {
                database: "a PostgreSQL",
                feature: "database-postgres",
            },
            "mysql" | "mariadb" => Self::NoDriver {
                database: "a MySQL or MariaDB",
                feature: "database-mysql",
            },
            "sqlite" => Self::NoDriver {
                database: "an SQLite",
                feature: "database-sqlite",
            },
            _ => Self::UnknownDatabase,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn an_address_without_a_driver_names_the_feature_that_brings_it() {
        for (url, feature) in [
            ("postgres://observe@db/observe", "database-postgres"),
            ("postgresql://observe@db/observe", "database-postgres"),
            ("mysql://observe@db/observe", "database-mysql"),
            ("mariadb://observe@db/observe", "database-mysql"),
            ("SQLite://storage/observe.sqlite", "database-sqlite"),
        ] {
            let said = Error::undriven(url).to_string();

            assert!(said.contains(feature), "{url}: {said}");
            assert!(said.starts_with("`OBSERVE_DATABASE_URL`"), "{said}");
        }
    }

    #[test]
    fn an_address_of_no_database_says_which_ones_there_are() {
        for url in ["redis://cache:6379", "observe-db:5432/observe", ""] {
            let said = Error::undriven(url).to_string();

            assert!(
                said.contains("must start with `postgres:`"),
                "{url}: {said}"
            );
        }
    }
}
