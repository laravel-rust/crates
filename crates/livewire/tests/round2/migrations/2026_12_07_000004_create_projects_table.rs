use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("projects", |table| {
            table.id();
            table.big_integer("team_id");
            table.string("name");
            table.big_integer("budget");
        })
        .await
}
