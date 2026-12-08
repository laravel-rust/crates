use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("secrets", |table| {
            table.id();
            table.string("owner");
            table.string("token");
        })
        .await
}
