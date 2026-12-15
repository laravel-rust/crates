use laravel::db::AnyTransaction;

/// What one instance did in one minute: its executions by kind, and under the kind `process`
/// the processor time it used, in microseconds, the most memory of its own it held, in
/// bytes, and the most it had resident with the files it has mapped.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("observe_instance_rollups", |table| {
            // Any language fits, whatever the database's default (a MySQL and MariaDB setting).
            table.charset("utf8mb4");
            table.id();
            table.string("application").length(64);
            table.big_integer("instance_id");
            table.string("kind").length(16);
            table.big_integer("bucket");
            table.big_integer("count").default(0);
            table.big_integer("failed").default(0);
            table.big_integer("client_errors").default(0);
            table.big_integer("duration_sum").default(0);
            table.big_integer("cpu").default(0);
            table.big_integer("memory").default(0);
            table.big_integer("resident").default(0);
            table.unique(["instance_id", "kind", "bucket"]);
            table.index(["application", "bucket"]);
        })
        .await
}
