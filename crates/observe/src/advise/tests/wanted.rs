//! The index a statement wants on one table, and the reason when it wants none.

use super::*;
use Role::{Filter, Group, Range, Sort};

#[test]
fn the_statements_of_the_demo_get_the_verdicts_a_reader_would_give() {
    let shop = shop();

    for (statement, expected) in [
        (
            "select `id`, `name`, `price` from `products` where `slug` = ? limit ?",
            vec![served("products", "products_slug_unique")],
        ),
        (
            "select `customer_id`, `total` from `orders` where `id` = ? limit ?",
            vec![served("orders", "orders_pkey")],
        ),
        (
            "update `products` set `stock` = `stock` - ? where `id` = ?",
            vec![served("products", "products_pkey")],
        ),
        (
            "select count(*) as `aggregate` from `orders` where `status` = ?",
            vec![suggest("orders", &[("status", Filter)])],
        ),
        (
            "select count(*) as `aggregate` from `products` where `name` like ? escape ?",
            vec![nothing("products", Why::OnlyUnusable)],
        ),
        (
            "select count(*) as `aggregate` from `products`",
            vec![nothing("products", Why::NoFilter)],
        ),
        (
            "select `name` from `products` order by `name` asc",
            vec![nothing("products", Why::NoFilter)],
        ),
        (
            "insert into `orders` (`customer_id`, `total`, `created_at`) values (?, ...) returning `id`",
            vec![],
        ),
        (
            "insert into `products` (`slug`, `name`, `price`) values (?, ...), ...",
            vec![],
        ),
    ] {
        assert_eq!(verdicts(statement, &shop), expected, "{statement}");
    }
}

#[test]
fn equality_columns_come_first_then_a_range_or_the_sorting() {
    let shop = shop();

    for (statement, expected) in [
        // Every column compared by equality, once, in the statement's order.
        (
            "select * from orders where customer_id = ? and status = ? and customer_id = ?",
            suggest("orders", &[("customer_id", Filter), ("status", Filter)]),
        ),
        (
            "select * from orders where status in (?, ...) and shipped_at is null",
            suggest("orders", &[("status", Filter), ("shipped_at", Filter)]),
        ),
        // Then one range.
        (
            "select * from orders where created_at > ? and customer_id = ?",
            suggest("orders", &[("customer_id", Filter), ("created_at", Range)]),
        ),
        (
            "select * from orders where created_at between ? and ?",
            suggest("orders", &[("created_at", Range)]),
        ),
        // Of two ranges an index can read one: the first.
        (
            "select * from orders where created_at > ? and total < ?",
            suggest("orders", &[("created_at", Range)]),
        ),
        // A column that equals a value is no range as well.
        (
            "select * from orders where total = ? and total > ? and created_at < ?",
            suggest("orders", &[("total", Filter), ("created_at", Range)]),
        ),
        // Or the sorting, after the equality columns.
        (
            "select * from orders where customer_id = ? order by created_at desc limit ?",
            suggest("orders", &[("customer_id", Filter), ("created_at", Sort)]),
        ),
        (
            "select * from orders where customer_id = ? order by created_at desc",
            suggest("orders", &[("customer_id", Filter), ("created_at", Sort)]),
        ),
        (
            "select * from orders where customer_id = ? order by created_at, id limit ?",
            suggest(
                "orders",
                &[("customer_id", Filter), ("created_at", Sort), ("id", Sort)],
            ),
        ),
        // With a limit, the sorting wins over a range: the reading can stop early.
        (
            "select * from orders where customer_id = ? and total > ? order by created_at limit ?",
            suggest("orders", &[("customer_id", Filter), ("created_at", Sort)]),
        ),
        // Without one, the range does.
        (
            "select * from orders where customer_id = ? and total > ? order by created_at",
            suggest("orders", &[("customer_id", Filter), ("total", Range)]),
        ),
        // Sorting by the column of the range is both at once.
        (
            "select * from orders where created_at > ? order by created_at limit ?",
            suggest("orders", &[("created_at", Sort)]),
        ),
        // A column that equals one value sorts nothing.
        (
            "select * from orders where customer_id = ? order by customer_id, created_at limit ?",
            suggest("orders", &[("customer_id", Filter), ("created_at", Sort)]),
        ),
        // The first rows in an order, with nothing else asked.
        (
            "select * from orders order by created_at desc limit ?",
            suggest("orders", &[("created_at", Sort)]),
        ),
        // Columns that sort in different directions can't be read off one index.
        (
            "select * from orders where customer_id = ? order by created_at desc, id asc limit ?",
            suggest("orders", &[("customer_id", Filter)]),
        ),
        // Grouping is like sorting when nothing else sorts.
        (
            "select status, count(*) from orders where customer_id = ? group by status",
            suggest("orders", &[("customer_id", Filter), ("status", Group)]),
        ),
        (
            "select status, count(*) from orders where customer_id = ? group by status order by status",
            suggest("orders", &[("customer_id", Filter), ("status", Sort)]),
        ),
    ] {
        assert_eq!(verdicts(statement, &shop), [expected], "{statement}");
    }
}

