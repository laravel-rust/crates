//! The `postgres:vacuum`, `postgres:analyze` and `postgres:refresh` commands.

use std::time::Instant;

use laravel::console::{Console, command};
use laravel::db::sqlx::AssertSqlSafe;
use laravel::db::{self, AnyConnection};

use crate::on::check_driver;
use crate::schema::ConnectionExt as _;
use crate::sql::quote_paths;

/// The connection a command works on, which must be PostgreSQL.
fn connection(command: &str, database: Option<&str>) -> laravel::Result<AnyConnection> {
    let connection = match database {
        Some(name) => db::connection(name)?,
        None => db::default_connection()?,
    };
    check_driver(command, connection.driver())?;
    Ok(connection)
}

/// The tables as a sentence: `users`, `users and posts`, or `3 tables`.
fn listed(tables: &[String]) -> String {
    match tables {
        [] => "no tables".to_owned(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The tables a command works on, as SQL and as a sentence: the ones named, or else the
/// application's own, which are every table and materialized view outside PostgreSQL's catalogs.
///
/// Naming them keeps PostgreSQL from warning about each shared catalog that only a superuser may
/// vacuum or analyze.
async fn tables_to(
    connection: &AnyConnection,
    tables: Vec<String>,
) -> laravel::Result<Option<(String, String)>> {
    if !tables.is_empty() {
        return Ok(Some((quote_paths(&tables), listed(&tables))));
    }
    let rows = connection
        .query("select quote_ident(schemaname) || '.' || quote_ident(relname) from pg_stat_user_tables order by 1")
        .use_write_connection()
        .select()
        .await?;
    let names = rows
        .iter()
        .map(|row| row.try_get::<String>(0))
        .collect::<laravel::Result<Vec<_>>>()?;
    Ok(match names.len() {
        0 => None,
        1 => Some((names.join(", "), "1 table".to_owned())),
        count => Some((names.join(", "), format!("{count} tables"))),
    })
}

/// Vacuum PostgreSQL tables, which makes the space of deleted and updated rows reusable.
///
/// Without tables, vacuums every table and materialized view outside PostgreSQL's catalogs.
/// Autovacuum usually does this; run it after deleting or rewriting a large part of a table.
#[command("postgres:vacuum")]
pub async fn vacuum(
    /// The tables to vacuum, such as `users` or `analytics.events`
    tables: Vec<String>,
    /// Rewrite each table, giving its free space back to the operating system. Locks each table, reads and writes included, while it runs
    #[arg(long)]
    full: bool,
    /// Freeze every row's transaction ID
    #[arg(long)]
    freeze: bool,
    /// Also update the planner's statistics
    #[arg(long)]
    analyze: bool,
    /// The database connection to use instead of the default
    #[arg(long, value_name = "NAME")]
    database: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let connection = connection("postgres:vacuum", database.as_deref())?;
    let Some((targets, described)) = tables_to(&connection, tables).await? else {
        console.info("There are no tables to vacuum.");
        return Ok(());
    };
    let options: Vec<&str> = [(full, "full"), (freeze, "freeze"), (analyze, "analyze")]
        .into_iter()
        .filter_map(|(on, option)| on.then_some(option))
        .collect();
    let mut sql = String::from("vacuum");
    if !options.is_empty() {
        sql.push_str(&format!(" ({})", options.join(", ")));
    }
    sql.push(' ');
    sql.push_str(&targets);
    let started = Instant::now();
    // VACUUM can't run in a transaction, so it runs on the connection, where it commits itself.
    connection.query(AssertSqlSafe(sql)).statement().await?;
    console.success(format!(
        "{} {described} in {} ms.",
        if analyze {
            "Vacuumed and analyzed"
        } else {
            "Vacuumed"
        },
        started.elapsed().as_millis()
    ));
    Ok(())
}

/// Update the planner's statistics of PostgreSQL tables.
///
/// Without tables, analyzes every table and materialized view outside PostgreSQL's catalogs. Run
/// it after loading or changing a large part of a table, so queries get good plans before
/// autovacuum gets to it.
#[command("postgres:analyze")]
pub async fn analyze(
    /// The tables to analyze, such as `users` or `analytics.events`
    tables: Vec<String>,
    /// The database connection to use instead of the default
    #[arg(long, value_name = "NAME")]
    database: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let connection = connection("postgres:analyze", database.as_deref())?;
    let Some((targets, described)) = tables_to(&connection, tables).await? else {
        console.info("There are no tables to analyze.");
        return Ok(());
    };
    let started = Instant::now();
    connection
        .query(AssertSqlSafe(format!("analyze {targets}")))
        .statement()
        .await?;
    console.success(format!(
        "Analyzed {described} in {} ms.",
        started.elapsed().as_millis()
    ));
    Ok(())
}

/// Refresh materialized views, in the order they're named.
///
/// Schedule it to keep the views as current as you need, such as
/// `schedule.command("postgres:refresh monthly_sales --concurrently").hourly()`.
#[command("postgres:refresh")]
pub async fn refresh(
    /// The materialized views to refresh
    #[arg(required = true)]
    views: Vec<String>,
    /// Keep the views readable while they refresh. Each view needs a unique index on plain columns,
    /// and rows from an earlier refresh
    #[arg(long)]
    concurrently: bool,
    /// The database connection to use instead of the default
    #[arg(long, value_name = "NAME")]
    database: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let connection = connection("postgres:refresh", database.as_deref())?;
    for view in &views {
        let started = Instant::now();
        let refresh = connection.postgres().refresh_materialized_view(view);
        if concurrently {
            refresh.concurrently().await?;
        } else {
            refresh.await?;
        }
        console.success(format!(
            "Refreshed {view} in {} ms.",
            started.elapsed().as_millis()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_read_as_a_sentence() {
        assert_eq!(listed(&[]), "no tables");
        assert_eq!(listed(&["users".into()]), "users");
        assert_eq!(
            listed(&["users".into(), "posts".into(), "tags".into()]),
            "users, posts and tags"
        );
    }
}
