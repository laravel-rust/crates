use laravel::db::AnyTransaction;
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("members", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.query("insert into members (name) values ('First'), ('Second')")
        .statement()
        .await?;

    tx.postgres()
        .alter("members", |table| {
            table.column("acl_admin", "boolean").initial(false);
            table.column("acl_read", "boolean").initial(false).default(true);
            table.case_insensitive_text("nickname").nullable().compression("lz4");
        })
        .await
}
