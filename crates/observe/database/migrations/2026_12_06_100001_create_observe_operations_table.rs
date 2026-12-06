use laravel::db::AnyTransaction;

/// Everything the application does more than once: a route, a job, a command, a statement,
/// a destination, a span. Figures are kept per operation.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("observe_operations", |table| {
            // Any language fits, whatever the database's default (a MySQL and MariaDB setting).
            table.charset("utf8mb4");
            table.id();
            table.string("application").length(64);
            table.string("kind").length(16);
            table.string("hash").length(32);
            table.text("name");
            table.string("method").length(16).nullable();
            table.text("detail").nullable();
            table.timestamp("created_at");
            table.unique(["application", "kind", "hash"]);
        })
        .await
}
