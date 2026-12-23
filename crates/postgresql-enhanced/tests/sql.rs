//! The SQL every helper writes, checked without a server, and the refusals on other databases.

use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::AssertSqlSafe;
use laravel::db::{self, Connection, DatabaseManager, Direction, col};
use laravel::testing::prelude::*;
use laravel_postgresql_enhanced::prelude::*;
use laravel_postgresql_enhanced::{
    Error, Parallel, PostgresServiceProvider, Security, Volatility, all_values, any_value,
    between_symmetric, cast, full_text_search, integer_array_matches, lateral, nulls_first,
    nulls_last, uuid7, uuid7_native, with_query, zero_downtime,
};

/// A PostgreSQL connection that never connects, which is all `to_sql` needs.
fn postgres() -> Connection {
    DatabaseManager::new(&Database::default(), std::env::temp_dir())
        .connect(ConnectionConfig::new(
            "postgres://nobody@127.0.0.1:1/nothing",
        ))
        .unwrap()
}

fn sql(statements: laravel::Result<Vec<String>>) -> Vec<String> {
    statements.unwrap()
}

fn message(error: laravel::Error) -> String {
    error.to_string()
}

#[test]
fn extensions() {
    let db = postgres();
    assert_eq!(
        sql(db.postgres().create_extension("citext").to_sql()),
        ["create extension \"citext\""]
    );
    assert_eq!(
        sql(db
            .postgres()
            .create_extension_if_not_exists("hstore")
            .schema("extensions")
            .cascade()
            .to_sql()),
        ["create extension if not exists \"hstore\" schema \"extensions\" cascade"]
    );
    assert_eq!(
        sql(db
            .postgres()
            .drop_extension_if_exists(["tablefunc", "fuzzystrmatch"])
            .cascade()
            .to_sql()),
        ["drop extension if exists \"tablefunc\", \"fuzzystrmatch\" cascade"]
    );
}

#[test]
fn a_table_keeps_the_framework_columns_and_gets_postgresql_types_in_place() {
    let db = postgres();
    let statements = sql(db
        .postgres()
        .create("subscribers", |table| {
            table.id();
            table
                .case_insensitive_text("email")
                .comment("Where we write")
                .unique();
            table.string("name");
            table.identity("number").always();
            table.timestamp_tz_range("during").nullable();
            table.integer_array("tags").default(db::raw!("'{{}}'"));
            table.column("acl", "boolean").initial(false).default(true);
            table
                .tsvector("search")
                .stored_as(db::raw!("to_tsvector('simple', name)"));
            table.domain("balance", "billing.price").index();
            table.timestamps();
        })
        .to_sql());
    assert_eq!(
        statements,
        [
            "create table \"subscribers\" (\"id\" bigserial not null primary key, \"email\" citext not null, \"name\" varchar(255) not null, \"number\" bigint generated always as identity not null, \"during\" tstzrange null, \"tags\" integer[] not null default ('{}'), \"acl\" boolean not null default FALSE, \"search\" tsvector generated always as (to_tsvector('simple', name)) stored, \"balance\" \"billing\".\"price\" not null, \"created_at\" timestamp(6) without time zone null, \"updated_at\" timestamp(6) without time zone null)",
            "comment on column \"subscribers\".\"email\" is E'Where we write'",
            "alter table \"subscribers\" add constraint \"subscribers_email_unique\" unique (\"email\")",
            "alter table \"subscribers\" alter column \"acl\" set default TRUE",
            "create index \"subscribers_balance_index\" on \"subscribers\" (\"balance\")",
        ]
    );
}

