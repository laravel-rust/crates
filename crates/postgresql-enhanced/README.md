# PostgreSQL features for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-postgresql-enhanced.svg)](https://crates.io/crates/laravel-postgresql-enhanced)
[![Documentation](https://docs.rs/laravel-postgresql-enhanced/badge.svg)](https://docs.rs/laravel-postgresql-enhanced)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

[Laravel Rust](https://laravel.com/rust)'s database layer writes SQL that every database it supports understands. PostgreSQL can do a good deal more, and this crate adds that to your migrations and queries: extensions, views, functions, triggers, domains, partial and covering indexes, PostgreSQL's own column types, row level security, migrations that give up instead of blocking your application, query plans, lateral joins and common table expressions.

```rust,no_run
use laravel::db::{Transaction, col};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres().create_extension_if_not_exists("citext").await?;

    tx.postgres()
        .create("users", |table| {
            table.id();
            table.case_insensitive_text("email");
            table.string("name");
            table.timestamp("deleted_at").nullable();
            table.timestamps();

            // An address may come back once its old account is deleted.
            table.unique_index("email").filter(col("deleted_at").is_null());
        })
        .await
}
```

It is the Laravel Rust counterpart of [tpetry/laravel-postgresql-enhanced](https://github.com/tpetry/laravel-postgresql-enhanced) for PHP. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what isn't carried over and why.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
- [Usage](#usage)
    - [Changes on a transaction or a connection](#changes-on-a-transaction-or-a-connection)
    - [Zero-downtime migrations](#zero-downtime-migrations)
    - [Extensions](#extensions)
    - [Functions](#functions)
    - [Triggers](#triggers)
    - [Views](#views)
    - [Materialized views](#materialized-views)
    - [Indexes](#indexes)
    - [Domain types](#domain-types)
    - [Table options](#table-options)
    - [Row level security](#row-level-security)
    - [Column types](#column-types)
    - [Column options](#column-options)
    - [Grants](#grants)
    - [Query plans](#query-plans)
    - [Full-text search](#full-text-search)
    - [Lateral joins](#lateral-joins)
    - [Common table expressions](#common-table-expressions)
    - [Conditions](#conditions)
    - [NULLs first or last](#nulls-first-or-last)
    - [Reading and writing PostgreSQL types](#reading-and-writing-postgresql-types)
    - [Time-ordered UUIDs](#time-ordered-uuids)
    - [Returning rows, and upserts](#returning-rows-and-upserts)
    - [Commands](#commands)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with a PostgreSQL connection
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-postgresql-enhanced@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- PostgreSQL 13 or later. A few features need a newer server, and say so: multiranges, column compression, replacing a trigger and the `search` and `cycle` clauses need PostgreSQL 14, and `nulls_not_distinct` needs PostgreSQL 15. A change that uses one of them asks the server for its version first, and fails with a message that names the feature on an older one.

## Installation

Add the crate to your application:

```shell
cargo add laravel-postgresql-enhanced
```

It turns on Laravel Rust's `database-postgres` feature. The migration and query helpers work without anything else. To get the [commands](#commands) and the [settings](#configuration), register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_postgresql_enhanced::PostgresServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure().with_providers(|providers| {
        providers.add(PostgresServiceProvider);
    })
}
```

The provider reads the `POSTGRES_*` variables, checks them when the application boots, and adds the `postgres:vacuum`, `postgres:analyze` and `postgres:refresh` commands.

## Configuration

The settings are the limits of [zero-downtime migrations](#zero-downtime-migrations):

```ini
POSTGRES_ZERO_DOWNTIME_TIMEOUT=1
POSTGRES_ZERO_DOWNTIME_LOCK_TIMEOUT=0.5
```

| Variable | Default | What it sets |
| --- | --- | --- |
| `POSTGRES_ZERO_DOWNTIME_TIMEOUT` | `1` | How many seconds a zero-downtime migration may run, as a whole and per statement. Fractions such as `0.5` work |
| `POSTGRES_ZERO_DOWNTIME_LOCK_TIMEOUT` | The timeout | How many seconds one of its statements may wait for a lock |

A value that isn't a number of seconds greater than zero stops the application from booting.

### Changing the configuration in code

`PostgresConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration). Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use std::time::Duration;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_postgresql_enhanced::{PostgresConfig, PostgresServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(PostgresServiceProvider);
        })
        .with_config(|config, _| {
            let postgres = config.section_mut::<PostgresConfig>();

            postgres.zero_downtime_timeout = Duration::from_secs(5);
            postgres.zero_downtime_lock_timeout = Some(Duration::from_millis(500));
        })
}
```

## Usage

The examples build on the `users` table above. Tables and columns they use without creating, such as `orders`, stand for your own.

### Changes on a transaction or a connection

A migration takes a transaction, and `tx.schema()` changes its tables. Import `TransactionExt`, and `tx.postgres()` makes PostgreSQL's own changes in the same transaction. A connection has `postgres()` too, through `ConnectionExt`, and its changes commit as they run. `laravel_postgresql_enhanced::prelude::*` imports both, and [`QueryExt`](#query-plans).

Each method of `postgres()` returns a change that runs when you `.await` it. `to_sql()` returns its statements without running them, for review and tests. A change on a connection that isn't PostgreSQL fails with a message that says so.

`postgres().create(..)` and `postgres().alter(..)` take a closure, as `tx.schema().create(..)` does. Its table has every method of Laravel Rust's blueprint, which it dereferences to, and adds PostgreSQL's column types, index options, triggers, policies and table options:

```rust,no_run
use laravel::db::{self, Transaction, col};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create("bookings", |table| {
            table.id();
            table.foreign_id("room_id").constrained();
            table.timestamp_tz_range("during");
            table.integer_array("tags").default(db::raw!("'{{}}'"));
            table.inet("client").nullable();
            table.boolean("cancelled").default(false);
            table.timestamps();

            table.spatial_index("during");
            table.index("room_id").include(["during"]).filter(col("cancelled").eq(false));
        })
        .await
}
```

The framework's changes run first, then the crate's, in the order you wrote them. Columns of PostgreSQL's types keep their place among the framework's.

### Zero-downtime migrations

A migration that changes a large table, or waits for a lock behind a long query, can block your application for as long as it takes. Wrap its changes in `zero_downtime`, and they stop and roll back once they take longer than `POSTGRES_ZERO_DOWNTIME_TIMEOUT`, one second unless you set it:

```rust,no_run
use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    laravel_postgresql_enhanced::zero_downtime(tx, async |tx| {
        tx.schema()
            .alter("users", |table| {
                table.string("name").length(128).change();
            })
            .await
    })
    .await
}
```

While the changes run, every statement may run for at most the limit, and wait for a lock for at most the lock timeout. These are PostgreSQL's `statement_timeout` and `lock_timeout`, set for the migration's transaction only and put back afterwards. When the changes as a whole take longer, they stop, and the migration fails with `Error::ZeroDowntimeTimeout`. A statement that waits too long for a lock fails with PostgreSQL's `canceling statement due to lock timeout`. Either way the transaction rolls back, and `migrate` can run again later.

`ZeroDowntime` sets the limits of one migration:

```rust,no_run
use std::time::Duration;

use laravel::db::Transaction;
use laravel_postgresql_enhanced::ZeroDowntime;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    ZeroDowntime::new()
        .timeout(Duration::from_secs(5))
        .lock_timeout(Duration::from_millis(500))
        .run(tx, async |tx| {
            tx.schema()
                .alter("orders", |table| {
                    table.string("reference").nullable();
                })
                .await
        })
        .await
}
```

### Extensions

```rust,no_run
use laravel::db::Transaction;
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres().create_extension("tablefunc").await?;
    tx.postgres().create_extension_if_not_exists("hstore").await?;

    tx.postgres().drop_extension("tablefunc").await?;
    tx.postgres().drop_extension_if_exists(["tablefunc", "fuzzystrmatch"]).cascade().await
}
```

Since PostgreSQL 13, the owner of a database may install trusted extensions, such as `citext`, `hstore`, `ltree`, `isn`, `intarray`, `pg_trgm` and `btree_gist`, without being a superuser. `migrate:fresh` leaves extensions alone, so use `create_extension_if_not_exists`.

An extension's types and functions go into the first schema of the `search_path`, usually `public`. `.schema("extensions")` puts them into another schema, which must exist already. A connection then finds them only when that schema is on its `search_path` too, and the [column types](#column-types) below, such as `hstore`, name their types without a schema.

### Functions

Name the function's parameters, return type, language and body on the change:

```rust,no_run
use laravel::db::Transaction;
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create_function("sales_tax")
        .parameter("subtotal", "numeric")
        .returns("numeric")
        .language("plpgsql")
        .body("begin return subtotal * 0.06; end;")
        .await
}
```

The language `sql:expression` makes the body one SQL expression. PostgreSQL 14 and later store it as `return (..)` and can inline it into the query that calls the function, which is much faster than calling it. On PostgreSQL 13 it becomes `select (..)`. A body in plain `sql` is stored as `begin atomic .. end` on PostgreSQL 14 and later, so PostgreSQL checks it when it's created and knows which tables it reads.

```rust,no_run
use laravel::db::Transaction;
use laravel_postgresql_enhanced::{Parallel, TransactionExt as _, Volatility};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create_function("sales_tax")
        .or_replace()
        .parameter("subtotal", "numeric")
        .returns("numeric")
        .language("sql:expression")
        .body("subtotal * 0.06")
        .volatility(Volatility::Immutable)
        .parallel(Parallel::Safe)
        .await?;

    // A function that returns rows.
    tx.postgres()
        .create_function("search_user")
        .parameter("pattern", "text")
        .returns_table([("id", "bigint"), ("email", "text")])
        .language("sql")
        .body("select id, email from users where name ilike '%' || pattern || '%'")
        .await
}
```

Write a function that returns rows in `sql` where you can. In `plpgsql`, the names of `returns_table` columns are variables too, so `select id ..` is ambiguous and needs `users.id`, and the rows must have exactly the declared types, so `email` of type `citext` needs `::text`.

| Option | What it declares |
| --- | --- |
| `called_on_null(bool)` | Whether the function runs when an argument is NULL. With `false`, a NULL argument makes the result NULL without a call |
| `cost(n)` | What a call costs, for the planner |
| `leakproof(bool)` | That the function reveals nothing about its arguments but its result. Only a superuser may declare it |
| `parallel(..)` | `Parallel::Safe`, `Restricted` or `Unsafe`, whether it may run in a parallel query |
| `security(..)` | `Security::Definer` or `Invoker`, whose privileges it runs with |
| `volatility(..)` | `Volatility::Immutable`, `Stable` or `Volatile`, what it may do. PostgreSQL skips calls it may skip, and indexes only immutable functions |
| `search_path([..])` | The schemas the body finds unqualified names in |

`drop_function("sales_tax")` and `drop_function_if_exists(..)` drop a function. When several functions share a name, add `.arguments(["numeric"])`.

### Triggers

When rows change, a trigger calls a function, one that returns `trigger`. Give the trigger a name, the function and when it fires:

```rust,no_run
use laravel::db::{Transaction, col};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create_function("update_quota_by_projects")
        .returns("trigger")
        .language("plpgsql")
        .body("begin update quotas set projects = (select count(*) from projects); return null; end;")
        .await?;
    tx.postgres()
        .create_function("touch_updated_at")
        .returns("trigger")
        .language("plpgsql")
        .body("begin NEW.updated_at = now(); return NEW; end;")
        .await?;

    tx.postgres()
        .alter("projects", |table| {
            table.trigger("rollup_quota", "update_quota_by_projects()", "after insert or delete");

            table
                .trigger("touch", "touch_updated_at()", "before update")
                .for_each_row()
                .when_condition(col("NEW.name").ne(col("OLD.name")));
        })
        .await
}
```

| Option | What it does |
| --- | --- |
| `for_each_row()` | Calls the function once for every changed row |
| `for_each_statement()` | Calls it once for every statement, the default |
| `old_table("old_rows")`, `new_table("new_rows")` | Give a statement trigger the changed rows as they were and as they are, as tables of these names |
| `when_condition(..)` | Calls the function only for the rows that meet a condition, which reads them through `NEW` and `OLD`. Needs `for_each_row()` |
| `or_replace()` | Replaces a trigger of the same name. Needs PostgreSQL 14 |

`table.drop_trigger("touch")` and `table.drop_trigger_if_exists(..)` remove one.

PostgreSQL writes a row even when an update changes nothing in it. The built-in `suppress_redundant_updates_trigger()`, as a `before update` row trigger, skips those writes.

### Views

A view's query is SQL, a query builder, or `db::raw!`:

```rust,no_run
use laravel::db::{self, Transaction, col};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create_view("users_with_2fa", "select * from users where two_factor_secret is not null")
        .await?;

    let without = db::table("users").select(["id"]).filter(col("two_factor_secret").is_null());
    tx.postgres()
        .create_view("users_without_2fa", without)
        .columns(["user_id"])
        .or_replace()
        .await?;

    tx.postgres().drop_view_if_exists(["old_view", "older_view"]).await
}
```

PostgreSQL stores a view's query without parameters, so the values of a query builder or of `db::raw!` are written into it as literals, the way Laravel Rust writes a column's default.

A recursive view reads itself, and needs its column names:

```rust,no_run
use laravel::db::Transaction;
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create_recursive_view(
            "category_tree",
            "select id, parent_id, name from categories where parent_id is null \
             union all select c.id, c.parent_id, c.name from categories c join category_tree t on c.parent_id = t.id",
            ["id", "parent_id", "name"],
        )
        .await
}
```

### Materialized views

A materialized view stores the rows of its query until it's refreshed, which caches an expensive query. Created `with_no_data`, it's created at once, and can't be read until its first refresh:

```rust,no_run
use laravel::db::Transaction;
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create_materialized_view(
            "monthly_sales",
            "select date_trunc('month', paid_at) as month, sum(total) as total from orders group by 1",
        )
        .with_no_data()
        .await?;

    // A concurrent refresh needs a unique index on the view.
    tx.postgres()
        .alter("monthly_sales", |table| {
            table.unique_index("month");
        })
        .await
}
```

Refresh it whenever you want, such as from a [scheduled command](#commands):

```rust,no_run
use laravel::db;
use laravel_postgresql_enhanced::ConnectionExt as _;

# async fn example() -> laravel::Result<()> {
let db = db::default_connection()?;

db.postgres().refresh_materialized_view("monthly_sales").await?;

// Readers keep reading the old rows while the new ones are computed.
db.postgres().refresh_materialized_view("monthly_sales").concurrently().await?;

// Empty it, until the next refresh.
db.postgres().refresh_materialized_view("monthly_sales").with_no_data().await?;
# Ok(()) }
```

A concurrent refresh needs a view that has rows already, so refresh one created `with_no_data` once without `concurrently`, such as with `laravel postgres:refresh monthly_sales` when you deploy it. Until then, a concurrent refresh fails with PostgreSQL's `CONCURRENTLY cannot be used when the materialized view is not populated`.

`drop_materialized_view(..)` and `drop_materialized_view_if_exists(..)` drop them. `migrate:fresh` drops a materialized view along with the tables it reads.

### Indexes

`index`, `full_text` and `spatial_index` on the table take PostgreSQL's options, and `unique_index` adds a unique index. The blueprint's `unique` stays a unique constraint, which can't have most of these options:

```rust,no_run
use laravel::db::{Transaction, col};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .alter("users", |table| {
            // Covering: `select first_name, last_name .. where email = ..` reads only the index.
            table.index("email").include(["first_name", "last_name"]);

            // Expressions, operator classes, collations and sort orders.
            table.index(["(lower(last_name))"]).name("users_last_name_lower_index");
            table.index(["last_name asc nulls first", "first_name"]);
            table.index("attributes jsonb_path_ops").algorithm("gin");

            // Index methods and storage parameters.
            table.index("settings").algorithm("gin").with("fastupdate", false);
            table.index("created_at").algorithm("brin");
        })
        .await?;

    tx.postgres()
        .alter("subscriptions", |table| {
            // Partial: only the subscriptions that still renew.
            table.index("renews_at").filter(col("cancelled_at").is_null());

            // One active subscription per user: NULLs count as equal. Needs PostgreSQL 15.
            table.unique_index(["user_id", "cancelled_at"]).nulls_not_distinct();

            // Skip it when an index of the same name exists.
            table.index(["plan", "renews_at"]).if_not_exists();
        })
        .await
}
```

A column is a name; a name followed by its options, such as `last_name desc nulls last`, `attributes jsonb_path_ops` or `title collate "C"`; a name in double quotes; or an expression in parentheses. An index on an expression needs a name. Otherwise an index is named as Laravel Rust names its own: `{table}_{columns}_index`, `_unique`, `_fulltext` or `_spatialindex`.

A full-text index takes a text search configuration, `english` unless you set one, and a weight for each column, from `A`, the most relevant, to `D`. It covers the same expression as [`full_text_search`](#full-text-search) with the same language and weights, and without weights the same as Laravel Rust's `db::search`:

```rust,no_run
use laravel::db::Transaction;
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .alter("books", |table| {
            table.full_text(["title", "description"]).language("spanish").weight(["A", "B"]);
        })
        .await
}
```

#### Building and dropping indexes concurrently

Building an index locks the table against writes until it's done. `concurrently()` builds it without the lock, which takes longer, and drops one the same way. PostgreSQL can't do either inside a transaction, so the migration takes a connection instead, and the change fails with a clear message when it's given a transaction:

```rust,no_run
use laravel::db::Connection;
use laravel_postgresql_enhanced::ConnectionExt as _;

pub async fn migrate(db: &Connection) -> laravel::Result<()> {
    db.postgres()
        .alter("blog_visits", |table| {
            table.index(["url", "ip_address"]).concurrently().if_not_exists();
            table.drop_index_if_exists(["referrer"]).concurrently();
        })
        .await
}
```

A concurrent build that fails leaves an invalid index behind, which `if_not_exists` then skips. Drop it and run the migration again.

#### Dropping indexes that may not exist

`drop_index_if_exists`, `drop_unique_index`, `drop_unique_index_if_exists`, `drop_full_text_if_exists` and `drop_spatial_index_if_exists` take an index's name or its columns, as the blueprint's `drop_index` does. `drop_unique_if_exists` drops a unique constraint, and `drop_primary_if_exists` the primary key.

### Domain types

A domain is a type based on another, with a check every value must pass, such as a price that is never negative:

```rust,no_run
use laravel::db::{self, Transaction, col};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres().create_domain("price", "numeric(9, 2)").check(col("VALUE").ge(0)).await?;
    tx.postgres()
        .create_domain("license_plate", "text")
        .check(db::raw!("VALUE ~ '^[A-Z]{{2}}-[0-9]+$'"))
        .await?;

    tx.postgres()
        .create("products", |table| {
            table.id();
            table.string("name");
            table.domain("price", "price");
        })
        .await
}
```

`col("VALUE")` names the value being checked. The check is named `{domain}_check`. A domain's base type can't change, but its check can, or go:

```rust,no_run
use laravel::db::{Transaction, col};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres().change_domain_constraint("price", col("VALUE").gt(0)).await?;
    tx.postgres().drop_domain_constraint("license_plate").await?;

    // The columns of a domain's type must be gone first.
    tx.postgres().drop_domain_if_exists(["license_plate"]).await
}
```

A new check is checked against the values already stored, and the change fails when one doesn't pass.

### Table options

```rust,no_run
use laravel::db::Transaction;
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .alter("sessions", |table| {
            // Much faster writes, emptied after a crash and not replicated.
            table.unlogged();

            // Room on each page for updates that don't move rows, and statistics that keep up
            // with a table of millions of rows.
            table.with("fillfactor", 90);
            table.with("autovacuum_analyze_scale_factor", 0.02);
        })
        .await
}
```

`logged()` makes an unlogged table safe again, which writes it all to the log. `reset("fillfactor")` puts a storage parameter back to the server's default.

### Row level security

With row level security on, a role sees and changes only the rows a policy lets it, even when your application forgets a condition somewhere:

```rust,no_run
use laravel::db::{self, Transaction};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create("invoices", |table| {
            table.id();
            table.big_integer("tenant_id");
            table.integer("total");

            table.row_level_security();
            table
                .policy("invoices_of_tenant")
                .to("app")
                .using(db::raw!("tenant_id = nullif(current_setting('app.tenant_id', true), '')::bigint"));
        })
        .await
}
```

Set the tenant in each request's transaction, before its queries. `set_config` takes the tenant as text, and an integer in its place fails with `invalid byte sequence for encoding "UTF8"`:

```rust,no_run
use laravel::db;

# async fn example(tenant_id: i64) -> laravel::Result<()> {
let tenant = tenant_id.to_string();

let totals: Vec<i32> = db::transaction(async |_tx| {
    db::query!("select set_config('app.tenant_id', {tenant}, true)").statement().await?;
    db::table("invoices").order_by("id").pluck("total").await
})
.await?;
# Ok(()) }
```

The setting lasts until the transaction ends. Outside a transaction it ends with its own statement, and the policy then shows no rows. Once a connection has set it, PostgreSQL puts it back to an empty string rather than removing it, which is why the policy reads it with `nullif(.., '')`: `''::bigint` fails.

A policy without `for_select()`, `for_insert()`, `for_update()` or `for_delete()` covers every command. `using(..)` says which rows a role sees, updates and deletes, and `with_check(..)` which rows it may write. Policies that allow are combined with `or`; a `restrictive()` one must hold as well. `alter_policy(name)` changes a policy's roles and conditions, and `drop_policy(..)` and `drop_policy_if_exists(..)` remove one.

Superusers and the table's owner aren't bound by policies, unless the table has `force_row_level_security()`. Your migrations usually run as the owner, and your application as another role. `disable_row_level_security()` and `no_force_row_level_security()` turn them off again.

### Column types

| Method | Type |
| --- | --- |
| `integer_array` | `integer[]` |
| `integer_range`, `big_integer_range`, `decimal_range`, `date_range`, `timestamp_range`, `timestamp_tz_range` | `int4range`, `int8range`, `numrange`, `daterange`, `tsrange`, `tstzrange` |
| `integer_multi_range`, `big_integer_multi_range`, `decimal_multi_range`, `date_multi_range`, `timestamp_multi_range`, `timestamp_tz_multi_range` | Their multiranges, from PostgreSQL 14 |
| `bit(name, length)`, `varbit(name, Some(length))` | `bit(n)`, `varbit(n)` |
| `case_insensitive_text` | `citext`, from the `citext` extension |
| `tsvector` | `tsvector` |
| `inet`, `ip_network` | `inet`, `cidr` |
| `macaddr`, `macaddr8` | `macaddr`, `macaddr8` |
| `hstore` | `hstore`, from the `hstore` extension |
| `label_tree` | `ltree`, from the `ltree` extension |
| `european_article_number13`, `international_standard_book_number`, `international_standard_book_number13`, `international_standard_music_number`, `international_standard_music_number13`, `international_standard_serial_number`, `international_standard_serial_number13`, `universal_product_number` | `ean13`, `isbn`, `isbn13`, `ismn`, `ismn13`, `issn`, `issn13`, `upc`, from the `isn` extension |
| `xml` | `xml` |
| `identity` | `bigint generated by default as identity`, or `always` |
| `domain(name, domain)` | A [domain](#domain-types) |
| `column(name, type)` | Any type, such as `point` or `text[]`, as Laravel Rust's own `raw_column` since 0.6 |

Laravel Rust's own `ip_address` is an `inet` column on PostgreSQL since Laravel Rust 0.6, as this crate's `inet` is, and its `mac_address` is a text column. Its `vector`, `jsonb`, `uuid`, `geometry` and `geography` columns work on PostgreSQL as they are.

```rust,no_run
use laravel::db::{self, Transaction};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create("events", |table| {
            table.identity("id").always().primary();
            table.inet("client").nullable();
            table.integer_array("tags").default(db::raw!("'{{}}'"));
            table.tsvector("search").stored_as(db::raw!("to_tsvector('english', title)"));
            table.string("title");
        })
        .await
}
```

A column of these types takes `nullable`, `default`, `stored_as`, `comment`, `collation`, `primary`, `unique`, `index`, `change` with `using`, and the [column options](#column-options) below.

### Column options

`initial` gives the rows that exist when a column is added a value, while new rows get the column's default, or none:

```rust,no_run
use laravel::db::Transaction;
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .alter("projects", |table| {
            // Existing projects stay public, and new projects must say whether they are.
            table.column("public", "boolean").initial(true);
            // Existing projects count as reviewed, and new projects start unreviewed.
            table.column("reviewed", "boolean").initial(true).default(false);
        })
        .await?;

    tx.postgres()
        .alter("books", |table| {
            // Large values of a column compressed with lz4. Needs PostgreSQL 14.
            table.xml("contents").nullable().compression("lz4");
            table.compression("description", "lz4");
        })
        .await
}
```

`compression` on a column of the blueprint's own types goes through `table.compression(column, method)`. Values already stored keep their compression until they're written again.

`using` converts the values of a column whose type changes, when PostgreSQL can't cast them itself. Laravel Rust's blueprint has it, and so do the columns above:

```rust,no_run
use laravel::db::{self, Transaction};
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .alter("products", |table| {
            // Tags were text such as `3,4,7`.
            table
                .integer_array("tags")
                .nullable()
                .using(db::raw!("string_to_array(tags, ',')::integer[]"))
                .change();
        })
        .await
}
```

PostgreSQL can't change the type of a column that a view reads, so drop the view first and create it again after.

### Grants

PostgreSQL gives a new role access to nothing, and grants on tables cover the tables that exist. These cover what a second role, such as one for reports, usually needs:

```rust,no_run
use laravel::db::Transaction;
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres().grant_connect("reporting").await?;
    tx.postgres().grant_read_only("reporting").schema("public").include_future().await?;
    tx.postgres().grant_read_write("worker").include_future().await
}
```

`include_future()` also covers the tables, and for read-write the sequences, that the role running the migration creates later.

The roles must exist. They belong to the whole server rather than to one database, so create them once, outside your migrations, as a user that may create roles: `create role reporting login password '..'`.

### Query plans

`explain()` asks PostgreSQL how it runs a query, with every option the server has. `analyze()` runs the query too and adds what happened at each step: rows, time, buffers and WAL:

```rust,no_run
use laravel::db::{self, col};
use laravel_postgresql_enhanced::QueryExt as _;

# async fn example() -> laravel::Result<()> {
let plan = db::table("migrations").filter(col("batch").eq(1)).explain().analyze().await?;
println!("{plan}");
// Seq Scan on public.migrations  (cost=0.00..1.01 rows=1 width=528) (actual time=0.010..0.011 rows=1 loops=1)
//   Output: id, migration, batch
//   Filter: (migrations.batch = 1)
//   Buffers: shared hit=1
// Planning Time: 0.080 ms
// Execution Time: 0.026 ms
# Ok(()) }
```

A query with `analyze()` runs for real, so a query that writes still writes. The plan comes from the default connection, or from the one `.connection("name")` names.

### Full-text search

Laravel Rust's `db::search` searches a full-text index in natural language, as a phrase, or as a web search engine reads terms. `full_text_search` adds a weight for each column, so matches in heavier columns rank higher, and PostgreSQL's own query syntax:

```rust,no_run
use laravel::db;
use laravel_postgresql_enhanced::full_text_search;

# async fn example() -> laravel::Result<()> {
let search = full_text_search(["title", "description"], "postgresql")
    .language("spanish")
    .weight(["A", "B"]);

let titles: Vec<String> = db::table("books")
    .filter(search.clone())
    .order_by(search.clone())
    .pluck("title")
    .await?;
# Ok(()) }
```

| Mode | What the terms are |
| --- | --- |
| The default | Words, which must all appear |
| `phrase()` | Words that must appear in this order, next to each other |
| `websearch()` | As a web search engine reads them: `"quoted phrases"`, `or` and `-excluded` |
| `raw()` | A query for `to_tsquery`, such as `postgresql & !mysql`. Invalid syntax fails the search, so don't pass a visitor's input |

Ordering by the search puts the best matches first. `search.relevance()` is the score itself, for `select`. A search uses a [full-text index](#indexes) with the same columns, language and weights.

### Lateral joins

A lateral subquery may read the tables before it in the `from` clause, so PostgreSQL runs it once for each row, like a loop. Each user with their three most expensive orders:

```rust,no_run
use laravel::db::{self, col};
use laravel_postgresql_enhanced::QueryExt as _;

# async fn example() -> laravel::Result<()> {
let orders = db::table("orders")
    .filter(col("orders.user_id").eq(col("users.id")))
    .order_by(col("price").desc())
    .limit(3);

let rows = db::table("users")
    .select(["users.email", "orders.*"])
    .left_join_lateral(orders, "orders")
    .into_query()
    .select()
    .await?;
# Ok(()) }
```

`left_join_lateral` keeps the users without orders, with NULL in the order's columns, and `cross_join_lateral` leaves them out. `join_lateral(query, alias, on)` joins on a condition, and `lateral(query, alias)` is the subquery itself, for `join`, `left_join` and `cross_join`. The subquery's values are written into the SQL as literals.

### Common table expressions

`with_query` names a query that a select reads from:

```rust,no_run
use laravel::db::{self, FromRow, col};
use laravel::time::Timestamp;
use laravel_postgresql_enhanced::with_query;

#[derive(FromRow)]
struct Active {
    id: i64,
    last_login_at: Timestamp,
}

# async fn example() -> laravel::Result<()> {
let last_logins = db::table("logins")
    .select(("user_id", col("created_at").max().alias("last_login_at")))
    .group_by(["user_id"]);

let active: Vec<Active> = with_query("last_logins", last_logins)
    .materialized()
    .select(
        db::table("users")
            .select(["users.id", "last_logins.last_login_at"])
            .join("last_logins", col("last_logins.user_id").eq(col("users.id"))),
    )
    .get()
    .await?;
# Ok(()) }
```

| Option | What it does |
| --- | --- |
| `.with(name, query)` | Names another query, which may read the ones before it |
| `.materialized()`, `.not_materialized()` | Run the last query once and keep its rows, or fold it into the select, instead of letting PostgreSQL decide |
| `.columns([..])` | Names the last query's columns |
| `.recursive()` | Lets the queries read themselves, for trees and graphs |
| `.search("depth first by id set path")` | Numbers a recursive query's rows in an order. Needs PostgreSQL 14 |
| `.cycle("id set is_cycle using path")` | Stops a recursive query at a loop in the data. Needs PostgreSQL 14 |

Use `cycle` with every recursive query over data that can have loops, or it runs forever. Each query keeps its values as bound parameters. `get`, `first` and `into_query` run on the default connection, or on the one `.connection("name")` names, and `to_sql()` returns the statement and its values.

A text that Laravel would embed, which `similar_to`, `cosine_distance` and `db::vector` take since Laravel Rust 0.5, can't be embedded in a statement that `with_query` or `explain` runs, and such a query fails with `Error::Invalid`. Pass the embedding itself.

### Conditions

```rust,no_run
use laravel::db::{self, col};
use laravel_postgresql_enhanced::{all_values, any_value, between_symmetric, integer_array_matches};

# fn example(min: i64, max: i64) {
// reference like 'RV-%' or reference like 'RZ-%'
let orders = db::table("orders").filter(any_value("reference", "like", ["RV-%", "RZ-%"]));

// The settings have both keys.
let users = db::table("users").filter(all_values("settings", "?", ["theme", "locale"]));

// Between the bounds a visitor entered, whichever way round.
let products = db::table("products").filter(between_symmetric("price", min, max));

// With the intarray extension: tags 3 and 4, either 5 or 6, and not 7.
let tagged = db::table("products").filter(integer_array_matches("tags", "3&4&(5|6)&!7"));
# }
```

`any_value` holds when the comparison holds for at least one value, and never for no values. `all_values` holds when it holds for all of them, and always for no values. The operator is a symbol such as `=`, `>` or `@>`, or one of `like`, `ilike`, `not like` and `not ilike`. Combine them with `&`, `|` and `!` as other conditions.

Laravel Rust's query builder already has the PHP package's other conditions: `col(..).is_distinct_from(..)`, `like` without regard to case, and booleans bound as booleans.

These helpers, `lateral`, `cast` and `uuid7` write PostgreSQL's syntax into the query. On another database, the query fails with that database's syntax error.

### NULLs first or last

PostgreSQL puts NULL after everything in ascending order and before everything in descending order. `nulls_first` and `nulls_last` say where they go:

```rust,no_run
use laravel::db::{self, Direction};
use laravel_postgresql_enhanced::nulls_last;

# fn example() {
// The latest first, and the users who never signed in last.
let users = db::table("users").order_by(nulls_last("last_login_at", Direction::Desc));
# }
```

An index serves such an order only with the same placement, such as `table.index(["last_login_at desc nulls last"])`.

### Reading and writing PostgreSQL types

Laravel Rust leaves the type of a string to PostgreSQL, which reads it as the type of the column it is written to or compared with. So a string writes an `inet`, a range, an array, an `hstore` or an `ltree` column, in the form PostgreSQL prints the value in, and compares with one:

```rust,no_run
use laravel::db::{self, col, values};

# async fn example(room_id: i64) -> laravel::Result<()> {
db::table("bookings")
    .insert(values! {
        room_id: room_id,
        during: "[2026-01-05 09:00, 2026-01-05 10:00)",
        tags: "{1,2,3}",
        client: "192.168.0.1",
    })
    .await?;

let at_that_address = db::table("bookings")
    .filter(col("client").eq("192.168.0.1"))
    .count()
    .await?;
# Ok(()) }
```

A `citext` column reads and writes as a `String`, and compares with a string without regard to case: `col("email").eq(email)`.

`cast(value, type)` gives a value a type of its own, as `('192.168.0.0/24')::cidr`, for where PostgreSQL has no column to take the type from, such as a value in a select list:

```rust,no_run
use laravel::db;
use laravel_postgresql_enhanced::cast;

# fn example() {
let query = db::table("bookings").select(("id", cast("192.168.0.0/24", "cidr").alias("network")));
# }
```

Laravel Rust reads numbers, text, dates and times, JSON and UUIDs, and since 0.6 an `inet` into a `std::net::IpAddr`. A column of another PostgreSQL type, such as an array, a range, an `hstore` or an `ltree`, is read in one of two ways. The first is as what the select turns it into: an array or an `hstore` as JSON, a range by its bounds, and any type as text.

```rust,no_run
use std::collections::BTreeMap;

use laravel::db::{self, FromRow};

#[derive(FromRow)]
struct Booking {
    id: i64,
    #[db(json)]
    tags: Vec<i32>,
    #[db(json)]
    settings: BTreeMap<String, Option<String>>,
    seats_from: i32,
    seats_to: i32,
    path: String,
}

# async fn example() -> laravel::Result<()> {
let bookings: Vec<Booking> = db::table("bookings")
    .select((
        "id",
        db::raw!("to_jsonb(tags)").alias("tags"),
        db::raw!("hstore_to_jsonb(settings)").alias("settings"),
        db::raw!("lower(seats)").alias("seats_from"),
        db::raw!("upper(seats)").alias("seats_to"),
        db::raw!("path::text").alias("path"),
    ))
    .get()
    .await?;
# Ok(()) }
```

`::text` reads a value as PostgreSQL prints it, as in `db::raw!("client::text").alias("client")`: a range as `[1,10)`, a multirange as `{[1,3),[5,7)}`, an `inet` as `192.168.0.1/32`.

The second, since Laravel Rust 0.6, is a Rust type of your own that reads the column as it is. Implement Laravel's [`db::Decode`](https://laravel.com/rust/docs/database#custom-database-types) for it with `row.raw(..)`, which gives the column's type name and its bytes as PostgreSQL sends them, and turn it into a `db::Value` with the text PostgreSQL reads. An `ltree` arrives as a version, which is 1, and the path's text:

```rust,no_run
use laravel::db::{self, Decode, FromRow, Row, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct LabelPath(pub String);

impl Decode for LabelPath {
    fn decode(row: &Row, index: usize) -> laravel::Result<Self> {
        let column = row.raw(index)?;

        match (column.type_name, column.bytes) {
            ("ltree", [1, path @ ..]) => Ok(Self(std::str::from_utf8(path)?.to_owned())),
            (name, _) => Err(laravel::Error::msg(format!("can't read `{name}` as a label path"))),
        }
    }
}

impl From<&LabelPath> for Value<'_> {
    fn from(path: &LabelPath) -> Self {
        path.0.clone().into()
    }
}

impl From<LabelPath> for Value<'_> {
    fn from(path: LabelPath) -> Self {
        path.0.into()
    }
}

#[derive(FromRow)]
struct Category {
    id: i64,
    path: LabelPath,
}

# async fn example() -> laravel::Result<()> {
let science: Vec<Category> = db::table("categories")
    .select(("id", "path"))
    .filter(db::col("path").eq(LabelPath("top.science".to_owned())))
    .get()
    .await?;
# Ok(()) }
```

Such a type is a field of a model like any other, and so is an `IpAddr` for an `inet` column. A model reads its columns as they are, so without a type that reads it, leave a column of these types out of the model and read it with the query builder as above.

### Time-ordered UUIDs

`uuid7()` generates a version 7 UUID in the database: 48 bits of the time in milliseconds, then random bits, so new keys sort by when they were made and stay close together in an index. Since the database makes it, rows inserted with plain SQL get one too:

```rust,no_run
use laravel::db::Transaction;
use laravel_postgresql_enhanced::{TransactionExt as _, uuid7};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create("comments", |table| {
            table.uuid("id").default(uuid7()).primary();
            table.text("text");
        })
        .await
}
```

It runs on PostgreSQL 13 and later. On PostgreSQL 18, `uuid7_native()` uses the server's own `uuidv7()`.

### Returning rows, and upserts

Laravel Rust already returns the rows a statement writes. `create!` returns the stored model with its defaults and generated columns, and a raw query reads what it changed:

```rust,no_run
use laravel::db;

# async fn example() -> laravel::Result<()> {
let deleted = db::query!("delete from users where last_login_at < now() - interval '1 year' returning *")
    .delete_returning_all()
    .await?;
# Ok(()) }
```

`upsert(rows, unique_by, updates)` updates the existing rows with the incoming values, through `excluded`, and needs a unique index on exactly the `unique_by` columns. A partial unique index needs its condition in the `on conflict` clause too, which the query builder doesn't write, so write that upsert with `db::query!`:

```rust,no_run
use laravel::db;

# async fn example(email: &str, name: &str) -> laravel::Result<()> {
db::query!(
    "insert into users (email, name) values ({email}, {name}) \
     on conflict (email) where deleted_at is null do update set name = excluded.name"
)
.insert()
.await?;
# Ok(()) }
```

### Commands

```shell
laravel postgres:vacuum orders order_items --analyze
laravel postgres:analyze orders
laravel postgres:refresh monthly_sales --concurrently
```

| Command | What it does |
| --- | --- |
| `postgres:vacuum [tables..]` | Makes the space of deleted and updated rows reusable. `--analyze` also updates the planner's statistics, `--freeze` freezes the rows, and `--full` rewrites each table to give its space back, locking it while it runs. Without tables, every table and materialized view outside PostgreSQL's catalogs |
| `postgres:analyze [tables..]` | Updates the planner's statistics, as after loading a large part of a table. Without tables, the same tables as `postgres:vacuum` |
| `postgres:refresh views..` | Refreshes materialized views in order. `--concurrently` keeps them readable, and needs a unique index on each and a view that [has rows already](#materialized-views) |

Each takes `--database=name` for another connection, which must be PostgreSQL. Autovacuum usually takes care of vacuuming and statistics; these are for after large changes, and for refreshing materialized views on a schedule:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;

pub fn configure() -> ApplicationBuilder {
    Application::configure().with_schedule(|schedule, _| {
        schedule.command("postgres:refresh monthly_sales --concurrently").hourly();
    })
}
```

## Testing your application

`to_sql()` returns what a change would run, without a server, which a test can check, such as in `tests/schema.rs`:

```rust,test_harness
use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{DatabaseManager, col};
use laravel_postgresql_enhanced::ConnectionExt as _;

#[test]
fn deleted_users_free_their_email() -> laravel::Result<()> {
    // A PostgreSQL connection that never connects, which is all `to_sql` needs.
    let db = DatabaseManager::new(&Database::default(), std::env::temp_dir())
        .connect(ConnectionConfig::new("postgres://localhost/app"))?;

    let statements = db
        .postgres()
        .alter("users", |table| {
            table.unique_index("email").filter(col("deleted_at").is_null());
        })
        .to_sql()?;

    assert_eq!(
        statements,
        [r#"create unique index "users_email_unique" on "users" ("email") where "deleted_at" is null"#]
    );
    Ok(())
}
```

Tests that use `refresh_database()` run your migrations in a database of their own on your PostgreSQL server, those that build indexes `concurrently` included, and then each test in a transaction that rolls back. What can't run inside a transaction, such as a `concurrently` change or `postgres:vacuum`, fails inside such a test, so test it against a database without `refresh_database()` and clean up after it.

## Coming from the PHP package

| tpetry/laravel-postgresql-enhanced | laravel-postgresql-enhanced |
| --- | --- |
| `use ZeroDowntimeMigration;` with `$timeout` | `zero_downtime(tx, ..)`, or `ZeroDowntime::new().timeout(..)` |
| `Schema::createExtension('x')`, `createExtensionIfNotExists`, `dropExtension`, `dropExtensionIfExists` | `tx.postgres().create_extension("x")`, `create_extension_if_not_exists`, `drop_extension`, `drop_extension_if_exists` |
| `Schema::createFunction(name, params, return, language, body, options)`, `createFunctionOrReplace` | `create_function(name).parameter(..).returns(..).language(..).body(..)`, with `.or_replace()` |
| `'sql:expression'` | The same language name |
| Options `calledOnNull`, `cost`, `leakproof`, `parallel`, `security`, `volatility`, `searchPath` | `called_on_null`, `cost`, `leakproof`, `parallel`, `security`, `volatility`, `search_path` |
| `Schema::dropFunction`, `dropFunctionIfExists` | `drop_function`, `drop_function_if_exists`, with `.arguments([..])` |
| `$table->trigger(name, action, fire)` with `forEachRow`, `forEachStatement`, `transitionTables`, `whenCondition`, `replace` | `table.trigger(name, function, fire)` with `for_each_row`, `for_each_statement`, `old_table`/`new_table`, `when_condition`, `or_replace` |
| `$table->dropTrigger`, `dropTriggerIfExists` | `table.drop_trigger`, `drop_trigger_if_exists` |
| `Schema::createView`, `createViewOrReplace`, `createRecursiveView`, `createRecursiveViewOrReplace` | `create_view`, `create_recursive_view`, with `.or_replace()` and `.columns([..])` |
| `Schema::dropView`, `dropViewIfExists` | `drop_view`, `drop_view_if_exists` |
| `Schema::createMaterializedView(..., withData: false)`, `dropMaterializedView` | `create_materialized_view(..).with_no_data()`, `drop_materialized_view` |
| `Schema::refreshMaterializedView(..., concurrently: true, withData: false)` | `refresh_materialized_view(..).concurrently()`, `.with_no_data()`, and `laravel postgres:refresh` |
| `$table->uniqueIndex(..)` | `table.unique_index(..)` |
| `->concurrently()`, `->nullsNotDistinct()`, `->where(..)`, `->include(..)`, `->ifNotExists()`, `->with([..])` | `.concurrently()`, `.nulls_not_distinct()`, `.filter(..)`, `.include(..)`, `.if_not_exists()`, `.with(name, value)` once per parameter |
| `'firstname ASC NULLS FIRST'`, `'(LOWER(email))'`, `'attributes jsonb_path_ops'` | The same strings |
| `->language('spanish')->weight(['A', 'B'])` on `fullText` | The same, on `table.full_text(..)` |
| `dropIndexIfExists`, `dropUniqueIndex`, `dropFullTextIfExists`, ... | `drop_index_if_exists`, `drop_unique_index`, `drop_full_text_if_exists`, ..., and `.concurrently()` on each |
| `Schema::createDomain(name, type, check)`, `changeDomainConstraint`, `dropDomain` | `create_domain(name, type).check(..)`, `change_domain_constraint`, `drop_domain_constraint`, `drop_domain` |
| `$table->domain(column, type)` | `table.domain(column, domain)` |
| `$table->unlogged()`, `unlogged(false)`, `$table->with([..])` | `table.unlogged()`, `table.logged()`, `table.with(name, value)`, `table.reset(name)` |
| `$table->rowLevelSecurity()`, `createPolicy(..)`, `createPolicySelect(..)`, ... | `table.row_level_security()`, `table.policy(name).to(role).using(..)`, `.for_select()`, ... |
| `->compression('lz4')`, `->initial(..)`, `->using(..)` | `.compression("lz4")` and `table.compression(..)`, `.initial(..)`, `.using(..)` |
| `integerArray`, the ranges and multiranges, `bit`, `varbit`, `caseInsensitiveText`, `tsvector`, `ipNetwork`, `hstore`, `identity`, the product numbers, `labelTree`, `xml` | The same names in snake case |
| `vector` | Laravel Rust's own `vector` |
| `Schema::grantConnect`, `grantReadOnly`, `grantReadWrite` | `grant_connect`, `grant_read_only`, `grant_read_write`, with `.schema(..)` and `.include_future()` |
| `->explain()`, `->explain(analyze: true)` | `.explain()`, `.explain().analyze()` |
| `whereFullText(columns, value, ['language', 'mode', 'weight'])` | `full_text_search(columns, terms)` with `.language`, `.phrase`/`.websearch`/`.raw`, `.weight` |
| `crossJoinSubLateral`, `joinSubLateral`, `leftJoinSubLateral` | `cross_join_lateral`, `join_lateral`, `left_join_lateral`, and `lateral(..)` |
| `withExpression($as, $query, ['materialized', 'recursive', 'cycle', 'search'])` | `with_query(name, query)` with `.materialized()`, `.recursive()`, `.cycle(..)`, `.search(..)` |
| `whereAnyValue`, `whereAllValues` and their `Not`/`or` forms | `any_value`, `all_values`, with `!` and `\|` |
| `whereBetweenSymmetric` | `between_symmetric` |
| `whereIntegerArrayMatches` | `integer_array_matches` |
| `whereDistinctFrom`, `whereLike`, `whereBoolean` | Laravel Rust's `is_distinct_from` and `like`; booleans bind as booleans |
| `orderByNullsFirst`, `orderByNullsLast`, `orderBy(.., nulls: ..)` | `nulls_first`, `nulls_last` |
| `orderByVectorSimilarity` | Laravel Rust's `similar_to` and `cosine_distance` |
| `deleteReturning`, `updateReturning`, `insertReturning`, ... | `db::query!(..)` with `delete_returning_all`, `update_returning_all`, `insert_returning_all`, ... |
| `upsertPartial` | `db::query!` with `on conflict (..) where ..`, [as above](#returning-rows-and-upserts) |
| `lazyByCursor` | Laravel Rust's `cursor()`, which streams the rows of one query |
| `RefreshDataOnSave` | Nothing to do: `create!` returns the stored row, and `update_values` reloads it |
| `IntegerArrayCast` | `to_jsonb(column)` in the select and a `#[db(json)]` field of `Vec<i32>` to read, `cast(.., "integer[]")` to write |
| `new Uuid7()`, `new Uuid7(native: true)` | `uuid7()`, `uuid7_native()` |

Some things work differently:

- PostgreSQL's changes go through `tx.postgres()`, beside the framework's `tx.schema()`, and their columns are added with the framework's. Inside `postgres().create(..)` and `alter(..)`, `index`, `full_text` and `spatial_index` are the crate's.
- Index conditions, trigger conditions, policies, domain checks and views are Laravel Rust conditions and queries, or `db::raw!`, where the PHP package takes strings or closures. Their values are written into the SQL as literals, as PHP does.
- A policy is named as you name it. The PHP package adds `_select`, `_insert` and so on to the names of its `createPolicySelect` and others.
- A zero-downtime migration sets `statement_timeout` and `lock_timeout` once for the whole migration, and stops it from the application side when the time runs out. The PHP package resets `statement_timeout` before every query to the time that's left.
- The full-text vector reads a NULL column as empty text, as Laravel Rust's `db::search` does, so a row with one NULL column still matches on the others.

Not carried over:

- `NOT ENFORCED` foreign keys and temporal primary keys, unique keys and foreign keys (`WITHOUT OVERLAPS`, `PERIOD`), which need PostgreSQL 18, and need the framework's foreign key builder to write them.
- Timescale's hypertables, policies and continuous aggregates. They are a large API of their own and belong in a crate of their own.
- Lazy transactions, which delay `BEGIN` until the first query. Laravel Rust's transactions begin when they're asked for, and a package can't change that.
- `whereBoolean`, the date format traits and the `JsonForceEmptyObjectAsArray` cast, which make up for PHP's type juggling that Rust doesn't have.
- `upsertReturning` and the other builder methods that return rows, and `upsertPartial`, because the query builder writes inserts, updates and deletes itself, with no way for a crate to add to them. `db::query!` does all of them.
- Rust types for arrays, ranges, `hstore` and the other PostgreSQL types as model fields. Since Laravel Rust 0.6 a type of your own reads such a column, as [Reading and writing PostgreSQL types](#reading-and-writing-postgresql-types) shows, and an `IpAddr` reads an `inet`.
- The IDE helper and PHPStan extensions, which Rust's compiler and rust-analyzer make unnecessary.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. `tests/sql.rs` checks the SQL of every helper without a server, and that each refuses SQLite. `tests/postgres.rs` runs the helpers against a real PostgreSQL server, and checks the catalogs and how the objects behave. Point it at a database on PostgreSQL 15 or later whose role owns it, may create databases and isn't a superuser, and create a role named `app_reader` for the grants:

```shell
LARAVEL_PGSQL_TEST_URL=postgres://app:secret@127.0.0.1:5432/pgsql_tests cargo test -p laravel-postgresql-enhanced
cargo clippy -p laravel-postgresql-enhanced --all-targets -- -D warnings
```

Without the variable, the tests that need a server pass without doing anything. The crate was tested on PostgreSQL 16. The SQL for PostgreSQL 13 and 14, where it differs, is written from PostgreSQL's documentation and hasn't run on those versions.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
