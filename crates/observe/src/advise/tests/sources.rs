//! How the tables of a statement are read: joins, subqueries, unions and `with`.

use super::*;

#[test]
fn joins_give_tables_and_pairs_of_columns() {
    for join in [
        "join",
        "inner join",
        "left join",
        "left outer join",
        "straight_join",
    ] {
        let statement = format!(
            "select * from orders o {join} customers c on c.id = o.customer_id where c.country = ?"
        );

        assert_eq!(
            tables(&statement),
            ["orders as o", "customers as c"],
            "{statement}"
        );
        assert_eq!(
            joins(&statement),
            [pair("c.id", "o.customer_id")],
            "{statement}"
        );
        assert_eq!(uses(&statement), [equal("c.country")], "{statement}");
        assert!(!read(&statement).partial, "{statement}");
    }

    // A right join keeps every row of the table it joins in: the tables before it are the
    // ones a row can be missing of. A full join has no side to start from: less certain.
    for (join, optional, partial) in [
        ("right join", &["o"][..], false),
        ("right outer join", &["o"][..], false),
        ("full join", &["o", "c"][..], true),
        ("full outer join", &["o", "c"][..], true),
    ] {
        let statement =
            format!("select * from orders o {join} customers c on c.id = o.customer_id");
        let found = read(&statement);

        assert_eq!(
            tables(&statement),
            ["orders as o", "customers as c"],
            "{statement}"
        );
        assert_eq!(
            joins(&statement),
            [pair("c.id", "o.customer_id")],
            "{statement}"
        );
        assert_eq!(found.optional, optional, "{statement}");
        assert_eq!(found.partial, partial, "{statement}");
    }

    // Several joins, each with its own condition.
    let statement = "select * from order_items i \
        inner join orders o on o.id = i.order_id \
        left join products p on p.id = i.product_id \
        where o.customer_id = ? and i.quantity > ?";
    assert_eq!(
        tables(statement),
        ["order_items as i", "orders as o", "products as p"]
    );
    assert_eq!(
        joins(statement),
        [pair("o.id", "i.order_id"), pair("p.id", "i.product_id")]
    );
    assert_eq!(
        uses(statement),
        [equal("o.customer_id"), range("i.quantity")]
    );

    // A cross join has no condition, and a comma is a cross join.
    assert_eq!(tables("select * from a cross join b"), ["a", "b"]);
    assert!(joins("select * from a cross join b").is_empty());
    assert_eq!(tables("select * from a, b, c"), ["a", "b", "c"]);

    // The condition of a join written in the WHERE.
    let statement =
        "select * from orders o, customers c where c.id = o.customer_id and c.country = ?";
    assert_eq!(joins(statement), [pair("c.id", "o.customer_id")]);
    assert_eq!(uses(statement), [equal("c.country")]);
    assert!(!read(statement).partial);

    // Two columns in one join.
    assert_eq!(
        joins("select * from a join b on b.x = a.x and b.y = a.y"),
        [pair("b.x", "a.x"), pair("b.y", "a.y")]
    );
    // Columns compared any other way join nothing.
    assert!(joins("select * from a join b on b.x > a.x").is_empty());
    assert_eq!(
        uses("select * from a join b on b.x > a.x"),
        [unusable("b.x"), unusable("a.x")]
    );

    // Tables joined in parentheses.
    assert_eq!(
        tables("select * from a left join (b inner join c on c.b_id = b.id) on b.a_id = a.id"),
        ["a", "b", "c"]
    );
    // A function named like a join is none.
    assert_eq!(
        uses("select * from users where left(name, ?) = ?"),
        [unusable("name")]
    );
}

#[test]
fn a_natural_join_and_using_are_read_as_far_as_they_go() {
    let found = read("select * from orders join customers using (customer_id)");
    assert_eq!(
        found.joins,
        [(
            ColumnRef {
                qualifier: Some("orders".to_owned()),
                column: "customer_id".to_owned()
            },
            ColumnRef {
                qualifier: Some("customers".to_owned()),
                column: "customer_id".to_owned()
            }
        )]
    );
    assert!(!found.partial);

    // With aliases, and two columns.
    assert_eq!(
        joins("select * from a x join b y using (p, q)"),
        [pair("x.p", "y.p"), pair("x.q", "y.q")]
    );

    // With two tables before it, which of them has the column is not written down.
    let found = read("select * from a join b on b.a_id = a.id join c using (b_id)");
    assert_eq!(found.joins.len(), 2);
    assert!(found.partial);

    // Which columns a natural join compares is not written down at all.
    let found = read("select * from a natural join b");
    assert_eq!(found.tables.len(), 2);
    assert!(found.joins.is_empty());
    assert!(found.partial);
    assert!(read("select * from a natural left outer join b").partial);
}