#[test]
fn every_column_type() {
    let db = postgres();
    let statements = sql(db
        .postgres()
        .alter("things", |table| {
            table.integer_array("a");
            table.big_integer_range("b");
            table.big_integer_multi_range("c");
            table.date_range("d");
            table.date_multi_range("e");
            table.decimal_range("f");
            table.decimal_multi_range("g");
            table.integer_range("h");
            table.integer_multi_range("i");
            table.timestamp_range("j");
            table.timestamp_multi_range("k");
            table.timestamp_tz_range("l");
            table.timestamp_tz_multi_range("m");
            table.bit("n", 8);
            table.varbit("o", Some(16));
            table.varbit("p", None);
            table.case_insensitive_text("q");
            table.tsvector("r");
            table.inet("s");
            table.ip_network("t");
            table.macaddr("u");
            table.macaddr8("v");
            table.hstore("w");
            table.label_tree("x");
            table.xml("y");
            table.european_article_number13("z1");
            table.international_standard_book_number("z2");
            table.international_standard_book_number13("z3");
            table.international_standard_music_number("z4");
            table.international_standard_music_number13("z5");
            table.international_standard_serial_number("z6");
            table.international_standard_serial_number13("z7");
            table.universal_product_number("z8");
            table.identity("z9");
            table.column("z10", "point");
        })
        .to_sql());
    let types: Vec<&str> = statements
        .iter()
        .map(|statement| {
            statement
                .strip_prefix("alter table \"things\" add column ")
                .and_then(|definition| definition.strip_suffix(" not null"))
                .unwrap_or(statement)
        })
        .collect();
    assert_eq!(
        types,
        [
            "\"a\" integer[]",
            "\"b\" int8range",
            "\"c\" int8multirange",
            "\"d\" daterange",
            "\"e\" datemultirange",
            "\"f\" numrange",
            "\"g\" nummultirange",
            "\"h\" int4range",
            "\"i\" int4multirange",
            "\"j\" tsrange",
            "\"k\" tsmultirange",
            "\"l\" tstzrange",
            "\"m\" tstzmultirange",
            "\"n\" bit(8)",
            "\"o\" varbit(16)",
            "\"p\" varbit",
            "\"q\" citext",
            "\"r\" tsvector",
            "\"s\" inet",
            "\"t\" cidr",
            "\"u\" macaddr",
            "\"v\" macaddr8",
            "\"w\" hstore",
            "\"x\" ltree",
            "\"y\" xml",
            "\"z1\" ean13",
            "\"z2\" isbn",
            "\"z3\" isbn13",
            "\"z4\" ismn",
            "\"z5\" ismn13",
            "\"z6\" issn",
            "\"z7\" issn13",
            "\"z8\" upc",
            "\"z9\" bigint generated by default as identity",
            "\"z10\" point",
        ]
    );
}

#[test]
fn columns_change_in_place() {
    let db = postgres();
    assert_eq!(
        sql(db
            .postgres()
            .alter("users", |table| {
                table
                    .case_insensitive_text("email")
                    .compression("lz4")
                    .change()
                    .using(db::raw!("email::citext"));
                table.inet("last_ip").nullable().compression("pglz");
                table.compression("bio", "lz4");
            })
            .to_sql()),
        [
            "alter table \"users\" alter column \"email\" type citext using email::citext, alter column \"email\" set not null, alter column \"email\" drop default",
            "alter table \"users\" add column \"last_ip\" inet compression pglz null",
            "comment on column \"users\".\"email\" is null",
            "alter table \"users\" alter column \"email\" set compression lz4",
            "alter table \"users\" alter column \"bio\" set compression lz4",
        ]
    );

    let initial_change = db
        .postgres()
        .alter("users", |table| {
            table.column("admin", "boolean").change().initial(false);
        })
        .to_sql()
        .unwrap_err();
    assert!(message(initial_change).contains("`initial` fills the rows when a column is added"));

    let always = db
        .postgres()
        .alter("users", |table| {
            table.inet("ip").always();
        })
        .to_sql()
        .unwrap_err();
    assert_eq!(
        message(always),
        "`always` applies only to identity columns, not to `ip`."
    );

    let bad_type = db
        .postgres()
        .alter("users", |table| {
            table.column("x", "int; drop table users");
        })
        .to_sql()
        .unwrap_err();
    assert_eq!(
        message(bad_type),
        "The column type `int; drop table users` contains `;`."
    );
}

