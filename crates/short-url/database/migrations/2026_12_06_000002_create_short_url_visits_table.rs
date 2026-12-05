use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("short_url_visits", |table| {
            table.id();
            table
                .foreign_id("short_url_id")
                .constrained()
                .cascade_on_delete();
            table.string("ip_address").nullable();
            table.string("operating_system").nullable();
            table.string("operating_system_version").nullable();
            table.string("browser").nullable();
            table.string("browser_version").nullable();
            table.text("referer_url").nullable();
            table.string("device_type").nullable();
            table.timestamp("visited_at");
            table.timestamps();
        })
        .await
}
