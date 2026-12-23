//! The SQL every statement writes on each database, checked without a server, and what the
//! crate refuses.

use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{self, Connection, DatabaseManager, Driver, Value, col};

use crate::statement::{Statement, with_model_columns};
use crate::{Error, QueriesExpressions as _, values};

/// A connection to `driver` that never connects, which is all compiling needs.
fn connection(driver: Driver) -> Connection {
    let url = match driver {
        Driver::Postgres => "postgres://nobody@127.0.0.1:1/nothing",
        Driver::MySql => "mysql://nobody@127.0.0.1:1/nothing",
        Driver::MariaDb => "mariadb://nobody@127.0.0.1:1/nothing",
        Driver::Sqlite => "sqlite::memory:",
    };
    DatabaseManager::new(&Database::default(), std::env::temp_dir())
        .connect(ConnectionConfig::new(url))
        .unwrap()
}

const DRIVERS: [Driver; 4] = [
    Driver::Postgres,
    Driver::MySql,
    Driver::MariaDb,
    Driver::Sqlite,
];

/// The SQL with `"` for the driver's quote character.
fn quoted(driver: Driver, sql: &str) -> String {
    match driver {
        Driver::Postgres => sql.to_owned(),
        Driver::MySql | Driver::MariaDb | Driver::Sqlite => sql.replace('"', "`"),
    }
}

/// The SQL with `?` placeholders as `$1`, `$2` .. on PostgreSQL.
fn numbered(driver: Driver, sql: &str) -> String {
    if driver != Driver::Postgres {
        return sql.to_owned();
    }
    let mut number = 0;
    sql.chars()
        .map(|character| {
            if character == '?' {
                number += 1;
                format!("${number}")
            } else {
                character.to_string()
            }
        })
        .collect()
}

fn text(statement: laravel::Result<Statement>) -> String {
    statement.unwrap().sql
}

fn crate_error(statement: laravel::Result<Statement>) -> Error {
    let error = statement.unwrap_err();
    error
        .downcast_ref::<Error>()
        .cloned()
        .unwrap_or_else(|| panic!("not this crate's error: {error}"))
}

