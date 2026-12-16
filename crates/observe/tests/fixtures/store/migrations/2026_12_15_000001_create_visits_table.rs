use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("visits", |table| {
            table.id();
            table.string("name");
            table.timestamp("visited_at");
        })
        .await
}
