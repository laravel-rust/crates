//! Advice for statements that read several tables, and how each column finds its table.

use super::*;
use Role::{Filter, Join, Range, Sort};

#[test]
fn a_join_starts_where_the_where_narrows_and_looks_the_rest_up() {
    let shop = shop();
    let join = "select * from orders o join customers c on c.id = o.customer_id";

    // The WHERE narrows the customers: the orders are looked up by their customer.
    assert_eq!(
        verdicts(&format!("{join} where c.country = ?"), &shop),
        [
            suggest("orders", &[("customer_id", Join)]),
            suggest("customers", &[("country", Filter)]),
        ]
    );
    // The WHERE narrows the orders: each one's customer is found by the primary key.
    assert_eq!(
        verdicts(&format!("{join} where o.status = ?"), &shop),
        [
            suggest("orders", &[("status", Filter)]),
            served("customers", "customers_pkey"),
        ]
    );
    // Nothing narrows anything: the first table is read in full.
    assert_eq!(
        verdicts(join, &shop),
        [
            nothing("orders", Why::NoFilter),
            served("customers", "customers_pkey"),
        ]
    );
    // An equality is a better place to start than a range.
    assert_eq!(
        verdicts(
            &format!("{join} where o.created_at > ? and c.country = ?"),
            &shop
        ),
        [
            suggest("orders", &[("customer_id", Join), ("created_at", Range)]),
            suggest("customers", &[("country", Filter)]),
        ]
    );
    // The condition of the join written in the WHERE, and the tables after a comma.
    assert_eq!(
        verdicts(
            "select * from orders o, customers c where c.id = o.customer_id and c.country = ?",
            &shop
        ),
        [
            suggest("orders", &[("customer_id", Join)]),
            suggest("customers", &[("country", Filter)]),
        ]
    );
    // The index on the join column is there.
    let tables = shop_with("orders", vec![index("by_customer", &["customer_id"])]);
    assert_eq!(
        verdicts(&format!("{join} where c.country = ?"), &tables),
        [
            served("orders", "by_customer"),
            suggest("customers", &[("country", Filter)]),
        ]
    );
}

#[test]
fn a_table_that_is_joined_in_is_looked_up_by_its_join_column_and_its_own_values() {
    let shop = shop();
    let statement = "select * from orders o join order_items i on i.order_id = o.id and i.kind = ? where o.customer_id = ?";

    assert_eq!(
        verdicts(statement, &shop),
        [
            suggest("orders", &[("customer_id", Filter)]),
            suggest("order_items", &[("order_id", Join), ("kind", Filter)]),
        ]
    );

    // With the foreign key indexed, as it usually is.
    let tables = shop_with("order_items", vec![index("by_order", &["order_id"])]);
    assert_eq!(
        verdicts(statement, &tables)[1],
        extend(
            "order_items",
            &[("order_id", Join), ("kind", Filter)],
            "by_order"
        )
    );

    // A left join's ON narrows the table it joins in.
    assert_eq!(
        verdicts(
            "select * from customers c left join orders o on o.customer_id = c.id and o.status = ? where c.country = ?",
            &shop
        ),
        [
            suggest("customers", &[("country", Filter)]),
            suggest("orders", &[("customer_id", Join), ("status", Filter)]),
        ]
    );

    // A range on a table that is looked up comes after its join column.
    assert_eq!(
        verdicts(
            "select * from customers c join orders o on o.customer_id = c.id where c.country = ? and o.created_at > ?",
            &shop
        ),
        [
            suggest("customers", &[("country", Filter)]),
            suggest("orders", &[("customer_id", Join), ("created_at", Range)]),
        ]
    );

    // Sorting by a table that is looked up can't be read off an index.
    assert_eq!(
        verdicts(
            "select * from customers c join orders o on o.customer_id = c.id where c.country = ? order by o.created_at desc limit ?",
            &shop
        ),
        [
            suggest("customers", &[("country", Filter)]),
            suggest("orders", &[("customer_id", Join)]),
        ]
    );
    // Sorting by the table the reading starts with can.
    assert_eq!(
        verdicts(
            "select * from customers c join orders o on o.customer_id = c.id where c.country = ? order by c.created_at desc limit ?",
            &shop
        ),
        [
            suggest("customers", &[("country", Filter), ("created_at", Sort)]),
            suggest("orders", &[("customer_id", Join)]),
        ]
    );
}