fn integers(values: &[Value<'static>]) -> Vec<i64> {
    values
        .iter()
        .map(|value| match value {
            Value::BigInteger(Some(value)) => *value,
            Value::Integer(Some(value)) => i64::from(*value),
            other => panic!("not an integer: {other:?}"),
        })
        .collect()
}

#[test]
fn expressions_come_before_the_select_on_every_database() {
    for driver in DRIVERS {
        let sql = connection(driver)
            .table("p")
            .select(["p.id", "u.name"])
            .join("u", col("u.id").eq(col("p.user_id")))
            .filter(col("p.views").gt(10))
            .with_expression("p", db::table("posts").filter(col("published").eq(true)))
            .with_expression("u", "select id, name from users")
            .columns(["id", "name"])
            .to_sql()
            .unwrap();
        assert_eq!(
            sql.text(),
            numbered(
                driver,
                &quoted(
                    driver,
                    r#"with "p" as (select * from "posts" where "published" = ?), "u" ("id", "name") as (select id, name from users) select "p"."id", "u"."name" from "p" inner join "u" on "u"."id" = "p"."user_id" where "p"."views" > ?"#
                )
            ),
            "{driver}"
        );
        assert_eq!(sql.bindings().len(), 2);
    }
}

#[test]
fn placeholders_count_on_across_the_parts_of_a_postgresql_statement() {
    let (start, end) = (5, 9);
    let sql = connection(Driver::Postgres)
        .table("numbers")
        .filter(col("n").ne(7))
        .with_expression("a", db::table("x").filter(col("a").eq(1) & col("b").eq(2)))
        .with_recursive_expression(
            "numbers",
            db::raw!(
                "select {start} union all select n + 1 from numbers where n < {end} and '$1' <> 'x'"
            ),
        )
        .columns(["n"])
        .to_sql()
        .unwrap();
    assert_eq!(
        sql.text(),
        r#"with recursive "a" as (select * from "x" where "a" = $1 and "b" = $2), "numbers" ("n") as (select $3 union all select n + 1 from numbers where n < $4 and '$1' <> 'x') select * from "numbers" where "n" <> $5"#
    );
    assert_eq!(integers(sql.bindings()), [1, 2, 5, 9, 7]);
}

#[test]
fn recursive_unions_keep_their_members_readable_on_each_database() {
    let tree = || {
        db::union_all([
            db::table("categories").filter(col("parent_id").is_null()),
            db::table("categories")
                .select(["categories.*"])
                .join("tree", col("tree.id").eq(col("categories.parent_id"))),
        ])
    };
    for driver in DRIVERS {
        let sql = connection(driver)
            .table("tree")
            .with_recursive_expression("tree", tree())
            .to_sql()
            .unwrap();
        // SQLite reads the expression's own name only in a select of the union itself.
        let members = match driver {
            Driver::Sqlite => {
                r#"select * from "categories" where "parent_id" is null union all select "categories".* from "categories" inner join "tree" on "tree"."id" = "categories"."parent_id""#
            }
            _ => {
                r#"(select * from "categories" where "parent_id" is null) union all (select "categories".* from "categories" inner join "tree" on "tree"."id" = "categories"."parent_id")"#
            }
        };
        assert_eq!(
            sql.text(),
            quoted(
                driver,
                &format!(r#"with recursive "tree" as ({members}) select * from "tree""#)
            ),
            "{driver}"
        );
    }
}

#[test]
fn materialization_hints_are_written_where_the_database_has_them() {
    for driver in DRIVERS {
        let sql = connection(driver)
            .table("a")
            .join("b", col("a.id").eq(col("b.id")))
            .with_materialized_expression("a", "select 1 as id")
            .with_non_materialized_expression("b", "select 1 as id")
            .to_sql()
            .unwrap();
        let (materialized, not_materialized) = match driver {
            Driver::Postgres | Driver::Sqlite => ("materialized ", "not materialized "),
            Driver::MySql | Driver::MariaDb => ("", ""),
        };
        assert_eq!(
            sql.text(),
            quoted(
                driver,
                &format!(
                    r#"with "a" as {materialized}(select 1 as id), "b" as {not_materialized}(select 1 as id) select * from "a" inner join "b" on "a"."id" = "b"."id""#
                )
            ),
            "{driver}"
        );
    }
}

#[test]
fn cycle_detection_is_written_as_each_database_reads_it() {
    let query = |driver| {
        connection(driver)
            .table("numbers")
            .with_recursive_expression_and_cycle_detection(
                "numbers",
                "select 1, 1 union all select number + 1, (number + 1) % 5 from numbers",
                ["modulo"],
            )
            .columns(["number", "modulo"])
    };
    assert_eq!(
        query(Driver::Postgres).to_sql().unwrap().text(),
        r#"with recursive "numbers" ("number", "modulo") as (select 1, 1 union all select number + 1, (number + 1) % 5 from numbers) cycle "modulo" set "is_cycle" using "path" select * from "numbers""#
    );
    assert_eq!(
        query(Driver::Postgres)
            .cycle_mark("seen")
            .cycle_path("trail")
            .to_sql()
            .unwrap()
            .text(),
        r#"with recursive "numbers" ("number", "modulo") as (select 1, 1 union all select number + 1, (number + 1) % 5 from numbers) cycle "modulo" set "seen" using "trail" select * from "numbers""#
    );
    assert_eq!(
        query(Driver::MariaDb).to_sql().unwrap().text(),
        "with recursive `numbers` (`number`, `modulo`) as (select 1, 1 union all select number + 1, (number + 1) % 5 from numbers) cycle `modulo` restrict select * from `numbers`"
    );
    for driver in [Driver::MySql, Driver::Sqlite] {
        let error = query(driver).to_sql().unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "Cycle detection runs only on PostgreSQL 14 or later and MariaDB 10.5.2 or later, and this connection is {driver}."
            )
        );
    }
}

