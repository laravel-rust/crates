use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("short_urls", |table| {
            table.id();
            table.text("destination_url");
            table.string("url_key").unique();
            table.string("default_short_url");
            table.boolean("single_use").default(false);
            table.boolean("forward_query_params").default(false);
            table.boolean("track_visits").default(true);
            table.integer("redirect_status_code").default(301);
            table.boolean("track_ip_address").default(false);
            table.boolean("track_operating_system").default(false);
            table.boolean("track_operating_system_version").default(false);
            table.boolean("track_browser").default(false);
            table.boolean("track_browser_version").default(false);
            table.boolean("track_referer_url").default(false);
            table.boolean("track_device_type").default(false);
            table.timestamp("activated_at").nullable();
            table.timestamp("deactivated_at").nullable();
            table.timestamps();
        })
        .await
}
