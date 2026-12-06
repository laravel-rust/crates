//! Advice for statements inside statements.

use super::*;
use Role::{Filter, Group, Join, Range, Sort};

#[test]
fn a_subquery_is_advised_on_its_own_tables() {
    let shop = shop();

    // The rows of the statement around it are what the subquery is looked up by.
    assert_eq!(
        verdicts(
            "select * from posts where author_id = ? and exists (select 1 from comments where comments.post_id = posts.id and comments.approved = ?)",
            &shop
        ),
        [
            uncertain("posts", &[("author_id", Filter)]),
            suggest("comments", &[("post_id", Join), ("approved", Filter)]),
        ]
    );
    // The count of a relation, as the query builder writes it.
    assert_eq!(
        verdicts(
            r#"select "posts".*, (select count(*) from "comments" where "comments"."post_id" = "posts"."id") as "comments_count" from "posts" where "posts"."author_id" = ?"#,
            &shop
        ),
        [
            uncertain("posts", &[("author_id", Filter)]),
            suggest("comments", &[("post_id", Join)]),
        ]
    );
    // The latest row of a relation: looked up, then read in order.
    assert_eq!(
        verdicts(
            "select * from posts where published_at > (select max(created_at) from comments where comments.post_id = posts.id) and exists (select 1 from comments c where c.post_id = posts.id order by c.created_at desc limit ?)",
            &shop
        ),
        [
            uncertain("posts", &[("published_at", Range)]),
            suggest("comments", &[("post_id", Join)]),
            suggest("comments", &[("post_id", Join), ("created_at", Sort)]),
        ]
    );
    // With the index there.
    let tables = shop_with("comments", vec![index("by_post", &["post_id", "approved"])]);
    assert_eq!(
        verdicts(
            "select * from posts where exists (select 1 from comments where comments.post_id = posts.id and comments.approved = ?)",
            &tables
        ),
        [
            nothing("posts", Why::NotUnderstood),
            served("comments", "by_post"),
        ]
    );

    // A bare name the subquery's table does not have is a column of the statement around it.
    assert_eq!(
        verdicts(
            "select * from posts where exists (select 1 from comments where post_id = title)",
            &shop
        ),
        [
            nothing("posts", Why::NotUnderstood),
            suggest("comments", &[("post_id", Join)]),
        ]
    );

    // A list from a subquery is an equality, and the subquery has a table of its own.
    assert_eq!(
        verdicts(
            "select * from orders where customer_id in (select id from customers where country = ?)",
            &shop
        ),
        [
            uncertain("orders", &[("customer_id", Filter)]),
            suggest("customers", &[("country", Filter)]),
        ]
    );
}

#[test]
fn a_subquery_in_from_is_joined_like_a_table() {
    let shop = shop();
    let latest = "select * from orders o join (select customer_id, max(created_at) as latest from orders group by customer_id) l on l.customer_id = o.customer_id and l.latest = o.created_at";

    // Nothing narrows the orders: they are looked up by what the subquery hands over.
    // The subquery itself reads every order, which is not worth a second verdict.
    assert_eq!(
        verdicts(latest, &shop),
        [uncertain(
            "orders",
            &[("customer_id", Join), ("created_at", Join)]
        )]
    );
    // With a WHERE on the orders, that is where the reading starts.
    assert_eq!(
        verdicts(&format!("{latest} where o.status = ?"), &shop),
        [uncertain("orders", &[("status", Filter)])]
    );

    // The subquery's own table.
    assert_eq!(
        verdicts(
            "select * from (select customer_id, sum(total) as spent from orders where status = ? group by customer_id) as totals where totals.spent > ?",
            &shop
        ),
        [suggest(
            "orders",
            &[("status", Filter), ("customer_id", Group)]
        )]
    );
}

#[test]
fn unions_and_withs_are_advised_side_by_side() {
    let shop = shop();

    assert_eq!(
        verdicts(
            "(select id from customers where country = ?) union (select id from customers where email = ?) order by id limit ?",
            &shop
        ),
        [
            suggest("customers", &[("country", Filter)]),
            served("customers", "customers_email_unique"),
        ]
    );

    assert_eq!(
        verdicts(
            "with recent as (select * from orders where created_at > ?) select * from recent join customers on customers.id = recent.customer_id where customers.country = ?",
            &shop
        ),
        [
            uncertain("customers", &[("country", Filter)]),
            suggest("orders", &[("created_at", Range)]),
        ]
    );
    // The name of a `with` is no table, even when a table has the same name.
    assert_eq!(
        verdicts(
            "with orders as (select * from customers where country = ?) select * from orders where status = ?",
            &shop
        ),
        [suggest("customers", &[("country", Filter)])]
    );

    // An insert is advised on what it selects from.
    assert_eq!(
        verdicts(
            "insert into wide (a) select id from orders where status = ? and created_at < ?",
            &shop
        ),
        [suggest(
            "orders",
            &[("status", Filter), ("created_at", Range)]
        )]
    );
    assert_eq!(
        verdicts(
            "delete from orders where customer_id in (select id from customers where country = ?)",
            &shop
        ),
        [
            uncertain("orders", &[("customer_id", Filter)]),
            suggest("customers", &[("country", Filter)]),
        ]
    );
}

#[test]
fn the_same_index_wanted_twice_is_suggested_once() {
    let shop = shop();

    // Certain from one side of the union, less certain from the other.
    assert_eq!(
        verdicts(
            "(select * from orders where status = ? and (total > ? or id < ?)) union (select * from orders where status = ?)",
            &shop
        ),
        [suggest("orders", &[("status", Filter)])]
    );
    // Less certain from both.
    assert_eq!(
        verdicts(
            "select id from orders where status = ? union select id from orders where status = ?",
            &shop
        ),
        [uncertain("orders", &[("status", Filter)])]
    );
    // Two different indexes on one table are two suggestions.
    assert_eq!(
        verdicts(
            "(select * from orders where status = ?) union (select * from orders where customer_id = ?)",
            &shop
        ),
        [
            suggest("orders", &[("status", Filter)]),
            suggest("orders", &[("customer_id", Filter)]),
        ]
    );
}
