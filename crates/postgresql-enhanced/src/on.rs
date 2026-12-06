//! Where a change's statements run, and the checks every change makes before it runs them.

use laravel::db::schema::Schema;
use laravel::db::sqlx::AssertSqlSafe;
use laravel::db::{AnyConnection, AnyQuery, AnyTransaction, Driver};

use crate::Error;

/// The version `to_sql` writes for, when it can't ask the server: the newest.
pub(crate) const NEWEST: u32 = u32::MAX;

/// A connection, whose statements commit as they run, or a transaction, such as a migration's.
pub(crate) enum On<'a> {
    Connection(&'a AnyConnection),
    Transaction(&'a mut (dyn Statements + Send + 'a)),
}

/// A transaction, erased so a change needs one lifetime.
pub(crate) trait Statements {
    fn driver(&self) -> Driver;
    fn query(&mut self, sql: String) -> AnyQuery<'_>;
    fn schema(&mut self) -> Schema<'_>;
}

impl Statements for AnyTransaction<'_> {
    fn driver(&self) -> Driver {
        Self::driver(self)
    }

    fn query(&mut self, sql: String) -> AnyQuery<'_> {
        Self::query(self, AssertSqlSafe(sql))
    }

    fn schema(&mut self) -> Schema<'_> {
        Self::schema(self)
    }
}

impl On<'_> {
    pub(crate) fn driver(&self) -> Driver {
        match self {
            Self::Connection(connection) => connection.driver(),
            Self::Transaction(tx) => tx.driver(),
        }
    }

    pub(crate) const fn is_transaction(&self) -> bool {
        matches!(self, Self::Transaction(_))
    }

    pub(crate) fn query(&mut self, sql: String) -> AnyQuery<'_> {
        match self {
            // A replica may not have the change yet, so a connection reads from the primary.
            Self::Connection(connection) => {
                connection.query(AssertSqlSafe(sql)).use_write_connection()
            }
            Self::Transaction(tx) => tx.query(sql),
        }
    }

    pub(crate) fn schema(&mut self) -> Schema<'_> {
        match self {
            Self::Connection(connection) => connection.schema(),
            Self::Transaction(tx) => tx.schema(),
        }
    }

    /// The server's `server_version_num`, such as `160002` for PostgreSQL 16.2.
    pub(crate) async fn server_version(&mut self) -> laravel::Result<u32> {
        let version = self
            .query("select current_setting('server_version_num')::bigint".to_owned())
            .scalar::<i64>()
            .await?
            .unwrap_or_default();
        Ok(u32::try_from(version).unwrap_or_default())
    }
}

/// A feature that needs a newer server than PostgreSQL 13.
#[derive(Clone, Debug)]
pub(crate) struct Requirement {
    pub(crate) major: u32,
    pub(crate) feature: String,
}

impl Requirement {
    pub(crate) fn new(major: u32, feature: impl Into<String>) -> Self {
        Self {
            major,
            feature: feature.into(),
        }
    }
}

/// A change this crate writes the SQL of.
pub(crate) trait Operation<'a> {
    fn on(&mut self) -> &mut On<'a>;

    fn on_ref(&self) -> &On<'a>;

    /// The method that made the change, for messages, such as `create_view`.
    fn what(&self) -> &'static str;

    /// The features the change uses that need a newer server.
    fn requirements(&self) -> Vec<Requirement> {
        Vec::new()
    }

    /// Whether the SQL depends on the server's version, beyond the requirements.
    fn depends_on_version(&self) -> bool {
        false
    }

    /// The feature that can't run inside a transaction, if the change uses one.
    fn outside_transaction(&self) -> Option<String> {
        None
    }

    /// The statements, in order, for a server whose `server_version_num` is `version`.
    fn statements(&self, version: u32) -> laravel::Result<Vec<String>>;
}

/// Refuse a connection that isn't PostgreSQL.
pub(crate) fn check_driver(what: &str, driver: Driver) -> Result<(), Error> {
    if driver == Driver::Postgres {
        Ok(())
    } else {
        Err(Error::not_postgres(what, driver))
    }
}

pub(crate) fn to_sql<'a>(operation: &impl Operation<'a>) -> laravel::Result<Vec<String>> {
    check_driver(operation.what(), operation.on_ref().driver())?;
    operation.statements(NEWEST)
}

pub(crate) async fn run<'a>(mut operation: impl Operation<'a>) -> laravel::Result<()> {
    check_driver(operation.what(), operation.on_ref().driver())?;
    if operation.on_ref().is_transaction()
        && let Some(feature) = operation.outside_transaction()
    {
        return Err(Error::InTransaction(feature).into());
    }
    let requirements = operation.requirements();
    let version = if requirements.is_empty() && !operation.depends_on_version() {
        NEWEST
    } else {
        operation.on().server_version().await?
    };
    check_version(version, requirements)?;
    for statement in operation.statements(version)? {
        operation.on().query(statement).statement().await?;
    }
    Ok(())
}

/// Refuse a server older than a feature needs. `version` is a `server_version_num`.
pub(crate) fn check_version(version: u32, requirements: Vec<Requirement>) -> Result<(), Error> {
    for requirement in requirements {
        if version / 10_000 < requirement.major {
            return Err(Error::Version {
                feature: requirement.feature,
                needed: requirement.major,
                found: format!("{}.{}", version / 10_000, version % 10_000),
            });
        }
    }
    Ok(())
}

/// Give a change type `to_sql` and make it awaitable.
macro_rules! change {
    ($type:ident) => {
        impl $type<'_> {
            /// Return the statements this change runs, in order, without running them.
            ///
            /// Where the SQL depends on the server's version, this is the SQL for the newest
            /// PostgreSQL. Awaiting the change asks the server for its version first.
            ///
            /// # Errors
            ///
            /// Fails on a connection that isn't PostgreSQL, and when an argument can't be written
            /// into SQL.
            pub fn to_sql(&self) -> laravel::Result<Vec<String>> {
                crate::on::to_sql(self)
            }
        }

        impl<'a> ::std::future::IntoFuture for $type<'a> {
            type Output = laravel::Result<()>;
            type IntoFuture = ::std::pin::Pin<
                Box<dyn ::std::future::Future<Output = laravel::Result<()>> + Send + 'a>,
            >;

            fn into_future(self) -> Self::IntoFuture {
                Box::pin(crate::on::run(self))
            }
        }

        impl ::std::fmt::Debug for $type<'_> {
            fn fmt(&self, formatter: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                formatter
                    .debug_struct(stringify!($type))
                    .field("statements", &crate::on::to_sql(self))
                    .finish_non_exhaustive()
            }
        }
    };
}

pub(crate) use change;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_servers_are_refused_by_feature() {
        let requirements = || {
            vec![
                Requirement::new(14, "a column's `compression`"),
                Requirement::new(15, "`nulls_not_distinct`"),
            ]
        };
        assert!(check_version(150_002, requirements()).is_ok());
        assert!(check_version(NEWEST, requirements()).is_ok());
        assert_eq!(
            check_version(140_011, requirements())
                .unwrap_err()
                .to_string(),
            "`nulls_not_distinct` needs PostgreSQL 15 or later, and the server runs PostgreSQL 14.11."
        );
        assert_eq!(
            check_version(130_018, requirements())
                .unwrap_err()
                .to_string(),
            "a column's `compression` needs PostgreSQL 14 or later, and the server runs PostgreSQL 13.18."
        );
        assert!(check_version(130_018, Vec::new()).is_ok());
    }
}
