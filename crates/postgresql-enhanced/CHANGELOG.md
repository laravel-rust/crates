# Changelog

All notable changes to `laravel-postgresql-enhanced` are documented here.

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
