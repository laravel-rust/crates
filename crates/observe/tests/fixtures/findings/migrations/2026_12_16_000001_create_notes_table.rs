use laravel::db::Transaction;

/// Notes, with an index on their owner only.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("notes", |table| {
            table.id();
            table.string("owner").index();
            table.string("title");
            table.timestamp("created_at");
        })
        .await
}
