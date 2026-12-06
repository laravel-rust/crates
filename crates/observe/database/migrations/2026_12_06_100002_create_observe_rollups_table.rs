use laravel::db::AnyTransaction;

/// Figures per operation and per period: how often, how many failed, how long in total, and
/// how the durations were spread over forty fixed ranges. Charts and percentiles are read
/// from these rows, never from single executions.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("observe_rollups", |table| {
            // Any language fits, whatever the database's default (a MySQL and MariaDB setting).
            table.charset("utf8mb4");
            table.id();
            table.string("application").length(64);
            table.string("kind").length(16);
            table.big_integer("operation_id");
            table.integer("period");
            table.big_integer("bucket");
            table.big_integer("count").default(0);
            table.big_integer("failed").default(0);
            table.big_integer("client_errors").default(0);
            table.big_integer("duration_sum").default(0);
            table.big_integer("t_query").default(0);
            table.big_integer("t_outgoing").default(0);
            table.big_integer("t_cache").default(0);
            table.big_integer("t_mail").default(0);
            table.big_integer("t_spans").default(0);

            for range in 0..40 {
                table.integer(format!("b{range:02}")).default(0);
            }

            table.unique(["operation_id", "period", "bucket"]);
            table.index(["application", "kind", "bucket"]);
        })
        .await
}
