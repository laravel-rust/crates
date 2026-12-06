use laravel::db::AnyTransaction;

/// Small pieces of shared state: which process is clearing out old data right now.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("observe_state", |table| {
            // Any language fits, whatever the database's default (a MySQL and MariaDB setting).
            table.charset("utf8mb4");
            table.id();
            table.string("name").length(64).unique();
            table.string("owner").length(128).nullable();
            table.timestamp("expires_at").nullable();
        })
        .await
}
