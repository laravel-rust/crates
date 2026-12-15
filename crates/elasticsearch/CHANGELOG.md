# Changelog

All notable changes to `laravel-elasticsearch` are documented here.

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
