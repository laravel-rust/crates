//! The crate against a real PostgreSQL server.
//!
//! These tests run when `LARAVEL_PGSQL_TEST_URL` names a database on PostgreSQL 15 or later, such
//! as `postgres://app:secret@127.0.0.1:5432/pgsql_tests`, whose role owns the database, may create
//! databases, and isn't a superuser, so row level security applies to it. A role named
//! `app_reader` must exist for the grants. Without the variable, every test passes without doing
//! anything.
//!
//! Most tests boot an application that refreshes the database with the migrations in
//! `tests/app/database/migrations`, which use the crate the way an application would, and check
//! the catalogs and how the objects behave. The tests of what can't run in a transaction work on
//! the configured database itself, with names of their own, and clean up.

use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{
    self, AssertSqlSafe, Connection, DatabaseManager, Direction, FromRow, col, values,
};
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_postgresql_enhanced::prelude::*;
use laravel_postgresql_enhanced::{
    Error, PostgresServiceProvider, ZeroDowntime, all_values, any_value, between_symmetric, cast,
    full_text_search, integer_array_matches, nulls_last, uuid7, with_query, zero_downtime,
};
use std::time::{Duration, Instant};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

fn url() -> Option<String> {
    std::env::var("LARAVEL_PGSQL_TEST_URL")
        .ok()
        .filter(|url| !url.is_empty())
}

fn configure(url: &str) -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_providers(|providers| {
            providers.add(PostgresServiceProvider);
        })
        .with_env("DB_CONNECTION", "pgsql")
        .with_env("DATABASE_URL", url)
}

/// An application whose test runs in a refreshed database with the test migrations.
fn migrated() -> Option<Application> {
    let url = url()?;
    Some(
        configure(&url)
            .with_migrations(migrations())
            .refresh_database()
            .create(),
    )
}

/// An application on the configured database itself, where statements commit as they run.
fn direct() -> Option<Application> {
    let url = url()?;
    Some(configure(&url).create())
}

/// A name no other run uses, for objects a direct test makes and removes.
fn unique(prefix: &str) -> String {
    format!(
        "{prefix}_{}",
        &laravel::str::uuid().simple().to_string()[..8]
    )
}

async fn text(sql: &'static str) -> laravel::Result<String> {
    Ok(db::default_connection()?
        .query(sql)
        .scalar::<String>()
        .await?
        .unwrap_or_default())
}

async fn texts(connection: &Connection, sql: String) -> laravel::Result<Vec<String>> {
    let rows = connection.query(AssertSqlSafe(sql)).select().await?;
    rows.iter().map(|row| row.try_get::<String>(0)).collect()
}

async fn count(sql: &'static str) -> laravel::Result<i64> {
    Ok(db::default_connection()?
        .query(sql)
        .scalar::<i64>()
        .await?
        .unwrap_or_default())
}