#[test]
fn index_options() {
    let db = postgres();
    assert_eq!(
        sql(db
            .postgres()
            .alter("users", |table| {
                table
                    .unique_index("email")
                    .filter(col("deleted_at").is_null() & col("active").eq(true))
                    .include(["first_name", "last_name"]);
                table
                    .unique_index(["user_id", "cancelled_at"])
                    .nulls_not_distinct()
                    .if_not_exists();
                table
                    .index(["(lower(email))"])
                    .name("users_email_lower_index")
                    .concurrently();
                table.index(["last_name asc nulls first", "first_name"]);
                table
                    .index("attributes jsonb_path_ops")
                    .algorithm("gin")
                    .with("fastupdate", false);
                table
                    .index("created_at")
                    .algorithm("brin")
                    .with("pages_per_range", 32);
                table.index("token").algorithm("hash");
                table.spatial_index("during").with("buffering", "auto");
                table
                    .full_text(["title", "body"])
                    .language("spanish")
                    .weight(["A", "B"]);
            })
            .to_sql()),
        [
            "create unique index \"users_email_unique\" on \"users\" (\"email\") include (\"first_name\", \"last_name\") where \"deleted_at\" is null and \"active\" = TRUE",
            "create unique index if not exists \"users_user_id_cancelled_at_unique\" on \"users\" (\"user_id\", \"cancelled_at\") nulls not distinct",
            "create index concurrently \"users_email_lower_index\" on \"users\" ((lower(email)))",
            "create index \"users_last_name_first_name_index\" on \"users\" (\"last_name\" asc nulls first, \"first_name\")",
            "create index \"users_attributes_index\" on \"users\" using gin (\"attributes\" jsonb_path_ops) with (fastupdate = off)",
            "create index \"users_created_at_index\" on \"users\" using brin (\"created_at\") with (pages_per_range = 32)",
            "create index \"users_token_index\" on \"users\" using hash (\"token\")",
            "create index \"users_during_spatialindex\" on \"users\" using gist (\"during\") with (buffering = E'auto')",
            "create index \"users_title_body_fulltext\" on \"users\" using gin ((setweight(to_tsvector('spanish', coalesce(\"title\", '')), 'A') || setweight(to_tsvector('spanish', coalesce(\"body\", '')), 'B')))",
        ]
    );

    let unnamed = db
        .postgres()
        .alter("users", |table| {
            table.index(["(lower(email))"]);
        })
        .to_sql()
        .unwrap_err();
    assert_eq!(
        message(unnamed),
        "The index on `(lower(email))` needs a name, because its name can't come from an expression."
    );
    let not_unique = db
        .postgres()
        .alter("users", |table| {
            table.index("email").nulls_not_distinct();
        })
        .to_sql()
        .unwrap_err();
    assert_eq!(
        message(not_unique),
        "`nulls_not_distinct` applies only to `unique_index`."
    );
}

#[test]
fn a_full_text_index_without_weights_is_the_frameworks() {
    let db = postgres();
    let ours = sql(db
        .postgres()
        .alter("posts", |table| {
            table.full_text(["title", "body"]);
        })
        .to_sql());
    let frameworks = sql(db
        .schema()
        .alter("posts", |table| {
            table.full_text(["title", "body"]);
        })
        .to_sql());
    assert_eq!(ours, frameworks);
}

#[test]
fn drops_and_table_options() {
    let db = postgres();
    assert_eq!(
        sql(db
            .postgres()
            .alter("analytics.events", |table| {
                table
                    .drop_index_if_exists(["user_id", "created_at"])
                    .concurrently();
                table.drop_unique_index("events_token_unique");
                table.drop_unique_index_if_exists(["token"]);
                table.drop_full_text_if_exists(["title"]);
                table.drop_spatial_index_if_exists(["area"]);
                table.drop_unique_if_exists(["email"]);
                table.drop_primary_if_exists();
                table.unlogged();
                table.logged();
                table.with("fillfactor", 90);
                table.with("autovacuum_enabled", false);
                table.reset("toast.autovacuum_enabled");
                table.row_level_security();
                table.force_row_level_security();
                table.no_force_row_level_security();
                table.disable_row_level_security();
            })
            .to_sql()),
        [
            "drop index concurrently if exists \"analytics\".\"analytics_events_user_id_created_at_index\"",
            "drop index \"analytics\".\"events_token_unique\"",
            "drop index if exists \"analytics\".\"analytics_events_token_unique\"",
            "drop index if exists \"analytics\".\"analytics_events_title_fulltext\"",
            "drop index if exists \"analytics\".\"analytics_events_area_spatialindex\"",
            "alter table \"analytics\".\"events\" drop constraint if exists \"analytics_events_email_unique\"",
            "alter table \"analytics\".\"events\" drop constraint if exists \"events_pkey\"",
            "alter table \"analytics\".\"events\" set unlogged",
            "alter table \"analytics\".\"events\" set logged",
            "alter table \"analytics\".\"events\" set (fillfactor = 90)",
            "alter table \"analytics\".\"events\" set (autovacuum_enabled = off)",
            "alter table \"analytics\".\"events\" reset (toast.autovacuum_enabled)",
            "alter table \"analytics\".\"events\" enable row level security",
            "alter table \"analytics\".\"events\" force row level security",
            "alter table \"analytics\".\"events\" no force row level security",
            "alter table \"analytics\".\"events\" disable row level security",
        ]
    );
}

