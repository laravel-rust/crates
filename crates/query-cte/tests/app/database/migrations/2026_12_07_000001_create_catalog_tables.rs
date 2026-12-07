use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("categories", |table| {
            table.id();
            table.big_integer("parent_id").nullable();
            table.string("name");
        })
        .await?;

    tx.schema()
        .create("products", |table| {
            table.id();
            table.big_integer("category_id");
            table.string("name");
        })
        .await
}
