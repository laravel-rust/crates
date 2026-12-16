use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("projects", |table| {
            table.id();
            table.big_integer("team_id");
            table.string("name");
            table.big_integer("budget");
        })
        .await
}
