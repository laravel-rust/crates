use laravel::db::AnyTransaction;

/// What each kind of execution runs: a route and a statement, a job and a function. One row
/// per pair and period says how often, for how long, in how many executions, and in how many
/// of those it ran so often that it looks like one query per row.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("observe_edges", |table| {
            // Any language fits, whatever the database's default (a MySQL and MariaDB setting).
            table.charset("utf8mb4");
            table.id();
            table.string("application").length(64);
            table.big_integer("parent_id");
            table.big_integer("child_id");
            table.string("child_kind").length(16);
            table.integer("period");
            table.big_integer("bucket");
            table.big_integer("count").default(0);
            table.big_integer("duration_sum").default(0);
            table.big_integer("executions").default(0);
            table.big_integer("repeated_executions").default(0);
            table.big_integer("repeated_count").default(0);
            table.unique(["parent_id", "child_id", "period", "bucket"]);
            table.index(["child_id", "bucket"]);
            table.index(["application", "child_kind", "bucket"]);
        })
        .await
}
