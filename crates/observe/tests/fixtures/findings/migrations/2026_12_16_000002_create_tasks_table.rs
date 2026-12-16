use laravel::db::Transaction;

/// Tasks, with an index on owner and creation time.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("tasks", |table| {
            table.id();
            table.string("owner");
            table.string("title");
            table.timestamp("created_at");
            table.index(["owner", "created_at"]);
        })
        .await
}
