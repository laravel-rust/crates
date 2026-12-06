use laravel::db::AnyTransaction;

/// Single executions: one request, one job run, one command run, one scheduled run.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("observe_entries", |table| {
            // Any language fits, whatever the database's default (a MySQL and MariaDB setting).
            table.charset("utf8mb4");
            table.id();
            table.string("uid").length(26).unique();
            table.string("trace_id").length(32).index();
            table.string("parent_uid").length(26).nullable();
            table.string("application").length(64);
            table.string("instance").length(128).nullable();
            table.string("release").length(64).nullable();
            table.string("kind").length(16);
            table.big_integer("operation_id");
            table.text("name");
            table.string("method").length(16).nullable();
            table.text("path").nullable();
            table.integer("status").nullable();
            table.boolean("failed").default(false);
            table.big_integer("duration");
            table.timestamp("started_at");
            table.string("user_key").length(191).nullable();
            table.big_integer("error_id").nullable();
            table.text("error").nullable();
            table.integer("span_count").default(0);
            table.integer("log_count").default(0);
            table.index(["application", "kind", "started_at"]);
            table.index(["operation_id", "started_at"]);
            table.index(["error_id", "started_at"]);
            table.index(["started_at"]);
        })
        .await?;

    // What an execution did, kept apart so that lists of executions stay narrow.
    tx.schema()
        .create("observe_entry_details", |table| {
            // Any language fits, whatever the database's default (a MySQL and MariaDB setting).
            table.charset("utf8mb4");
            table.id();
            table.string("uid").length(26).unique();
            table.string("application").length(64);
            table.long_text("payload");
            table.timestamp("started_at");
            table.index(["application", "started_at"]);
        })
        .await
}
