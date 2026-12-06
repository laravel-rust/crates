# Changelog

All notable changes to `laravel-dynamodb` are documented here.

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
