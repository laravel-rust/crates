//! The crate against real databases: trees, graphs with cycles, running totals, models, and
//! inserts, updates and deletes.
//!
//! Every scenario runs on SQLite. It runs on PostgreSQL, MySQL and MariaDB too when
//! `LARAVEL_CTE_TEST_POSTGRES_URL`, `LARAVEL_CTE_TEST_MYSQL_URL` and `LARAVEL_CTE_TEST_MARIADB_URL`
//! name a database whose user may create tables, such as
//! `mariadb://app:secret@127.0.0.1:3306/cte_tests`. Without a variable, that database's tests pass
//! without doing anything.
//!
//! Each test boots an application that refreshes its database with the migrations in
//! `tests/app/database/migrations`, fills the tables, and runs one scenario in the test's
//! transaction.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::db::{self, AnyQuery, FromRow, col};
use laravel::model::{HasMany, model};
use laravel::stream::TryStreamExt as _;
use laravel::testing::prelude::*;
use laravel::time::civil::{Date, date};
use laravel_query_cte::prelude::*;
use laravel_query_cte::{Error, values};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Database {
    Sqlite,
    Postgres,
    MySql,
    MariaDb,
}

impl Database {
    fn url(self) -> Option<String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let variable = match self {
            // A file each, so that tests don't wait for each other's write lock.
            Self::Sqlite => {
                return Some(format!(
                    "sqlite://{}/query-cte-{}.sqlite?mode=rwc",
                    env!("CARGO_TARGET_TMPDIR"),
                    NEXT.fetch_add(1, Ordering::SeqCst)
                ));
            }
            Self::Postgres => "LARAVEL_CTE_TEST_POSTGRES_URL",
            Self::MySql => "LARAVEL_CTE_TEST_MYSQL_URL",
            Self::MariaDb => "LARAVEL_CTE_TEST_MARIADB_URL",
        };
        std::env::var(variable).ok().filter(|url| !url.is_empty())
    }
}

/// An application on `database` with the test tables, or `None` when its URL isn't set.
fn app(database: Database) -> Option<Application> {
    let url = database.url()?;
    Some(
        Application::configure()
            .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
            .with_env("DB_CONNECTION", "tests")
            .with_env("DATABASE_URL", url)
            .with_migrations(migrations())
            .refresh_database()
            .create(),
    )
}

/// Run `scenario` on `database`, after filling the tables.
async fn run(
    database: Database,
    scenario: impl AsyncFnOnce(Database) -> laravel::Result<()>,
) -> laravel::Result<()> {
    let Some(app) = app(database) else {
        return Ok(());
    };
    app.scope(async || {
        seed().await?;
        scenario(database).await
    })
    .await
}

