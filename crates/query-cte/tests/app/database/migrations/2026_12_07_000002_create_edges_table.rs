use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("edges", |table| {
            table.id();
            table.big_integer("source");
            table.big_integer("target");
        })
        .await
}