#[laravel::test]
async fn extensions_domains_and_functions_are_created() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let extensions = texts(
            &db::default_connection()?,
            "select extname::text from pg_extension where extname <> 'plpgsql' order by 1".into(),
        )
        .await?;
        assert_eq!(extensions, ["btree_gist", "citext", "hstore", "intarray", "isn", "ltree"]);

        assert_eq!(text("select sales_tax(100)::text").await?, "6.00");
        assert_eq!(
            text("select provolatile::text || proparallel::text from pg_proc where proname = 'sales_tax'").await?,
            "is"
        );
        // PostgreSQL 14 and later store a function written as one expression as a standard body.
        assert_eq!(
            count("select count(*) from pg_proc where proname = 'sales_tax' and prosqlbody is not null").await?,
            1
        );

        assert_eq!(
            text("select pg_get_constraintdef(oid) from pg_constraint where conname = 'price_check'").await?,
            "CHECK ((VALUE >= (0)::numeric))"
        );
        let negative = db::query!("select (-1)::price").statement().await.unwrap_err();
        assert!(db::is_check_violation(&negative), "{negative}");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn columns_have_postgresql_types_in_order() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let columns = texts(
            &db::default_connection()?,
            "select attname || ' ' || format_type(atttypid, atttypmod) || case when attnotnull then ' not null' else '' end \
             || case attidentity when 'a' then ' identity always' when 'd' then ' identity' else '' end \
             || case attgenerated when 's' then ' generated' else '' end \
             from pg_attribute where attrelid = 'subscribers'::regclass and attnum > 0 and not attisdropped order by attnum"
                .into(),
        )
        .await?;
        assert_eq!(
            columns,
            [
                "id bigint not null",
                "email citext not null",
                "name character varying(255) not null",
                "number bigint not null identity always",
                "balance price not null",
                "last_ip inet",
                "network cidr",
                "device macaddr",
                "settings hstore",
                "path ltree",
                "tags integer[] not null",
                "seats int4range",
                "active_during tstzrange",
                "slots int4multirange",
                "flags bit(4)",
                "mask bit varying",
                "profile xml",
                "isbn isbn13",
                "bio text",
                "search tsvector generated",
                "deleted_at timestamp(6) without time zone",
                "created_at timestamp(6) without time zone",
                "updated_at timestamp(6) without time zone",
            ]
        );
        assert_eq!(
            text("select array_to_string(reloptions, ',') from pg_class where relname = 'subscribers'").await?,
            "fillfactor=90"
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn indexes_have_their_postgresql_options() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let connection = db::default_connection()?;
        let definition = async |name: &str| -> laravel::Result<String> {
            let definition = connection
                .query("select indexdef from pg_indexes where indexname = $1")
                .bind(name)
                .scalar::<String>()
                .await?;
            Ok(definition.unwrap_or_else(|| panic!("there's no index {name}")))
        };

        assert_eq!(
            definition("subscribers_email_unique").await?,
            "CREATE UNIQUE INDEX subscribers_email_unique ON public.subscribers USING btree (email) INCLUDE (name) WHERE (deleted_at IS NULL)"
        );
        assert_eq!(
            definition("subscribers_name_deleted_at_unique").await?,
            "CREATE UNIQUE INDEX subscribers_name_deleted_at_unique ON public.subscribers USING btree (name, deleted_at) NULLS NOT DISTINCT"
        );
        assert_eq!(
            definition("subscribers_lower_name_index").await?,
            "CREATE INDEX subscribers_lower_name_index ON public.subscribers USING btree (lower((name)::text))"
        );
        assert_eq!(
            definition("subscribers_name_desc_index").await?,
            "CREATE INDEX subscribers_name_desc_index ON public.subscribers USING btree (name DESC NULLS LAST)"
        );
        assert_eq!(
            definition("subscribers_tags_index").await?,
            "CREATE INDEX subscribers_tags_index ON public.subscribers USING gin (tags) WITH (fastupdate=off)"
        );
        assert_eq!(
            definition("subscribers_active_during_spatialindex").await?,
            "CREATE INDEX subscribers_active_during_spatialindex ON public.subscribers USING gist (active_during)"
        );
        let full_text = definition("subscribers_name_bio_fulltext").await?;
        assert!(full_text.contains("USING gin"), "{full_text}");
        assert!(full_text.contains("setweight(to_tsvector('english'::regconfig"), "{full_text}");
        assert!(full_text.contains("'A'::\"char\"") && full_text.contains("'B'::\"char\""), "{full_text}");

        // The zero-downtime migration's indexes.
        assert_eq!(
            definition("projects_subscriber_id_price_index").await?,
            "CREATE INDEX projects_subscriber_id_price_index ON public.projects USING btree (subscriber_id, price)"
        );
        // A materialized view takes a unique index, as a concurrent refresh needs.
        assert_eq!(
            definition("project_totals_subscriber_id_unique").await?,
            "CREATE UNIQUE INDEX project_totals_subscriber_id_unique ON public.project_totals USING btree (subscriber_id)"
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_partial_unique_index_lets_a_deleted_address_return() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        db::query!("insert into subscribers (email, name) values ('Sara@Example.com', 'Sara')")
            .statement()
            .await?;
        // citext compares without case, so the unique index sees the same address.
        let error = db::query!(
            "insert into subscribers (email, name) values ('sara@example.com', 'Sara L')"
        )
        .statement()
        .await
        .unwrap_err();
        assert!(db::is_unique_violation(&error), "{error}");

        db::query!("update subscribers set deleted_at = now()")
            .statement()
            .await?;
        db::query!("insert into subscribers (email, name) values ('sara@example.com', 'Sara L')")
            .statement()
            .await?;
        assert_eq!(count("select count(*) from subscribers").await?, 2);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn nulls_not_distinct_treats_null_as_a_value() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        db::query!("insert into subscribers (email, name) values ('a@example.com', 'Alex')")
            .statement()
            .await?;
        let error =
            db::query!("insert into subscribers (email, name) values ('b@example.com', 'Alex')")
                .statement()
                .await
                .unwrap_err();
        assert!(db::is_unique_violation(&error), "{error}");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_row_trigger_runs_when_its_condition_holds() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        db::query!("insert into subscribers (email, name, updated_at) values ('t@example.com', 'Tom', '2000-01-01')")
            .statement()
            .await?;
        db::query!("update subscribers set bio = 'no name change'").statement().await?;
        assert_eq!(text("select updated_at::date::text from subscribers").await?, "2000-01-01");

        db::query!("update subscribers set name = 'Thomas'").statement().await?;
        assert_eq!(
            text("select (updated_at::date = current_date)::text from subscribers").await?,
            "true"
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_statement_trigger_sees_the_inserted_rows() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        db::table("projects")
            .insert([
                values! { title: "One", price: 10 },
                values! { title: "Two", price: 200 },
                values! { title: "Three", price: 300 },
            ])
            .await?;
        assert_eq!(
            count("select inserted::bigint from project_counts").await?,
            3
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn row_level_security_shows_a_tenant_its_rows() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        db::query!("select set_config('app.tenant', 'acme', true)").select().await?;
        db::table("invoices").insert(values! { tenant: "acme", total: 10 }).await?;
        let error = db::table("invoices")
            .insert(values! { tenant: "globex", total: 20 })
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("violates row-level security policy"),
            "{error}"
        );
        assert_eq!(db::table("invoices").count().await?, 1);

        db::query!("select set_config('app.tenant', 'globex', true)").select().await?;
        assert_eq!(db::table("invoices").count().await?, 0);

        let policies = texts(
            &db::default_connection()?,
            "select policyname || ' ' || cmd || ' ' || coalesce(qual, '-') || ' ' || coalesce(with_check, '-') from pg_policies where tablename = 'invoices' order by 1".into(),
        )
        .await?;
        assert_eq!(
            policies,
            [
                "invoices_insert_of_tenant INSERT - ((tenant)::text = current_setting('app.tenant'::text, true))",
                "invoices_of_tenant ALL ((tenant)::text = current_setting('app.tenant'::text, true)) -",
            ]
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn grants_let_another_role_read() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        assert_eq!(
            text("select concat_ws(' ', has_table_privilege('app_reader', 'invoices', 'select'), has_table_privilege('app_reader', 'invoices', 'insert'))").await?,
            "t f"
        );
        assert_eq!(
            count("select count(*) from pg_database, aclexplode(datacl) acl where datname = current_database() and acl.grantee = 'app_reader'::regrole and acl.privilege_type = 'CONNECT'").await?,
            1
        );
        assert_eq!(
            count("select count(*) from pg_default_acl, aclexplode(defaclacl) acl where acl.grantee = 'app_reader'::regrole and acl.privilege_type = 'SELECT'").await?,
            1
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn views_and_materialized_views_select_their_queries() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        db::table("projects")
            .insert([
                values! { subscriber_id: 1, title: "Cheap", price: 10 },
                values! { subscriber_id: 1, title: "Dear", price: 200 },
                values! { subscriber_id: 2, title: "Dearer", price: 300 },
            ])
            .await?;
        let titles: Vec<String> = db::table("expensive_projects")
            .order_by("id")
            .pluck("title")
            .await?;
        assert_eq!(titles, ["Dear", "Dearer"]);
        assert_eq!(
            text("select pg_get_viewdef('expensive_projects')")
                .await?
                .trim(),
            "SELECT id,\n    title,\n    price\n   FROM projects\n  WHERE (price > 100);"
        );
        let countdown: Vec<i64> = db::table("countdown").pluck("n").await?;
        assert_eq!(countdown, [3, 2, 1]);

        // Created without data, the materialized view can't be read until it's refreshed.
        let unread = db::table("project_totals").count().await.unwrap_err();
        assert!(
            unread.to_string().contains("has not been populated"),
            "{unread}"
        );

        let connection = db::default_connection()?;
        connection
            .postgres()
            .refresh_materialized_view("project_totals")
            .await?;
        assert_eq!(db::table("project_totals").count().await?, 2);

        db::table("projects")
            .insert(values! { subscriber_id: 3, title: "New", price: 5 })
            .await?;
        connection
            .postgres()
            .refresh_materialized_view("project_totals")
            .concurrently()
            .await?;
        assert_eq!(db::table("project_totals").count().await?, 3);

        connection
            .postgres()
            .refresh_materialized_view("project_totals")
            .with_no_data()
            .await?;
        assert!(db::table("project_totals").count().await.is_err());
        Ok(())
    })
    .await
}

#[laravel::test]
async fn initial_values_fill_the_rows_that_exist() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let existing = texts(
            &db::default_connection()?,
            "select concat_ws(' ', name, acl_admin, acl_read) from members order by id".into(),
        )
        .await?;
        assert_eq!(existing, ["First f f", "Second f f"]);

        let defaults = texts(
            &db::default_connection()?,
            "select column_name || ' ' || coalesce(column_default, 'none') from information_schema.columns where table_name = 'members' and column_name like 'acl%' order by 1".into(),
        )
        .await?;
        assert_eq!(defaults, ["acl_admin none", "acl_read true"]);

        db::table("members").insert(values! { name: "Third", acl_admin: true }).await?;
        assert_eq!(
            text("select concat_ws(' ', acl_admin, acl_read) from members where name = 'Third'").await?,
            "t t"
        );
        assert_eq!(
            text("select attcompression::text from pg_attribute where attrelid = 'members'::regclass and attname = 'nickname'").await?,
            "l"
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn zero_downtime_sets_and_restores_the_timeouts() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let during = db::transaction(async |tx| {
            ZeroDowntime::new()
                .timeout(Duration::from_secs(3))
                .lock_timeout(Duration::from_millis(250))
                .run(tx, async |tx| {
                    let row = tx
                        .query("select current_setting('statement_timeout') || ' ' || current_setting('lock_timeout')")
                        .scalar::<String>()
                        .await?;
                    Ok(row.unwrap_or_default())
                })
                .await
        })
        .await?;
        assert_eq!(during, "3s 250ms");
        assert_eq!(
            text("select current_setting('statement_timeout') || ' ' || current_setting('lock_timeout')").await?,
            "0 0"
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_zero_downtime_migration_that_runs_too_long_rolls_back() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let started = Instant::now();
        let error = db::transaction(async |tx| {
            ZeroDowntime::new()
                .timeout(Duration::from_millis(300))
                .run(tx, async |tx| {
                    tx.query("insert into members (name, acl_admin) values ('Doomed', true)")
                        .statement()
                        .await?;
                    tx.query("select pg_sleep(5)").select().await?;
                    Ok(())
                })
                .await
        })
        .await
        .unwrap_err();
        assert!(
            matches!(
                error.downcast_ref::<Error>(),
                Some(Error::ZeroDowntimeTimeout(300))
            ),
            "{error}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(
            count("select count(*) from members where name = 'Doomed'").await?,
            0
        );

        // The default limit is the configuration's: one second.
        let error = db::transaction(async |tx| {
            zero_downtime(tx, async |tx| {
                tx.query("select pg_sleep(3)").select().await?;
                Ok(())
            })
            .await
        })
        .await
        .unwrap_err();
        assert!(
            matches!(
                error.downcast_ref::<Error>(),
                Some(Error::ZeroDowntimeTimeout(1000))
            ),
            "{error}"
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn explain_returns_the_plan() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let query = db::table("subscribers").filter(col("email").eq("sara@example.com"));
        let plan = query.explain().await?;
        assert!(plan.contains("Output:"), "{plan}");
        assert!(plan.contains("Planning Time"), "{plan}");
        assert!(!plan.contains("Execution Time"), "{plan}");

        let analyzed = query.explain().analyze().await?;
        assert!(analyzed.contains("actual time="), "{analyzed}");
        assert!(analyzed.contains("Execution Time"), "{analyzed}");
        assert_eq!(
            query.explain().to_sql()?,
            "explain (settings true, summary true, verbose true) select * from \"subscribers\" where \"email\" = $1"
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn any_all_and_between_symmetric_filter_rows() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        db::table("projects")
            .insert([
                values! { title: "RV-1", price: 10 },
                values! { title: "RZ-2", price: 50 },
                values! { title: "RX-3", price: 90 },
            ])
            .await?;
        let titles = |query: db::Builder| async move {
            let titles: Vec<String> = query.order_by("id").pluck("title").await?;
            Ok::<_, laravel::Error>(titles)
        };

        assert_eq!(
            titles(db::table("projects").filter(any_value("title", "like", ["RV-%", "RZ-%"])))
                .await?,
            ["RV-1", "RZ-2"]
        );
        assert_eq!(
            titles(db::table("projects").filter(all_values("title", "not like", ["RV-%", "RZ-%"])))
                .await?,
            ["RX-3"]
        );
        assert_eq!(
            titles(db::table("projects").filter(any_value("price", ">", [80_i64, 1000]))).await?,
            ["RX-3"]
        );
        assert!(
            titles(db::table("projects").filter(any_value("title", "=", Vec::<String>::new())))
                .await?
                .is_empty()
        );
        assert_eq!(
            titles(db::table("projects").filter(between_symmetric("price", 60, 5))).await?,
            ["RV-1", "RZ-2"]
        );
        assert_eq!(
            titles(db::table("projects").filter(!between_symmetric(col("price") * 2, 200, 30)))
                .await?,
            ["RV-1"]
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn integer_arrays_match_intarray_queries() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        for (email, tags) in [
            ("a@x.com", "{3,4,5}"),
            ("b@x.com", "{3,4,6,7}"),
            ("c@x.com", "{3,4,6}"),
        ] {
            db::table("subscribers")
                .insert(values! { email: email, name: email, tags: cast(tags, "integer[]") })
                .await?;
        }
        let emails: Vec<String> = db::table("subscribers")
            .filter(integer_array_matches("tags", "3&4&(5|6)&!7"))
            .order_by("email")
            .pluck("email")
            .await?;
        assert_eq!(emails, ["a@x.com", "c@x.com"]);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn nulls_last_orders_and_uses_the_index() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        db::table("projects")
            .insert([
                values! { title: "Young", price: 1, age: 1 },
                values! { title: "Unknown", price: 1, age: None::<i64> },
                values! { title: "Old", price: 1, age: 9 },
            ])
            .await?;
        let query = db::table("projects").order_by(nulls_last("age", Direction::Desc));
        let titles: Vec<String> = query.clone().pluck("title").await?;
        assert_eq!(titles, ["Old", "Young", "Unknown"]);

        db::query!("set local enable_seqscan = off")
            .statement()
            .await?;
        let plan = query.select(["age"]).explain().await?;
        assert!(
            plan.contains("Index Only Scan using projects_age_index"),
            "{plan}"
        );
        assert!(!plan.contains("Sort"), "{plan}");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn weighted_full_text_search_ranks_and_uses_the_index() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        db::table("subscribers")
            .insert([
                values! { email: "bio@x.com", name: "Sam", bio: "writes about postgresql" },
                values! { email: "name@x.com", name: "Postgresql Pat", bio: "writes about rust" },
                values! { email: "none@x.com", name: "Kim", bio: "writes about cooking" },
            ])
            .await?;
        let search = full_text_search(["name", "bio"], "postgresql").weight(["A", "B"]);
        let emails: Vec<String> = db::table("subscribers")
            .filter(search.clone())
            .order_by(search.clone())
            .pluck("email")
            .await?;
        // A match in the name weighs more than one in the bio.
        assert_eq!(emails, ["name@x.com", "bio@x.com"]);

        let ranks: Vec<f64> = db::table("subscribers")
            .select([search.relevance().alias("rank")])
            .filter(search.clone())
            .order_by(col("rank").desc())
            .pluck("rank")
            .await?;
        assert!(ranks[0] > ranks[1], "{ranks:?}");

        let websearch = full_text_search(["name", "bio"], "writes -rust -cooking")
            .weight(["A", "B"])
            .websearch();
        let emails: Vec<String> = db::table("subscribers")
            .filter(websearch)
            .pluck("email")
            .await?;
        assert_eq!(emails, ["bio@x.com"]);

        db::query!("set local enable_seqscan = off")
            .statement()
            .await?;
        let plan = db::table("subscribers").filter(search).explain().await?;
        assert!(plan.contains("subscribers_name_bio_fulltext"), "{plan}");
        Ok(())
    })
    .await
}

#[derive(Debug, FromRow, PartialEq)]
struct TopProject {
    email: String,
    title: Option<String>,
}

#[laravel::test]
async fn lateral_joins_read_the_outer_row() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let first = db::table("subscribers")
            .insert_get_id(values! { email: "one@x.com", name: "One" }, "id")
            .await?;
        db::table("subscribers")
            .insert(values! { email: "two@x.com", name: "Two" })
            .await?;
        db::table("projects")
            .insert([
                values! { subscriber_id: first, title: "Small", price: 1 },
                values! { subscriber_id: first, title: "Large", price: 30 },
                values! { subscriber_id: first, title: "Medium", price: 20 },
            ])
            .await?;
        let top = db::table("projects")
            .select(["title"])
            .filter(col("projects.subscriber_id").eq(col("subscribers.id")))
            .order_by(col("price").desc())
            .limit(2);
        let rows: Vec<TopProject> = db::table("subscribers")
            .select(["subscribers.email", "top.title"])
            .left_join_lateral(top.clone(), "top")
            .order_by("subscribers.id")
            .get()
            .await?;
        let expected = |email: &str, title: Option<&str>| TopProject {
            email: email.to_owned(),
            title: title.map(str::to_owned),
        };
        assert_eq!(
            rows,
            [
                expected("one@x.com", Some("Large")),
                expected("one@x.com", Some("Medium")),
                expected("two@x.com", None),
            ]
        );

        let crossed: Vec<TopProject> = db::table("subscribers")
            .select(["subscribers.email", "top.title"])
            .cross_join_lateral(top, "top")
            .get()
            .await?;
        assert_eq!(crossed.len(), 2);
        Ok(())
    })
    .await
}

#[derive(Debug, FromRow, PartialEq)]
struct Total {
    subscriber_id: i64,
    total: i64,
}

#[derive(Debug, FromRow, PartialEq)]
struct Node {
    id: i64,
    depth: i64,
    is_cycle: bool,
}

#[laravel::test]
async fn named_queries_feed_the_select() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        db::table("projects")
            .insert([
                values! { subscriber_id: 1, title: "A", price: 10 },
                values! { subscriber_id: 1, title: "B", price: 20 },
                values! { subscriber_id: 2, title: "C", price: 5 },
            ])
            .await?;
        let totals = db::table("projects")
            .select(("subscriber_id", col("price").sum().alias("total")))
            .filter(col("price").gt(1))
            .group_by(["subscriber_id"]);
        let query = with_query("totals", totals).materialized().select(
            db::table("totals")
                .select(["subscriber_id", "total"])
                .filter(col("total").gt(10))
                .order_by("subscriber_id"),
        );
        let (sql, bindings) = query.to_sql()?;
        assert!(sql.starts_with("with \"totals\" as materialized (select"), "{sql}");
        assert!(sql.contains("\"price\" > $1") && sql.ends_with("\"total\" > $2 order by \"subscriber_id\" asc"), "{sql}");
        assert_eq!(bindings.len(), 2);
        let rows: Vec<Total> = query.get().await?;
        assert_eq!(rows, [Total { subscriber_id: 1, total: 30 }]);

        // A recursive query over a graph with a loop, stopped by `cycle`.
        let graph = with_query(
            "walk",
            "select 1::bigint as id, 0::bigint as depth union all select (walk.id % 3) + 1, walk.depth + 1 from walk",
        )
        .recursive()
        .cycle("id set is_cycle using path")
        .select(db::table("walk").select(["id", "depth", "is_cycle"]).order_by("depth"));
        let nodes: Vec<Node> = graph.get().await?;
        assert_eq!(
            nodes,
            [
                Node { id: 1, depth: 0, is_cycle: false },
                Node { id: 2, depth: 1, is_cycle: false },
                Node { id: 3, depth: 2, is_cycle: false },
                Node { id: 1, depth: 3, is_cycle: true },
            ]
        );
        Ok(())
    })
    .await
}