#[test]
fn triggers_and_policies() {
    let db = postgres();
    assert_eq!(
        sql(db
            .postgres()
            .alter("projects", |table| {
                table.trigger(
                    "rollup_quota",
                    "update_quota_by_projects()",
                    "after insert or delete",
                );
                table
                    .trigger("audit", "audit_projects", "after update")
                    .for_each_statement()
                    .old_table("old_rows")
                    .new_table("new_rows")
                    .or_replace();
                table
                    .trigger("closed", "archive()", "before update of status")
                    .for_each_row()
                    .when_condition(
                        col("NEW.status").eq("it's closed")
                            & col("OLD.status").ne(col("NEW.status")),
                    );
                table.drop_trigger("old");
                table.drop_trigger_if_exists("older");
                table
                    .policy("access")
                    .to("app")
                    .to("public")
                    .using(db::raw!(
                        "user_id = current_setting('app.user_id', true)::bigint"
                    ));
                table
                    .policy("insert-own")
                    .restrictive()
                    .for_insert()
                    .with_check(col("user_id").eq(1));
                table
                    .alter_policy("access")
                    .to("current_user")
                    .using(col("visible").eq(true));
                table.drop_policy("access");
                table.drop_policy_if_exists("gone");
            })
            .to_sql()),
        [
            "create trigger \"rollup_quota\" after insert or delete on \"projects\" execute function update_quota_by_projects()",
            "create or replace trigger \"audit\" after update on \"projects\" referencing new table as \"new_rows\" old table as \"old_rows\" for each statement execute function audit_projects()",
            "create trigger \"closed\" before update of status on \"projects\" for each row when (NEW.\"status\" = E'it''s closed' and OLD.\"status\" <> NEW.\"status\") execute function archive()",
            "drop trigger \"old\" on \"projects\"",
            "drop trigger if exists \"older\" on \"projects\"",
            "create policy \"access\" on \"projects\" for all to \"app\", public using (user_id = current_setting('app.user_id', true)::bigint)",
            "create policy \"insert-own\" on \"projects\" as restrictive for insert with check (\"user_id\" = 1)",
            "alter policy \"access\" on \"projects\" to current_user using (\"visible\" = TRUE)",
            "drop policy \"access\" on \"projects\"",
            "drop policy if exists \"gone\" on \"projects\"",
        ]
    );

    let unconditional = db
        .postgres()
        .alter("projects", |table| {
            table
                .trigger("t", "f()", "after update")
                .when_condition(col("NEW.a").eq(1));
        })
        .to_sql()
        .unwrap_err();
    assert_eq!(
        message(unconditional),
        "The trigger `t` has a condition, which needs `for_each_row`."
    );
    let altered = db
        .postgres()
        .alter("projects", |table| {
            table.alter_policy("access").for_select();
        })
        .to_sql()
        .unwrap_err();
    assert!(message(altered).contains("drop it and create it again"));
}

#[test]
fn views() {
    let db = postgres();
    let without = db
        .table("users")
        .select(["id"])
        .filter(col("two_factor_secret").is_null() & col("role").eq("it's"));
    assert_eq!(
        sql(db
            .postgres()
            .create_view("users_without_2fa", without)
            .columns(["user_id"])
            .or_replace()
            .to_sql()),
        [
            "create or replace view \"users_without_2fa\" (\"user_id\") as select \"id\" from \"users\" where \"two_factor_secret\" is null and \"role\" = E'it''s'"
        ]
    );
    let role = "admin";
    assert_eq!(
        sql(db
            .postgres()
            .create_view(
                "admins",
                db::raw!("select * from users where role = {role}")
            )
            .to_sql()),
        ["create view \"admins\" as select * from users where role = E'admin'"]
    );
    assert_eq!(
        sql(db
            .postgres()
            .create_recursive_view(
                "countdown",
                "select 3 as n union all select n - 1 from countdown where n > 1;",
                ["n"]
            )
            .to_sql()),
        [
            "create recursive view \"countdown\" (\"n\") as select 3 as n union all select n - 1 from countdown where n > 1"
        ]
    );
    assert_eq!(
        sql(db
            .postgres()
            .create_materialized_view(
                "reporting.totals",
                AssertSqlSafe("select 1 as one".to_owned())
            )
            .columns(["one"])
            .with_no_data()
            .if_not_exists()
            .to_sql()),
        [
            "create materialized view if not exists \"reporting\".\"totals\" (\"one\") as select 1 as one with no data"
        ]
    );
    assert_eq!(
        sql(db.postgres().refresh_materialized_view("totals").to_sql()),
        ["refresh materialized view \"totals\""]
    );
    assert_eq!(
        sql(db
            .postgres()
            .refresh_materialized_view("totals")
            .concurrently()
            .to_sql()),
        ["refresh materialized view concurrently \"totals\""]
    );
    assert_eq!(
        sql(db
            .postgres()
            .refresh_materialized_view("totals")
            .with_no_data()
            .to_sql()),
        ["refresh materialized view \"totals\" with no data"]
    );
    assert_eq!(
        sql(db
            .postgres()
            .drop_view_if_exists(["a", "b"])
            .cascade()
            .to_sql()),
        ["drop view if exists \"a\", \"b\" cascade"]
    );
    assert_eq!(
        sql(db.postgres().drop_materialized_view("totals").to_sql()),
        ["drop materialized view \"totals\""]
    );

    let both = db
        .postgres()
        .refresh_materialized_view("totals")
        .concurrently()
        .with_no_data()
        .to_sql()
        .unwrap_err();
    assert!(message(both).contains("can't be emptied concurrently"));
    let unnamed = db
        .postgres()
        .create_recursive_view("countdown", "select 1", Vec::<String>::new())
        .to_sql()
        .unwrap_err();
    assert_eq!(
        message(unnamed),
        "The recursive view `countdown` needs its column names."
    );
    let two = db
        .postgres()
        .create_view("two", "select 1; select 2")
        .to_sql()
        .unwrap_err();
    assert!(message(two).contains("contains `;`"));
}