#[test]
fn a_chain_of_joins_is_followed_from_where_it_starts() {
    let shop = shop();
    let chain = "select * from customers c \
        join orders o on o.customer_id = c.id \
        join order_items i on i.order_id = o.id";

    // From the customer down.
    assert_eq!(
        verdicts(&format!("{chain} where c.email = ?"), &shop),
        [
            served("customers", "customers_email_unique"),
            suggest("orders", &[("customer_id", Join)]),
            suggest("order_items", &[("order_id", Join)]),
        ]
    );
    // From the line up: every step finds one row by its primary key.
    assert_eq!(
        verdicts(&format!("{chain} where i.product_id = ?"), &shop),
        [
            served("customers", "customers_pkey"),
            served("orders", "orders_pkey"),
            suggest("order_items", &[("product_id", Filter)]),
        ]
    );
    // From the middle, both ways.
    assert_eq!(
        verdicts(&format!("{chain} where o.status = ?"), &shop),
        [
            served("customers", "customers_pkey"),
            suggest("orders", &[("status", Filter)]),
            suggest("order_items", &[("order_id", Join)]),
        ]
    );

    // A table joined to nothing is read on its own.
    assert_eq!(
        verdicts(
            "select * from customers c cross join products p where c.country = ?",
            &shop
        ),
        [
            suggest("customers", &[("country", Filter)]),
            nothing("products", Why::NoFilter),
        ]
    );
    assert_eq!(
        verdicts(
            "select * from customers c, products p where c.country = ? and p.price > ?",
            &shop
        ),
        [
            suggest("customers", &[("country", Filter)]),
            suggest("products", &[("price", Range)]),
        ]
    );

    // Two columns in one join.
    let tables = vec![
        table("a", &["id", "x", "y", "z"], vec![]),
        table("b", &["id", "x", "y"], vec![]),
    ];
    assert_eq!(
        verdicts(
            "select * from a join b on b.x = a.x and b.y = a.y where a.z = ?",
            &tables
        ),
        [
            suggest("a", &[("z", Filter)]),
            suggest("b", &[("x", Join), ("y", Join)]),
        ]
    );
    // `using` is the same join.
    assert_eq!(
        verdicts("select * from a join b using (x, y) where a.z = ?", &tables),
        [
            suggest("a", &[("z", Filter)]),
            suggest("b", &[("x", Join), ("y", Join)]),
        ]
    );
}

#[test]
fn a_table_joined_with_itself_gets_a_verdict_for_each_way_it_is_read() {
    let shop = shop();

    assert_eq!(
        verdicts(
            "select * from customers c join customers r on r.id = c.referrer_id where c.country = ?",
            &shop
        ),
        [
            suggest("customers", &[("country", Filter)]),
            served("customers", "customers_pkey"),
        ]
    );
    // Read the same way twice, it gets one.
    assert_eq!(
        verdicts(
            "select * from customers c join customers r on r.referrer_id = c.referrer_id",
            &shop
        ),
        [suggest("customers", &[("referrer_id", Join)])]
    );
}

#[test]
fn every_column_is_given_to_its_table() {
    let shop = shop();

    // By the table's name, by its alias, and by being the only table.
    for statement in [
        "select * from orders where orders.status = ?",
        "select * from orders as o where o.status = ?",
        "select * from orders o where status = ?",
        r#"select * from "public"."orders" where "orders"."status" = ?"#,
    ] {
        assert_eq!(
            verdicts(statement, &shop),
            [suggest("orders", &[("status", Filter)])],
            "{statement}"
        );
    }

    // With several tables, a bare column belongs to the one that has it.
    assert_eq!(
        verdicts(
            "select * from orders join customers on customers.id = customer_id where country = ? and status = ?",
            &shop
        ),
        [
            suggest("orders", &[("status", Filter)]),
            served("customers", "customers_pkey"),
        ]
    );

    // An alias hides the table's name: `orders.status` names nothing here.
    assert_eq!(
        verdicts(
            "select * from orders o where orders.status = ? and o.total > ?",
            &shop
        ),
        [uncertain("orders", &[("total", Range)])]
    );
    // A column two tables have, without a qualifier, could be either's.
    assert_eq!(
        verdicts(
            "select * from orders o join customers c on c.id = o.customer_id where created_at > ? and o.status = ?",
            &shop
        ),
        [
            uncertain("orders", &[("status", Filter)]),
            served("customers", "customers_pkey"),
        ]
    );

    // The suggestion spells names as the table does.
    assert_eq!(
        verdicts(
            "select * from ORDERS where STATUS = ? and Customer_Id = ?",
            &shop
        ),
        [suggest(
            "orders",
            &[("status", Filter), ("customer_id", Filter)]
        )]
    );
}