/// Each scenario as a test on each database.
macro_rules! scenarios {
    ($($scenario:ident),* $(,)?) => {
        mod sqlite {
            $(#[laravel::test] async fn $scenario() -> laravel::Result<()> { super::run(super::Database::Sqlite, super::$scenario).await })*
        }
        mod postgres {
            $(#[laravel::test] async fn $scenario() -> laravel::Result<()> { super::run(super::Database::Postgres, super::$scenario).await })*
        }
        mod mysql {
            $(#[laravel::test] async fn $scenario() -> laravel::Result<()> { super::run(super::Database::MySql, super::$scenario).await })*
        }
        mod mariadb {
            $(#[laravel::test] async fn $scenario() -> laravel::Result<()> { super::run(super::Database::MariaDb, super::$scenario).await })*
        }
    };
}

scenarios!(
    expressions_are_read_by_name,
    recursive_expressions_count,
    trees_are_walked_down_and_up,
    graphs_with_cycles_stop,
    running_totals_add_up,
    materialized_hints_are_kept_where_the_database_has_them,
    a_union_reads_the_expressions,
    models_are_read_from_an_expression,
    reading_methods_run_the_expressions,
    inserts_take_rows_from_expressions,
    updates_read_expressions,
    deletes_read_expressions,
    statements_run_in_the_open_transaction,
);

/// A category of the catalog, in a tree.
#[model]
pub struct Category {
    /// The key.
    pub id: i64,
    /// The category above this one.
    pub parent_id: Option<i64>,
    /// The name.
    pub name: String,
    /// The products in the category.
    #[has_many]
    pub products: HasMany<Product>,
}

/// A product of the catalog.
#[model]
pub struct Product {
    /// The key.
    pub id: i64,
    /// The category it's in.
    pub category_id: i64,
    /// The name.
    pub name: String,
}

#[derive(Debug, PartialEq, FromRow)]
struct Node {
    id: i64,
    name: String,
    depth: i64,
}

#[derive(Debug, PartialEq, FromRow)]
struct User {
    id: i64,
    name: String,
}

async fn seed() -> laravel::Result<()> {
    let categories = [
        (1, None, "Electronics"),
        (2, Some(1), "Computers"),
        (3, Some(1), "Phones"),
        (4, Some(2), "Laptops"),
        (5, Some(2), "Desktops"),
        (6, None, "Books"),
        (7, Some(6), "Fiction"),
    ];
    db::table("categories")
        .insert(
            categories
                .into_iter()
                .map(|(id, parent_id, name): (i64, Option<i64>, &str)| db::values! { id: id, parent_id: parent_id, name: name })
                .collect::<Vec<_>>(),
        )
        .await?;
    db::table("products")
        .insert([
            db::values! { id: 1, category_id: 4, name: "Ultrabook" },
            db::values! { id: 2, category_id: 4, name: "Gaming laptop" },
            db::values! { id: 3, category_id: 3, name: "Smartphone" },
            db::values! { id: 4, category_id: 7, name: "Novel" },
        ])
        .await?;
    // 1 -> 2 -> 3 -> 1 is a cycle, and 3 -> 4 -> 5 leaves it.
    db::table("edges")
        .insert([
            db::values! { id: 1, source: 1, target: 2 },
            db::values! { id: 2, source: 2, target: 3 },
            db::values! { id: 3, source: 3, target: 1 },
            db::values! { id: 4, source: 3, target: 4 },
            db::values! { id: 5, source: 4, target: 5 },
        ])
        .await?;
    db::table("payments")
        .insert([
            db::values! { id: 1, paid_on: date(2026, 1, 1), amount: 100 },
            db::values! { id: 2, paid_on: date(2026, 1, 2), amount: 250 },
            db::values! { id: 3, paid_on: date(2026, 1, 3), amount: -50 },
            db::values! { id: 4, paid_on: date(2026, 1, 4), amount: 400 },
        ])
        .await?;
    db::table("users")
        .insert([
            db::values! { id: 1, name: "Taylor", active: true, followers: 10 },
            db::values! { id: 2, name: "Abigail", active: true, followers: 20 },
            db::values! { id: 3, name: "James", active: false, followers: 30 },
        ])
        .await?;
    db::table("posts")
        .insert([
            db::values! { id: 1, user_id: 1, title: "First", views: 0 },
            db::values! { id: 2, user_id: 2, title: "Second", views: 0 },
            db::values! { id: 3, user_id: 3, title: "Third", views: 0 },
        ])
        .await?;
    Ok(())
}

/// The message of the crate's error inside a framework error.
fn crate_error(error: &laravel::Error) -> Option<&Error> {
    error.downcast_ref::<Error>()
}

async fn expressions_are_read_by_name(_: Database) -> laravel::Result<()> {
    let ids: Vec<i64> = db::table("u")
        .select(["u.id"])
        .join("p", col("p.user_id").eq(col("u.id")))
        .filter(col("p.title").ne("Third"))
        .order_by("u.id")
        .with_expression("u", db::table("users"))
        .with_expression("p", db::table("posts"))
        .get()
        .await?;
    assert_eq!(ids, [1, 2]);

    // An expression may read the ones before it, and its values stay bound parameters.
    let names: Vec<String> = db::table("popular")
        .order_by("name")
        .with_expression("active", db::table("users").filter(col("active").eq(true)))
        .with_expression(
            "popular",
            db::table("active").filter(col("followers").ge(15)),
        )
        .pluck("name")
        .await?;
    assert_eq!(names, ["Abigail"]);
    Ok(())
}

async fn recursive_expressions_count(_: Database) -> laravel::Result<()> {
    let numbers: Vec<i64> = db::table("numbers")
        .order_by("number")
        .with_recursive_expression(
            "numbers",
            "select 1 union all select number + 1 from numbers where number < 3",
        )
        .columns(["number"])
        .pluck("number")
        .await?;
    assert_eq!(numbers, [1, 2, 3]);

    let (from, to) = (5, 8);
    let numbers: Vec<i64> = db::table("numbers")
        .order_by("number")
        .with_recursive_expression(
            "numbers",
            db::raw!("select {from} union all select number + 1 from numbers where number < {to}"),
        )
        .columns(["number"])
        .pluck("number")
        .await?;
    assert_eq!(numbers, [5, 6, 7, 8]);
    Ok(())
}

async fn trees_are_walked_down_and_up(_: Database) -> laravel::Result<()> {
    // Down from Electronics, counting the depth. The depth is added as SQL, so that PostgreSQL
    // gives both halves of the union the same type.
    let descendants = db::union_all([
        db::table("categories")
            .select(("id", "name", db::raw!("0").alias("depth")))
            .filter(col("id").eq(1)),
        db::table("categories")
            .select((
                "categories.id",
                "categories.name",
                db::raw!("tree.depth + 1").alias("depth"),
            ))
            .join("tree", col("tree.id").eq(col("categories.parent_id"))),
    ]);
    let nodes: Vec<Node> = db::table("tree")
        .order_by("depth")
        .order_by("name")
        .with_recursive_expression("tree", descendants)
        .get()
        .await?;
    let found: Vec<(&str, i64)> = nodes
        .iter()
        .map(|node| (node.name.as_str(), node.depth))
        .collect();
    assert_eq!(
        found,
        [
            ("Electronics", 0),
            ("Computers", 1),
            ("Phones", 1),
            ("Desktops", 2),
            ("Laptops", 2)
        ]
    );
    assert_eq!(nodes[0].id, 1);

    // Up from Laptops to its root.
    let ancestors = db::union_all([
        db::table("categories").filter(col("id").eq(4)),
        db::table("categories")
            .select(["categories.*"])
            .join("tree", col("categories.id").eq(col("tree.parent_id"))),
    ]);
    let mut path: Vec<String> = db::table("tree")
        .with_recursive_expression("tree", ancestors)
        .pluck("name")
        .await?;
    path.sort();
    assert_eq!(path, ["Computers", "Electronics", "Laptops"]);
    Ok(())
}

async fn graphs_with_cycles_stop(database: Database) -> laravel::Result<()> {
    let reachable = |all| {
        let start = db::table("edges")
            .select(["target"])
            .filter(col("source").eq(1));
        let step = db::table("edges")
            .select(["edges.target"])
            .join("reach", col("reach.node").eq(col("edges.source")));
        if all {
            db::union_all([start, step])
        } else {
            db::union([start, step])
        }
    };

    // Everywhere: `union` drops the rows the recursion has already found, so it ends.
    let nodes: Vec<i64> = db::table("reach")
        .order_by("node")
        .with_recursive_expression("reach", reachable(false))
        .columns(["node"])
        .pluck("node")
        .await?;
    assert_eq!(nodes, [1, 2, 3, 4, 5]);

    // Cycle detection follows `union all` and stops where a node repeats.
    let detected = db::table("reach")
        .with_recursive_expression_and_cycle_detection("reach", reachable(true), ["node"])
        .columns(["node"]);
    match database {
        Database::Postgres => {
            #[derive(FromRow)]
            struct Reached {
                node: i64,
                is_cycle: bool,
            }
            let rows: Vec<Reached> = detected
                .clone()
                .scope(|query| query.select(["node", "is_cycle"]))
                .get()
                .await?;
            // PostgreSQL keeps the row that closes the cycle, and marks it.
            assert_eq!(rows.len(), 6);
            let mut nodes: Vec<i64> = rows
                .iter()
                .filter(|row| !row.is_cycle)
                .map(|row| row.node)
                .collect();
            nodes.sort_unstable();
            assert_eq!(nodes, [1, 2, 3, 4, 5]);
            assert_eq!(
                rows.iter()
                    .filter(|row| row.is_cycle)
                    .map(|row| row.node)
                    .collect::<Vec<_>>(),
                [2]
            );

            // The mark and the path take other names, and the path reads as text.
            let marked: Vec<(i64, bool, String)> = detected
                .cycle_mark("seen")
                .cycle_path("trail")
                .scope(|query| {
                    query
                        .select(("node", "seen", db::raw!("trail::text").alias("trail")))
                        .filter(col("seen").eq(true))
                })
                .get()
                .await?;
            assert_eq!(marked, [(2, true, "{(2),(3),(1),(2)}".to_owned())]);
        }
        Database::MariaDb => {
            // MariaDB leaves out the row that would close the cycle.
            let mut nodes: Vec<i64> = detected.pluck("node").await?;
            nodes.sort_unstable();
            assert_eq!(nodes, [1, 2, 3, 4, 5]);
        }
        Database::MySql | Database::Sqlite => {
            let error = detected.pluck::<i64, _>("node").await.unwrap_err();
            assert!(
                matches!(crate_error(&error), Some(Error::Unsupported { .. })),
                "{error}"
            );
        }
    }
    Ok(())
}

async fn running_totals_add_up(_: Database) -> laravel::Result<()> {
    #[derive(Debug, PartialEq, FromRow)]
    struct Total {
        paid_on: Date,
        amount: i64,
        total: i64,
    }

    // Number the payments, then add each one to the total of the one before it.
    let numbered = db::table("payments").select((
        "paid_on",
        "amount",
        db::raw!("row_number() over (order by paid_on)").alias("n"),
    ));
    let totals = db::union_all([
        db::table("numbered")
            .select(["n", "paid_on", "amount", "amount"])
            .filter(col("n").eq(1)),
        db::table("numbered")
            .select((
                "numbered.n",
                "numbered.paid_on",
                "numbered.amount",
                db::raw!("totals.total + numbered.amount"),
            ))
            .join("totals", col("numbered.n").eq(col("totals.n") + 1)),
    ]);
    let totals: Vec<Total> = db::table("totals")
        .select(["paid_on", "amount", "total"])
        .order_by("n")
        .with_expression("numbered", numbered)
        .with_recursive_expression("totals", totals)
        .columns(["n", "paid_on", "amount", "total"])
        .get()
        .await?;
    let running: Vec<(i64, i64)> = totals.iter().map(|row| (row.amount, row.total)).collect();
    assert_eq!(running, [(100, 100), (250, 350), (-50, 300), (400, 700)]);
    assert_eq!(totals[3].paid_on, date(2026, 1, 4));
    Ok(())
}

async fn materialized_hints_are_kept_where_the_database_has_them(
    database: Database,
) -> laravel::Result<()> {
    let query = db::table("u")
        .select(["u.id"])
        .order_by("u.id")
        .with_materialized_expression("u", db::table("users"))
        .with_non_materialized_expression("p", db::table("posts"));
    let sql = query.to_sql()?;
    let hinted = matches!(database, Database::Postgres | Database::Sqlite);
    assert_eq!(
        sql.text().contains("as materialized ("),
        hinted,
        "{}",
        sql.text()
    );
    assert_eq!(
        sql.text().contains("as not materialized ("),
        hinted,
        "{}",
        sql.text()
    );

    let ids: Vec<i64> = query.get().await?;
    assert_eq!(ids, [1, 2, 3]);
    Ok(())
}

async fn a_union_reads_the_expressions(_: Database) -> laravel::Result<()> {
    let ids: Vec<i64> = db::union_all([
        db::table("u").select(["id"]).filter(col("id").eq(1)),
        db::table("u").select(["id"]).filter(col("id").eq(2)),
    ])
    .order_by("id")
    .with_expression("u", db::table("users"))
    .get()
    .await?;
    assert_eq!(ids, [1, 2]);
    Ok(())
}

async fn models_are_read_from_an_expression(_: Database) -> laravel::Result<()> {
    let subtree = || {
        db::union_all([
            db::table("categories").filter(col("id").eq(2)),
            db::table("categories")
                .select(["categories.*"])
                .join("tree", col("tree.id").eq(col("categories.parent_id"))),
        ])
    };

    // The model reads the expression under its own table's name.
    let mut categories: Vec<Category> = Category::from_expression("tree")
        .order_by(Category::id)
        .with_recursive_expression("tree", subtree())
        .get()
        .await?;
    let names: Vec<&str> = categories
        .iter()
        .map(|category| category.name.as_str())
        .collect();
    assert_eq!(names, ["Computers", "Laptops", "Desktops"]);

    // Relations load afterwards.
    categories.load(Category::products).await?;
    assert_eq!(categories[1].products.len(), 2);
    assert!(categories[0].products.is_empty());

    // A model query of the table may filter by the expression, and keeps every column of the
    // model first even with a join.
    let in_tree = Category::query()
        .join("tree", col("tree.id").eq(Category::id))
        .filter(Category::name.ne("Desktops"))
        .order_by(Category::id)
        .with_recursive_expression("tree", subtree());
    let categories: Vec<Category> = in_tree.get().await?;
    assert_eq!(
        categories
            .iter()
            .map(|category| category.id)
            .collect::<Vec<_>>(),
        [2, 4]
    );
    assert_eq!(in_tree.count().await?, 2);
    assert!(in_tree.exists().await?);
    assert_eq!(
        in_tree.first().await?.map(|category| category.name),
        Some("Computers".to_owned())
    );

    let page = in_tree.paginate(1).await?;
    assert_eq!(page.total(), 2);
    assert_eq!(page.items().len(), 1);

    let streamed: Vec<Category> = in_tree.cursor().try_collect().await?;
    assert_eq!(streamed.len(), 2);
    Ok(())
}

async fn reading_methods_run_the_expressions(_: Database) -> laravel::Result<()> {
    let active = || {
        db::table("u")
            .order_by("id")
            .with_expression("u", db::table("users").filter(col("active").eq(true)))
    };

    assert_eq!(active().count().await?, 2);
    assert!(active().exists().await?);
    assert!(
        !active()
            .scope(|query| query.filter(col("id").gt(5)))
            .exists()
            .await?
    );
    assert_eq!(
        active().first::<User>().await?,
        Some(User {
            id: 1,
            name: "Taylor".to_owned()
        })
    );
    assert_eq!(
        active().value::<String, _>("name").await?,
        Some("Taylor".to_owned())
    );
    assert_eq!(
        active().pluck::<String, _>("name").await?,
        ["Taylor", "Abigail"]
    );
    assert_eq!(
        active()
            .scope(|query| query.filter(col("id").eq(2)))
            .sole::<User>()
            .await?
            .name,
        "Abigail"
    );

    let none = active()
        .scope(|query| query.filter(col("id").eq(9)))
        .sole::<User>()
        .await
        .unwrap_err();
    assert!(none.is::<db::RecordNotFound>(), "{none}");
    let several = active().sole::<User>().await.unwrap_err();
    assert!(several.is::<db::MultipleRecordsFound>(), "{several}");

    let streamed: Vec<User> = active().cursor().try_collect().await?;
    assert_eq!(streamed.len(), 2);

    let page = active().paginate::<User>(1).await?;
    assert_eq!(page.total(), 2);
    assert_eq!(page.items()[0].name, "Taylor");

    let query: AnyQuery<'static> = active().into_query();
    assert_eq!(query.select().await?.len(), 2);
    Ok(())
}

async fn inserts_take_rows_from_expressions(_: Database) -> laravel::Result<()> {
    let inserted = db::table("profiles")
        .with_expression(
            "u",
            db::table("users")
                .select(["id", "name"])
                .filter(col("active").eq(true)),
        )
        .insert_using(["user_id", "name"], db::table("u"))
        .await?;
    assert_eq!(inserted, 2);
    let names: Vec<String> = db::table("profiles")
        .order_by("user_id")
        .pluck("name")
        .await?;
    assert_eq!(names, ["Taylor", "Abigail"]);

    // A recursive expression can make the rows.
    let inserted = db::table("profiles")
        .with_recursive_expression(
            "numbers",
            "select 100 union all select number + 1 from numbers where number < 102",
        )
        .columns(["number"])
        .insert_using(
            ["user_id", "name"],
            db::table("numbers").select(("number", db::raw!("'generated'"))),
        )
        .await?;
    assert_eq!(inserted, 3);
    assert_eq!(
        db::table("profiles")
            .filter(col("name").eq("generated"))
            .count()
            .await?,
        3
    );
    Ok(())
}

async fn updates_read_expressions(database: Database) -> laravel::Result<()> {
    let update = db::table("posts")
        .with_expression("u", db::table("users").filter(col("id").gt(1)))
        .update(values! { views: db::raw!("(select count(*) from u)") })
        .await;
    if database == Database::MariaDb {
        let error = update.unwrap_err();
        assert!(
            matches!(crate_error(&error), Some(Error::Unsupported { .. })),
            "{error}"
        );
        return Ok(());
    }
    assert_eq!(update?, 3);
    assert_eq!(
        db::table("posts")
            .order_by("id")
            .pluck::<i64>("views")
            .await?,
        [2, 2, 2]
    );

    // The filter reads the expression too.
    let updated = db::table("posts")
        .filter(col("user_id").is_in(db::table("inactive").select(["id"])))
        .with_expression(
            "inactive",
            db::table("users").filter(col("active").eq(false)),
        )
        .update(values! { views: col("views") + 10, title: "Archived" })
        .await?;
    assert_eq!(updated, 1);
    let rows: Vec<(i64, String)> = db::table("posts")
        .select(["views", "title"])
        .order_by("id")
        .get()
        .await?;
    assert_eq!(rows[2], (12, "Archived".to_owned()));
    assert_eq!(rows[0], (2, "First".to_owned()));
    Ok(())
}

async fn deletes_read_expressions(database: Database) -> laravel::Result<()> {
    let delete = db::table("posts")
        .filter(col("user_id").is_in(db::table("u").select(["id"])))
        .with_expression("u", db::table("users").filter(col("id").gt(1)))
        .delete()
        .await;
    if database == Database::MariaDb {
        let error = delete.unwrap_err();
        assert!(
            matches!(crate_error(&error), Some(Error::Unsupported { .. })),
            "{error}"
        );
        return Ok(());
    }
    assert_eq!(delete?, 2);
    assert_eq!(db::table("posts").pluck::<i64>("user_id").await?, [1]);

    // An alias works on every database, MySQL's own form included.
    let deleted = db::table("posts as p")
        .filter(col("p.user_id").is_in(db::table("u").select(["id"])))
        .with_expression("u", db::table("users"))
        .delete()
        .await?;
    assert_eq!(deleted, 1);
    Ok(())
}

async fn statements_run_in_the_open_transaction(_: Database) -> laravel::Result<()> {
    let rolled_back: laravel::Result<()> = db::transaction(async |_| {
        db::table("profiles")
            .with_expression("u", db::table("users").select(["id", "name"]))
            .insert_using(["user_id", "name"], db::table("u"))
            .await?;
        // The transaction sees its own insert, through an expression as well.
        let seen = db::table("p")
            .with_expression("p", db::table("profiles"))
            .count()
            .await?;
        assert_eq!(seen, 3);
        Err(laravel::Error::msg("roll it back"))
    })
    .await;
    assert!(rolled_back.is_err());
    assert_eq!(db::table("profiles").count().await?, 0);
    Ok(())
}

/// An empty SQLite database for this process, which no other test uses.
fn empty_sqlite(name: &str) -> String {
    let file = format!(
        "{}/query-cte-{name}-{}.sqlite",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id()
    );
    let _ = std::fs::remove_file(&file);
    format!("sqlite://{file}?mode=rwc")
}

/// An application on an empty SQLite database, with a second connection, `reporting`, to
/// another.
fn reporting_app() -> Application {
    let reporting = empty_sqlite("reporting");
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env("DB_CONNECTION", "tests")
        .with_env("DATABASE_URL", empty_sqlite("default"))
        .with_config(move |config, _| {
            config.database.add_connection(
                "reporting",
                laravel::config::database::ConnectionConfig::new(reporting.clone()),
            );
        })
        .create()
}

#[laravel::test]
async fn a_named_connection_runs_the_expressions_too() -> laravel::Result<()> {
    let app = reporting_app();
    app.scope(async || {
        let reporting = db::connection("reporting")?;
        reporting
            .schema()
            .create("events", |table| {
                table.id();
                table.string("kind");
            })
            .await?;
        reporting
            .table("events")
            .insert([db::values! { kind: "signup" }, db::values! { kind: "login" }, db::values! { kind: "signup" }])
            .await?;

        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
        let listened = std::sync::Arc::clone(&seen);
        db::listen(move |query| {
            if let Ok(mut seen) = listened.lock() {
                seen.push((query.connection.clone(), query.sql.clone()));
            }
        });

        // The expression's query starts on the default connection, which has no `events`, and
        // runs where the statement runs.
        let signups = db::table("s")
            .with_expression("s", db::table("events").filter(col("kind").eq("signup")))
            .connection("reporting")
            .count()
            .await?;
        assert_eq!(signups, 2);

        let seen = seen.lock().map(|seen| seen.clone()).unwrap_or_default();
        let (connection, sql) = seen.last().cloned().unwrap_or_default();
        assert_eq!(connection, "reporting");
        assert_eq!(
            sql,
            "with `s` as (select * from `events` where `kind` = ?) select count(*) from (select 1 from `s`) as `aggregate`"
        );

        // Without it, the default connection has no such table.
        let missing = db::table("s")
            .with_expression("s", db::table("events"))
            .count()
            .await
            .unwrap_err();
        assert!(missing.to_string().contains("events"), "{missing}");
        Ok(())
    })
    .await
}
