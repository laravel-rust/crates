# Changelog

All notable changes to `laravel-elasticsearch` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-elasticsearch@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-elasticsearch@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-elasticsearch@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-elasticsearch@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which this version requires. An application on Laravel Rust 0.3 couldn't be built with version 0.1, which brought Laravel Rust 0.2 along with it.

Nothing else is different from 0.1.1, and there is nothing to change in your code: take this version when you upgrade Laravel Rust. Version 0.1 stays the one for Laravel Rust 0.2.

## 0.1.1

For Laravel Rust 0.2. Version 0.2 of this crate is the same for Laravel Rust 0.3.

### Added

- `Index::open_point_in_time`, and `close_point_in_time` on the facade and on a connection, to go through every hit of a search page by page.

### Fixed

- The log: a line of the application's own was left out when one of its fields was called `to`, `from`, `cc`, `bcc`, `subject`, `html` or `text`. Only the lines Laravel itself logs with what a mail or a text message says are left out now.
- The log: a server or a queue worker took up to twenty seconds to stop while the cluster took requests and didn't answer them. What is left is now given three seconds, when a server or a worker stops as when a command ends.
- The log: a cluster that doesn't take the lines is left alone for two seconds, then four, and so on up to a minute, where it was asked again every two seconds.
- The log: the warning about lines Elasticsearch refused says why, in Elasticsearch's words.
- The log: `error.stack_trace` has an error's causes one to a line. It had them as a list in JSON.
- An error's text has the first cause Elasticsearch names. A search that failed said only `all shards failed`.
- `elasticsearch:index-delete` fails when its question is answered with no, or can't be asked because there is no terminal. It ended as if the index had been deleted. A script that runs it has to pass `--force`.
- The README: its searches sorted by `_id`, which Elasticsearch 8 and 9 refuse unless the cluster is set to allow it, and its next page is now read in a point in time. Its restore couldn't run beside the index it restored. Its sample document showed microseconds where the crate writes nanoseconds. The limits of `ELASTICSEARCH_LOGS_BATCH`, `ELASTICSEARCH_LOGS_BUFFER` and `ELASTICSEARCH_LOGS_FLUSH_SECONDS` were missing.

## 0.1.0

The first release.

### Added

- Connections to Elasticsearch from the `ELASTICSEARCH_*` variables: a host or several nodes, an Elastic Cloud ID, a user and a password, an API key, a bearer token, a file of certificate authorities, a timeout and retries. More connections are added in `with_config`.
- The `Elasticsearch` facade and the `Manager` in the container. Requests go through Laravel's HTTP client: they are logged, traced and faked like the application's other requests.
- Indices: `exists`, `create`, `create_with`, `delete`, `refresh`, `mapping`, `put_mapping`, `settings`, `put_settings`, `put_alias`, `delete_alias`, `has_alias`, and `update_aliases` to move an alias in one step.
- Documents of any type `serde` reads and writes: `put`, `add`, `insert`, `get`, `has`, `update`, `upsert`, `remove`, with `wait_for_refresh`, `refresh_now`, `routing` and `pipeline` on the index.
- Searches with Elasticsearch's own body, answered with the total, the hits, typed documents, sort values, highlights and aggregations. `count`, `count_where` and `delete_where`.
- Bulk requests of any size, sent as requests of 1,000 actions or 5 MB at most, with what became of each action.
- Every other API through `request`, `get`, `post`, `put` and `delete`, with query strings, headers and lines of JSON.
- Errors with Elasticsearch's status, its name for what went wrong, its reason and its whole answer.
- Requests take the nodes of a connection in turn, and go on to the next node when one doesn't answer or is overloaded.
- The application's log written to Elasticsearch in the Elastic Common Schema, with `ELASTICSEARCH_LOGS=true`: into a data stream named in Elastic's scheme for logs, in bulk requests every two seconds, when a server or a worker stops and when a command ends, with the request, job, command or scheduled task each line was written in, and the trace a tracer names with `TraceContext`.
- Console commands: `elasticsearch:info`, `elasticsearch:indices`, `elasticsearch:index-exists`, `elasticsearch:index-create`, `elasticsearch:index-delete`, `elasticsearch:index-mapping`, `elasticsearch:alias-create`, `elasticsearch:alias-remove-index` and `elasticsearch:alias-switch-index`.