#[derive(Debug, FromRow)]
struct Typed {
    #[db(json)]
    tags: Vec<i32>,
    seats_from: i32,
    seats_to: i32,
    seats: String,
    #[db(json)]
    settings: std::collections::BTreeMap<String, Option<String>>,
    path: String,
    email: String,
    last_ip: String,
    slots: String,
}

#[laravel::test]
async fn casts_write_postgresql_types_and_selects_read_them_as_json_and_text() -> laravel::Result<()>
{
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        db::table("subscribers")
            .insert(values! {
                email: "Typed@Example.com",
                name: "Typed",
                tags: cast("{1,2,3}", "integer[]"),
                seats: cast("[1,10)", "int4range"),
                settings: cast("theme => dark", "hstore"),
                path: cast("top.science", "ltree"),
                last_ip: cast("192.168.0.1", "inet"),
                slots: cast("{[1,3), [5,7)}", "int4multirange"),
            })
            .await?;

        let row: Typed = db::table("subscribers")
            .select((
                db::raw!("to_jsonb(tags)").alias("tags"),
                db::raw!("lower(seats)").alias("seats_from"),
                db::raw!("upper(seats)").alias("seats_to"),
                db::raw!("seats::text").alias("seats"),
                db::raw!("hstore_to_jsonb(settings)").alias("settings"),
                db::raw!("path::text").alias("path"),
                "email",
                db::raw!("last_ip::text").alias("last_ip"),
                db::raw!("slots::text").alias("slots"),
            ))
            .first()
            .await?
            .expect("the row was inserted");
        assert_eq!(row.tags, [1, 2, 3]);
        assert_eq!((row.seats_from, row.seats_to), (1, 10));
        assert_eq!(row.seats, "[1,10)");
        assert_eq!(row.settings.get("theme"), Some(&Some("dark".to_owned())));
        assert_eq!(row.path, "top.science");
        assert_eq!(row.email, "Typed@Example.com");
        assert_eq!(row.last_ip, "192.168.0.1/32");
        assert_eq!(row.slots, "{[1,3),[5,7)}");

        // A citext column compares without case once the value is cast to citext.
        let found = db::table("subscribers")
            .filter(col("email").eq(cast("typed@example.com", "citext")))
            .count()
            .await?;
        assert_eq!(found, 1);
        let found = db::table("subscribers")
            .filter(col("last_ip").eq(cast("192.168.0.1", "inet")))
            .count()
            .await?;
        assert_eq!(found, 1);
        Ok(())
    })
    .await
}