#[test]
fn sorted_groups_are_read_off_an_index_only_when_the_sorting_follows_the_grouping() {
    let shop = shop();

    for (statement, expected) in [
        // The first groups, in the order an index has them.
        (
            "select status, count(*) from orders group by status limit ?",
            suggest("orders", &[("status", Group)]),
        ),
        (
            "select status, count(*) from orders group by status order by status desc limit ?",
            suggest("orders", &[("status", Sort)]),
        ),
        (
            "select customer_id, status, count(*) from orders group by customer_id, status order by customer_id limit ?",
            suggest("orders", &[("customer_id", Sort), ("status", Group)]),
        ),
        // After an equality column, grouping by index saves the sorting of the rows.
        (
            "select status, count(*) from orders where customer_id = ? group by status order by status",
            suggest("orders", &[("customer_id", Filter), ("status", Sort)]),
        ),
    ] {
        assert_eq!(verdicts(statement, &shop), [expected], "{statement}");
    }

    // Sorted by something else, such as the count: every group is read before the first
    // is handed over, so the limit saves nothing.
    for statement in [
        "select status, count(*) as n from orders group by status order by n desc limit ?",
        "select status, sum(total) as total from orders group by status order by total desc limit ?",
        "select status, count(*) from orders group by status order by count(*) desc limit ?",
        "select status, max(created_at) from orders group by status order by created_at limit ?",
        "select customer_id, status from orders group by customer_id, status order by status limit ?",
    ] {
        assert_eq!(
            verdicts(statement, &shop),
            [nothing("orders", Why::NoFilter)],
            "{statement}"
        );
    }
    // The grouping after an equality column is still worth it.
    assert_eq!(
        verdicts(
            "select status, count(*) as n from orders where customer_id = ? group by status order by n desc limit ?",
            &shop
        ),
        [uncertain(
            "orders",
            &[("customer_id", Filter), ("status", Group)]
        )]
    );
    // Grouped by something computed: the sorting of the groups is no sorting of rows.
    assert_eq!(
        verdicts(
            "select count(*) from orders where customer_id = ? group by date(created_at) order by status limit ?",
            &shop
        ),
        [uncertain("orders", &[("customer_id", Filter)])]
    );
}

#[test]
fn sorting_every_row_of_a_table_is_no_reason_for_an_index() {
    let shop = shop();

    for statement in [
        "select * from orders order by created_at desc",
        "select status, count(*) from orders group by status",
        "select * from orders",
        "select * from orders limit ?",
        "delete from orders",
        "update orders set status = ?",
    ] {
        assert_eq!(
            verdicts(statement, &shop),
            [nothing("orders", Why::NoFilter)],
            "{statement}"
        );
    }
}

#[test]
fn an_index_has_four_columns_at_most() {
    let shop = shop();

    assert_eq!(
        verdicts(
            "select * from wide where a = ? and b = ? and c = ? and d = ? and e = ? order by f limit ?",
            &shop
        ),
        [suggest(
            "wide",
            &[("a", Filter), ("b", Filter), ("c", Filter), ("d", Filter)]
        )]
    );
    assert_eq!(
        verdicts(
            "select * from wide where a = ? and b = ? and c = ? order by d, e, f limit ?",
            &shop
        ),
        [suggest(
            "wide",
            &[("a", Filter), ("b", Filter), ("c", Filter), ("d", Sort)]
        )]
    );

    // An index of exactly those four serves it.
    let indexed = shop_with("wide", vec![index("wide_abcd", &["d", "c", "b", "a"])]);
    assert_eq!(
        verdicts(
            "select * from wide where a = ? and b = ? and c = ? and d = ? and e = ?",
            &indexed
        ),
        [served("wide", "wide_abcd")]
    );
}

#[test]
fn an_update_and_a_delete_are_judged_by_their_where() {
    let shop = shop();

    assert_eq!(
        verdicts(
            "update orders set status = ? where customer_id = ? and created_at < ?",
            &shop
        ),
        [suggest(
            "orders",
            &[("customer_id", Filter), ("created_at", Range)]
        )]
    );
    assert_eq!(
        verdicts(
            "delete from orders where status = ? order by created_at limit ?",
            &shop
        ),
        [suggest("orders", &[("status", Filter)])]
    );
    assert_eq!(
        verdicts("delete from orders where created_at < ?", &shop),
        [suggest("orders", &[("created_at", Range)])]
    );
    assert_eq!(
        verdicts(
            r#"update "orders" as "o" set "status" = ? where "o"."id" = ?"#,
            &shop
        ),
        [served("orders", "orders_pkey")]
    );
}