#[test]
fn functions() {
    let db = postgres();
    assert_eq!(
        sql(db
            .postgres()
            .create_function("sales_tax")
            .parameter("subtotal", "numeric")
            .returns("numeric")
            .language("sql:expression")
            .body("subtotal * 0.06")
            .volatility(Volatility::Immutable)
            .parallel(Parallel::Safe)
            .leakproof(false)
            .called_on_null(false)
            .security(Security::Invoker)
            .cost(10)
            .search_path(["pg_catalog", "public"])
            .to_sql()),
        [
            "create function \"sales_tax\"(\"subtotal\" numeric) returns numeric language sql immutable not leakproof returns null on null input security invoker parallel safe cost 10 set search_path to \"pg_catalog\", \"public\" return (subtotal * 0.06)"
        ]
    );
    assert_eq!(
        sql(db
            .postgres()
            .create_function("search_user")
            .or_replace()
            .parameter("pattern", "text")
            .returns_table([("id", "bigint"), ("email", "text")])
            .language("plpgsql")
            .body("begin return query select id, email from users where name ilike '%' || pattern || '%'; end;")
            .to_sql()),
        ["create or replace function \"search_user\"(\"pattern\" text) returns table(\"id\" bigint, \"email\" text) language plpgsql as $body$ begin return query select id, email from users where name ilike '%' || pattern || '%'; end; $body$"]
    );
    assert_eq!(
        sql(db
            .postgres()
            .create_function("one")
            .returns("integer")
            .language("sql")
            .body("select 1;")
            .volatility(Volatility::Stable)
            .to_sql()),
        [
            "create function \"one\"() returns integer language sql stable begin atomic select 1; end"
        ]
    );
    assert_eq!(
        sql(db
            .postgres()
            .create_function("quoted")
            .returns("text")
            .language("plpgsql")
            .body("begin return $body$x$body$; end;")
            .to_sql()),
        [
            "create function \"quoted\"() returns text language plpgsql as $body1$ begin return $body$x$body$; end; $body1$"
        ]
    );
    assert_eq!(
        sql(db
            .postgres()
            .drop_function("sales_tax")
            .arguments(["numeric"])
            .cascade()
            .to_sql()),
        ["drop function \"sales_tax\"(numeric) cascade"]
    );
    assert_eq!(
        sql(db.postgres().drop_function_if_exists("sales_tax").to_sql()),
        ["drop function if exists \"sales_tax\""]
    );

    let incomplete = db
        .postgres()
        .create_function("x")
        .returns("int")
        .body("select 1")
        .to_sql()
        .unwrap_err();
    assert_eq!(
        message(incomplete),
        "The function `x` needs a language; set it on the change."
    );
}

