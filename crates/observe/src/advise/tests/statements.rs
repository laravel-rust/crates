//! How whole statements are read: names, aliases, limits, endings, and what is no
//! statement at all.

use super::*;

#[test]
fn the_statements_the_query_builder_writes_are_read_in_full() {
    // As recorded from a SQLite or MySQL connection.
    let found = read("select `id`, `name`, `price` from `products` where `slug` = ? limit ?");
    assert_eq!(found.verb, Verb::Select);
    assert_eq!(
        found.tables,
        [TableRef {
            name: "products".to_owned(),
            alias: None
        }]
    );
    assert_eq!(
        found.filters,
        [ColumnUse {
            column: ColumnRef {
                qualifier: None,
                column: "slug".to_owned()
            },
            kind: Use::Equal,
            joined: false,
            several: false,
        }]
    );
    assert!(found.joins.is_empty() && found.order.is_empty() && found.group.is_empty());
    assert!(found.limited && found.filtered && !found.partial);
    assert!(!found.sorted && !found.grouped);
    assert!(found.subqueries.is_empty() && found.derived.is_empty());

    // As recorded from PostgreSQL.
    let found = read(
        r#"select "orders".* from "orders" where "orders"."customer_id" = ? and "orders"."created_at" >= ? order by "orders"."created_at" desc limit ? offset ?"#,
    );
    assert_eq!(
        uses(
            r#"select * from "orders" where "orders"."customer_id" = ? and "orders"."created_at" >= ?"#
        ),
        [equal("orders.customer_id"), range("orders.created_at")]
    );
    assert_eq!(found.order.len(), 1);
    assert!(found.order[0].1);
    assert!(found.limited && !found.partial);

    for statement in [
        "select `name` from `products` order by `name` asc",
        "select count(*) as `aggregate` from `products`",
        "select count(*) as `aggregate` from `orders` where `status` = ?",
        "update `products` set `stock` = `stock` - ? where `id` = ?",
        "update `orders` set `status` = ? where `id` = ?",
        "insert into `orders` (`customer`, `total`, `created_at`) values (?, ...) returning `id`",
        "insert into `products` (`slug`, `name`, `price`) values (?, ...), ...",
        "select exists(select 1 from `jobs` where `queue` = ?) as `exists`",
    ] {
        assert!(shape(statement).is_some(), "{statement}");
    }
}

