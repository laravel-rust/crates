use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("secrets", |table| {
            table.id();
            table.string("owner");
            table.string("token");
        })
        .await
}
