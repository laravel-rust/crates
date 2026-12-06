//! The statements Laravel's query builder really writes, read by this module.
//!
//! The other tests spell their statements out. These build them with the query builder
//! itself, so that a change in how Laravel writes SQL shows up here. They are in SQLite's
//! dialect, the one driver the tests are built with: backticks around names, `?` for values.

use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{self, AnyConnection, Condition, DatabaseManager, Sql, col};

use crate::advise::index::{KnownIndex, KnownTable, Role, Suggestion, Verdict, Why, advise};
use crate::advise::sql::{Shape, Use, shape};
use crate::record::layer::statement_shape;

mod joins;

fn connection() -> AnyConnection {
    DatabaseManager::new(&Database::default(), "/tmp")
        .connect(ConnectionConfig::new("sqlite::memory:"))
        .expect("a connection that is never opened")
}

/// The statement of a query as laravel-observe stores it, and its shape.
fn read(query: laravel::Result<Sql>) -> (String, Shape) {
    let statement = statement_shape(query.expect("a query that compiles").text());
    let shape = shape(&statement).unwrap_or_else(|| panic!("could not read: {statement}"));

    (statement, shape)
}

fn uses(shape: &Shape) -> Vec<(String, Use)> {
    shape
        .filters
        .iter()
        .map(|filter| {
            let column = match &filter.column.qualifier {
                Some(qualifier) => format!("{qualifier}.{}", filter.column.column),
                None => filter.column.column.clone(),
            };
            (column, filter.kind)
        })
        .collect()
}

fn names(shape: &Shape) -> Vec<&str> {
    shape
        .tables
        .iter()
        .map(|table| table.name.as_str())
        .collect()
}

fn used(column: &str, kind: Use) -> (String, Use) {
    (column.to_owned(), kind)
}

fn table(name: &str, columns: &[&str], indexes: &[(&str, &[&str], bool)]) -> KnownTable {
    KnownTable {
        name: name.to_owned(),
        columns: columns.iter().map(|column| (*column).to_owned()).collect(),
        indexes: indexes
            .iter()
            .map(|(name, columns, primary)| KnownIndex {
                name: (*name).to_owned(),
                columns: columns.iter().map(|column| (*column).to_owned()).collect(),
                unique: *primary,
                primary: *primary,
            })
            .collect(),
    }
}

fn schema() -> Vec<KnownTable> {
    vec![
        table(
            "orders",
            &[
                "id",
                "customer_id",
                "status",
                "total",
                "paid",
                "meta",
                "created_at",
                "shipped_at",
            ],
            &[("orders_pkey", &["id"], true)],
        ),
        table(
            "customers",
            &["id", "email", "country", "active", "created_at"],
            &[("customers_pkey", &["id"], true)],
        ),
        table(
            "posts",
            &["id", "author_id", "title"],
            &[("posts_pkey", &["id"], true)],
        ),
        table(
            "comments",
            &["id", "post_id", "approved", "created_at"],
            &[("comments_pkey", &["id"], true)],
        ),
    ]
}

fn suggest(table: &str, columns: &[(&str, Role)], certain: bool) -> Verdict {
    Verdict::Suggest(Suggestion {
        table: table.to_owned(),
        columns: columns
            .iter()
            .map(|(column, _)| (*column).to_owned())
            .collect(),
        roles: columns.iter().map(|(_, role)| *role).collect(),
        extends: None,
        certain,
    })
}

fn served(table: &str, index: &str) -> Verdict {
    Verdict::Served {
        table: table.to_owned(),
        index: index.to_owned(),
    }
}

fn nothing(table: &str, why: Why) -> Verdict {
    Verdict::Nothing {
        table: table.to_owned(),
        why,
    }
}

