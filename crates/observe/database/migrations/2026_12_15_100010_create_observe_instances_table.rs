use laravel::db::AnyTransaction;

/// Every process that records: a server, a queue worker, a command. In Kubernetes that is a
/// container of a pod, and its cluster, namespace, pod, container and node are kept with it.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("observe_instances", |table| {
            // Any language fits, whatever the database's default (a MySQL and MariaDB setting).
            table.charset("utf8mb4");
            table.id();
            table.string("application").length(64);
            table.string("instance").length(128);
            table.string("role").length(16).nullable();
            table.string("cluster").length(128).nullable();
            table.string("namespace").length(128).nullable();
            table.string("pod").length(191).nullable();
            table.string("container").length(128).nullable();
            table.string("node").length(191).nullable();
            table.string("host").length(191).nullable();
            table.integer("pid").nullable();
            table.string("release").length(64).nullable();
            table.string("environment").length(32).nullable();
            table.string("version").length(16).nullable();
            // Processors the process may use, its limit in thousandths of one, and its
            // memory limit in bytes, where a container has them.
            table.integer("cpus").nullable();
            table.integer("cpu_limit").nullable();
            table.big_integer("memory_limit").nullable();
            table.timestamp("started_at");
            table.timestamp("seen_at");
            table.unique(["application", "instance"]);
            table.index(["application", "seen_at"]);
        })
        .await
}
