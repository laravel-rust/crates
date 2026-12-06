//! Migrations that give up, and roll back, instead of blocking the application.

use std::time::{Duration, Instant};

use laravel::db::AnyTransaction;

use crate::Error;
use crate::config::PostgresConfig;
use crate::on::check_driver;

/// Run a migration's changes with a time limit, so a change that waits for a lock, or rewrites a
/// table that turned out larger than expected, fails and rolls back instead of blocking your
/// application.
///
/// The limit is `POSTGRES_ZERO_DOWNTIME_TIMEOUT`, one second unless you set it. Use
/// [`ZeroDowntime`] to choose it for one migration.
///
/// ```no_run
/// use laravel::db::AnyTransaction;
///
/// pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
///     laravel_postgresql_enhanced::zero_downtime(tx, async |tx| {
///         tx.schema()
///             .alter("users", |table| {
///                 table.string("name").length(128).change();
///             })
///             .await
///     })
///     .await
/// }
/// ```
///
/// # Errors
///
/// Fails with [`Error::ZeroDowntimeTimeout`] when the migration runs longer than its limit, with
/// PostgreSQL's error when a statement waits longer for a lock, and with the migration's own
/// error. The migration's transaction then rolls back.
pub async fn zero_downtime<T>(
    tx: &mut AnyTransaction<'_>,
    migration: impl AsyncFnOnce(&mut AnyTransaction<'_>) -> laravel::Result<T>,
) -> laravel::Result<T> {
    ZeroDowntime::new().run(tx, migration).await
}

/// A time limit for a migration's changes, which [`zero_downtime`] sets from the configuration.
///
/// While the changes run, every statement may run for at most the limit, and wait for a lock for
/// at most the lock timeout, which is the limit unless you set one. When the changes as a whole
/// take longer, they stop, and the migration fails. The settings are PostgreSQL's
/// `statement_timeout` and `lock_timeout`, set for the migration's transaction only.
///
/// ```no_run
/// use std::time::Duration;
///
/// use laravel::db::AnyTransaction;
/// use laravel_postgresql_enhanced::ZeroDowntime;
///
/// pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
///     ZeroDowntime::new()
///         .timeout(Duration::from_secs(5))
///         .lock_timeout(Duration::from_millis(500))
///         .run(tx, async |tx| {
///             tx.schema()
///                 .alter("orders", |table| {
///                     table.string("reference").nullable();
///                 })
///                 .await
///         })
///         .await
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub struct ZeroDowntime {
    timeout: Duration,
    lock_timeout: Option<Duration>,
}

impl Default for ZeroDowntime {
    fn default() -> Self {
        Self::new()
    }
}

impl ZeroDowntime {
    /// The limits from the configuration, or one second when the service provider isn't
    /// registered.
    pub fn new() -> Self {
        let config = PostgresConfig::current();
        Self {
            timeout: config.zero_downtime_timeout,
            lock_timeout: config.zero_downtime_lock_timeout,
        }
    }

    /// How long the migration's changes may take, as a whole and per statement.
    pub const fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// How long a statement may wait for a lock before it fails.
    pub const fn lock_timeout(mut self, timeout: Duration) -> Self {
        self.lock_timeout = Some(timeout);
        self
    }

    /// Run `migration` within the limits, in the migration's transaction.
    ///
    /// # Errors
    ///
    /// Fails as [`zero_downtime`] does, and on a connection that isn't PostgreSQL.
    pub async fn run<T>(
        self,
        tx: &mut AnyTransaction<'_>,
        migration: impl AsyncFnOnce(&mut AnyTransaction<'_>) -> laravel::Result<T>,
    ) -> laravel::Result<T> {
        check_driver("zero_downtime", tx.driver())?;
        if self.timeout.is_zero() {
            return Err(Error::invalid(
                "A zero-downtime migration needs a timeout longer than zero.",
            )
            .into());
        }
        let previous = tx
            .query("select current_setting('statement_timeout') as statement_timeout, current_setting('lock_timeout') as lock_timeout")
            .select_one()
            .await?;
        let (statement_timeout, lock_timeout) = match previous {
            Some(row) => (
                row.try_get::<String>("statement_timeout")?,
                row.try_get::<String>("lock_timeout")?,
            ),
            None => ("0".to_owned(), "0".to_owned()),
        };
        set(
            tx,
            &milliseconds(self.timeout),
            &milliseconds(self.lock_timeout.unwrap_or(self.timeout)),
        )
        .await?;

        let started = Instant::now();
        match laravel::task::timeout(self.timeout, migration(&mut *tx)).await {
            Ok(Ok(value)) => {
                set(tx, &statement_timeout, &lock_timeout).await?;
                Ok(value)
            }
            // PostgreSQL cancels a statement when its timeout runs out, which may come first.
            Ok(Err(_)) if started.elapsed() >= self.timeout => {
                Err(Error::ZeroDowntimeTimeout(self.timeout.as_millis()).into())
            }
            Ok(Err(error)) => Err(error),
            // The statement that was running when time ran out may still hold the connection, and
            // the transaction rolls back anyway, so the settings aren't restored.
            Err(_) => Err(Error::ZeroDowntimeTimeout(self.timeout.as_millis()).into()),
        }
    }
}

/// A duration as PostgreSQL's timeouts take it: whole milliseconds, at least one, since `0` turns
/// a timeout off.
fn milliseconds(duration: Duration) -> String {
    format!("{}ms", duration.as_millis().max(1))
}

/// Set both timeouts for the rest of the transaction.
async fn set(
    tx: &mut AnyTransaction<'_>,
    statement_timeout: &str,
    lock_timeout: &str,
) -> laravel::Result<()> {
    tx.query(
        "select set_config('statement_timeout', $1, true), set_config('lock_timeout', $2, true)",
    )
    .bind(statement_timeout)
    .bind(lock_timeout)
    .select()
    .await?;
    Ok(())
}
