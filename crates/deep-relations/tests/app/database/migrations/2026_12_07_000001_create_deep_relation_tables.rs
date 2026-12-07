use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("countries", |table| {
            table.id();
            table.string("name");
            table.string("code").unique();
        })
        .await?;
    tx.schema()
        .create("users", |table| {
            table.id();
            table.foreign_id("country_id").nullable();
            table.string("country_code").nullable();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("posts", |table| {
            table.id();
            table.foreign_id("user_id");
            table.string("title");
            table.boolean("published").default(false);
        })
        .await?;
    tx.schema()
        .create("comments", |table| {
            table.id();
            table.foreign_id("post_id");
            table.foreign_id("user_id");
            table.foreign_id("parent_id").nullable();
            table.string("body");
            table.boolean("approved").default(true);
        })
        .await?;
    tx.schema()
        .create("roles", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("role_user", |table| {
            table.foreign_id("user_id");
            table.foreign_id("role_id");
            table.string("level");
            table.unique(["user_id", "role_id"]);
        })
        .await?;
    tx.schema()
        .create("permissions", |table| {
            table.id();
            table.foreign_id("role_id");
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("videos", |table| {
            table.id();
            table.foreign_id("user_id");
            table.string("title");
        })
        .await?;
    tx.schema()
        .create("likes", |table| {
            table.id();
            table.morphs("likeable");
            table.foreign_id("user_id");
        })
        .await?;
    tx.schema()
        .create("tags", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("taggables", |table| {
            table.foreign_id("tag_id");
            table.morphs("taggable");
        })
        .await
}
