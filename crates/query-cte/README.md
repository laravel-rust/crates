# Common table expressions for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-query-cte.svg)](https://crates.io/crates/laravel-query-cte)
[![Documentation](https://docs.rs/laravel-query-cte/badge.svg)](https://docs.rs/laravel-query-cte)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

A common table expression is a query with a name, written with `with` before a statement, which the statement reads like a table. A recursive one, `with recursive`, reads its own rows to find more rows, which is how SQL walks a tree, follows a graph or counts a series in one query. This crate adds them to [Laravel Rust](https://laravel.com/rust)'s query builder, on PostgreSQL, MySQL, MariaDB and SQLite:

```rust,no_run
# #[derive(laravel::db::FromRow)] struct Category { id: i64, name: String }
# async fn example() -> laravel::Result<()> {
use laravel::db::{self, col};
use laravel_query_cte::prelude::*;

// "Electronics" and every category below it, at any depth.
let below = db::union_all([
    db::table("categories").filter(col("name").eq("Electronics")),
    db::table("categories")
        .select(["categories.*"])
        .join("tree", col("tree.id").eq(col("categories.parent_id"))),
]);

let categories: Vec<Category> = db::table("tree")
    .with_recursive_expression("tree", below)
    .get()
    .await?;
# Ok(()) }
```

This is a community package. It isn't affiliated with, or endorsed by, Laravel.

It is the Laravel Rust counterpart of [staudenmeir/laravel-cte](https://github.com/staudenmeir/laravel-cte) for PHP, and keeps that package's method names. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what. The crate is called `laravel-query-cte` because the name `laravel-cte` on crates.io belongs to an unrelated placeholder, which says it isn't usable yet.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
- [Usage](#usage)
    - [Select queries](#select-queries)
    - [Recursive expressions](#recursive-expressions)
    - [Trees](#trees)
    - [Graphs](#graphs)
    - [Series and running totals](#series-and-running-totals)
    - [Materialized expressions](#materialized-expressions)
    - [Custom columns](#custom-columns)
    - [Cycle detection](#cycle-detection)
    - [SQL instead of a query builder](#sql-instead-of-a-query-builder)
    - [Running the query](#running-the-query)
    - [Models](#models)
    - [Inserts, updates and deletes](#inserts-updates-and-deletes)
    - [Unions](#unions)
    - [Connections and transactions](#connections-and-transactions)
    - [What each database supports](#what-each-database-supports)
- [Errors](#errors)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with a database driver: `database-postgres`, `database-mysql` or `database-sqlite`
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-query-cte@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- PostgreSQL, MySQL 8.0 or later, MariaDB 10.2 or later, or SQLite. Materialized hints need PostgreSQL 12 or SQLite 3.35, and cycle detection needs PostgreSQL 14 or MariaDB 10.5.2. The SQLite that Laravel Rust bundles is newer than 3.35.

## Installation

Add the crate to your application:

```shell
cargo add laravel-query-cte
```

There is no service provider to register. The methods come from three traits, and the prelude imports them all:

```rust
use laravel_query_cte::prelude::*;
```

- `QueriesExpressions` adds `with_expression` and the other `with_*` methods to the query builder.
- `ReturnsModels` runs a model query that has expressions, and returns models.
- `FromExpression` lets a model read its rows from an expression, as in `Category::from_expression("tree")`.

The crate turns on Laravel Rust's `database` feature, and works with whichever database driver your application enables.

## Configuration

The crate reads no settings. One database setting matters for deep recursion: MySQL and MariaDB stop a recursive expression after 1,000 rounds of recursion. MySQL then fails with "Recursive query aborted after 1001 iterations". MariaDB doesn't fail: it returns the rows it found so far, with no more than a warning that the result may be incomplete, so a series of 5,000 numbers comes back with 1,001. To allow more, raise `cte_max_recursion_depth` on MySQL, or `max_recursive_iterations` on MariaDB, above the deepest recursion you expect, for every connection the pool opens, in your database configuration section, `src/config/database.rs`:

```rust,no_run
use laravel::config::database::Database;
use laravel::config::{self, Env};

#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database::from_env(env);
    let name = database.default.clone();
    if let Some(connection) = database.connections.remove(&name) {
        database.add_connection(
            name,
            connection.initialize("set session cte_max_recursion_depth = 10000"),
        );
    }
    database
}
```

On MariaDB the statement is `set session max_recursive_iterations = 10000`. PostgreSQL and SQLite have no such limit: a recursive expression runs until a round finds no new rows. Data with loops needs [`db::union` or cycle detection](#graphs).

## Usage

The examples read tables such as `users`, `posts` and `categories`, which stand for your own.

### Select queries

`with_expression` names a query, and the query you call it on reads it by that name, like a table:

```rust,no_run
use laravel::db::{self, FromRow, col};
use laravel_query_cte::prelude::*;

#[derive(FromRow)]
struct Post {
    title: String,
    name: String,
}

# async fn example() -> laravel::Result<()> {
let posts: Vec<Post> = db::table("p")
    .select(["p.title", "u.name"])
    .join("u", col("u.id").eq(col("p.user_id")))
    .with_expression("p", db::table("posts").filter(col("published").eq(true)))
    .with_expression("u", db::table("users"))
    .get()
    .await?;
# Ok(()) }
```

That runs one statement, here on PostgreSQL:

```sql
with "p" as (select * from "posts" where "published" = $1), "u" as (select * from "users")
select "p"."title", "u"."name" from "p" inner join "u" on "u"."id" = "p"."user_id"
```

`with_expression` turns the query into a `WithExpressions`, which runs it. Give the query its other clauses first, or afterwards with `scope`:

```rust,no_run
# async fn example() -> laravel::Result<()> {
use laravel::db::{self, col};
use laravel_query_cte::prelude::*;

let names: Vec<String> = db::table("active")
    .with_expression("active", db::table("users").filter(col("active").eq(true)))
    .scope(|query| query.filter(col("followers").ge(100)).order_by("name"))
    .pluck("name")
    .await?;
# Ok(()) }
```

An expression may read the expressions before it. Every value stays a bound parameter, and every query in the statement is written for the database of the connection the statement runs on.

### Recursive expressions

`with_recursive_expression` names a query that reads itself. The query is a union of two queries: the first finds the rows to start from, and the second reads the expression's own name to find the rows that follow from those. The database repeats the second query with the rows each round found, until a round finds none, and returns all of them.

Build the union with `db::union_all`, or with `db::union` to drop the rows that were already found.

### Trees

Walk down a tree from its roots, and count how deep each row is:

```rust,no_run
use laravel::db::{self, FromRow, col};
use laravel_query_cte::prelude::*;

#[derive(FromRow)]
struct Node {
    id: i64,
    name: String,
    depth: i64,
}

# async fn example() -> laravel::Result<()> {
let below = db::union_all([
    db::table("categories")
        .select(("id", "name", db::raw!("0").alias("depth")))
        .filter(col("parent_id").is_null()),
    db::table("categories")
        .select(("categories.id", "categories.name", db::raw!("tree.depth + 1").alias("depth")))
        .join("tree", col("tree.id").eq(col("categories.parent_id"))),
]);

let nodes: Vec<Node> = db::table("tree")
    .order_by("depth")
    .order_by("name")
    .with_recursive_expression("tree", below)
    .get()
    .await?;
# Ok(()) }
```

The `+ 1` is written in the SQL for PostgreSQL's sake. PostgreSQL wants both halves of the union to have the same column types, and Laravel Rust binds every integer as a `bigint` there, so `col("tree.depth") + 1` would give the second half a `bigint` depth while the first half's `0` is an `integer`.

Walk up from a row to its root by joining the other way:

```rust,no_run
# async fn example() -> laravel::Result<()> {
use laravel::db::{self, col};
use laravel_query_cte::prelude::*;

let laptops = 4;
let up = db::union_all([
    db::table("categories").filter(col("id").eq(laptops)),
    db::table("categories")
        .select(["categories.*"])
        .join("tree", col("categories.id").eq(col("tree.parent_id"))),
]);

let path: Vec<String> = db::table("tree")
    .with_recursive_expression("tree", up)
    .pluck("name")
    .await?;
# Ok(()) }
```

### Graphs

A graph can loop back on itself, and a recursive `union all` over a loop never ends. `db::union` leaves out the rows the recursion has already found, so it ends on every database. Here every node that can be reached from node 1, in a table of `edges` with a `source` and a `target`:

```rust,no_run
# async fn example() -> laravel::Result<()> {
use laravel::db::{self, col};
use laravel_query_cte::prelude::*;

let reachable = db::union([
    db::table("edges").select(["target"]).filter(col("source").eq(1)),
    db::table("edges")
        .select(["edges.target"])
        .join("reach", col("reach.node").eq(col("edges.source"))),
]);

let nodes: Vec<i64> = db::table("reach")
    .order_by("node")
    .with_recursive_expression("reach", reachable)
    .columns(["node"])
    .pluck("node")
    .await?;
# Ok(()) }
```

When the rows carry more than the node, such as a path or a depth, they don't repeat, and `union` doesn't stop the loop. PostgreSQL and MariaDB can stop it with [cycle detection](#cycle-detection).

### Series and running totals

An expression can be SQL, and `columns` names what it selects. The numbers from 1 to 10:

```rust,no_run
# async fn example() -> laravel::Result<()> {
use laravel::db;
use laravel_query_cte::prelude::*;

let numbers: Vec<i64> = db::table("numbers")
    .order_by("number")
    .with_recursive_expression(
        "numbers",
        "select 1 union all select number + 1 from numbers where number < 10",
    )
    .columns(["number"])
    .pluck("number")
    .await?;
# Ok(()) }
```

Several expressions work together. This numbers the payments in date order, then adds each payment to the running total of the one before it. `paid_on` is a `date` column, which reads as a `Date`:

```rust,no_run
use laravel::db::{self, FromRow, col};
use laravel::time::civil::Date;
use laravel_query_cte::prelude::*;

#[derive(FromRow)]
struct Total {
    paid_on: Date,
    amount: i64,
    total: i64,
}

# async fn example() -> laravel::Result<()> {
let numbered = db::table("payments").select((
    "paid_on",
    "amount",
    db::raw!("row_number() over (order by paid_on)").alias("n"),
));
let totals = db::union_all([
    db::table("numbered")
        .select(["n", "paid_on", "amount", "amount"])
        .filter(col("n").eq(1)),
    db::table("numbered")
        .select((
            "numbered.n",
            "numbered.paid_on",
            "numbered.amount",
            db::raw!("totals.total + numbered.amount"),
        ))
        .join("totals", col("numbered.n").eq(col("totals.n") + 1)),
]);

let totals: Vec<Total> = db::table("totals")
    .select(["paid_on", "amount", "total"])
    .order_by("n")
    .with_expression("numbered", numbered)
    .with_recursive_expression("totals", totals)
    .columns(["n", "paid_on", "amount", "total"])
    .get()
    .await?;
# Ok(()) }
```

When any expression is recursive, the statement starts with `with recursive`, and the expressions before it may still be ordinary queries, as `numbered` is here. On MySQL and MariaDB, more than 1,000 payments need the [setting](#configuration) raised.

### Materialized expressions

PostgreSQL and SQLite may fold an expression into the query that reads it, or run it once and keep its rows. `with_materialized_expression` asks for the second, and `with_non_materialized_expression` for the first:

```rust,no_run
# #[derive(laravel::db::FromRow)] struct Post { id: i64, name: String }
# async fn example() -> laravel::Result<()> {
use laravel::db::{self, col};
use laravel_query_cte::prelude::*;

let posts: Vec<Post> = db::table("p")
    .select(["p.id", "u.name"])
    .join("u", col("u.id").eq(col("p.user_id")))
    .with_materialized_expression("p", db::table("posts"))
    .with_non_materialized_expression("u", db::table("users"))
    .get()
    .await?;
# Ok(()) }
```

`materialized()` and `not_materialized()` set the same for the last expression, such as a recursive one. MySQL and MariaDB have no such hints and decide for themselves, so the crate leaves them out there, and the same code runs on every database.

### Custom columns

`columns` names the columns of the last expression, as in `"numbers" ("number") as (..)`. The names its query gives them don't matter then, which suits SQL that doesn't name them, as in [the series above](#series-and-running-totals).

### Cycle detection

PostgreSQL 14 and MariaDB 10.5.2 can stop a recursive expression where its rows come back to values they had before. `with_recursive_expression_and_cycle_detection` takes the columns whose values repeat at a cycle:

```rust,no_run
use laravel::db::{self, FromRow, col};
use laravel_query_cte::prelude::*;

#[derive(FromRow)]
struct Reached {
    node: i64,
    is_cycle: bool,
}

# async fn example() -> laravel::Result<()> {
let reachable = db::union_all([
    db::table("edges").select(["target"]).filter(col("source").eq(1)),
    db::table("edges")
        .select(["edges.target"])
        .join("reach", col("reach.node").eq(col("edges.source"))),
]);

// On PostgreSQL.
let rows: Vec<Reached> = db::table("reach")
    .select(["node", "is_cycle"])
    .with_recursive_expression_and_cycle_detection("reach", reachable, ["node"])
    .columns(["node"])
    .get()
    .await?;
# Ok(()) }
```

The two databases do it differently:

- PostgreSQL keeps the row that closes a cycle, marked with `is_cycle` set to true, and doesn't follow it further. It adds two columns to the expression: `is_cycle`, and `path`, the rows it took to reach each row. `cycle_mark("seen")` and `cycle_path("trail")` name them otherwise. `path` is an array of rows, which Laravel Rust can't decode, so leave it out of what you read, or read it as text with `db::raw!("path::text")`.
- MariaDB leaves out the row that would close the cycle, and adds no columns.

MySQL and SQLite have no cycle detection, and the query fails with [`Error::Unsupported`](#errors) before it runs. Use `db::union` there, as [above](#graphs).

### SQL instead of a query builder

An expression's query can be any of these:

- A query builder: `db::table(..)`, a model's `query()`, or a `db::union_all` of two of them.
- SQL text: a `&'static str`, as in [the series above](#series-and-running-totals).
- SQL you built at run time and checked: `AssertSqlSafe(format!(..))`. Never build it from user input.
- SQL with values, from `db::raw!`, which binds the variables it names:

```rust,no_run
# async fn example() -> laravel::Result<()> {
use laravel::db;
use laravel_query_cte::prelude::*;

let (from, to) = (5, 8);
let numbers: Vec<i64> = db::table("numbers")
    .with_recursive_expression(
        "numbers",
        db::raw!("select {from} union all select number + 1 from numbers where number < {to}"),
    )
    .columns(["number"])
    .pluck("number")
    .await?;
# Ok(()) }
```

SQL text has no values, so a placeholder such as `$1` or `?` in it fails before the query runs: bind values with `db::raw!` instead.

### Running the query

A `WithExpressions` runs as the query builder runs its queries:

| Method | Returns |
| --- | --- |
| `get::<T>()` | Every row, mapped with `FromRow` |
| `first::<T>()` | The first row, or `None` |
| `sole::<T>()` | The only row; `RecordNotFound` (a `404`) when there is none, `MultipleRecordsFound` when there are several |
| `value::<T, _>("column")` | The column's value in the first row |
| `pluck::<T, _>("column")` | The column's value in each row |
| `count()` | How many rows there are |
| `exists()` | Whether there are any |
| `cursor::<T>()` | A stream of the rows |
| `paginate::<T>(per_page)` | A `Paginator` of the page that the request's `page` parameter asks for |
| `into_query()?` | The statement as a raw query, for `Row`s |
| `to_sql()` | The statement's SQL and values, without running it |

`count` and `exists` count the rows of the query in a derived table, `select count(*) from (..)`, after the expressions. `paginate` runs two statements, the count and the page, and each runs the expressions.

```rust,no_run
# #[derive(laravel::db::FromRow)] struct User { id: i64, name: String }
# async fn example() -> laravel::Result<()> {
use laravel::db::{self, col};
use laravel_query_cte::prelude::*;

let active = db::table("u")
    .order_by("name")
    .with_expression("u", db::table("users").filter(col("active").eq(true)));

let total = active.count().await?;
let first: Option<User> = active.first().await?;
let page = active.paginate::<User>(15).await?;
# Ok(()) }
```

### Models

A model query takes expressions too, and `ReturnsModels` gives it `get`, `first`, `cursor` and `paginate`, which return models. There are two ways to use them.

The model's query reads its own table, and filters or joins by the expression:

```rust,no_run
use laravel::db::{self, col};
use laravel::model::{HasMany, model};
use laravel_query_cte::prelude::*;

#[model]
pub struct Category {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    #[has_many]
    pub products: HasMany<Product>,
}

#[model]
pub struct Product {
    pub id: i64,
    pub category_id: i64,
    pub name: String,
}

# async fn example() -> laravel::Result<()> {
let below = db::union_all([
    db::table("categories").filter(col("id").eq(2)),
    db::table("categories")
        .select(["categories.*"])
        .join("tree", col("tree.id").eq(col("categories.parent_id"))),
]);

let categories: Vec<Category> = Category::query()
    .filter(Category::id.is_in(db::table("tree").select(["id"])))
    .order_by(Category::name)
    .with_recursive_expression("tree", below)
    .get()
    .await?;
# Ok(()) }
```

Or `from_expression` reads the model's rows from the expression itself, which then needs every column of the model. `Category::from_expression("tree")` reads `from "tree" as "categories"`, so the model's typed columns, such as `Category::name`, still name its columns:

```rust,no_run
# use laravel::db::{self, col};
# use laravel::model::{HasMany, model};
# use laravel_query_cte::prelude::*;
# #[model] pub struct Category { pub id: i64, pub parent_id: Option<i64>, pub name: String, #[has_many] pub products: HasMany<Product> }
# #[model] pub struct Product { pub id: i64, pub category_id: i64, pub name: String }
# async fn example() -> laravel::Result<()> {
# let below = db::union_all([db::table("categories")]);
let categories: Vec<Category> = Category::from_expression("tree")
    .filter(Category::name.ne("Desktops"))
    .with_recursive_expression("tree", below)
    .get()
    .await?;
# Ok(()) }
```

Either way the statement selects every column of the model's table first, as the query builder does for a model, so the columns of a joined table don't replace the model's own, such as `id`.

Relations aren't loaded: a `with(..)` on the model query doesn't reach a query with expressions. Load them into the models afterwards with `load`, which `laravel::prelude` brings into scope, such as the `products` of the categories above:

```rust,no_run
# use laravel::db::{self, col};
# use laravel::model::{HasMany, model};
# use laravel_query_cte::prelude::*;
# #[model] pub struct Category { pub id: i64, pub parent_id: Option<i64>, pub name: String, #[has_many] pub products: HasMany<Product> }
# #[model] pub struct Product { pub id: i64, pub category_id: i64, pub name: String }
# async fn example() -> laravel::Result<()> {
# let below = db::union_all([db::table("categories")]);
use laravel::prelude::*;

let mut categories: Vec<Category> = Category::from_expression("tree")
    .with_recursive_expression("tree", below)
    .get()
    .await?;

categories.load(Category::products).await?;
# Ok(()) }
```

### Inserts, updates and deletes

`insert_using` inserts the rows a query returns, and the query may read the expressions:

```rust,no_run
# async fn example() -> laravel::Result<()> {
use laravel::db::{self, col};
use laravel_query_cte::prelude::*;

let inserted = db::table("profiles")
    .with_expression(
        "u",
        db::table("users").select(["id", "name"]).filter(col("active").eq(true)),
    )
    .insert_using(["user_id", "name"], db::table("u"))
    .await?;
# Ok(()) }
```

`update` and `delete` change the rows the query's filters match, and the filters and values may read the expressions. An update takes this crate's `values!`, which works as `db::values!` does, because only the query builder can read its own `Values`:

```rust,no_run
# async fn example() -> laravel::Result<()> {
use laravel::db::{self, col};
use laravel_query_cte::prelude::*;
use laravel_query_cte::values;

let updated = db::table("posts")
    .filter(col("user_id").is_in(db::table("u").select(["id"])))
    .with_expression("u", db::table("users").filter(col("active").eq(false)))
    .update(values! { views: col("views") + 1, archived: true })
    .await?;

let deleted = db::table("posts")
    .filter(col("user_id").is_in(db::table("u").select(["id"])))
    .with_expression("u", db::table("users").filter(col("active").eq(false)))
    .delete()
    .await?;
# Ok(()) }
```

They each run as one statement, with the expressions where each database takes them:

- PostgreSQL and SQLite: `with .. insert into .. select ..`, `with .. update ..` and `with .. delete ..`.
- MySQL: `insert into .. with .. select ..`, and `with` before an update or a delete.
- MariaDB: `insert into .. with .. select ..`. MariaDB has no `with` before an update or a delete, so those fail with `Error::Unsupported` before they run. Filter by a subquery that repeats the expression's query instead.

Like the query builder's own updates and deletes, these change the filtered rows of one table, and refuse a join, `having`, an order, a limit or an offset: filter with a subquery instead. An update sets whole columns, not JSON paths such as `options->theme`. `insert_using` reads only the query's table, as the query builder's does.

### Unions

A union of queries can read the expressions as well. They come before the whole union:

```rust,no_run
# async fn example() -> laravel::Result<()> {
use laravel::db::{self, col};
use laravel_query_cte::prelude::*;

let ids: Vec<i64> = db::union_all([
    db::table("u").select(["id"]).filter(col("id").eq(1)),
    db::table("u").select(["id"]).filter(col("id").eq(2)),
])
.order_by("id")
.with_expression("u", db::table("users"))
.get()
.await?;
# Ok(()) }
```

### Connections and transactions

The statement runs where the query builder would run the query: on the default connection, on the one that `connection("name")` names, or in the transaction that is open when it runs. The expressions' queries run there too, whatever connection they were started on.

```rust,no_run
# async fn example() -> laravel::Result<()> {
use laravel::db::{self, col};
use laravel_query_cte::prelude::*;

let signups = db::table("s")
    .with_expression("s", db::table("events").filter(col("kind").eq("signup")))
    .connection("reporting")
    .count()
    .await?;

db::transaction(async |_| {
    db::table("archive")
        .with_expression("old", db::table("posts").filter(col("views").eq(0)))
        .insert_using(["post_id"], db::table("old").select(["id"]))
        .await?;
    Ok(())
})
.await?;
# Ok(()) }
```

On a connection with read replicas, a read goes to a replica, unless the query locks rows, as `lock_for_update` does, or asks for the write connection with `use_write_connection()`, before or after its expressions.

### What each database supports

| | PostgreSQL | MySQL | MariaDB | SQLite |
| --- | --- | --- | --- | --- |
| Selects, recursive expressions | Yes | 8.0 | 10.2 | Yes |
| Materialized hints | 12 | Left out | Left out | 3.35 |
| Cycle detection | 14, marks the cycle | Fails | 10.5.2, leaves it out | Fails |
| `insert_using` | `with .. insert` | `insert .. with` | `insert .. with` | `with .. insert` |
| `update`, `delete` | Yes | Yes | Fails | Yes |

The crate's tests run every feature on PostgreSQL 16, MySQL 8.0, MariaDB 10.11 and the SQLite that Laravel Rust bundles.

## Errors

The crate's own [`Error`](https://docs.rs/laravel-query-cte/latest/laravel_query_cte/enum.Error.html) comes back inside Laravel Rust's error, before the statement runs, and a handler that returns it answers `500`:

| Variant | When |
| --- | --- |
| `Unsupported` | The connection's database lacks what the statement asks for: cycle detection on MySQL or SQLite, an update or a delete on MariaDB |
| `Invalid` | Something can't be written into SQL: an empty or dotted expression name, an empty column name, SQL text with placeholders, a text for Laravel to embed, an update with no values or with a JSON path, or a write with a join, an order or a limit |
| `Unrecognized` | Laravel Rust wrote SQL in a shape the crate doesn't recognize, which a newer framework version might do. Please report it |

Read it with `error.downcast_ref::<laravel_query_cte::Error>()`. Errors from the database, such as a missing table, come back as Laravel Rust's `QueryError`, with the statement.

Since Laravel Rust 0.5, `similar_to`, `cosine_distance` and `db::vector` take a text in place of an embedding, and Laravel's `ai` feature embeds it when the query builder runs the query. A statement with common table expressions is run by this crate, which can't embed it, so such a query is `Invalid`. Pass the embedding itself, as before.

## Testing your application

`to_sql()` returns the statement without running it, and needs only a connection, which never has to connect. A test can check the SQL that a query writes, such as in `tests/tree.rs`:

```rust,test_harness
use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{self, DatabaseManager, col};
use laravel_query_cte::prelude::*;

#[test]
fn the_tree_starts_at_the_roots() -> laravel::Result<()> {
    let db = DatabaseManager::new(&Database::default(), std::env::temp_dir())
        .connect(ConnectionConfig::new("postgres://localhost/app"))?;

    let roots = db::union_all([
        db::table("categories").filter(col("parent_id").is_null()),
        db::table("categories")
            .select(["categories.*"])
            .join("tree", col("tree.id").eq(col("categories.parent_id"))),
    ]);
    let sql = db
        .table("tree")
        .with_recursive_expression("tree", roots)
        .to_sql()?;

    assert_eq!(
        sql.text(),
        r#"with recursive "tree" as ((select * from "categories" where "parent_id" is null) union all (select "categories".* from "categories" inner join "tree" on "tree"."id" = "categories"."parent_id")) select * from "tree""#
    );
    Ok(())
}
```

In tests that use `refresh_database()`, the statements run on the test's database inside the test's transaction, like any other query.

## Coming from the PHP package

| PHP | Rust |
| --- | --- |
| `->withExpression('p', DB::table('posts'))` | `.with_expression("p", db::table("posts"))` |
| `->withExpression('u', function ($query) { $query->from('users'); })` | `.with_expression("u", db::table("users"))` |
| `->withExpression('n', 'select 1 ...', ['number'])` | `.with_expression("n", "select 1 ...").columns(["number"])` |
| `->withRecursiveExpression('tree', $query)` | `.with_recursive_expression("tree", query)` |
| `->withMaterializedExpression(..)`, `->withNonMaterializedExpression(..)` | `.with_materialized_expression(..)`, `.with_non_materialized_expression(..)` |
| `->withRecursiveExpressionAndCycleDetection('tree', $query, 'id', 'is_cycle', 'path')` | `.with_recursive_expression_and_cycle_detection("tree", query, ["id"])`, with `.cycle_mark(..)` and `.cycle_path(..)` for other names |
| `->insertUsing(['user_id', 'name'], DB::table('u'))` | `.insert_using(["user_id", "name"], db::table("u"))` |
| `->update(['views' => DB::raw('(select count(*) from u)')])` | `.update(values! { views: db::raw!("(select count(*) from u)") })`, with this crate's `values!` |
| `->delete()` | `.delete()` |
| An update or a delete with a `join` or a `limit` | Refused, as Laravel Rust's query builder refuses them: filter with a subquery |
| `->updateFrom(..)` (PostgreSQL) | Not ported. Since Laravel Rust 0.6 the query builder has an `update_from` of its own, on every database, which takes the query that an expression would hold as its source: `.update_from(db::sub(query, "u"), ..)` |
| `->recursionLimit(100)` (SQL Server) | Not ported: Laravel Rust doesn't run on SQL Server. On MySQL and MariaDB, see [Configuration](#configuration) |
| `use QueriesExpressions;` in a model | Nothing to add: every model query has the methods, and `ReturnsModels` returns models |
| `User::from('tree')->withRecursiveExpression('tree', $query)->get()` | `User::from_expression("tree").with_recursive_expression("tree", query).get()` |
| Eager loading with `with(..)` on that query | `load(..)` on the models it returns |
| `DatabaseServiceProvider`, the Lumen and Oracle builders | Not needed: the methods come from traits |
| SQL Server, Oracle and SingleStore | Not supported by Laravel Rust |

Materialized hints are left out on MySQL and MariaDB, where the PHP package writes them and the database rejects them, so the same code runs everywhere. PostgreSQL's own `search` clause, for depth-first or breadth-first order, is in [`laravel-postgresql-enhanced`](https://crates.io/crates/laravel-postgresql-enhanced).

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its unit tests check the SQL it writes for each database without a server, and its integration tests boot a Laravel Rust application and run every feature on SQLite:

```shell
cargo test -p laravel-query-cte
cargo clippy -p laravel-query-cte --all-targets -- -D warnings
```

The same tests run on PostgreSQL, MySQL and MariaDB when these variables name a database whose user may create databases, since `refresh_database()` makes one for each test thread:

```shell
LARAVEL_CTE_TEST_POSTGRES_URL=postgres://app:secret@127.0.0.1:5432/cte_tests \
LARAVEL_CTE_TEST_MYSQL_URL=mysql://app:secret@127.0.0.1:3306/cte_tests \
LARAVEL_CTE_TEST_MARIADB_URL=mariadb://app:secret@127.0.0.1:3307/cte_tests \
cargo test -p laravel-query-cte
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
