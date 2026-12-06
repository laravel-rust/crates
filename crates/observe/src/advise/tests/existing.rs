//! What the indexes that exist already do for a statement.

use super::*;
use Role::{Filter, Range, Sort};

#[test]
fn an_existing_index_serves_when_it_starts_with_what_is_wanted() {
    let statement = "select * from orders where customer_id = ? and status = ?";

    for existing in [
        index("found", &["customer_id", "status"]),
        // The equality columns in any order.
        index("found", &["status", "customer_id"]),
        // With more columns behind.
        index("found", &["customer_id", "status", "created_at"]),
        unique("found", &["status", "customer_id", "total"]),
    ] {
        let tables = shop_with("orders", vec![existing.clone()]);
        assert_eq!(
            verdicts(statement, &tables),
            [served("orders", "found")],
            "{existing:?}"
        );
    }

    // Equality columns, then the sorting in its order.
    let statement =
        "select * from orders where customer_id = ? order by created_at desc, id desc limit ?";
    for existing in [
        index("found", &["customer_id", "created_at", "id"]),
        index("found", &["customer_id", "created_at", "id", "total"]),
    ] {
        let tables = shop_with("orders", vec![existing.clone()]);
        assert_eq!(
            verdicts(statement, &tables),
            [served("orders", "found")],
            "{existing:?}"
        );
    }

    // A range after the equality column.
    let tables = shop_with(
        "orders",
        vec![index("found", &["customer_id", "created_at"])],
    );
    assert_eq!(
        verdicts(
            "select * from orders where created_at >= ? and customer_id = ?",
            &tables
        ),
        [served("orders", "found")]
    );

    // Names are compared as the databases compare them: without regard to case.
    let tables = shop_with("orders", vec![index("found", &["Customer_ID", "STATUS"])]);
    assert_eq!(
        verdicts(
            "select * from ORDERS where CUSTOMER_id = ? and Status = ?",
            &tables
        ),
        [served("orders", "found")]
    );
}

#[test]
fn an_index_in_the_wrong_order_does_not_serve() {
    let wanted = [("customer_id", Filter), ("created_at", Sort)];
    let statement = "select * from orders where customer_id = ? order by created_at desc limit ?";

    // The sorting in front of the equality column, or something else in between.
    for existing in [
        index("other", &["created_at", "customer_id"]),
        index("other", &["total", "customer_id", "created_at"]),
        index("other", &["created_at"]),
        index("other", &["status"]),
    ] {
        let tables = shop_with("orders", vec![existing.clone()]);
        assert_eq!(
            verdicts(statement, &tables),
            [suggest("orders", &wanted)],
            "{existing:?}"
        );
    }

    // Two sorting columns the other way round.
    let tables = shop_with("orders", vec![index("other", &["id", "created_at"])]);
    assert_eq!(
        verdicts(
            "select * from orders order by created_at, id limit ?",
            &tables
        ),
        [suggest("orders", &[("created_at", Sort), ("id", Sort)])]
    );
}

#[test]
fn a_key_that_allows_one_row_serves_whatever_else_is_asked() {
    let shop = shop();

    for statement in [
        "select * from orders where id = ?",
        "select * from orders where id = ? and status = ?",
        "select * from orders where status = ? and id = ? order by created_at desc limit ?",
        "select * from orders where id in (?, ...) and created_at > ?",
        "delete from orders where id = ?",
    ] {
        assert_eq!(
            verdicts(statement, &shop),
            [served("orders", "orders_pkey")],
            "{statement}"
        );
    }

    assert_eq!(
        verdicts(
            "select * from customers where email = ? and country = ? order by created_at desc limit ?",
            &shop
        ),
        [served("customers", "customers_email_unique")]
    );

    // A key of two columns with one of them given allows many rows.
    let tables = shop_with(
        "order_items",
        vec![unique("one_line_per_product", &["order_id", "product_id"])],
    );
    assert_eq!(
        verdicts(
            "select * from order_items where order_id = ? and kind = ?",
            &tables
        ),
        [extend(
            "order_items",
            &[("order_id", Filter), ("kind", Filter)],
            "one_line_per_product"
        )]
    );
    // With both given, it finds the row.
    assert_eq!(
        verdicts(
            "select * from order_items where product_id = ? and order_id = ? and kind = ?",
            &tables
        ),
        [served("order_items", "one_line_per_product")]
    );
}

#[test]
fn an_index_that_covers_the_first_columns_is_named_and_built_on() {
    let statement = "select * from orders where customer_id = ? and status = ?";
    let wanted = [("customer_id", Filter), ("status", Filter)];

    let tables = shop_with("orders", vec![index("by_customer", &["customer_id"])]);
    assert_eq!(
        verdicts(statement, &tables),
        [extend("orders", &wanted, "by_customer")]
    );

    // The new index starts with the existing one's columns, so that it can replace it.
    let tables = shop_with("orders", vec![index("by_status", &["status"])]);
    assert_eq!(
        verdicts(statement, &tables),
        [extend(
            "orders",
            &[("status", Filter), ("customer_id", Filter)],
            "by_status"
        )]
    );

    // An index that goes on with another column still covers the first.
    let tables = shop_with(
        "orders",
        vec![index("by_customer_total", &["customer_id", "total"])],
    );
    assert_eq!(
        verdicts(statement, &tables),
        [extend("orders", &wanted, "by_customer_total")]
    );

    // Of two that cover as much, the one that is used in full is the one to build on.
    let tables = shop_with(
        "orders",
        vec![
            index("by_customer_total", &["customer_id", "total"]),
            index("by_customer", &["customer_id"]),
        ],
    );
    assert_eq!(
        verdicts(statement, &tables),
        [extend("orders", &wanted, "by_customer")]
    );
    // And the one that covers more wins over both.
    let tables = shop_with(
        "orders",
        vec![
            index("by_customer", &["customer_id"]),
            index(
                "by_status_customer_total",
                &["status", "customer_id", "total"],
            ),
        ],
    );
    assert_eq!(
        verdicts(
            "select * from orders where customer_id = ? and status = ? and created_at > ?",
            &tables
        ),
        [extend(
            "orders",
            &[
                ("status", Filter),
                ("customer_id", Filter),
                ("created_at", Range)
            ],
            "by_status_customer_total"
        )]
    );

    // Covered up to the middle of the sorting.
    let tables = shop_with(
        "orders",
        vec![index("by_customer_date", &["customer_id", "created_at"])],
    );
    assert_eq!(
        verdicts(
            "select * from orders where customer_id = ? order by created_at, id limit ?",
            &tables
        ),
        [extend(
            "orders",
            &[("customer_id", Filter), ("created_at", Sort), ("id", Sort)],
            "by_customer_date"
        )]
    );

    // An index whose first column is not wanted covers nothing.
    let tables = shop_with(
        "orders",
        vec![index("by_total_customer", &["total", "customer_id"])],
    );
    assert_eq!(verdicts(statement, &tables), [suggest("orders", &wanted)]);
}