#[test]
fn comparisons_are_read_as_the_builder_writes_them() {
    let db = connection();
    let orders = || db.table("orders");

    for (query, expected, partial) in [
        (
            orders().filter(col("total").gt(100)),
            vec![used("total", Use::Range)],
            false,
        ),
        (
            orders().filter(col("status").eq("open") & col("total").le(5) & col("paid").ne(0)),
            vec![
                used("status", Use::Equal),
                used("total", Use::Range),
                used("paid", Use::Unusable),
            ],
            false,
        ),
        (
            orders().filter(col("status").is_in(["open", "paid"]) & col("shipped_at").is_null()),
            vec![used("status", Use::Equal), used("shipped_at", Use::Equal)],
            false,
        ),
        (
            orders().filter(col("status").is_not_in(["a", "b"]) & col("shipped_at").is_not_null()),
            vec![
                used("status", Use::Unusable),
                used("shipped_at", Use::Unusable),
            ],
            false,
        ),
        (
            orders().filter(col("total").between(1, 9) & col("status").eq("open")),
            vec![used("total", Use::Range), used("status", Use::Equal)],
            false,
        ),
        (
            orders().filter(!col("total").between(1, 9)),
            vec![used("total", Use::Unusable)],
            false,
        ),
        (
            orders().filter(!col("status").eq("open")),
            vec![used("status", Use::Unusable)],
            false,
        ),
        // A value that may be NULL: SQLite's `is` and `is not`.
        (
            orders().filter(!col("status").is_distinct_from("open")),
            vec![used("status", Use::Equal)],
            false,
        ),
        (
            orders().filter(col("status").is_distinct_from("open")),
            vec![used("status", Use::Unusable)],
            false,
        ),
        // Patterns, with and without the escape the builder adds, and its `glob`.
        (
            orders().filter(col("status").like("op%") & col("status").contains("pe")),
            vec![used("status", Use::Unusable), used("status", Use::Unusable)],
            false,
        ),
        (
            orders().filter(col("status").like_case_sensitive("Op%")),
            vec![used("status", Use::Unusable)],
            false,
        ),
        // Parts of a date, and a path into JSON.
        (
            orders().filter(col("created_at").date().eq("2026-01-01")),
            vec![used("created_at", Use::Unusable)],
            false,
        ),
        (
            orders().filter(col("created_at").year().eq(2026) & col("created_at").month().ge(6)),
            vec![
                used("created_at", Use::Unusable),
                used("created_at", Use::Unusable),
            ],
            false,
        ),
        (
            orders().filter(col("meta->theme").eq("dark")),
            vec![used("meta", Use::Unusable)],
            false,
        ),
        // Two columns of one table.
        (
            orders().filter(col("total").ge(col("paid"))),
            vec![used("total", Use::Unusable), used("paid", Use::Unusable)],
            false,
        ),
        // Groups: an AND inside an AND is more conditions, an OR makes it less certain.
        (
            orders().filter(db::all([
                col("status").eq("open"),
                db::all([col("total").lt(2), col("paid").eq(3)]),
            ])),
            vec![
                used("status", Use::Equal),
                used("total", Use::Range),
                used("paid", Use::Equal),
            ],
            false,
        ),
        (
            orders()
                .filter(db::any([
                    col("status").eq("open"),
                    db::all([col("total").eq(2), col("paid").eq(3)]),
                ]))
                .filter(col("customer_id").le(4)),
            vec![used("customer_id", Use::Range)],
            true,
        ),
        (
            orders().filter(col("created_at").between(1, 2) | col("total").gt(5)),
            vec![],
            true,
        ),
        // What the builder writes for a list or a group of nothing.
        (
            orders().filter(col("customer_id").is_in(Vec::<i64>::new())),
            vec![],
            false,
        ),
        (
            orders().filter(db::all(Vec::<Condition>::new())),
            vec![],
            false,
        ),
    ] {
        let (statement, found) = read(query.to_sql());

        assert_eq!(names(&found), ["orders"], "{statement}");
        assert_eq!(uses(&found), expected, "{statement}");
        assert_eq!(found.partial, partial, "{statement}");
        assert!(found.filtered, "{statement}");
    }
}

#[test]
fn sources_sorting_and_paging_are_read_as_the_builder_writes_them() {
    let db = connection();

    // An alias, a sorting and a limit.
    let (statement, found) = read(
        db.table("customers as c")
            .filter(col("c.email").eq("a@b.test") & col("c.active").eq(true))
            .order_by(col("c.created_at").desc())
            .limit(10)
            .to_sql(),
    );
    assert_eq!(found.tables[0].alias.as_deref(), Some("c"), "{statement}");
    assert_eq!(found.order.len(), 1, "{statement}");
    assert!(
        found.limited && found.sorted && !found.partial,
        "{statement}"
    );
    assert_eq!(
        advise(&found, &schema()),
        [suggest(
            "customers",
            &[
                ("email", Role::Filter),
                ("active", Role::Filter),
                ("created_at", Role::Sort)
            ],
            true
        )],
        "{statement}"
    );

    // A schema in front of the table.
    let (statement, found) = read(
        db.table("public.orders")
            .filter(col("orders.id").eq(1))
            .to_sql(),
    );
    assert_eq!(names(&found), ["orders"], "{statement}");
    assert_eq!(
        advise(&found, &schema()),
        [served("orders", "orders_pkey")],
        "{statement}"
    );

    // Two sortings the same way, a page further on.
    let (statement, found) = read(
        db.table("orders")
            .filter(col("customer_id").eq(7))
            .order_by(col("created_at").desc())
            .order_by(col("id").desc())
            .limit(15)
            .offset(30)
            .to_sql(),
    );
    assert_eq!(
        advise(&found, &schema()),
        [suggest(
            "orders",
            &[
                ("customer_id", Role::Filter),
                ("created_at", Role::Sort),
                ("id", Role::Sort)
            ],
            true
        )],
        "{statement}"
    );

    // An offset alone: SQLite needs a limit to carry it, and the builder writes "all of them".
    let (statement, found) = read(db.table("orders").order_by("id").offset(5).to_sql());
    assert!(!found.limited, "{statement}");
    assert_eq!(
        advise(&found, &schema()),
        [nothing("orders", Why::NoFilter)],
        "{statement}"
    );

    // A random order is no order of a column.
    let (statement, found) = read(
        db.table("orders")
            .filter(col("status").eq("open"))
            .order_by(db::random())
            .limit(1)
            .to_sql(),
    );
    assert!(found.partial && found.order.is_empty(), "{statement}");
    assert_eq!(
        advise(&found, &schema()),
        [suggest("orders", &[("status", Role::Filter)], false)],
        "{statement}"
    );

    // Sums by group, the largest first: every group is read.
    let (statement, found) = read(
        db.table("orders")
            .select([
                col("status").alias("s"),
                col("total").sum().alias("total"),
                col("id").count().alias("n"),
                col("total").avg().alias("mean"),
            ])
            .group_by(["status"])
            .having(col("status").ne("x"))
            .order_by(col("total").desc())
            .limit(3)
            .to_sql(),
    );
    assert!(
        found.grouped && found.sorted && found.order.is_empty(),
        "{statement}"
    );
    assert!(found.filters.is_empty(), "{statement}");
    assert_eq!(
        advise(&found, &schema()),
        [nothing("orders", Why::NoFilter)],
        "{statement}"
    );

    let (statement, found) = read(
        db.table("orders")
            .distinct()
            .select(["customer_id"])
            .to_sql(),
    );
    assert_eq!(names(&found), ["orders"], "{statement}");
}
