# Changelog

All notable changes to `laravel-postgresql-enhanced` are documented here.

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