#[test]
fn domains_and_grants() {
    let db = postgres();
    assert_eq!(
        sql(db
            .postgres()
            .create_domain("price", "numeric(9, 2)")
            .check(col("VALUE").ge(0))
            .to_sql()),
        ["create domain \"price\" as numeric(9, 2) constraint \"price_check\" check (VALUE >= 0)"]
    );
    assert_eq!(
        sql(db.postgres().create_domain("billing.code", "text").to_sql()),
        ["create domain \"billing\".\"code\" as text"]
    );
    assert_eq!(
        sql(db
            .postgres()
            .change_domain_constraint("billing.price", col("value").gt(0))
            .to_sql()),
        [
            "alter domain \"billing\".\"price\" drop constraint if exists \"price_check\"",
            "alter domain \"billing\".\"price\" add constraint \"price_check\" check (\"value\" > 0)",
        ]
    );
    assert_eq!(
        sql(db.postgres().drop_domain_constraint("price").to_sql()),
        ["alter domain \"price\" drop constraint if exists \"price_check\""]
    );
    assert_eq!(
        sql(db.postgres().drop_domain(["price", "code"]).to_sql()),
        ["drop domain \"price\", \"code\""]
    );
    assert_eq!(
        sql(db.postgres().grant_connect("report's").to_sql()),
        [
            "do $body$ begin execute format('grant connect on database %I to %s', current_database(), E'\"report''s\"'); end $body$"
        ]
    );
    assert_eq!(
        sql(db
            .postgres()
            .grant_read_only("reporting")
            .schema("sales")
            .to_sql()),
        [
            "grant usage on schema \"sales\" to \"reporting\"",
            "grant select on all tables in schema \"sales\" to \"reporting\"",
        ]
    );
    assert_eq!(
        sql(db
            .postgres()
            .grant_read_write("PUBLIC")
            .include_future()
            .to_sql())
        .len(),
        5
    );
}

#[test]
fn conditions_and_orders() {
    let db = postgres();
    let text = |query: db::Builder| query.to_sql().unwrap().text().to_owned();
    assert_eq!(
        text(
            db.table("invoices")
                .filter(any_value("invoice", "like", ["RV-%", "RZ-%"]))
        ),
        "select * from \"invoices\" where \"invoice\" like any(array[$1, $2])"
    );
    assert_eq!(
        text(db.table("events").filter(
            all_values("payload", "?", ["user"]) | any_value("id", "=", Vec::<i64>::new())
        )),
        "select * from \"events\" where (\"payload\" ? all(array[$1])) or (false)"
    );
    assert_eq!(
        text(
            db.table("products")
                .filter(between_symmetric(col("price") * 2, 80, 4))
        ),
        "select * from \"products\" where (\"price\" * 2) between symmetric $1 and $2"
    );
    assert_eq!(
        text(
            db.table("products")
                .filter(integer_array_matches("products.tags", "1&(2|3)"))
        ),
        "select * from \"products\" where \"products\".\"tags\" @@ $1::query_int"
    );
    assert_eq!(
        text(
            db.table("users")
                .order_by(nulls_last("age", Direction::Desc))
                .order_by(nulls_first("name", Direction::Asc))
        ),
        "select * from \"users\" order by \"age\" desc nulls last, \"age\" asc, \"name\" asc nulls first, \"name\" asc"
    );
    assert_eq!(
        text(
            db.table("logins")
                .filter(col("ip").eq(cast("10.0.0.1", "inet")))
        ),
        "select * from \"logins\" where \"ip\" = ($1)::inet"
    );
    let bindings = db
        .table("logins")
        .filter(col("ip").eq(cast("10.0.0.1", "inet")))
        .to_sql()
        .unwrap()
        .bindings()
        .to_vec();
    let expected: db::Value<'static> = "10.0.0.1".into();
    assert_eq!(bindings, [expected]);
}

#[test]
fn full_text_search_writes_the_indexed_vector() {
    let db = postgres();
    let search = full_text_search(["title", "body"], "postgresql")
        .weight(["A", "B"])
        .language("simple");
    let query = db
        .table("posts")
        .select(("title", search.relevance().alias("rank")))
        .filter(search.clone())
        .order_by(search.clone());
    let vector = "setweight(to_tsvector('simple', coalesce(\"title\", '')), 'A') || setweight(to_tsvector('simple', coalesce(\"body\", '')), 'B')";
    assert_eq!(
        query.to_sql().unwrap().text(),
        format!(
            "select \"title\", ts_rank({vector}, plainto_tsquery('simple', $1)) as \"rank\" from \"posts\" where ({vector}) @@ plainto_tsquery('simple', $2) order by ts_rank({vector}, plainto_tsquery('simple', $3)) desc"
        )
    );
    for (search, function) in [
        (
            full_text_search(["title"], "a b").phrase(),
            "phraseto_tsquery",
        ),
        (
            full_text_search(["title"], "a -b").websearch(),
            "websearch_to_tsquery",
        ),
        (full_text_search(["title"], "a & !b").raw(), "to_tsquery"),
    ] {
        let sql = db
            .table("posts")
            .filter(search)
            .to_sql()
            .unwrap()
            .text()
            .to_owned();
        assert!(
            sql.ends_with(&format!("@@ {function}('english', $1)")),
            "{sql}"
        );
    }

    // Without weights, the search is Laravel Rust's own, which its full-text index serves.
    let ours = db
        .table("posts")
        .filter(full_text_search(["title", "body"], "x"))
        .to_sql()
        .unwrap();
    let frameworks = db
        .table("posts")
        .filter(db::search(["title", "body"], "x"))
        .to_sql()
        .unwrap();
    assert_eq!(ours.text(), frameworks.text());
}