/// The README's type that reads an `ltree` column as it is, with Laravel Rust 0.6's `db::Decode`.
#[derive(Debug, Clone, PartialEq)]
struct LabelPath(String);

impl db::Decode for LabelPath {
    fn decode(row: &db::Row, index: usize) -> laravel::Result<Self> {
        let column = row.raw(index)?;

        match (column.type_name, column.bytes) {
            ("ltree", [1, path @ ..]) => Ok(Self(std::str::from_utf8(path)?.to_owned())),
            (name, _) => Err(laravel::Error::msg(format!(
                "can't read `{name}` as a label path"
            ))),
        }
    }
}

impl From<&LabelPath> for db::Value<'_> {
    fn from(path: &LabelPath) -> Self {
        path.0.clone().into()
    }
}

impl From<LabelPath> for db::Value<'_> {
    fn from(path: LabelPath) -> Self {
        path.0.into()
    }
}

#[derive(FromRow)]
struct AsTheyAre {
    path: LabelPath,
    last_ip: std::net::IpAddr,
}

#[laravel::test]
async fn strings_write_postgresql_types_and_rust_types_read_them_as_they_are() -> laravel::Result<()>
{
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        // PostgreSQL reads a string as the type of the column it is written to.
        db::table("subscribers")
            .insert(values! {
                email: "Plain@Example.com",
                name: "Plain",
                tags: "{1,2,3}",
                seats: "[1,10)",
                settings: "theme => dark",
                path: "top.science",
                last_ip: "192.168.0.1",
                slots: "{[1,3), [5,7)}",
            })
            .await?;
        assert_eq!(
            text("select tags::text || seats::text || slots::text || (settings -> 'theme') from subscribers").await?,
            "{1,2,3}[1,10){[1,3),[5,7)}dark"
        );

        // And as the type of the column it is compared with: a citext without regard to case.
        for (column, value) in [
            ("last_ip", "192.168.0.1"),
            ("path", "top.science"),
            ("seats", "[1,10)"),
            ("tags", "{1,2,3}"),
            ("email", "PLAIN@EXAMPLE.COM"),
        ] {
            let found = db::table("subscribers")
                .filter(col(column).eq(value))
                .count()
                .await?;
            assert_eq!(found, 1, "{column}");
        }

        // An inet reads into an IpAddr, and an ltree into a type that decodes its bytes.
        let row: AsTheyAre = db::table("subscribers")
            .select(("path", "last_ip"))
            .filter(col("path").eq(LabelPath("top.science".to_owned())))
            .first()
            .await?
            .expect("the row was inserted");
        assert_eq!(row.path, LabelPath("top.science".to_owned()));
        assert_eq!(row.last_ip.to_string(), "192.168.0.1");
        let address: std::net::IpAddr = "192.168.0.1".parse()?;
        let found = db::table("subscribers")
            .filter(col("last_ip").eq(address))
            .count()
            .await?;
        assert_eq!(found, 1);

        // A String reads neither, which is why the selects above turn them into text.
        let unread = db::table("subscribers")
            .value::<String>("last_ip")
            .await
            .unwrap_err();
        assert!(unread.to_string().contains("inet"), "{unread}");

        // A value in a select list has no column to take its type from: a cast gives it one.
        let network = cast("192.168.0.0/24", "cidr");
        let network: Option<String> = db::table("subscribers")
            .select((db::raw!("{network}::text").alias("network"),))
            .value("network")
            .await?;
        assert_eq!(network.as_deref(), Some("192.168.0.0/24"));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn uuid7_makes_time_ordered_version_7_uuids() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let connection = db::default_connection()?;
        connection
            .postgres()
            .create("tokens", |table| {
                table.uuid("id").default(uuid7()).primary();
                table.string("name");
            })
            .await?;
        for name in ["first", "second", "third"] {
            db::table("tokens").insert(values! { name: name }).await?;
            laravel::task::sleep(Duration::from_millis(3)).await;
        }
        let ids = texts(&connection, "select id::text from tokens order by id".into()).await?;
        let names = texts(&connection, "select name from tokens order by id".into()).await?;
        assert_eq!(names, ["first", "second", "third"]);
        for id in &ids {
            assert_eq!(&id[14..15], "7", "{id}");
            assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"), "{id}");
        }
        let milliseconds = texts(
            &connection,
            "select abs(extract(epoch from now()) * 1000 - ('x' || substr(replace(id::text, '-', ''), 1, 12))::bit(48)::bigint)::bigint::text from tokens".into(),
        )
        .await?;
        for difference in milliseconds {
            assert!(difference.parse::<i64>().unwrap() < 60_000, "{difference}");
        }
        Ok(())
    })
    .await
}

