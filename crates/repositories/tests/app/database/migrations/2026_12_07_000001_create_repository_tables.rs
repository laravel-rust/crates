use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("name");
            table.string("email").unique();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("categories", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("posts", |table| {
            table.id();
            table.foreign_id("user_id");
            table.foreign_id("category_id").nullable();
            table.string("title");
            table.string("slug").unique();
            table.text("body").nullable();
            table.string("status").default("draft");
            table.integer("votes").default(0);
            table.integer("price").default(0);
            table.boolean("published").default(false);
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("comments", |table| {
            table.id();
            table.foreign_id("post_id");
            table.foreign_id("user_id");
            table.string("body");
            table.boolean("approved").default(true);
        })
        .await?;
    tx.schema()
        .create("tags", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("post_tag", |table| {
            table.foreign_id("post_id");
            table.foreign_id("tag_id");
            table.unique(["post_id", "tag_id"]);
        })
        .await?;
    tx.schema()
        .create("cache", |table| {
            table.string("key").primary();
            table.medium_text("value");
            table.timestamp("expiration").index();
        })
        .await?;
    tx.schema()
        .create("cache_locks", |table| {
            table.string("key").primary();
            table.string("owner");
            table.timestamp("expiration").index();
        })
        .await
}