#[test]
fn names_are_read_however_they_are_written() {
    for statement in [
        "select * from users where email = ?",
        "SELECT * FROM users WHERE email = ?",
        "select * from `users` where `email` = ?",
        r#"select * from "users" where "email" = ?"#,
        r#"select * from "public"."users" where "email" = ?"#,
        "select * from app.users where email = ?",
        "select * from db.app.users where email = ?",
        "select *\n\tfrom users\n  where email=?",
        "select * from users where (email) = (?)",
        "select * from users where ((email = ?))",
    ] {
        assert_eq!(tables(statement), ["users"], "{statement}");
        assert_eq!(uses(statement), [equal("email")], "{statement}");
        assert!(!read(statement).partial, "{statement}");
    }

    // The case is kept as written, so that the caller can compare it as the database does.
    assert_eq!(tables(r#"select * from "Users""#), ["Users"]);
    assert_eq!(
        uses(r#"select * from "Users" where "Users"."Email" = ?"#),
        [equal("Users.Email")]
    );
    // A qualified column keeps its qualifier, and loses a schema in front of it.
    assert_eq!(
        uses("select * from users where users.email = ? and app.users.id > ?"),
        [equal("users.email"), range("users.id")]
    );
    // A name that needs its quotes.
    assert_eq!(
        uses("select * from `order items` where `unit price` > ?"),
        [range("unit price")]
    );
    assert_eq!(tables("select * from `order items`"), ["order items"]);
}

#[test]
fn an_alias_is_read_with_and_without_as() {
    assert_eq!(tables("select * from users as u"), ["users as u"]);
    assert_eq!(tables("select * from users u"), ["users as u"]);
    assert_eq!(tables(r#"select * from "users" as "u""#), ["users as u"]);
    assert_eq!(
        tables("select * from `users` `u` where `u`.`id` = ?"),
        ["users as u"]
    );
    assert_eq!(
        tables("select * from users u, orders as o"),
        ["users as u", "orders as o"]
    );
    // What follows a table and is no alias.
    assert_eq!(tables("select * from users where id = ?"), ["users"]);
    assert_eq!(tables("select * from users order by id"), ["users"]);
    assert_eq!(tables("select * from users limit ?"), ["users"]);
    assert_eq!(
        tables("select * from users join orders on orders.user_id = users.id"),
        ["users", "orders"]
    );
    assert_eq!(tables("select * from users for update"), ["users"]);
    assert_eq!(tables("select * from only users"), ["users"]);
}

#[test]
fn a_limit_is_seen_in_every_dialect() {
    for (paging, limited) in [
        ("limit ?", true),
        ("limit ? offset ?", true),
        ("limit ?, ?", true),
        ("offset ? limit ?", true),
        ("LIMIT ? OFFSET ?", true),
        ("limit (?)", true),
        ("fetch first ? rows only", true),
        ("offset ? rows fetch next ? rows only", true),
        // Every row from a place on: no limit.
        ("limit -? offset ?", false),
        ("limit all offset ?", false),
        ("offset ?", false),
        ("", false),
    ] {
        let statement = format!("select * from t where a = ? order by b {paging}");
        let found = read(&statement);

        assert_eq!(found.limited, limited, "{statement}");
        assert_eq!(uses(&statement), [equal("a")], "{statement}");
        assert_eq!(found.order.len(), 1, "{statement}");
        assert!(!found.partial, "{statement}");
    }

    assert!(read("select top ? * from t where a = ?").limited);
    assert!(read("select top (?) a, b from t").limited);

    // A column that is named like a clause keeps the statement readable.
    assert_eq!(
        uses("select * from t where `limit` = ? and `offset` > ?"),
        [equal("limit"), range("offset")]
    );
    assert_eq!(uses("select * from t where offset = ?"), [equal("offset")]);
}

#[test]
fn what_follows_the_sorting_is_left_alone() {
    for ending in [
        "for update",
        "for update skip locked",
        "for update nowait",
        "for share",
        "for no key update",
        "lock in share mode",
    ] {
        let statement = format!("select * from jobs where queue = ? order by id limit ? {ending}");
        let found = read(&statement);

        assert_eq!(tables(&statement), ["jobs"], "{statement}");
        assert_eq!(uses(&statement), [equal("queue")], "{statement}");
        assert!(found.limited && !found.partial, "{statement}");
        assert_eq!(found.order.len(), 1, "{statement}");
    }

    // Without a sorting or a limit in front.
    assert_eq!(
        uses("select * from jobs where queue = ? for update"),
        [equal("queue")]
    );
}

#[test]
fn distinct_from_does_not_start_a_from() {
    let statement =
        r#"select * from "users" where "deleted_at" is distinct from ? and "email" = ?"#;
    assert_eq!(tables(statement), ["users"]);
    assert_eq!(uses(statement), [unusable("deleted_at"), equal("email")]);

    let statement = "select a is not distinct from b as same from t where c = ?";
    assert_eq!(tables(statement), ["t"]);
    assert_eq!(uses(statement), [equal("c")]);
}

#[test]
fn a_select_without_a_table_and_odd_selections_are_read() {
    let found = read("select 1");
    assert_eq!(found.verb, Verb::Select);
    assert!(found.tables.is_empty() && !found.filtered);
    assert!(read("select ? where ? = ?").filtered);
    assert_eq!(tables("select distinct a from t"), ["t"]);
    assert_eq!(tables("select all a, b as c, t.d e from t"), ["t"]);
    assert_eq!(tables("select extract(year from created_at) from t"), ["t"]);
    assert_eq!(tables("select substring(name from ? for ?) from t"), ["t"]);
    assert_eq!(
        tables("select case when a = ? then b else c end from t where d = ?"),
        ["t"]
    );
    assert_eq!(tables("select count(*) filter (where a = ?) from t"), ["t"]);
    assert!(uses("select count(*) filter (where a = ?) from t").is_empty());

    // Counting rows off with a window is beyond an index of one table.
    let found = read("select row_number() over (partition by a order by b) from t where c = ?");
    assert!(found.partial);
    assert_eq!(found.filters.len(), 1);
    assert!(read("select sum(x) over w from t window w as (partition by a)").partial);
    assert!(read("select a into outfile ? from t").partial);
}

#[test]
fn comments_placeholders_and_whitespace_change_nothing() {
    let plain = read("select * from users where email = ? and age > ? limit ?");

    for statement in [
        "select * from users where email = $1 and age > $2 limit $3",
        "select * from users where email = :email and age > :age limit :limit",
        "select * from users where email = 'a@b.test' and age > 41 limit 10",
        "select * from users where email = @email and age > @age limit 5",
        "select *\n  from users -- the people\n  where email = ? /* theirs */\n    and age > ?\n  limit ?",
        "  select  *  from  users  where  email=?  and  age>?  limit  ?  ",
        "select * from users where email = ? and age > ? limit ?;",
        ";select * from users where email = ? and age > ? limit ?;;",
        "SELECT * FROM users WHERE email = ? AND age > ? LIMIT ?",
    ] {
        assert_eq!(read(statement), plain, "{statement}");
    }

    // Of several statements the first is read, and the shape says there was more.
    let found = read("select * from users where email = ?; delete from users");
    assert_eq!(found.verb, Verb::Select);
    assert!(found.partial);
}

#[test]
fn what_is_no_statement_to_index_gives_nothing() {
    for statement in [
        "",
        "   ",
        ";",
        "-- nothing",
        "pragma foreign_keys = on",
        "PRAGMA table_info(`users`)",
        "begin",
        "begin immediate",
        "commit",
        "rollback",
        "savepoint a",
        "set names utf8mb4",
        "show tables",
        "create table t (a int)",
        "create index t_a_index on t (a)",
        "alter table t add column b int",
        "drop table t",
        "truncate table t",
        "explain select * from t",
        "analyze t",
        "vacuum",
        "call cleanup(?)",
        "values (?, ?)",
        "table t",
        "(",
        ")",
        "()",
        "?",
        "from t where a = ?",
        "where a = ?",
        "selects * from t",
        "\u{0}\u{1}",
        "🙂",
    ] {
        assert_eq!(shape(statement), None, "{statement:?}");
    }

    // Recognized, and left unread.
    let found = read("merge into t using s on t.id = s.id when matched then update set a = s.a");
    assert_eq!(found.verb, Verb::Other);
    assert!(found.partial && found.tables.is_empty());
}

#[test]
fn hints_and_other_decorations_of_a_table_are_stepped_over() {
    for statement in [
        "select * from t use index (t_a_index) where a = ?",
        "select * from t force index for order by (t_a_index) where a = ?",
        "select * from t use index for group by (t_a_index) where a = ?",
        "select * from t ignore index for join (t_a_index) where a = ?",
        "select * from t ignore key (t_a_index) where a = ?",
        "select * from t partition (p0, p1) where a = ?",
        "select * from t tablesample bernoulli (?) where a = ?",
        "select * from t with (nolock) where a = ?",
    ] {
        let found = read(statement);

        assert_eq!(tables(statement), ["t"], "{statement}");
        assert_eq!(uses(statement), [equal("a")], "{statement}");
        assert!(found.partial, "{statement}");
    }

    // An alias in front of a hint, and names for the columns behind an alias.
    assert_eq!(
        tables("select * from t as x use index (i) join u y force index (j) on y.t_id = x.id"),
        ["t as x", "u as y"]
    );
    assert_eq!(
        read("select * from generate_series(?, ?) as g (n) join t on t.n = g.n").derived,
        ["g"]
    );
    // A lateral subquery reads the tables before it.
    let found = read("select * from t, lateral (select * from u where u.t_id = t.id limit ?) as l");
    assert_eq!(found.tables.len(), 1);
    assert_eq!(found.derived, ["l"]);
    assert!(found.partial);
    // Something this reader has never seen ends the table, not the reading.
    let found = read("select * from t as of system time ? join u on u.t_id = t.id where u.a = ?");
    assert_eq!(found.tables.len(), 2);
    assert!(found.partial);
    assert_eq!(found.filters.len(), 1);
}

#[test]
fn a_statement_that_is_cut_off_is_read_as_far_as_it_goes() {
    let found = read("select * from t where a in (?, ?, ");
    assert_eq!(found.tables[0].name, "t");
    assert!(found.partial);

    let found = read("select * from t where a = ? and b in (select x from u where");
    assert_eq!(found.filters.len(), 2);
    assert!(found.partial);

    let found = read("select * from t where a = ? and");
    assert_eq!(found.filters.len(), 1);
    let found = read("select * from t where");
    assert!(found.filtered && found.filters.is_empty());
    assert_eq!(read("select * from").tables.len(), 0);
    assert_eq!(read("select * from t order by").order.len(), 0);

    // An ending inside a name, a string or a comment, or on a word that needs another one.
    for statement in [
        "select * from t where a = ? and",
        "select * from t where",
        "select * from t where a =",
        "select * from t where a = ? order by",
        "select * from t where a in",
        "select * from t where a = ? and `b",
        "select * from t where a = ? and b = 'unfinis",
        "select * from t where a = ? /* and b",
        "select a, b, from t where c = ?,",
        "select * from t join",
        "select * from t t2 left",
        "select * from t where a = ? and t.",
        "select * from t where a between ? and",
    ] {
        assert!(read(statement).partial, "{statement}");
    }
    // Endings that are whole.
    for statement in [
        "select * from t where a = ?",
        "select * from t where a is null",
        "select * from t where a = ? for update",
        "select * from t order by a desc",
        "select count(*) from t",
        "select *",
        "select t.* from t",
        "insert into t default values",
        "insert into t (a) values (?) on conflict do nothing",
        "select * from t where a = ? limit all",
        "select * from t where a = ? -- the end",
        "select * from t where a = ?;",
        "select * from t where `a` = 'b'",
    ] {
        assert!(!read(statement).partial, "{statement}");
    }
}

#[test]
fn deep_nesting_is_cut_short_instead_of_followed_forever() {
    let depth = 5_000;

    let nested = format!(
        "select * from t where a = {}?{}",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    assert_eq!(read(&nested).tables[0].name, "t");

    let subqueries = format!(
        "select * from t where a in {}select 1{}",
        "(select b from u where c in ".repeat(depth),
        ")".repeat(depth)
    );
    let found = read(&subqueries);
    assert_eq!(found.tables[0].name, "t");
    assert!(found.partial);

    let conditions = format!(
        "select * from t where {}a = ?{}",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    assert!(read(&conditions).partial);

    let joins = format!("select * from {}t{}", "(".repeat(depth), ")".repeat(depth));
    assert!(read(&joins).partial);

    let withs = format!("{}select 1", "with a as (select 1) ".repeat(3));
    assert!(shape(&withs).is_none());
}