#[test]
fn a_value_in_the_on_of_a_join_narrows_the_joined_table() {
    // In an inner join it is as good as in the WHERE, but does not say where to start.
    let found = read("select * from a join b on b.a_id = a.id and b.kind = ? and a.live = ?");
    assert_eq!(
        found
            .filters
            .iter()
            .map(|filter| (written(&filter.column), filter.kind, filter.joined))
            .collect::<Vec<_>>(),
        [
            ("b.kind".to_owned(), Use::Equal, true),
            ("a.live".to_owned(), Use::Equal, true)
        ]
    );
    assert!(!found.partial);

    // A left join keeps every row of the tables before it: what its ON says about them
    // narrows nothing.
    let found = read("select * from a left join b on b.a_id = a.id and b.kind = ? and a.live = ?");
    assert_eq!(
        found
            .filters
            .iter()
            .map(|filter| (written(&filter.column), filter.joined))
            .collect::<Vec<_>>(),
        [("b.kind".to_owned(), true)]
    );
    assert!(!found.partial);

    // With an alias, the alias is what counts.
    assert_eq!(
        uses("select * from a left join b as x on x.a_id = a.id and x.kind > ?"),
        [range("x.kind")]
    );
    // A bare column could be either table's.
    let found = read("select * from a left join b on b.a_id = a.id and kind = ?");
    assert!(found.filters.is_empty());
    assert!(found.partial);

    // The WHERE after the joins is read as ever.
    let found = read("select * from a left join b on b.a_id = a.id where a.live = ?");
    assert_eq!(found.filters.len(), 1);
    assert!(!found.filters[0].joined);

    // A right join is the same the other way around: it keeps every row of the table it
    // joins in, so only what its ON says about the tables before it narrows anything.
    let found = read("select * from a right join b on b.a_id = a.id and b.kind = ? and a.live = ?");
    assert_eq!(
        found
            .filters
            .iter()
            .map(|filter| (written(&filter.column), filter.joined))
            .collect::<Vec<_>>(),
        [("a.live".to_owned(), true)]
    );
    assert_eq!(found.joins.len(), 1);
    assert!(!found.partial);
    let found = read("select * from a right join b on b.a_id = a.id and live = ?");
    assert!(found.filters.is_empty());
    assert!(found.partial);

    // The value conditions of a full join are left out.
    let found = read("select * from a full join b on b.a_id = a.id and b.kind = ?");
    assert!(found.filters.is_empty());
    assert_eq!(found.joins.len(), 1);
    assert!(found.partial);

    // Tables joined in as a group: which of them a condition is about is not followed.
    let grouped =
        "select * from a left join (b join c on c.b_id = b.id) on b.a_id = a.id and c.kind = ?";
    let found = read(grouped);
    assert_eq!(tables(grouped), ["a", "b", "c"]);
    assert_eq!(found.optional, ["b", "c"]);
    assert!(found.filters.is_empty());
    assert_eq!(found.joins.len(), 2);
    assert!(found.partial);
}

