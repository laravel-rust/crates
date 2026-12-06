use laravel::db::AnyTransaction;
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("project_counts", |table| {
            table.id();
            table.integer("inserted");
        })
        .await?;

    tx.postgres()
        .create("projects", |table| {
            table.id();
            table.foreign_id("subscriber_id").nullable();
            table.string("title");
            table.integer("price");
            table.integer("age").nullable();
            table
                .trigger("projects_count", "count_projects", "after insert")
                .for_each_statement()
                .new_table("new_projects");
        })
        .await
}
