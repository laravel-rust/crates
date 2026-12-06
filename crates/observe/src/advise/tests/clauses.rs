//! How sorting and grouping are read, and how updates, deletes and inserts are.

use super::*;

#[test]
fn sorting_is_read_when_it_is_by_plain_columns() {
    assert_eq!(
        order("select * from t order by a"),
        [("a".to_owned(), false)]
    );
    assert_eq!(
        order("select * from t order by a asc, b asc"),
        [("a".to_owned(), false), ("b".to_owned(), false)]
    );
    assert_eq!(
        order("select * from t order by `t`.`a` desc, b desc"),
        [("t.a".to_owned(), true), ("b".to_owned(), true)]
    );
    assert_eq!(
        order("select * from t order by a desc, b"),
        [("a".to_owned(), true), ("b".to_owned(), false)]
    );
    assert_eq!(
        order("select * from t where c = ? ORDER BY a DESC limit ?"),
        [("a".to_owned(), true)]
    );

    // By anything else, nothing is kept and the shape says so.
    for sorting in [
        "lower(a)",
        "a, lower(b)",
        "random()",
        "?",
        "a nulls last",
        "a desc nulls first",
        "a collate nocase",
        "a + b",
        "case when a = ? then ? else ? end",
        "field(a, ?, ...)",
        "a is null, a asc",
    ] {
        let statement = format!("select * from t order by {sorting}");
        let found = read(&statement);

        assert!(found.order.is_empty(), "{statement}");
        assert!(found.partial, "{statement}");
    }

    // Sorting by a name that the select computes is not sorting by the column of that name.
    for statement in [
        "select lower(name) as name from t order by name",
        "select count(*) as total from t group by a order by total desc",
        "select sum(x) total from t group by a order by total",
    ] {
        let found = read(statement);
        assert!(found.order.is_empty(), "{statement}");
        assert!(found.partial, "{statement}");
    }
    // A column under its own name is still the column.
    assert_eq!(
        order("select t.name as name, id as id from t order by name, id"),
        [("name".to_owned(), false), ("id".to_owned(), false)]
    );
}

#[test]
fn a_statement_says_whether_it_sorts_and_groups_at_all() {
    for (statement, sorted, grouped) in [
        ("select * from t", false, false),
        ("select * from t order by a", true, false),
        ("select * from t order by lower(a)", true, false),
        ("select a from t group by a", false, true),
        ("select count(*) from t group by date(a)", false, true),
        (
            "select a, count(*) as n from t group by a order by n desc limit ?",
            true,
            true,
        ),
        (
            "select a from t where b = ? GROUP BY a HAVING count(*) > ? ORDER BY a",
            true,
            true,
        ),
        // The sorting and grouping of a subquery are its own.
        (
            "select * from t where a in (select b from u group by b order by b)",
            false,
            false,
        ),
        (
            "update t set a = ? where b = ? order by c limit ?",
            false,
            false,
        ),
    ] {
        let found = read(statement);
        assert_eq!(
            (found.sorted, found.grouped),
            (sorted, grouped),
            "{statement}"
        );
    }
}

#[test]
fn grouping_is_read_when_it_is_by_plain_columns() {
    assert_eq!(group("select a, count(*) from t group by a"), ["a"]);
    assert_eq!(
        group(
            "select a, b, count(*) from t where c = ? group by t.a, b having count(*) > ? order by a"
        ),
        ["t.a", "b"]
    );
    // What HAVING says is about groups, not about rows.
    assert_eq!(
        uses("select a, count(*) from t where c = ? group by a having count(*) > ? and max(d) < ?"),
        [equal("c")]
    );

    for grouping in [
        "date(a)",
        "a, lower(b)",
        "?",
        "a with rollup",
        "rollup(a, b)",
    ] {
        let statement = format!("select count(*) from t group by {grouping}");
        let found = read(&statement);

        assert!(found.group.is_empty(), "{statement}");
        assert!(found.partial, "{statement}");
    }
}

#[test]
fn an_update_is_read_by_its_where() {
    let statement = "update `orders` set `status` = ?, `total` = `total` + ? where `id` = ?";
    let found = read(statement);
    assert_eq!(found.verb, Verb::Update);
    assert_eq!(tables(statement), ["orders"]);
    // What SET assigns is no comparison.
    assert_eq!(uses(statement), [equal("id")]);
    assert!(found.filtered && !found.partial);

    // Without a WHERE it changes every row.
    let found = read("update orders set status = ?");
    assert!(found.filters.is_empty() && !found.filtered);

    // With an alias, as PostgreSQL and SQLite get it.
    let statement = r#"update "orders" as "o" set "status" = ? where "o"."customer_id" = ? and "o"."status" = ?"#;
    assert_eq!(tables(statement), ["orders as o"]);
    assert_eq!(uses(statement), [equal("o.customer_id"), equal("o.status")]);

    // PostgreSQL's FROM and MySQL's join.
    let statement = "update orders o set status = c.status from customers c where c.id = o.customer_id and c.country = ?";
    assert_eq!(tables(statement), ["orders as o", "customers as c"]);
    assert_eq!(joins(statement), [pair("c.id", "o.customer_id")]);
    assert_eq!(uses(statement), [equal("c.country")]);

    let statement = "update orders o join customers c on c.id = o.customer_id set o.status = ? where c.country = ?";
    assert_eq!(tables(statement), ["orders as o", "customers as c"]);
    assert_eq!(joins(statement), [pair("c.id", "o.customer_id")]);
    assert_eq!(uses(statement), [equal("c.country")]);

    for statement in [
        "update or ignore t set a = ? where b = ?",
        "update low_priority ignore t set a = ? where b = ?",
        "update only t set a = ? where b = ?",
        "UPDATE t SET a = ? WHERE b = ? RETURNING id",
        "update t set a = ? where b = ? order by c limit ?",
        "update t set a = (select max(x) from u) where b = ?",
    ] {
        assert_eq!(tables(statement), ["t"], "{statement}");
        assert_eq!(uses(statement), [equal("b")], "{statement}");
    }

    // An update that sets nothing is no statement.
    assert_eq!(shape("update t where a = ?"), None);
    assert_eq!(shape("update"), None);
}

