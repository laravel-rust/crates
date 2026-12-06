use laravel::db::{self, AnyTransaction, col};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create("subscribers", |table| {
            table.id();
            table.case_insensitive_text("email");
            table.string("name");
            table.identity("number").always();
            table.domain("balance", "price").default(0);
            table.inet("last_ip").nullable();
            table.ip_network("network").nullable();
            table.macaddr("device").nullable();
            table.hstore("settings").nullable();
            table.label_tree("path").nullable();
            table.integer_array("tags").default(db::raw!("'{{}}'"));
            table.integer_range("seats").nullable();
            table.timestamp_tz_range("active_during").nullable();
            table.integer_multi_range("slots").nullable();
            table.bit("flags", 4).nullable();
            table.varbit("mask", None).nullable();
            table.xml("profile").nullable();
            table.international_standard_book_number13("isbn").nullable();
            table.text("bio").nullable();
            table
                .tsvector("search")
                .stored_as(db::raw!("to_tsvector('simple', coalesce(name, ''))"));
            table.timestamp("deleted_at").nullable();
            table.timestamps();

            table
                .unique_index("email")
                .filter(col("deleted_at").is_null())
                .include(["name"]);
            table.unique_index(["name", "deleted_at"]).nulls_not_distinct();
            table.index(["(lower(name))"]).name("subscribers_lower_name_index");
            table.index(["name desc nulls last"]).name("subscribers_name_desc_index");
            table.index("tags").algorithm("gin").with("fastupdate", false);
            table.spatial_index("active_during");
            table.full_text(["name", "bio"]).weight(["A", "B"]);
            table.with("fillfactor", 90);
            table
                .trigger("subscribers_touch", "touch_updated_at()", "before update")
                .for_each_row()
                .when_condition(col("NEW.name").ne(col("OLD.name")));
        })
        .await
}