#[laravel::test]
async fn concurrently_refuses_to_run_in_a_transaction() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let error = db::transaction(async |tx| {
            tx.postgres()
                .alter("projects", |table| {
                    table.index("title").concurrently();
                })
                .await
        })
        .await
        .unwrap_err();
        assert_eq!(
            error.downcast_ref::<Error>(),
            Some(&Error::InTransaction("`concurrently`".to_owned()))
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn domain_checks_change_and_drop() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let connection = db::default_connection()?;
        connection
            .postgres()
            .change_domain_constraint("price", col("VALUE").ge(10))
            .await?;
        assert_eq!(
            text(
                "select pg_get_constraintdef(oid) from pg_constraint where conname = 'price_check'"
            )
            .await?,
            "CHECK ((VALUE >= (10)::numeric))"
        );
        // The subscribers' balances default to 0, which the new check refuses.
        let error = db::table("subscribers")
            .insert(values! { email: "d@x.com", name: "D" })
            .await
            .unwrap_err();
        assert!(db::is_check_violation(&error), "{error}");

        connection
            .postgres()
            .drop_domain_constraint("price")
            .await?;
        db::query!("select (-5)::price").statement().await?;

        connection
            .postgres()
            .create_domain("license_plate", "text")
            .check(db::raw!("VALUE ~ '^[A-Z]{{2}}-[0-9]+$'"))
            .await?;
        db::query!("select 'AB-123'::license_plate")
            .statement()
            .await?;
        assert!(
            db::query!("select 'ab-123'::license_plate")
                .statement()
                .await
                .is_err()
        );
        connection
            .postgres()
            .drop_domain_if_exists(["license_plate", "nothing"])
            .await?;
        assert_eq!(
            count("select count(*) from pg_type where typname = 'license_plate'").await?,
            0
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn objects_drop() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let connection = db::default_connection()?;
        connection.postgres().drop_view("expensive_projects").await?;
        connection.postgres().drop_view_if_exists(["expensive_projects", "countdown"]).await?;
        connection.postgres().drop_materialized_view("project_totals").await?;
        connection.postgres().drop_function("sales_tax").arguments(["numeric"]).await?;
        connection.postgres().drop_function_if_exists("sales_tax").await?;
        assert_eq!(
            count("select count(*) from pg_class where relname in ('expensive_projects', 'countdown', 'project_totals')").await?,
            0
        );
        assert_eq!(count("select count(*) from pg_proc where proname = 'sales_tax'").await?, 0);
        let missing = connection.postgres().drop_view("expensive_projects").await.unwrap_err();
        assert!(missing.to_string().contains("does not exist"), "{missing}");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn table_options_change() -> laravel::Result<()> {
    let Some(app) = migrated() else { return Ok(()) };
    app.scope(async || {
        let connection = db::default_connection()?;
        connection
            .postgres()
            .alter("subscribers", |table| {
                table.unlogged();
                table.reset("fillfactor");
                table.with("autovacuum_analyze_scale_factor", 0.02);
                table.drop_trigger("subscribers_touch");
                table.drop_unique_index(["email"]);
                table.drop_index_if_exists("subscribers_lower_name_index");
                table.drop_full_text_if_exists(["name", "bio"]);
                table.drop_spatial_index_if_exists(["active_during"]);
                table.drop_unique_index_if_exists("nothing");
                table.drop_primary_if_exists();
                table.compression("bio", "lz4");
            })
            .await?;
        assert_eq!(
            text("select relpersistence::text || ' ' || array_to_string(reloptions, ',') from pg_class where relname = 'subscribers'").await?,
            "u autovacuum_analyze_scale_factor=0.02"
        );
        let indexes = texts(
            &connection,
            "select indexname::text from pg_indexes where tablename = 'subscribers' order by 1".into(),
        )
        .await?;
        assert_eq!(
            indexes,
            ["subscribers_name_deleted_at_unique", "subscribers_name_desc_index", "subscribers_tags_index"]
        );
        assert_eq!(count("select count(*) from pg_trigger where tgname = 'subscribers_touch'").await?, 0);

        connection
            .postgres()
            .alter("invoices", |table| {
                table.alter_policy("invoices_of_tenant").to("app_reader");
                table.drop_policy("invoices_insert_of_tenant");
                table.drop_policy_if_exists("nothing");
                table.no_force_row_level_security();
                table.disable_row_level_security();
            })
            .await?;
        assert_eq!(
            text("select array_to_string(roles, ',') from pg_policies where policyname = 'invoices_of_tenant'").await?,
            "app_reader"
        );
        assert_eq!(
            text("select concat_ws(' ', relrowsecurity, relforcerowsecurity) from pg_class where relname = 'invoices'").await?,
            "f f"
        );

        connection
            .postgres()
            .alter("subscribers", |table| {
                table.logged();
                table
                    .trigger("subscribers_touch", "touch_updated_at()", "before update")
                    .for_each_row()
                    .or_replace();
                table
                    .trigger("subscribers_touch", "touch_updated_at()", "before insert or update")
                    .for_each_row()
                    .or_replace();
            })
            .await?;
        assert_eq!(
            text("select pg_get_triggerdef(oid) from pg_trigger where tgname = 'subscribers_touch'").await?,
            "CREATE TRIGGER subscribers_touch BEFORE INSERT OR UPDATE ON public.subscribers FOR EACH ROW EXECUTE FUNCTION touch_updated_at()"
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn indexes_build_and_drop_concurrently() -> laravel::Result<()> {
    let Some(app) = direct() else { return Ok(()) };
    app.scope(async || {
        let table = unique("concurrent");
        let connection = db::default_connection()?;
        connection
            .postgres()
            .create(&table, |blueprint| {
                blueprint.id();
                blueprint.string("email");
            })
            .await?;
        let built = connection
            .postgres()
            .alter(&table, |blueprint| {
                blueprint.unique_index("email").concurrently();
            })
            .await;
        let valid = texts(
            &connection,
            format!("select indisvalid::text from pg_index where indexrelid = '{table}_email_unique'::regclass"),
        )
        .await;
        let dropped = connection
            .postgres()
            .alter(&table, |blueprint| {
                blueprint.drop_unique_index(["email"]).concurrently();
            })
            .await;
        let remaining = texts(
            &connection,
            format!("select indexname::text from pg_indexes where tablename = '{table}' order by 1"),
        )
        .await;
        connection.schema().drop(&table).await?;

        built?;
        assert_eq!(valid?, ["true"]);
        dropped?;
        assert_eq!(remaining?, [format!("{table}_pkey")]);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn commands_vacuum_analyze_and_refresh() -> laravel::Result<()> {
    let Some(app) = direct() else { return Ok(()) };
    let table = unique("vacuumed");
    let view = unique("totals");
    app.scope(async || {
        let connection = db::default_connection()?;
        connection
            .postgres()
            .create(&table, |blueprint| {
                blueprint.id();
                blueprint.integer("amount");
            })
            .await?;
        connection
            .query(AssertSqlSafe(format!(
                "insert into \"{table}\" (amount) select generate_series(1, 100)"
            )))
            .statement()
            .await?;
        connection
            .postgres()
            .create_materialized_view(
                &view,
                AssertSqlSafe(format!(
                    "select 1 as id, sum(amount) as total from \"{table}\""
                )),
            )
            .await?;
        connection
            .postgres()
            .alter(&view, |blueprint| {
                blueprint.unique_index("id");
            })
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await?;

    let vacuumed = app
        .command(&format!("postgres:vacuum {table} --analyze"))
        .await;
    let analyzed = app.command(&format!("postgres:analyze {table}")).await;
    let refreshed = app
        .command(&format!("postgres:refresh {view} --concurrently"))
        .await;
    let refused = app.command("postgres:vacuum --database nowhere").await;

    let stats = app
        .scope(async || {
            let connection = db::default_connection()?;
            connection.query("select pg_stat_clear_snapshot()").select().await?;
            let stats = texts(
                &connection,
                format!(
                    "select concat_ws(' ', last_vacuum is not null, last_analyze is not null) from pg_stat_user_tables where relname = '{table}'"
                ),
            )
            .await;
            connection.postgres().drop_materialized_view(view.as_str()).await?;
            connection.schema().drop(&table).await?;
            stats
        })
        .await?;

    vacuumed
        .assert_successful()
        .assert_error_output_contains(&format!("Vacuumed and analyzed {table} in"));
    analyzed
        .assert_successful()
        .assert_error_output_contains(&format!("Analyzed {table}"));
    refreshed
        .assert_successful()
        .assert_error_output_contains(&format!("Refreshed {view}"));
    refused.assert_exit_code(1);
    assert_eq!(stats, ["t t"]);
    Ok(())
}

#[laravel::test]
async fn zero_downtime_gives_up_waiting_for_a_lock() -> laravel::Result<()> {
    let Some(app) = direct() else { return Ok(()) };
    app.scope(async || {
        let table = unique("locked");
        let connection = db::default_connection()?;
        connection
            .postgres()
            .create(&table, |blueprint| {
                blueprint.id();
            })
            .await?;

        // Another session holds the table while the migration wants to change it: a second
        // connection to the same database, whose transaction stays open around the attempt.
        let other = DatabaseManager::new(&Database::default(), "/tmp").connect(
            ConnectionConfig::new(url().expect("the test has a database")),
        )?;
        let (migrated, waited) = other
            .transaction(async |holder| {
                holder
                    .query(AssertSqlSafe(format!(
                        "lock table \"{table}\" in access exclusive mode"
                    )))
                    .statement()
                    .await?;

                let started = Instant::now();
                let migrated = connection
                    .transaction(async |tx| {
                        ZeroDowntime::new()
                            .timeout(Duration::from_secs(10))
                            .lock_timeout(Duration::from_millis(200))
                            .run(tx, async |tx| {
                                tx.postgres()
                                    .alter(&table, |blueprint| {
                                        blueprint.string("name").nullable();
                                    })
                                    .await
                            })
                            .await
                    })
                    .await;
                Ok((migrated, started.elapsed()))
            })
            .await?;
        connection.schema().drop(&table).await?;

        let error = migrated.unwrap_err();
        assert!(error.to_string().contains("lock timeout"), "{error}");
        assert!(waited < Duration::from_secs(5), "{waited:?}");
        Ok(())
    })
    .await
}
