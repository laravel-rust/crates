use laravel::db::{self, AnyTransaction};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create("invoices", |table| {
            table.id();
            table.string("tenant");
            table.integer("total");

            table.row_level_security();
            table.force_row_level_security();
            table
                .policy("invoices_of_tenant")
                .using(db::raw!("tenant = current_setting('app.tenant', true)"));
            table
                .policy("invoices_insert_of_tenant")
                .for_insert()
                .with_check(db::raw!("tenant = current_setting('app.tenant', true)"));
        })
        .await?;

    tx.postgres().grant_connect("app_reader").await?;
    tx.postgres().grant_read_only("app_reader").include_future().await
}
