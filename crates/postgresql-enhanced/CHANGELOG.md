# Changelog

All notable changes to `laravel-postgresql-enhanced` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-postgresql-enhanced@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-postgresql-enhanced@0.4`.

Nothing changes in the package's code. Its documentation follows Laravel Rust 0.6:

- *Reading and writing PostgreSQL types* and `cast`'s documentation said that a string needs `cast` to be written to an `inet`, a range or an array column, or compared with one. It doesn't: Laravel Rust has left a string's type to PostgreSQL since 0.3, which reads it as the column's type. That goes for `citext` too, which compares with a string without regard to case. `cast` is for where PostgreSQL has no column to take the type from, and still works everywhere else.
- The README shows the two ways to read such columns that Laravel Rust 0.6 adds: an `inet` into an `IpAddr`, and a column of any type, as it is, into a Rust type of your own that implements `db::Decode`. Such a type can be a field of a model, which the README said no column of these types could be.
- Laravel Rust's own `ip_address` is an `inet` column on PostgreSQL since 0.6, and its `raw_column` creates a column of any type. The README says both.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-postgresql-enhanced@0.3`.

Nothing changes in how the package is used.

- Since Laravel Rust 0.5, `similar_to`, `cosine_distance` and `db::vector` take a text in place of an embedding, which Laravel's `ai` feature embeds when its query builder runs the query. `with_query` and `explain` run a statement of their own, which can't embed it, so a query with such a text fails with `Error::Invalid` before it runs, where PostgreSQL would have been given an empty vector. Pass the embedding itself, as before.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-postgresql-enhanced@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-postgresql-enhanced@0.1`.

### Removed

- `Native<T>`, which read a column with SQLx's PostgreSQL types (`PgRange`, `PgHstore`, `PgLTree`, arrays). Laravel Rust 0.3 has its own database drivers and no SQLx underneath, and reads the types it knows: numbers, text, dates and times, JSON and UUIDs. Read a column of another type through the select: an array as `to_jsonb(tags)` into a `#[db(json)]` field of `Vec<i32>`, an `hstore` as `hstore_to_jsonb(settings)` into a `#[db(json)]` map, a range by `lower(seats)` and `upper(seats)`, and any type as `column::text`. "Reading and writing PostgreSQL types" in the README has the example.

### Changed

- The types of rows, raw queries and migrations have Laravel's new names, as its upgrade guide lists them: `laravel::db::Transaction` was `AnyTransaction`, `Connection` was `AnyConnection`, `Row` was `AnyRow`, `Query` was `AnyQuery`, and `AssertSqlSafe` is at `laravel::db::AssertSqlSafe`. Rename them where your migrations and queries name them, as in `tx: &mut Transaction<'_>`.

Nothing else changes in the migrations, the query builder's additions or the commands.

## 0.1.1

Fixes to the README, found by installing 0.1.0 from crates.io in a new application and running every example:

- The function that returns rows is written in `sql`. In `plpgsql`, its `id` was ambiguous with the `returns_table` columns and `citext` didn't match `text`, so every call failed. The docs of `returns_table` say so.
- The extensions example no longer installs `hstore` in a schema `extensions` that doesn't exist, which would also have hidden the `hstore` type from the `hstore` column. The docs of `.schema(..)` say what it needs.
- The triggers example creates the trigger functions it calls.
- The indexes example no longer creates `users_email_unique` a second time, and puts the subscription indexes on `subscriptions`.
- The `using` example converts text tags to an integer array instead of changing `users.email`, which the views read.
- `initial` and `compression` change `projects` and `books`, so the upsert into `users` still works. `bookings` has the `tags` and `client` that the cast and `Native<T>` examples use, and the cast example sets `room_id`.
- Row level security: the policy reads the tenant with `nullif(current_setting(..), '')`. Once a connection had set the tenant, PostgreSQL put it back to an empty string, so the README's `current_setting(..)::bigint` failed on every later query without a tenant. The tenant goes to `set_config` as text, in the request's transaction, with an example. An integer fails.
- A concurrent refresh, such as the scheduled `postgres:refresh --concurrently`, needs a view that was refreshed once without it. The README and the command's help say so.
- Grants say that the roles must exist first.
- "Testing your application" shows a whole test, and says that migrations that build indexes concurrently work with `refresh_database()`.
- The other examples read columns that the README's tables have, and the full-text search uses the language of the full-text index.

## 0.1.0

- `tx.postgres()` and `db.postgres()`, beside the framework's `schema()`, for PostgreSQL's own schema changes, each with `to_sql()`, and refused with a clear error on another database.
- Extensions, functions (including one-expression `sql:expression` functions), views, recursive views, materialized views and their refreshes, domains and their checks, and grants for a second role.
- `create` and `alter` with the framework's blueprint plus PostgreSQL's column types: integer arrays, ranges and multiranges, bit strings, `citext`, `tsvector`, `inet`, `cidr`, `macaddr`, `hstore`, `ltree`, the `isn` product numbers, `xml`, identity columns, domains and any other type; column `initial` values and `compression`.
- Unique indexes, partial indexes, included columns, `nulls not distinct`, expressions and column options, index methods, storage parameters, `if not exists`, weighted full-text indexes, and building and dropping indexes concurrently.
- Triggers with transition tables and conditions, unlogged tables, table storage parameters, row level security and policies.
- `zero_downtime` and `ZeroDowntime`, which run a migration's changes within a time limit and a lock timeout.
- `explain()`, weighted `full_text_search`, lateral joins, `with_query` common table expressions, `any_value`, `all_values`, `between_symmetric`, `integer_array_matches`, `nulls_first` and `nulls_last`.
- `cast` for writing PostgreSQL types, `Native<T>` for reading them with SQLx's types, and `uuid7()` for time-ordered keys made by the database.
- The `postgres:vacuum`, `postgres:analyze` and `postgres:refresh` commands.
