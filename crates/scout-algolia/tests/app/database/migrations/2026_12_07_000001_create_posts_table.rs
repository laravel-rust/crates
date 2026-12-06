use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("posts", |table| {
            table.id();
            table.string("title");
            table.text("body");
            table.string("category");
            table.boolean("published");
            table.big_integer("views");
            table.timestamp("published_at").nullable();
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("teams", |table| {
            table.uuid("id").primary();
            table.string("name");
            table.string("plan");
        })
        .await
}
