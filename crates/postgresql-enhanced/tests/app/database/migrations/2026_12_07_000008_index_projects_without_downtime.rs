use laravel::db::Transaction;
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    laravel_postgresql_enhanced::zero_downtime(tx, async |tx| {
        tx.postgres()
            .alter("projects", |table| {
                table.index(["subscriber_id", "price"]);
                table.index(["age desc nulls last"]).name("projects_age_index");
            })
            .await
    })
    .await
}
