use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("name");
            table.string("email").unique();
            table.string("guid").nullable().unique();
            table.string("password").nullable();
            table.remember_token();
            table.text("two_factor").nullable();
            table.timestamps();
        })
        .await
}