#[test]
#[should_panic(expected = "A full-text weight is `A`, `B`, `C` or `D`, not `E`.")]
fn full_text_weights_are_letters() {
    let _ = full_text_search(["title"], "x").weight(["E"]);
}

#[laravel::test]
async fn explain_refuses_a_text_that_laravel_would_embed() {
    let error = postgres()
        .table("documents")
        .similar_to("embedding", "red shoes", 0.4)
        .explain()
        .await
        .unwrap_err();
    assert_eq!(
        message(error),
        "A text that Laravel would embed, passed to `similar_to`, `cosine_distance` or `db::vector`, can't be used with `explain`. Pass its embedding instead."
    );
}

#[test]
fn lateral_subqueries_and_named_queries() {
    let db = postgres();
    let orders = db
        .table("orders")
        .filter(col("orders.user_id").eq(col("users.id")) & col("status").eq("paid"))
        .order_by(col("price").desc())
        .limit(3);
    assert_eq!(
        db.table("users")
            .select(["users.email", "orders.*"])
            .left_join_lateral(orders.clone(), "orders")
            .to_sql()
            .unwrap()
            .text(),
        "select \"users\".\"email\", \"orders\".* from \"users\" left join lateral (select * from \"orders\" where \"orders\".\"user_id\" = \"users\".\"id\" and \"status\" = E'paid' order by \"price\" desc limit 3) as \"orders\" on true"
    );
    assert_eq!(
        db.table("users")
            .cross_join(lateral(db.table("orders").select(["id"]), "o"))
            .to_sql()
            .unwrap()
            .text(),
        "select * from \"users\" cross join lateral (select \"id\" from \"orders\") as \"o\""
    );

    let (sql, bindings) = with_query("a", db.table("x").filter(col("a").eq(1)))
        .not_materialized()
        .with("b", db.table("y").filter(col("b").eq(2) & col("c").eq(3)))
        .columns(["b", "c"])
        .select(
            db.table("a")
                .join("b", col("a.id").eq(col("b.id")))
                .filter(col("d").eq(4)),
        )
        .to_sql()
        .unwrap();
    assert_eq!(
        sql,
        "with \"a\" as not materialized (select * from \"x\" where \"a\" = $1), \"b\" (\"b\", \"c\") as (select * from \"y\" where \"b\" = $2 and \"c\" = $3) select * from \"a\" inner join \"b\" on \"a\".\"id\" = \"b\".\"id\" where \"d\" = $4"
    );
    let expected: Vec<db::Value<'static>> = [1_i64, 2, 3, 4].into_iter().map(Into::into).collect();
    assert_eq!(bindings, expected);

    // A text that Laravel embeds when its query builder runs the query can't be embedded here.
    let refused = "A text that Laravel would embed, passed to `similar_to`, `cosine_distance` or `db::vector`, can't be used with `with_query`. Pass its embedding instead.";
    assert_eq!(
        message(
            with_query(
                "near",
                db.table("documents")
                    .similar_to("embedding", "red shoes", 0.4)
            )
            .select(db.table("near"))
            .to_sql()
            .unwrap_err()
        ),
        refused
    );
    assert_eq!(
        message(
            with_query("a", "select 1")
                .select(
                    db.table("documents")
                        .similar_to("embedding", "red shoes", 0.4)
                )
                .to_sql()
                .unwrap_err()
        ),
        refused
    );
    let (sql, bindings) = with_query("a", "select 1")
        .select(
            db.table("documents")
                .similar_to("embedding", [0.5_f32, 0.25], 0.4),
        )
        .to_sql()
        .unwrap();
    assert!(
        sql.starts_with("with \"a\" as (select 1) select * from \"documents\""),
        "{sql}"
    );
    assert!(
        bindings
            .iter()
            .any(|value| matches!(value, db::Value::Text(Some(text)) if text == "[0.5,0.25]")),
        "{bindings:?}"
    );

    let (sql, _) = with_query(
        "tree",
        "select 1 as id union all select id + 1 from tree where id < 3",
    )
    .recursive()
    .search("depth first by id set path")
    .cycle("id set is_cycle using cycle_path")
    .select(db.table("tree"))
    .to_sql()
    .unwrap();
    assert_eq!(
        sql,
        "with recursive \"tree\" as (select 1 as id union all select id + 1 from tree where id < 3) search depth first by id set path cycle id set is_cycle using cycle_path select * from \"tree\""
    );
}

