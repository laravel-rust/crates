# Changelog

All notable changes to `laravel-repositories` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-repositories@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-repositories@0.4`.

### Fixed

- The generators form plurals as Laravel Rust does, so a generated migration creates the table that the generated model reads. They had a rule of their own, which wrote `persons` for `Person` where the model reads `people`, and didn't know the plurals that Laravel Rust 0.6 changed, such as `feedback` for `Feedback`. The controller's file and the routes it suggests are named the same way: `people.rs` and `/people`.

Nothing else changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-repositories@0.3`.

Nothing changes in how the package is used.

### Fixed

- Two cached reads that differ only in a text for Laravel to embed no longer share one cached answer. Since Laravel Rust 0.5, `similar_to`, `cosine_distance` and `db::vector` take a text in place of an embedding, and the query builder keeps it apart from the query's values, which were all that a read's cache key was made of. The key is now made of everything the query builder keeps with a query, so the reads cached by 0.3 are read once more from the database.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-repositories@0.2`.

### Changed

- `first_or_create`, `first_or_new` and `update_or_create` take a condition that is always there, `impl Into<Condition>`, as a model's own `first_or_create` and `update_or_create` do since Laravel Rust 0.4. A comparison such as `Post::slug.eq("hello")` is passed as before. An optional condition, such as `Post::slug.eq_if_some(slug)` or an `Option`, no longer compiles here: without it, the lookup would take the first row of the table.

Nothing else changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-repositories@0.1`.

### Changed

- The migration that `make:repository` and `make:entity` write names Laravel's `Transaction`, which was `AnyTransaction` before Laravel Rust 0.3. Migrations that 0.1 wrote need that one name changed, as Laravel's upgrade guide says of every migration.

Nothing else changes in how the package is used.

## 0.1.1

Fixes in the README, from installing 0.1.0 from crates.io into a new application, following the README, and running the application on SQLite, PostgreSQL 16 and MySQL 8:

- The `PostRepositoryEloquent` of the trait and binding example implements `Default`, as the one `make:entity` writes does. Copied into an application, it failed `cargo clippy -- -D warnings` with `new_without_default`.
- RequestCriteria says how each database compares case: `like` ignores case on all three, and `=` ignores it only with MySQL's default collations.
- The `find_where` example no longer imports `laravel::db` without using it.

## 0.1.0

- `Repository<M>`: searchable fields with their conditions, including fields of related models, declared relations, a validator, a presenter, cache settings and criteria. Its methods return changed copies, so one repository can serve every request.
- Reads: `all`, `get`, `first`, `limit`, `paginate`, `simple_paginate`, `find`, `find_by_field`, `find_where` with typed conditions, `find_where_in`, `find_where_not_in`, `find_where_between`, `count`, `count_where` and `pluck`, with `with`, `with_eager`, `with_count`, `has`, `where_has`, `order_by`, `take` and `scope_query`.
- Writes through the model, with its hooks and events: `create`, `update`, `update_or_create`, `first_or_create`, `first_or_new`, `delete`, `delete_where`, `sync` and `sync_without_detaching`.
- Criteria: the `Criterion` trait, closures as criteria, `push_criteria`, `pop_criteria`, `get_criteria`, `skip_criteria`, `reset_criteria` and `get_by_criteria`.
- `RequestCriteria` with the PHP package's parameters: `search`, `searchFields`, `searchJoin`, `filter`, `orderBy` (with joins such as `author|name`), `sortedBy`, `with` and `withCount`. It accepts only what the repository declares, binds every value, and answers bad input with a `422`.
- Cached reads in any cache store, cleared by the repository's writes, with `REPOSITORY_CACHE_*` settings, `cache_only`, `cache_except`, `cache_minutes`, `skip_cache` and `?skipCache=true`.
- Validators with create and update rules from the framework's validation, which answer a failed write with a `422`.
- Presenters and transformers: the `data` and `meta.pagination` envelope, includes from `?include=`, the `array` serializer, `ModelPresenter` and `Transformable`, `skip_presenter`, and `filter`, `visible` and `hidden` without a presenter.
- The `RepositoryEntityCreating`, `Created`, `Updating`, `Updated`, `Deleting` and `Deleted` events.
- The `make:entity`, `make:repository`, `make:bindings`, `make:criteria`, `make:validator`, `make:presenter`, `make:transformer`, `make:rest-controller` and `repository:stubs` commands, with stubs you can replace.
- `sometimes::serialize`, which serializes the framework's `Sometimes` fields of an input.
- Tested on SQLite.