#[test]
fn a_subquery_is_read_on_its_own() {
    // In the WHERE.
    let found = read(
        "select * from posts where author_id = ? and exists (select 1 from comments where comments.post_id = posts.id and comments.approved = ?)",
    );
    assert_eq!(found.tables.len(), 1);
    assert_eq!(found.filters.len(), 1);
    assert!(found.partial);
    assert_eq!(found.subqueries.len(), 1);
    let inner = &found.subqueries[0];
    assert_eq!(inner.tables[0].name, "comments");
    assert_eq!(
        inner.joins,
        [(
            ColumnRef {
                qualifier: Some("comments".to_owned()),
                column: "post_id".to_owned()
            },
            ColumnRef {
                qualifier: Some("posts".to_owned()),
                column: "id".to_owned()
            }
        )]
    );
    assert_eq!(inner.filters.len(), 1);
    assert!(!inner.partial);

    let found = read(
        "select * from posts where not exists (select 1 from comments where comments.post_id = posts.id)",
    );
    assert!(found.filters.is_empty());
    assert_eq!(found.subqueries.len(), 1);

    // In the list of what is selected.
    let found = read(
        "select posts.*, (select count(*) from comments where comments.post_id = posts.id) as comments_count from posts where posts.author_id = ?",
    );
    assert_eq!(
        tables(
            "select posts.*, (select count(*) from comments where comments.post_id = posts.id) as comments_count from posts"
        ),
        ["posts"]
    );
    assert_eq!(found.subqueries.len(), 1);
    assert_eq!(found.filters.len(), 1);

    // In the FROM: its alias is no table.
    let found = read(
        "select * from (select customer_id, sum(total) as spent from orders where status = ? group by customer_id) as totals where totals.spent > ?",
    );
    assert!(found.tables.is_empty());
    assert_eq!(found.derived, ["totals"]);
    assert_eq!(found.subqueries.len(), 1);
    assert_eq!(found.subqueries[0].tables[0].name, "orders");
    assert_eq!(found.subqueries[0].group.len(), 1);
    assert!(found.partial);

    // Joined with a table.
    let found = read(
        "select * from orders o join (select customer_id, max(created_at) as latest from orders group by customer_id) l on l.customer_id = o.customer_id and l.latest = o.created_at",
    );
    assert_eq!(found.tables.len(), 1);
    assert_eq!(found.derived, ["l"]);
    assert_eq!(found.joins.len(), 2);

    // One inside another.
    let found = read(
        "select * from a where x in (select a_id from b where y in (select b_id from c where z = ?))",
    );
    assert_eq!(found.subqueries.len(), 1);
    assert_eq!(found.subqueries[0].subqueries.len(), 1);
    assert_eq!(found.subqueries[0].subqueries[0].tables[0].name, "c");

    // A function that returns rows is no table either.
    let found = read("select * from json_each(?) as item join tags on tags.name = item.value");
    assert_eq!(found.tables.len(), 1);
    assert_eq!(found.derived, ["item"]);
    assert!(found.partial);
}

#[test]
fn the_sides_of_a_union_are_statements_of_their_own() {
    // As PostgreSQL and MySQL get it from the query builder.
    let found = read(
        "(select `id` from `users` where `role` = ?) union (select `id` from `admins` where `active` = ?) order by `id` asc limit ?",
    );
    assert_eq!(found.verb, Verb::Select);
    assert!(found.tables.is_empty());
    assert!(found.partial);
    assert_eq!(found.subqueries.len(), 2);
    assert_eq!(found.subqueries[0].tables[0].name, "users");
    assert_eq!(found.subqueries[1].tables[0].name, "admins");
    assert!(!found.subqueries[0].limited);

    // As SQLite gets it.
    let found = read(
        "select * from (select `id` from `users` where `role` = ?) union all select * from (select `id` from `admins`)",
    );
    assert_eq!(found.subqueries.len(), 2);
    assert_eq!(found.subqueries[0].subqueries[0].tables[0].name, "users");

    // Without parentheses, what follows the last side sorts the whole result.
    let found =
        read("select a from t where b = ? union select a from u where c = ? order by a limit ?");
    assert_eq!(found.subqueries.len(), 2);
    let last = &found.subqueries[1];
    assert_eq!(last.tables[0].name, "u");
    assert_eq!(last.filters.len(), 1);
    assert!(last.order.is_empty() && !last.limited);

    // In parentheses, a side's sorting and limit are its own.
    let found = read("(select a from t order by a limit ?) union (select a from u)");
    assert!(found.subqueries[0].limited);
    assert_eq!(found.subqueries[0].order.len(), 1);

    for operator in [
        "union",
        "union all",
        "union distinct",
        "intersect",
        "except",
    ] {
        let statement = format!("select a from t {operator} select a from u");
        assert_eq!(read(&statement).subqueries.len(), 2, "{statement}");
    }

    // A single select in parentheses with its sorting outside.
    let found = read("(select a from t where b = ?) order by a");
    assert_eq!(found.tables[0].name, "t");
    assert!(found.partial);
    // And one that is just wrapped.
    let found = read("((select a from t where b = ?))");
    assert_eq!(found.tables[0].name, "t");
    assert!(!found.partial);
}