#[test]
fn uuid7_defaults() {
    let db = postgres();
    let statements = sql(db
        .postgres()
        .create("tokens", |table| {
            table.uuid("id").default(uuid7()).primary();
            table.uuid("other").default(uuid7_native());
        })
        .to_sql());
    assert!(statements[0].contains("\"id\" uuid not null default (encode(set_bit(set_bit(overlay(uuid_send(gen_random_uuid())"), "{}", statements[0]);
    assert!(
        statements[0].contains("\"other\" uuid not null default (uuidv7())"),
        "{}",
        statements[0]
    );
}

fn sqlite() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(PostgresServiceProvider);
        })
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", "sqlite::memory:")
        .create()
}

#[laravel::test]
async fn every_helper_refuses_another_database() -> laravel::Result<()> {
    let app = sqlite();
    app.scope(async || {
        let db = db::default_connection()?;
        let refused = |error: laravel::Error, what: &str| {
            assert_eq!(
                error.downcast_ref::<Error>(),
                Some(&Error::NotPostgres {
                    what: what.to_owned(),
                    driver: "SQLite".to_owned(),
                }),
                "{error}"
            );
        };
        refused(
            db.postgres()
                .create_view("v", "select 1")
                .to_sql()
                .unwrap_err(),
            "create_view",
        );
        refused(
            db.postgres()
                .create_view("v", "select 1")
                .await
                .unwrap_err(),
            "create_view",
        );
        refused(
            db.postgres().create_extension("citext").await.unwrap_err(),
            "create_extension",
        );
        refused(
            db.postgres()
                .create("t", |table| {
                    table.case_insensitive_text("email");
                })
                .await
                .unwrap_err(),
            "create",
        );
        refused(
            db.postgres()
                .refresh_materialized_view("v")
                .await
                .unwrap_err(),
            "refresh_materialized_view",
        );
        refused(db::table("users").explain().await.unwrap_err(), "explain");
        refused(
            with_query("a", "select 1")
                .select(db::table("a"))
                .get::<i64>()
                .await
                .unwrap_err(),
            "with_query",
        );
        refused(
            db::transaction(async |tx| zero_downtime(tx, async |_| Ok(())).await)
                .await
                .unwrap_err(),
            "zero_downtime",
        );
        Ok::<_, laravel::Error>(())
    })
    .await?;

    app.command("postgres:vacuum")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains(
            "postgres:vacuum runs only on PostgreSQL, and this connection is SQLite.",
        );
    app.command("postgres:refresh totals")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("postgres:refresh runs only on PostgreSQL");
    Ok(())
}

#[laravel::test]
async fn the_provider_reads_and_checks_the_settings() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(PostgresServiceProvider);
        })
        .with_env("POSTGRES_ZERO_DOWNTIME_TIMEOUT", "2.5")
        .with_env("POSTGRES_ZERO_DOWNTIME_LOCK_TIMEOUT", "0.25")
        .create();
    app.boot().await.unwrap();
    let config = app
        .config()
        .section::<laravel_postgresql_enhanced::PostgresConfig>()
        .clone();
    assert_eq!(
        config.zero_downtime_timeout,
        std::time::Duration::from_millis(2500)
    );
    assert_eq!(
        config.zero_downtime_lock_timeout,
        Some(std::time::Duration::from_millis(250))
    );

    let broken = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(PostgresServiceProvider);
        })
        .with_env("POSTGRES_ZERO_DOWNTIME_TIMEOUT", "0")
        .create();
    let error = broken.boot().await.unwrap_err();
    assert!(
        error.to_string().contains(
            "POSTGRES_ZERO_DOWNTIME_TIMEOUT must be a number of seconds greater than zero"
        ),
        "{error}"
    );
}