#[test]
fn expressions_prefix_a_union() {
    for driver in DRIVERS {
        let main = db::union_all([
            connection(driver).table("u").filter(col("id").eq(1)),
            connection(driver).table("u").filter(col("id").eq(2)),
        ])
        .order_by("id");
        let sql = main
            .with_expression("u", db::table("users"))
            .to_sql()
            .unwrap();
        let union = match driver {
            Driver::Sqlite => {
                r#"select * from (select * from "u" where "id" = ?) union all select * from (select * from "u" where "id" = ?)"#
            }
            _ => {
                r#"(select * from "u" where "id" = ?) union all (select * from "u" where "id" = ?)"#
            }
        };
        assert_eq!(
            sql.text(),
            numbered(
                driver,
                &quoted(
                    driver,
                    &format!(r#"with "u" as (select * from "users") {union} order by "id" asc"#)
                )
            ),
            "{driver}"
        );
    }
}

#[test]
fn inserts_put_the_expressions_where_each_database_takes_them() {
    for driver in DRIVERS {
        let query = connection(driver).table("profiles").with_expression(
            "u",
            db::table("users")
                .select(["id", "name"])
                .filter(col("active").eq(true)),
        );
        let sql = text(query.insert_statement(
            ["user_id", "profiles.name"],
            db::table("u").filter(col("id").gt(1)),
        ));
        let expected = match driver {
            Driver::MySql | Driver::MariaDb => {
                r#"insert into "profiles" ("user_id", "name") with "u" as (select "id", "name" from "users" where "active" = ?) select * from "u" where "id" > ?"#
            }
            Driver::Postgres | Driver::Sqlite => {
                r#"with "u" as (select "id", "name" from "users" where "active" = ?) insert into "profiles" ("user_id", "name") select * from "u" where "id" > ?"#
            }
        };
        assert_eq!(sql, numbered(driver, &quoted(driver, expected)), "{driver}");
    }

    // Without columns, the selected values fill the table's columns in order.
    let sql = text(
        connection(Driver::Sqlite)
            .table("archive")
            .with_expression("old", "select * from posts where id < 10")
            .insert_statement(Vec::<&str>::new(), db::table("old")),
    );
    assert_eq!(
        sql,
        "with `old` as (select * from posts where id < 10) insert into `archive` select * from `old`"
    );
}

#[test]
fn updates_and_deletes_read_their_table_and_filters() {
    for driver in [Driver::Postgres, Driver::MySql, Driver::Sqlite] {
        let query = connection(driver)
            .table("posts")
            .filter(col("user_id").is_in(db::table("u").select(["id"])))
            .with_expression("u", db::table("users").filter(col("id").gt(1)));
        assert_eq!(
            text(query.update_statement(
                values! { views: db::raw!("(select count(*) from u)"), title: "Hi" }
            )),
            numbered(
                driver,
                &quoted(
                    driver,
                    r#"with "u" as (select * from "users" where "id" > ?) update "posts" set "views" = (select count(*) from u), "title" = ? where "user_id" in (select "id" from "u")"#
                )
            ),
            "{driver}"
        );
        assert_eq!(
            text(query.delete_statement()),
            numbered(
                driver,
                &quoted(
                    driver,
                    r#"with "u" as (select * from "users" where "id" > ?) delete from "posts" where "user_id" in (select "id" from "u")"#
                )
            ),
            "{driver}"
        );
    }

    // MySQL deletes from an aliased table by naming the alias.
    let aliased = |driver| {
        connection(driver)
            .table("posts as p")
            .filter(col("p.views").eq(0))
            .with_expression("u", "select 1")
    };
    assert_eq!(
        text(aliased(Driver::MySql).delete_statement()),
        "with `u` as (select 1) delete `p` from `posts` as `p` where `p`.`views` = ?"
    );
    assert_eq!(
        text(aliased(Driver::Postgres).delete_statement()),
        r#"with "u" as (select 1) delete from "posts" as "p" where "p"."views" = $1"#
    );
    assert_eq!(
        text(aliased(Driver::Sqlite).update_statement(values! { "p.views": 1 })),
        "with `u` as (select 1) update `posts` as `p` set `views` = ? where `p`.`views` = ?"
    );
    // A query without filters changes every row.
    assert_eq!(
        text(
            connection(Driver::Postgres)
                .table("posts")
                .with_expression("u", "select 1")
                .delete_statement()
        ),
        r#"with "u" as (select 1) delete from "posts""#
    );
}

#[test]
fn mariadb_runs_no_update_or_delete_with_expressions() {
    let query = connection(Driver::MariaDb)
        .table("posts")
        .with_expression("u", db::table("users"));
    for error in [
        crate_error(query.update_statement(values! { views: 1 })),
        crate_error(query.delete_statement()),
    ] {
        assert!(matches!(error, Error::Unsupported { .. }), "{error}");
        assert!(
            error.to_string().ends_with(
                "runs only on PostgreSQL, MySQL and SQLite, and this connection is MariaDB."
            ),
            "{error}"
        );
    }
    // An insert takes them.
    assert!(query.insert_statement(["id"], db::table("u")).is_ok());
}

#[test]
fn writes_refuse_what_the_query_builder_refuses() {
    let query = || connection(Driver::Postgres).table("posts");
    let with = |query: laravel::db::Builder| query.with_expression("u", "select 1");
    assert_eq!(
        crate_error(
            with(query().join("u", col("u.id").eq(col("posts.user_id"))))
                .update_statement(values! { views: 1 })
        )
        .to_string(),
        "`update` can't use a join; filter with a subquery instead."
    );
    assert_eq!(
        crate_error(with(query().order_by("id").limit(1)).delete_statement()).to_string(),
        "`delete` can't use `order_by`; filter with a subquery instead."
    );
    assert_eq!(
        crate_error(with(query().limit(1)).delete_statement()).to_string(),
        "`delete` can't use `limit`; filter with a subquery instead."
    );
    assert_eq!(
        crate_error(with(query()).update_statement(values! {})).to_string(),
        "`update` needs at least one column."
    );
    assert_eq!(
        crate_error(with(query()).update_statement(values! { "options->theme": "dark" }))
            .to_string(),
        "`update` with expressions writes whole columns, so it can't write the JSON path `options->theme`."
    );
    let derived = connection(Driver::Postgres).table(db::sub(db::table("posts"), "p"));
    assert_eq!(
        crate_error(with(derived).delete_statement()).to_string(),
        "`delete` needs a table, not a subquery, a union, or raw SQL."
    );
}

#[test]
fn counting_reads_rows_not_columns() {
    let query = connection(Driver::MySql)
        .table("categories")
        .join("tree", col("tree.id").eq(col("categories.id")))
        .with_recursive_expression("tree", "select 1 as id");
    assert_eq!(
        text(query.count_statement(query.query())),
        "with recursive `tree` as (select 1 as id) select count(*) from (select 1 from `categories` inner join `tree` on `tree`.`id` = `categories`.`id`) as `aggregate`"
    );
    let distinct = connection(Driver::Postgres)
        .table("t")
        .select(["a"])
        .distinct()
        .with_expression("t", "select 1 as a");
    assert_eq!(
        text(distinct.count_statement(distinct.query())),
        r#"with "t" as (select 1 as a) select count(*) from (select distinct "a" from "t") as "aggregate""#
    );
}

#[test]
fn model_queries_select_the_models_columns_first() {
    assert_eq!(
        with_model_columns(
            Driver::Postgres,
            r#"select * from "tree" as "categories""#,
            "categories"
        ),
        r#"select "categories".* from "tree" as "categories""#
    );
    assert_eq!(
        with_model_columns(
            Driver::MySql,
            "select distinct * from `t`",
            "app.categories"
        ),
        "select distinct `app`.`categories`.* from `t`"
    );
    assert_eq!(
        with_model_columns(
            Driver::Sqlite,
            "select (select 1) as `n` from `t`",
            "categories"
        ),
        "select `categories`.*, (select 1) as `n` from `t`"
    );
    assert_eq!(
        with_model_columns(Driver::Sqlite, "select distinct `a` from `t`", "categories"),
        "select distinct `categories`.*, `a` from `t`"
    );
    assert_eq!(
        with_model_columns(Driver::Postgres, "(select 1) union (select 2)", "t"),
        "(select 1) union (select 2)"
    );
}

#[test]
fn names_and_sql_are_checked() {
    let query = || connection(Driver::Postgres).table("t");
    let error = |with: crate::WithExpressions| with.to_sql().unwrap_err().to_string();
    assert_eq!(
        error(query().with_expression(" ", "select 1")),
        "A common table expression needs a name."
    );
    assert_eq!(
        error(query().with_expression("app.t", "select 1")),
        "The common table expression `app.t` can't have a `.` in its name, because a query reads it as one table name."
    );
    assert_eq!(
        error(query().with_expression("t", "select 1").columns(["a", ""])),
        "The columns of the common table expression `t` need names."
    );
    assert_eq!(
        error(query().with_expression("t", "select 1").cycle_mark("seen")),
        "The cycle detection of `t` needs at least one column, whose values repeat at a cycle. Name them with `with_recursive_expression_and_cycle_detection`."
    );
    assert_eq!(
        error(query().with_expression("t", "  ")),
        "The SQL of a common table expression is empty."
    );
    assert_eq!(
        error(query().with_expression("t", "select $1")),
        "The SQL `select $1` has 1 placeholders for 0 values. Bind values with `db::raw!` instead of writing placeholders."
    );
    assert_eq!(
        connection(Driver::MySql)
            .table("t")
            .with_expression("t", "select '?' as q")
            .to_sql()
            .unwrap()
            .text(),
        "with `t` as (select '?' as q) select * from `t`"
    );
}

#[test]
fn a_text_that_laravel_would_embed_is_refused() {
    let refused = "A text that Laravel would embed, passed to `similar_to`, `cosine_distance` or `db::vector`, can't be used in a statement with common table expressions. Pass its embedding instead.";

    // Only PostgreSQL and MariaDB have vectors.
    for driver in [Driver::Postgres, Driver::MariaDb] {
        let documents = || connection(driver).table("documents");
        let error = |with: crate::WithExpressions| with.to_sql().unwrap_err().to_string();

        // In an expression, in the query that reads the expressions, and in a filter alone.
        assert_eq!(
            error(connection(driver).table("near").with_expression(
                "near",
                db::table("documents").similar_to("embedding", "red shoes", 0.4)
            )),
            refused,
            "{driver}"
        );
        assert_eq!(
            error(
                documents()
                    .similar_to("embedding", "red shoes", 0.4)
                    .with_expression("recent", "select 1")
            ),
            refused,
            "{driver}"
        );
        assert_eq!(
            error(
                documents()
                    .filter(
                        col("embedding")
                            .cosine_distance(String::from("red shoes"))
                            .lt(0.5)
                    )
                    .with_expression("recent", "select 1")
            ),
            refused,
            "{driver}"
        );

        // An embedding is a value like any other.
        let sql = documents()
            .similar_to("embedding", [0.1_f32, 0.2, 0.3], 0.4)
            .with_expression("recent", "select 1")
            .to_sql()
            .unwrap();
        assert!(sql.text().starts_with("with "), "{}", sql.text());
        assert!(
            sql.bindings()
                .iter()
                .any(|value| matches!(value, Value::Text(Some(text)) if text.starts_with("[0.1,"))),
            "{driver}: {:?}",
            sql.bindings()
        );
    }
}

#[test]
fn locking_reads_and_write_connection_reads_go_to_the_writer() {
    let forced = |query: crate::WithExpressions| {
        format!("{:?}", query.into_query()).contains("force_write: true")
    };
    let plain = || connection(Driver::Postgres).table("t");
    assert!(!forced(plain().with_expression("t", "select 1")));
    assert!(forced(
        plain().lock_for_update().with_expression("t", "select 1")
    ));
    assert!(forced(
        plain()
            .use_write_connection()
            .with_expression("t", "select 1")
    ));
    assert!(forced(
        plain()
            .with_expression("t", "select 1")
            .use_write_connection()
    ));
}