#[test]
fn a_with_names_statements_that_are_no_tables() {
    let found = read(
        "with recent as (select * from orders where created_at > ?) select * from recent join customers on customers.id = recent.customer_id where customers.country = ?",
    );
    assert_eq!(
        tables(
            "with recent as (select * from orders where created_at > ?) select * from recent join customers on customers.id = recent.customer_id"
        ),
        ["customers"]
    );
    assert_eq!(found.derived, ["recent"]);
    assert!(found.partial);
    assert_eq!(found.subqueries.len(), 1);
    assert_eq!(found.subqueries[0].tables[0].name, "orders");

    // Several, one reading another, with column names and a hint.
    let found = read(
        "with recursive a (id) as (select id from t where parent_id is null), b as not materialized (select * from a join u on u.t_id = a.id) select * from b",
    );
    assert!(found.tables.is_empty());
    assert_eq!(found.subqueries.len(), 2);
    assert_eq!(found.subqueries[0].tables[0].name, "t");
    // `a` is no table inside `b` either.
    assert_eq!(
        found.subqueries[1]
            .tables
            .iter()
            .map(|table| table.name.as_str())
            .collect::<Vec<_>>(),
        ["u"]
    );

    // A name that hides a real table hides it everywhere in the statement.
    let found = read(
        "with users as (select * from people where active = ?) select * from orders where user_id in (select id from users)",
    );
    assert_eq!(found.tables[0].name, "orders");
    assert!(
        found
            .subqueries
            .iter()
            .all(|inner| inner.tables.iter().all(|table| table.name != "users"))
    );

    // In front of a write.
    let found = read(
        "with old as (select id from jobs where created_at < ?) delete from jobs where id in (select id from old)",
    );
    assert_eq!(found.verb, Verb::Delete);
    assert_eq!(found.tables[0].name, "jobs");

    // A `with` that is cut off is not read.
    assert_eq!(shape("with a as (select 1"), None);
    assert_eq!(shape("with a as"), None);
    assert_eq!(shape("with"), None);
}

#[test]
fn is_null_after_a_left_join_asks_for_the_rows_without_a_partner() {
    let found = read("select a.* from a left join b on b.a_id = a.id where b.id is null");
    assert_eq!(found.optional, ["b"]);
    assert!(found.filters.is_empty());
    assert_eq!(found.joins.len(), 1);
    assert!(found.filtered && !found.partial);

    // With an alias, and beside a condition that does narrow the rows.
    let statement =
        "select * from a left join b as x on x.a_id = a.id where x.id is null and a.kind = ?";
    assert_eq!(read(statement).optional, ["x"]);
    assert_eq!(uses(statement), [equal("a.kind")]);

    // `is null` on a table whose rows are all there is an equality like any other.
    assert_eq!(
        uses("select * from a left join b on b.a_id = a.id where a.deleted_at is null"),
        [equal("a.deleted_at")]
    );
    // Any other condition on the joined table narrows it, and makes the join an inner one.
    assert_eq!(
        uses(
            "select * from a left join b on b.a_id = a.id where b.kind = ? and b.gone is not null"
        ),
        [equal("b.kind"), unusable("b.gone")]
    );
    // A bare column could be either table's.
    let found = read("select * from a left join b on b.a_id = a.id where gone is null");
    assert!(found.filters.is_empty());
    assert!(found.partial);
    // After a right join, the tables before it are the ones a row can be missing of.
    let found = read("select b.* from a right join b on b.a_id = a.id where a.id is null");
    assert_eq!(found.optional, ["a"]);
    assert!(found.filters.is_empty());
    assert!(!found.partial);
    assert_eq!(
        uses("select * from a right join b on b.a_id = a.id where b.gone is null"),
        [equal("b.gone")]
    );
    // Several joins: each adds the tables a row of which it can leave out, once.
    assert_eq!(
        read(
            "select * from a left join b on b.a_id = a.id right join c on c.a_id = a.id left join d on d.c_id = c.id"
        )
        .optional,
        ["b", "a", "d"]
    );
    // A subquery that is joined in counts by its name.
    assert_eq!(
        read("select * from a left join (select a_id from b) as x on x.a_id = a.id where x.a_id is null")
            .optional,
        ["x"]
    );
    // Without a left join there is nothing to ask.
    assert!(
        read("select * from a join b on b.a_id = a.id where b.id is null")
            .optional
            .is_empty()
    );
    assert_eq!(
        uses("select * from a join b on b.a_id = a.id where b.id is null"),
        [equal("b.id")]
    );
}
