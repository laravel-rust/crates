# Changelog

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-deep-relations@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-deep-relations@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-deep-relations@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-deep-relations@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-deep-relations@0.1`.

### Changed

- `Extra::read` takes Laravel's `Row`, which was `AnyRow` before Laravel Rust 0.3. It matters only if you implement `Extra` yourself.

Nothing else changes in how the package is used.

## 0.1.1

Fixes in the README, from installing 0.1.0 from crates.io into a new application and following it:

- Requirements and Installation name the database driver features of `laravel-rust`. With `cargo add laravel-rust` alone, the build failed inside `laravel-rust-database`.
- Installation says that the examples that derive `serde::Serialize` need `serde` with its `derive` feature.
- The example in Reversing a relation is `Comment::post_author_country`, so that it no longer has the name of the `Comment::country` in Belongs to through, and the two compile in one application.
- Testing your application says that its test needs the `database-sqlite` feature, and where the file goes.

## 0.1.0

- `HasManyDeep` and `HasOneDeep`: relations through any number of tables, with `has_many`, `has_one`, `belongs_to`, `belongs_to_many`, `morph_many`, `morph_one`, `morph_to`, `morph_to_many` and `morphed_by_many` steps, typed columns as keys, custom keys, keys of more than one column, table aliases, and conditions and an ordering in the definition.
- `BelongsToThrough`: a model's ancestor through `belongs_to` and `morph_to` steps.
- `get` for one parent, `of` as a scope for a query of the related model, and `load` for a list of parents with one query for each thousand parents, with clauses, nested relations of the related model, `limit_per_parent`, and join table or intermediate columns through `with_columns`.
- `exists`, `exists_where`, `count` and `count_where` as conditions and orderings for a query of the parent model, and `count_for` for a list of parents.
- `reverse`, and `nest` to put loaded models beside their parents in a response.
- Tested on SQLite, PostgreSQL 16 and MySQL 8.0.
