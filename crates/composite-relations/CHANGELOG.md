# Changelog

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-composite-relations@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-composite-relations@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-composite-relations@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-composite-relations@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-composite-relations@0.1`.

Nothing changes in how the package is used.

## 0.1.1

Fixes in the README, from installing 0.1.0 from crates.io into a new application and following it:

- The upsert in Creating and saving related rows, and its row in Coming from the PHP package, set `done`, the column the upsert updates, in its rows. On MySQL the example failed with `Unknown column 'excluded.done'`, because the update takes its values from the inserted rows; the README now says so.
- The tests run that upsert, on a unique index of `(team_id, category_id, title)`, on all four databases.

## 0.1.0

- `CompositeHasMany`, `CompositeHasOne` and `CompositeBelongsTo`: relations on keys of one or more pairs of typed columns, of the same type or with one side an `Option`, with conditions and an ordering in the definition.
- `get` for one parent, `of` as a scope for a query of the related model, and `load` for a list of parents with one query for each thousand distinct keys, using row values, with clauses, nested relations of the related model and `limit_per_parent`; `nest` to put loaded models beside their parents in a response.
- `exists`, `exists_where`, `count` and `count_where` as conditions and orderings for a query of the parent model, and `count_for` for a list of parents.
- NULL key columns as in the PHP package: NULL matches NULL in a pair of nullable columns, and a key that is NULL in every column matches nothing without a query; `nulls_never_match` for SQL's rules.
- Writes that set every key column: `keys` as a fill for `create!`, `row!` and `update!`, `create`, `save`, `associate` and `dissociate`, and the factory helpers `state_for` and `creating`.
- Self relations, whose existence conditions and counts read the related rows from a derived table.
- Tested on SQLite, PostgreSQL 16, MySQL 8.0 and MariaDB 10.11.