#[test]
fn there_is_a_reason_when_there_is_nothing_to_suggest() {
    let shop = shop();

    for (statement, why) in [
        ("select * from orders", Why::NoFilter),
        ("select count(*) from orders", Why::NoFilter),
        ("select * from orders where status <> ?", Why::OnlyUnusable),
        (
            "select * from orders where status not in (?, ...)",
            Why::OnlyUnusable,
        ),
        (
            "select * from orders where shipped_at is not null",
            Why::OnlyUnusable,
        ),
        (
            "select * from orders where status like ?",
            Why::OnlyUnusable,
        ),
        (
            "select * from orders where lower(status) = ?",
            Why::OnlyUnusable,
        ),
        (
            "select * from orders where date(created_at) = ?",
            Why::OnlyUnusable,
        ),
        (
            "select * from orders where total + ? > ?",
            Why::OnlyUnusable,
        ),
        (
            "select * from orders where not status = ?",
            Why::OnlyUnusable,
        ),
        (
            "select * from orders where total >= shipped_at",
            Why::OnlyUnusable,
        ),
        (
            "select * from orders where created_at = shipped_at",
            Why::OnlyUnusable,
        ),
        (
            "select * from orders where status = ? or total > ?",
            Why::NotUnderstood,
        ),
        (
            "select * from orders where (status = ? or total > ?)",
            Why::NotUnderstood,
        ),
        (
            "select * from orders where exists (select 1 from sessions where sessions.order_id = orders.id)",
            Why::NotUnderstood,
        ),
        ("select * from orders where nope = ?", Why::UnknownColumns),
        // Sorted by something computed, with no WHERE: it reads every row.
        ("select * from orders order by lower(status)", Why::NoFilter),
    ] {
        assert_eq!(
            verdicts(statement, &shop),
            [nothing("orders", why)],
            "{statement}"
        );
    }
}

#[test]
fn advice_on_a_statement_that_was_not_read_in_full_says_so() {
    let shop = shop();

    for statement in [
        "select * from orders where (status = ? or total > ?) and customer_id = ?",
        "select * from orders where customer_id = ? and total = shipped_at + ?",
        "select * from orders where customer_id = ? order by lower(status)",
        "select * from orders use index (orders_pkey) where customer_id = ?",
        "select *, row_number() over (order by created_at) from orders where customer_id = ?",
        "select * from orders where customer_id = ?; select 1",
        "select * from orders where customer_id = ? and status in (?, ",
        "select * from orders where customer_id = ? and x.status = ?",
    ] {
        assert_eq!(
            verdicts(statement, &shop),
            [uncertain("orders", &[("customer_id", Filter)])],
            "{statement}"
        );
    }
}

#[test]
fn after_a_list_of_values_the_rows_come_in_no_order() {
    let shop = shop();

    for (statement, expected) in [
        // One value: the rows that have it come out in the order of the next column.
        (
            "select * from orders where status in (?) order by created_at desc limit ?",
            suggest("orders", &[("status", Filter), ("created_at", Sort)]),
        ),
        // Several: the rows of one value follow those of another, so the sorting is left
        // to the database.
        (
            "select * from orders where status in (?, ...) order by created_at desc limit ?",
            suggest("orders", &[("status", Filter)]),
        ),
        (
            "select * from orders where status = any(?) order by created_at desc limit ?",
            suggest("orders", &[("status", Filter)]),
        ),
        (
            "select * from orders where customer_id = ? and status in (?, ...) order by created_at",
            suggest("orders", &[("customer_id", Filter), ("status", Filter)]),
        ),
        (
            "select status, count(*) from orders where customer_id in (?, ...) group by status",
            suggest("orders", &[("customer_id", Filter)]),
        ),
        // A range can still be read for each of the values.
        (
            "select * from orders where status in (?, ...) and total > ? order by created_at desc limit ?",
            suggest("orders", &[("status", Filter), ("total", Range)]),
        ),
    ] {
        assert_eq!(verdicts(statement, &shop), [expected], "{statement}");
    }

    // An index that exists for the list serves the statement, sorted or not.
    let indexed = shop_with("orders", vec![index("orders_status_index", &["status"])]);
    assert_eq!(
        verdicts(
            "select * from orders where status in (?, ...) order by created_at desc limit ?",
            &indexed
        ),
        [served("orders", "orders_status_index")]
    );
}
