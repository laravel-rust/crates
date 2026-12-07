//! Emptying the database between tests that don't refresh it.

/// The tables Laravel keeps for itself, which truncation leaves alone.
const KEPT: [&str; 2] = ["migrations", "refreshed_database"];

/// Empty every table of the default connection, but the migrations table and the tables in
/// `except`, as Dusk's `DatabaseTruncation` does. Foreign keys aren't checked while the tables
/// empty.
///
/// Call it at the start of a browser test whose application doesn't use
/// [`refresh_database`](laravel::foundation::ApplicationBuilder::refresh_database), such as one
/// that tests against a database other processes use too:
///
/// ```no_run
/// # async fn test() -> laravel::Result<()> {
/// laravel_dusk::truncate_database(&["roles"]).await?;
/// # Ok(()) }
/// ```
///
/// # Errors
///
/// Fails when the tables can't be listed or emptied.
pub async fn truncate_database(except: &[&str]) -> laravel::Result<()> {
    let connection = laravel::db::default_connection()?;
    let tables: Vec<String> = connection
        .schema()
        .tables()
        .await?
        .into_iter()
        .map(|table| table.name)
        .filter(|name| !KEPT.contains(&name.as_str()) && !except.contains(&name.as_str()))
        .collect();

    connection
        .schema()
        .without_foreign_key_constraints(async |_| {
            for table in &tables {
                laravel::db::table(table.as_str()).truncate().await?;
            }
            Ok(())
        })
        .await
}