#[test]
fn columns_and_tables_that_are_not_known_are_never_guessed_at() {
    let shop = shop();

    // A table nothing is known about gets no verdict.
    assert_eq!(
        verdicts("select * from sessions where user_id = ?", &shop),
        []
    );
    assert_eq!(
        verdicts(
            "select * from orders o join mystery m on m.id = o.customer_id where m.code = ?",
            &shop
        ),
        [suggest("orders", &[("customer_id", Join)])]
    );

    // A column the table does not have.
    assert_eq!(
        verdicts("select * from orders where nope = ?", &shop),
        [nothing("orders", Why::UnknownColumns)]
    );
    assert_eq!(
        verdicts(
            "select * from orders o where o.nope > ? order by o.gone limit ?",
            &shop
        ),
        [nothing("orders", Why::UnknownColumns)]
    );
    // Beside one it has, the advice rests on the one it has and says it is less certain.
    assert_eq!(
        verdicts("select * from orders where nope = ? and status = ?", &shop),
        [uncertain("orders", &[("status", Filter)])]
    );
    // A bare column that no table of a join has.
    assert_eq!(
        verdicts(
            "select * from orders o join customers c on c.id = o.customer_id where nope = ?",
            &shop
        ),
        [
            nothing("orders", Why::UnknownColumns),
            served("customers", "customers_pkey"),
        ]
    );
    // Sorting by a name the table does not have is sorting by something computed.
    assert_eq!(
        verdicts(
            "select * from orders where status = ? order by rank limit ?",
            &shop
        ),
        [suggest("orders", &[("status", Filter)])]
    );

    // Nothing known at all.
    assert_eq!(verdicts("select * from orders where status = ?", &[]), []);
    // An index without columns, as an index on an expression is reported, covers nothing.
    let tables = shop_with("orders", vec![index("on_expression", &[])]);
    assert_eq!(
        verdicts("select * from orders where status = ?", &tables),
        [suggest("orders", &[("status", Filter)])]
    );
}

#[test]
fn rows_without_a_partner_are_found_by_looking_the_partner_up() {
    let shop = shop();
    let lonely =
        "select c.* from customers c left join orders o on o.customer_id = c.id where o.id is null";

    // Every customer is read, and the orders are looked up by their customer.
    assert_eq!(
        verdicts(lonely, &shop),
        [
            nothing("customers", Why::NoFilter),
            suggest("orders", &[("customer_id", Join)]),
        ]
    );
    assert_eq!(
        verdicts(&format!("{lonely} and c.country = ?"), &shop),
        [
            suggest("customers", &[("country", Filter)]),
            suggest("orders", &[("customer_id", Join)]),
        ]
    );
    // A real condition on the orders is where the reading starts.
    assert_eq!(
        verdicts(
            "select c.* from customers c left join orders o on o.customer_id = c.id where o.status = ?",
            &shop
        ),
        [
            served("customers", "customers_pkey"),
            suggest("orders", &[("status", Filter)]),
        ]
    );
}

#[test]
fn a_right_join_is_read_from_the_table_it_joins_in() {
    let shop = shop();
    let all = "select * from customers c right join orders o on o.customer_id = c.id";

    // Every order is read, and its customer is looked up by the primary key.
    assert_eq!(
        verdicts(all, &shop),
        [
            served("customers", "customers_pkey"),
            nothing("orders", Why::NoFilter),
        ]
    );
    // The orders without a customer: the same reading.
    assert_eq!(
        verdicts(&format!("{all} where c.id is null"), &shop),
        [
            served("customers", "customers_pkey"),
            nothing("orders", Why::NoFilter),
        ]
    );
    // A condition on the orders narrows where the reading starts.
    assert_eq!(
        verdicts(&format!("{all} where o.status = ?"), &shop),
        [
            served("customers", "customers_pkey"),
            suggest("orders", &[("status", Filter)]),
        ]
    );
    // A condition on the customers leaves no order without one: an inner join, read from
    // the customers.
    assert_eq!(
        verdicts(&format!("{all} where c.country = ?"), &shop),
        [
            suggest("customers", &[("country", Filter)]),
            suggest("orders", &[("customer_id", Join)]),
        ]
    );
    // What the ON says about the table that is looked up narrows the lookup.
    assert_eq!(
        verdicts(
            "select * from orders o right join customers c on c.id = o.customer_id and o.status = ? and c.country = ?",
            &shop
        ),
        [
            suggest("orders", &[("customer_id", Join), ("status", Filter)]),
            nothing("customers", Why::NoFilter),
        ]
    );
    // A chain of right joins is read from its last table.
    assert_eq!(
        verdicts(
            "select * from customers c right join orders o on o.customer_id = c.id right join order_items i on i.order_id = o.id",
            &shop
        ),
        [
            served("customers", "customers_pkey"),
            served("orders", "orders_pkey"),
            nothing("order_items", Why::NoFilter),
        ]
    );
    // A full join has no side to start from: the advice is less certain.
    assert_eq!(
        verdicts(
            "select * from customers c full join orders o on o.customer_id = c.id",
            &shop
        ),
        [
            nothing("customers", Why::NoFilter),
            uncertain("orders", &[("customer_id", Join)]),
        ]
    );
}