#[test]
fn a_delete_is_read_by_its_where() {
    let statement = "delete from `jobs` where `queue` = ? and `reserved_at` < ?";
    let found = read(statement);
    assert_eq!(found.verb, Verb::Delete);
    assert_eq!(tables(statement), ["jobs"]);
    assert_eq!(uses(statement), [equal("queue"), range("reserved_at")]);
    assert!(found.filtered && !found.partial);

    // The query builder's form with an alias, on PostgreSQL and on MySQL.
    assert_eq!(
        tables(r#"delete from "jobs" as "j" where "j"."id" = ?"#),
        ["jobs as j"]
    );
    let statement = "delete `j` from `jobs` as `j` where `j`.`id` = ?";
    assert_eq!(tables(statement), ["jobs as j"]);
    assert_eq!(uses(statement), [equal("j.id")]);

    // With other tables to choose the rows by.
    let statement = "delete from order_items using orders where orders.id = order_items.order_id and orders.status = ?";
    assert_eq!(tables(statement), ["order_items", "orders"]);
    assert_eq!(
        joins(statement),
        [pair("orders.id", "order_items.order_id")]
    );
    assert_eq!(uses(statement), [equal("orders.status")]);

    let statement =
        "delete i from order_items i join orders o on o.id = i.order_id where o.status = ?";
    assert_eq!(tables(statement), ["order_items as i", "orders as o"]);

    // SQLite's truncate.
    let found = read("delete from `jobs`");
    assert!(!found.filtered && found.filters.is_empty());

    for statement in [
        "delete from only t where a = ?",
        "DELETE FROM t WHERE a = ? RETURNING *",
        "delete from t where a = ? order by b limit ?",
        "delete low_priority quick ignore from t where a = ?",
    ] {
        assert_eq!(tables(statement), ["t"], "{statement}");
        assert_eq!(uses(statement), [equal("a")], "{statement}");
    }

    assert_eq!(shape("delete"), None);
    assert_eq!(shape("delete t where a = ?"), None);
}

#[test]
fn an_insert_has_a_table_and_nothing_to_index() {
    for statement in [
        "insert into `orders` (`customer`, `total`) values (?, ...)",
        "insert into `orders` (`customer`, `total`) values (?, ...), ...",
        r#"insert into "orders" ("customer", "total") values (?, ...) returning "id""#,
        r#"insert into "public"."orders" ("customer") values (?) returning *"#,
        "insert into `orders` () values ()",
        r#"insert into "orders" default values"#,
        "insert ignore into `orders` (`customer`) values (?)",
        "insert or ignore into `orders` (`customer`) values (?)",
        "insert or replace into orders (customer) values (?)",
        r#"insert into "orders" ("customer") values (?) on conflict do nothing"#,
        r#"insert into "orders" ("id", "total") values (?, ...) on conflict ("id") do update set "total" = "excluded"."total""#,
        "insert into `orders` (`id`, `total`) values (?, ...) as `excluded` on duplicate key update `total` = `excluded`.`total`",
        "insert into `orders` (`id`, `total`) values (?, ...) on duplicate key update `total` = values(`total`)",
        "insert into orders set customer = ?, total = ?",
        "replace into orders (customer) values (?)",
        "INSERT orders (customer) VALUES (?)",
    ] {
        let found = read(statement);

        assert_eq!(found.verb, Verb::Insert, "{statement}");
        assert_eq!(tables(statement), ["orders"], "{statement}");
        assert!(
            found.filters.is_empty() && found.joins.is_empty(),
            "{statement}"
        );
        assert!(found.subqueries.is_empty(), "{statement}");
        assert!(!found.partial && !found.filtered, "{statement}");
    }

    // The select it takes its rows from is read on its own.
    let found = read(
        "insert into archive (id, total) select id, total from orders where created_at < ? on conflict (id) do nothing returning id",
    );
    assert_eq!(found.verb, Verb::Insert);
    assert_eq!(
        tables("insert into archive (id, total) select id, total from orders where created_at < ?"),
        ["archive"]
    );
    assert_eq!(found.subqueries.len(), 1);
    assert_eq!(found.subqueries[0].tables[0].name, "orders");
    assert_eq!(found.subqueries[0].filters.len(), 1);
    assert!(!found.subqueries[0].partial);

    // Unions and all.
    let found = read("insert into t select a from u union all select a from v");
    assert_eq!(found.verb, Verb::Insert);
    assert_eq!(found.subqueries[0].subqueries.len(), 2);

    assert_eq!(shape("insert"), None);
    assert_eq!(shape("insert into"), None);
}
