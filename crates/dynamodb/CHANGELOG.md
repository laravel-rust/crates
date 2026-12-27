# Changelog

All notable changes to `laravel-dynamodb` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-dynamodb@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-dynamodb@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-dynamodb@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-dynamodb@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-dynamodb@0.1`.

Nothing changes in how the package is used.

## 0.1.1

- README corrections, found by installing 0.1.0 from crates.io into a new application and following the README alone. The code is the same as 0.1.0.
- Installation now adds `serde_json`, which the raw requests use. A new application doesn't depend on it, and those examples didn't compile there.
- The `Order` of "Defining models" derives `Default` and has the `shipping` map and the `version` number that later examples use. "Creating and saving" built an `Order` without four of its fields, and "Conditional writes" read a `version` it didn't have: neither compiled.
- "Updating attributes" set and removed paths in `shipping`, a map the orders didn't have, and DynamoDB refused both with `ValidationException`. Every `Order` now has a `shipping` map, even an empty one, and the README says that a path into a map or a list needs the map or the list to exist.
- The README says that `find`, `save` and the other methods of a model are those of the `Model` trait, which each file that calls them imports.
- Paging asks `has_more()` before it asks for the next page. When the first page was the last, `after_key(None)` started again from the beginning and the second page repeated the first.
- The conditional writes say when each of them fails with `Error::ConditionFailed`. The counters count the views of `PageView`, as `Page` is the name of this crate's page of results. The scopes say to write this crate's `Query` in full, as `laravel::prelude` has a `Query` of its own.
- Every model and function an example uses is defined or described. `Customer` and `Cart` are models of yours, `vault_credentials` is your own way of fetching a key and a secret, and `CredentialSource::custom` takes a closure whose future gives `Result<Credentials, String>`. The scopes show the `Post` they implement `Model` for.
- One `Article`, defined under "Defining models", serves the sets, the raw requests and "Testing your application". The raw requests read an `articles` table and an `author_index` that nothing defined, and now put their article before they read it. The test section shows the handler it posts to and that handler's route, imports `Model` and `Article`, and builds the article with every field: before, its test didn't compile.
- Every example defines in hidden lines the `Order` that the README shows, so the doctests compile each example against it. `tests/readme.rs` keeps those hidden models the same as the README's, and the README's test the same as the one `tests/fake.rs` runs.

## 0.1.0

- `DynamoDbServiceProvider`, which reads the `DYNAMODB_*` variables of the PHP package, with its four connections, `aws`, `aws_iam_role`, `local` and `test`, a table prefix, a timeout and retries.
- Requests through Laravel Rust's HTTP client, signed with AWS Signature Version 4, and tried again when DynamoDB is too busy, fails on its side, or can't be reached.
- Credentials from the configuration, from `AWS_ACCESS_KEY_ID` and the other `AWS_*` variables, or from AWS's chain: a profile in the shared credentials file, a web identity token exchanged with STS, the container's credentials endpoint and the EC2 instance metadata service, kept until shortly before they expire. `CredentialSource::custom` for your own.
- The `Model` trait for serde structs: table, simple or composite key, global and local indexes, connection, timestamps.
- `find`, `find_or_fail`, `find_many`, `create`, `save`, `save_many`, `update` with `set`, `remove`, `append`, `prepend`, `add` and `delete_from_set`, `update_by_key`, `upsert`, atomic `increment` and `decrement`, `remove_attributes`, `refresh`, `delete`, `destroy` and `destroy_many`.
- Conditional writes with `when`, `if_exists` and `unless_exists`, failing with `Error::ConditionFailed`, which answers `409`.
- A query builder with the PHP package's `where_*` and `or_where_*` methods, groups, and conditions built from `attr` and combined with `&`, `|` and `!`. It reads with `GetItem`, `Query` on the table or one of its indexes, or `Scan`, and `to_dynamodb_query` shows which.
- Limits that count the items returned, pages with `after`, `after_key` and cursors for URLs, `count`, `first`, `chunk`, `descending`, global and local scopes, and `decorate` to change any request before it is sent.
- `batch_write` across tables, raw requests with `table` and `Connection::call`, and the marshal helpers.
- `Schema` to create and drop tables from models, and the `dynamodb:migrate` and `dynamodb:tables` commands.
- `laravel_dynamodb::fake()`, an in-memory DynamoDB for tests, with assertions on what was sent and stored.
