//! Joins and statements inside statements, as the query builder writes them.

use super::*;

#[test]
fn joins_are_read_as_the_builder_writes_them() {
    let db = connection();
    let schema = schema();

    let (statement, found) = read(
        db.table("orders")
            .join(
                "customers",
                col("customers.id").eq(col("orders.customer_id")),
            )
            .filter(col("customers.country").eq("NL"))
            .to_sql(),
    );
    assert_eq!(names(&found), ["orders", "customers"], "{statement}");
    assert_eq!(found.joins.len(), 1, "{statement}");
    assert_eq!(
        advise(&found, &schema),
        [
            suggest("orders", &[("customer_id", Role::Join)], true),
            suggest("customers", &[("country", Role::Filter)], true),
        ],
        "{statement}"
    );

    // A value in the ON of a left join, with an alias.
    let (statement, found) = read(
        db.table("customers")
            .left_join(
                "orders as o",
                col("o.customer_id").eq(col("customers.id")) & col("o.status").eq("open"),
            )
            .filter(col("customers.country").eq("NL"))
            .to_sql(),
    );
    assert!(!found.partial, "{statement}");
    assert_eq!(
        advise(&found, &schema),
        [
            suggest("customers", &[("country", Role::Filter)], true),
            suggest(
                "orders",
                &[("customer_id", Role::Join), ("status", Role::Filter)],
                true
            ),
        ],
        "{statement}"
    );

    let (statement, found) = read(
        db.table("orders as o")
            .right_join("customers as c", col("c.id").eq(col("o.customer_id")))
            .cross_join("posts")
            .to_sql(),
    );
    assert_eq!(
        names(&found),
        ["orders", "customers", "posts"],
        "{statement}"
    );
    assert!(!found.partial, "{statement}");
    // Every customer is kept, and the orders are looked up by their customer.
    assert_eq!(found.optional, ["o"], "{statement}");
    assert_eq!(
        advise(&found, &schema),
        [
            suggest("orders", &[("customer_id", Role::Join)], true),
            nothing("customers", Why::NoFilter),
            nothing("posts", Why::NoFilter),
        ],
        "{statement}"
    );
}

#[test]
fn statements_inside_statements_are_read_as_the_builder_writes_them() {
    let db = connection();
    let schema = schema();

    // A relation that has to exist.
    let (statement, found) = read(
        db.table("posts")
            .filter(db::exists(
                db.table("comments")
                    .filter(col("comments.post_id").eq(col("posts.id")))
                    .filter(col("comments.approved").eq(true)),
            ))
            .to_sql(),
    );
    assert_eq!(
        advise(&found, &schema),
        [
            nothing("posts", Why::NotUnderstood),
            suggest(
                "comments",
                &[("post_id", Role::Join), ("approved", Role::Filter)],
                true
            ),
        ],
        "{statement}"
    );

    // One that must not, with its latest row.
    let (statement, found) = read(
        db.table("posts")
            .select([col("posts.id")])
            .filter(!db::exists(
                db.table("comments")
                    .filter(col("comments.post_id").eq(col("posts.id")))
                    .order_by(col("comments.created_at").desc())
                    .limit(1),
            ))
            .to_sql(),
    );
    assert_eq!(
        advise(&found, &schema),
        [
            nothing("posts", Why::NotUnderstood),
            suggest(
                "comments",
                &[("post_id", Role::Join), ("created_at", Role::Sort)],
                true
            ),
        ],
        "{statement}"
    );

    // A list from another table.
    let (statement, found) = read(
        db.table("orders")
            .filter(
                col("customer_id").is_in(
                    db.table("customers")
                        .select(["id"])
                        .filter(col("country").eq("NL")),
                ),
            )
            .to_sql(),
    );
    assert_eq!(
        advise(&found, &schema),
        [
            suggest("orders", &[("customer_id", Role::Filter)], false),
            suggest("customers", &[("country", Role::Filter)], true),
        ],
        "{statement}"
    );

    // A statement as a table.
    let (statement, found) = read(
        db.table(db::sub(
            db.table("orders").filter(col("status").eq("open")),
            "open",
        ))
        .filter(col("open.total").gt(5))
        .to_sql(),
    );
    assert!(found.tables.is_empty(), "{statement}");
    assert_eq!(found.derived, ["open"], "{statement}");
    assert_eq!(
        advise(&found, &schema),
        [suggest("orders", &[("status", Role::Filter)], true)],
        "{statement}"
    );

    // A union, which SQLite gets as selects from statements.
    let (statement, found) = read(
        db::union_all([
            db.table("orders")
                .filter(col("status").eq("open"))
                .order_by("created_at")
                .limit(2),
            db.table("customers").filter(col("country").eq("NL")),
        ])
        .order_by("id")
        .limit(5)
        .to_sql(),
    );
    assert_eq!(found.subqueries.len(), 2, "{statement}");
    assert_eq!(
        advise(&found, &schema),
        [
            suggest(
                "orders",
                &[("status", Role::Filter), ("created_at", Role::Sort)],
                true
            ),
            suggest("customers", &[("country", Role::Filter)], true),
        ],
        "{statement}"
    );

    // A value inside JSON, which SQLite looks for with a statement of its own.
    let (statement, found) = read(
        db.table("orders")
            .filter(col("meta->tags").json_contains("a") & col("meta->size").json_length().gt(2))
            .to_sql(),
    );
    assert_eq!(names(&found), ["orders"], "{statement}");
    assert_eq!(
        advise(&found, &schema),
        [nothing("orders", Why::OnlyUnusable)],
        "{statement}"
    );
}
