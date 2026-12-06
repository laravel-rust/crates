use laravel::db::AnyTransaction;

/// Errors grouped by what they are and where they came from, with their state.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("observe_errors", |table| {
            // Any language fits, whatever the database's default (a MySQL and MariaDB setting).
            table.charset("utf8mb4");
            table.id();
            table.string("application").length(64);
            table.string("hash").length(32);
            table.big_integer("operation_id");
            table.string("type_name").length(255);
            table.text("message");
            table.string("location").length(512).nullable();
            table.string("state").length(16).default("open");
            table.big_integer("occurrences").default(0);
            table.timestamp("first_seen_at");
            table.timestamp("last_seen_at");
            table.string("first_release").length(64).nullable();
            table.string("last_release").length(64).nullable();
            table.string("last_entry_uid").length(26).nullable();
            table.timestamp("resolved_at").nullable();
            table.unique(["application", "hash"]);
            table.index(["application", "state", "last_seen_at"]);
        })
        .await
}
