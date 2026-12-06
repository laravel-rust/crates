use laravel::db::AnyTransaction;

/// The lines the application logged, linked to the execution they were written in.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("observe_logs", |table| {
            // Any language fits, whatever the database's default (a MySQL and MariaDB setting).
            table.charset("utf8mb4");
            table.id();
            table.string("application").length(64);
            table.string("instance").length(128).nullable();
            table.string("entry_uid").length(26).nullable().index();
            table.small_integer("level");
            table.string("target").length(191);
            table.text("message");
            table.text("fields").nullable();
            table.timestamp("logged_at");
            table.index(["application", "logged_at"]);
        })
        .await
}
