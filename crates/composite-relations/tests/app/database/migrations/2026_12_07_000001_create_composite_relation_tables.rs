use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("projects", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("users", |table| {
            table.id();
            table.big_integer("team_id");
            table.big_integer("category_id");
            table.string("name");
            table.timestamps();
            table.index(["team_id", "category_id"]);
        })
        .await?;
    tx.schema()
        .create("tasks", |table| {
            table.id();
            table.big_integer("team_id");
            table.big_integer("category_id");
            table.foreign_id("project_id").nullable();
            table.string("title");
            table.boolean("done").default(false);
            table.timestamps();
            table.index(["team_id", "category_id"]);
            // The README's upsert.
            table.unique(["team_id", "category_id", "title"]);
        })
        .await?;
    tx.schema()
        .create("customers", |table| {
            table.id();
            table.big_integer("booking_id");
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("allocations", |table| {
            table.id();
            table.big_integer("booking_id").nullable();
            table.big_integer("vehicle_id").nullable();
            table.big_integer("customer_id").nullable();
            table.string("label");
        })
        .await?;
    tx.schema()
        .create("tracking_tasks", |table| {
            table.id();
            table.big_integer("booking_id").nullable();
            table.big_integer("vehicle_id").nullable();
            table.string("note");
            table.index(["booking_id", "vehicle_id"]);
        })
        .await?;
    tx.schema()
        .create("pickup_points", |table| {
            table.id();
            table.string("contract_number");
            table.integer("pickup_index");
            table.string("name");
            table.unique(["contract_number", "pickup_index"]);
        })
        .await?;
    tx.schema()
        .create("pickup_times", |table| {
            table.id();
            table.string("contract_number");
            table.integer("pickup_index");
            table.string("days");
        })
        .await?;
    tx.schema()
        .create("offices", |table| {
            table.id();
            table.string("region");
            table.big_integer("code");
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("documents", |table| {
            table.id();
            table.uuid("tenant_id");
            table.big_integer("number");
            table.string("title");
        })
        .await?;
    tx.schema()
        .create("revisions", |table| {
            table.id();
            table.uuid("tenant_id");
            table.big_integer("document_number");
            table.string("summary");
        })
        .await?;
    tx.schema()
        .create("desks", |table| {
            table.id();
            table.string("region");
            table.big_integer("office_code");
            table.string("label");
        })
        .await?;

    Ok(())
}
