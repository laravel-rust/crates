use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("edges", |table| {
            table.id();
            table.big_integer("source");
            table.big_integer("target");
        })
        .await
}
