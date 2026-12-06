use laravel::db::{self, AnyTransaction, col};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    let expensive = db::table("projects")
        .select(["id", "title", "price"])
        .filter(col("price").gt(100));
    tx.postgres().create_view("expensive_projects", expensive).await?;

    tx.postgres()
        .create_recursive_view(
            "countdown",
            "select 3 as n union all select n - 1 from countdown where n > 1",
            ["n"],
        )
        .await?;

    tx.postgres()
        .create_materialized_view(
            "project_totals",
            "select subscriber_id, sum(price) as total, count(*) as projects from projects group by subscriber_id",
        )
        .with_no_data()
        .await?;

    tx.postgres()
        .alter("project_totals", |table| {
            table.unique_index("subscriber_id");
        })
        .await
}
