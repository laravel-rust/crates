# Elasticsearch for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-elasticsearch.svg)](https://crates.io/crates/laravel-elasticsearch)
[![Documentation](https://docs.rs/laravel-elasticsearch/badge.svg)](https://docs.rs/laravel-elasticsearch)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Use [Elasticsearch](https://www.elastic.co/elasticsearch) from a [Laravel Rust](https://laravel.com/rust) application: connections from your `.env`, indices, documents, searches and bulk writes through one facade, and your application's log written to Elasticsearch in the Elastic Common Schema:

```rust,no_run
use laravel_elasticsearch::Elasticsearch;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Deserialize, Serialize)]
struct Post {
    title: String,
    author: String,
}

async fn publish(post: &Post) -> laravel::Result<()> {
    Elasticsearch::index("posts").put("1", post).await?;

    Ok(())
}

async fn by_author(author: &str) -> laravel::Result<Vec<Post>> {
    let found = Elasticsearch::index("posts")
        .search(json!({ "query": { "term": { "author": author } }, "size": 20 }))
        .await?;

    Ok(found.documents()?)
}
```

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
  - [All variables](#all-variables)
  - [Security and TLS](#security-and-tls)
  - [Several nodes](#several-nodes)
  - [More connections](#more-connections)
- [Usage](#usage)
  - [Indices](#indices)
  - [Documents](#documents)
  - [Searching](#searching)
  - [Bulk requests](#bulk-requests)
  - [Every other API](#every-other-api)
  - [Errors](#errors)
- [Your application's log in Elasticsearch](#your-applications-log-in-elasticsearch)
- [Console commands](#console-commands)
- [Testing](#testing)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7. For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-elasticsearch@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1.
- Rust 1.99 or later
- Elasticsearch 8 or 9. The crate's tests run against 8.19 and 9.6.

## Installation

Add the crate to your application, with `serde` and `serde_json`, which the examples below use:

```shell
cargo add laravel-elasticsearch
cargo add serde --features derive
cargo add serde_json
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_elasticsearch::ElasticsearchServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ElasticsearchServiceProvider::new());
        })
}
```

The provider reads the `ELASTICSEARCH_*` variables, and then:

- lets the `Elasticsearch` facade reach your cluster from anywhere in the application
- puts the `Manager` of your connections in the container, for code that would rather be handed it
- adds the [console commands](#console-commands) for indices and aliases
- writes your application's log to Elasticsearch, when [you switch that on](#your-applications-log-in-elasticsearch)

Requests go through Laravel's own HTTP client. They are logged and traced like every other request your application makes, and [faked in tests](#testing) the same way.

## Configuration

Say where your cluster is in your `.env` file:

```ini
ELASTICSEARCH_HOST=localhost
ELASTICSEARCH_PORT=9200
ELASTICSEARCH_SCHEME=http
```

Check it with `laravel elasticsearch:info`, which shows the cluster the application reaches, its version and its health.

### All variables

| Variable | Default | What it sets |
| --- | --- | --- |
| `ELASTICSEARCH_HOST` | `localhost` | The host, or a whole address such as `https://search.internal:9200` |
| `ELASTICSEARCH_PORT` | `9200` | The port, for a host that names none |
| `ELASTICSEARCH_SCHEME` | `http` | `http` or `https`, for a host that names none |
| `ELASTICSEARCH_HOSTS` | *none* | [Several nodes](#several-nodes), separated by commas. Used in place of `ELASTICSEARCH_HOST` |
| `ELASTICSEARCH_CLOUD_ID` | *none* | The Cloud ID of an Elastic Cloud deployment. Used in place of the hosts |
| `ELASTICSEARCH_USER` | *none* | The user to sign in as |
| `ELASTICSEARCH_PASS` | *none* | The user's password. `ELASTICSEARCH_PASSWORD` is read too |
| `ELASTICSEARCH_API_KEY` | *none* | An API key in its encoded form, or the key's secret when `ELASTICSEARCH_API_ID` is set. Used in place of the user |
| `ELASTICSEARCH_API_ID` | *none* | The id of the API key, when the key is given as an id and a secret |
| `ELASTICSEARCH_TOKEN` | *none* | A bearer token, such as a service account token |
| `ELASTICSEARCH_SSL_VERIFICATION` | `true` | `false` to accept any certificate, or the path of a file of certificate authorities to trust besides the system's |
| `ELASTICSEARCH_TIMEOUT` | `30` | How many seconds a request may take |
| `ELASTICSEARCH_RETRIES` | One for every other node | How many more times a request is tried when a node doesn't answer or is overloaded |
| `ELASTICSEARCH_CONNECTION` | `default` | The connection that is used when none is named |

The variables of the log are [further down](#your-applications-log-in-elasticsearch).

### Security and TLS

Elasticsearch 8 and later starts with security switched on: it serves HTTPS with a certificate of an authority of its own, and asks every request who it is from. Give the application an API key, and the authority's certificate, which Elasticsearch writes to `config/certs/http_ca.crt`:

```ini
ELASTICSEARCH_HOST=https://localhost:9200
ELASTICSEARCH_API_KEY=VnVhQ2ZHY0JDZGJrUW0tZTVhT3g6dWkybHAyYXhUTm1zeWFrdzl0dk5udw==
ELASTICSEARCH_SSL_VERIFICATION=/etc/elasticsearch/certs/http_ca.crt
```

A user and a password work as well:

```ini
ELASTICSEARCH_USER=elastic
ELASTICSEARCH_PASS=secret
```

`ELASTICSEARCH_SSL_VERIFICATION=false` accepts any certificate. The connection is still encrypted, but nothing says to whom, so keep it to a cluster on your own machine.

For Elastic Cloud, the Cloud ID of the deployment says where it is:

```ini
ELASTICSEARCH_CLOUD_ID=my-deployment:dXMtZWFzdC0xLmF3cy5mb3VuZC5pbyRhYmMxMjMkZGVmNDU2
ELASTICSEARCH_API_KEY=VnVhQ2ZHY0JDZGJrUW0tZTVhT3g6dWkybHAyYXhUTm1zeWFrdzl0dk5udw==
```

### Several nodes

```ini
ELASTICSEARCH_HOSTS=https://es-1:9200,https://es-2:9200,https://es-3:9200
```

Each request goes to the next node in turn. When a node doesn't answer, or answers that it is overloaded or starting (502, 503 or 504), the request goes on to the next one, once for every other node unless `ELASTICSEARCH_RETRIES` says otherwise. An answer that is Elasticsearch's own "no", such as a query it can't read, is never asked for again.

### More connections

`ElasticsearchConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can change it, and add connections, in `with_config`. Your application's `with_config` runs after the provider has read the environment:

```rust,no_run
use std::time::Duration;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_elasticsearch::{ConnectionConfig, ElasticsearchConfig, ElasticsearchServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ElasticsearchServiceProvider::new());
        })
        .with_config(|config, env| {
            let elasticsearch = config.section_mut::<ElasticsearchConfig>();

            elasticsearch.connections.insert(
                "analytics".to_owned(),
                ConnectionConfig::new(["https://analytics-1:9200", "https://analytics-2:9200"])
                    .api_key(env.get::<String>("ANALYTICS_API_KEY").unwrap_or_default())
                    .ca_file("/etc/analytics/http_ca.crt")
                    .timeout(Duration::from_secs(10))
                    .header("X-Opaque-Id", "shop"),
            );
        })
}
```

`ConnectionConfig` also has `basic_auth`, `api_key_pair`, `bearer`, `without_verification` and `retries`. Use a connection by its name:

```rust,no_run
use laravel_elasticsearch::Elasticsearch;

# async fn example() -> Result<(), laravel_elasticsearch::Error> {
let events = Elasticsearch::connection("analytics")?.index("events").count().await?;
# let _ = events;
# Ok(())
# }
```

## Usage

The `Elasticsearch` facade works on the default connection. `Elasticsearch::connection("name")?` gives you another one, with the same functions. To have the connections handed to you, take the `Manager` from the container:

```rust,no_run
use laravel_elasticsearch::Manager;

# async fn example() -> laravel::Result<()> {
let elasticsearch = laravel::resolve::<Manager>().await?;
let up = elasticsearch.default_connection()?.ping().await;
# let _ = up;
# Ok(())
# }
```

### Indices

`Elasticsearch::index("posts")` is an index, a data stream, or several of them at once (`logs-*`, `posts,comments`). Making one sends nothing: it is a name to call things on.

```rust,no_run
use laravel_elasticsearch::Elasticsearch;
use serde_json::json;

# async fn example() -> Result<(), laravel_elasticsearch::Error> {
let posts = Elasticsearch::index("posts");

if !posts.exists().await? {
    posts
        .create_with(json!({
            "settings": { "number_of_shards": 1, "number_of_replicas": 1 },
            "mappings": { "properties": {
                "title": { "type": "text" },
                "author": { "type": "keyword" },
                "published_at": { "type": "date" },
            } },
        }))
        .await?;
}

posts.put_mapping(json!({ "properties": { "views": { "type": "integer" } } })).await?;
posts.put_settings(json!({ "index": { "refresh_interval": "5s" } })).await?;
let mapping = posts.mapping().await?;

posts.put_alias("articles").await?;
posts.refresh().await?;
posts.delete().await?;
# let _ = mapping;
# Ok(())
# }
```

`create` makes an index with Elasticsearch's defaults. `delete` and `delete_alias` return `false` when there was nothing to delete. To move an alias from one index to another in a single step, so that it never points to neither or to both:

```rust,no_run
use laravel_elasticsearch::Elasticsearch;
use serde_json::json;

# async fn example() -> Result<(), laravel_elasticsearch::Error> {
Elasticsearch::default_connection()?
    .update_aliases(json!([
        { "remove": { "index": "posts-v1", "alias": "posts" } },
        { "add": { "index": "posts-v2", "alias": "posts" } },
    ]))
    .await?;
# Ok(())
# }
```

### Documents

A document is anything `serde` can write as JSON, and comes back as any type `serde` can read:

```rust,no_run
use laravel_elasticsearch::Elasticsearch;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Deserialize, Serialize)]
struct Post {
    title: String,
    author: String,
    views: u32,
}

# async fn example() -> Result<(), laravel_elasticsearch::Error> {
let posts = Elasticsearch::index("posts");
let post = Post { title: "Hello".to_owned(), author: "ada".to_owned(), views: 0 };

// Under an id, in place of the document that has it now.
posts.put("1", &post).await?;
// With an id from Elasticsearch, which is returned.
let id = posts.add(&post).await?;
// Only when the id is free: `false` when it is taken.
let written = posts.insert("2", &post).await?;

// `None` when there is no such document.
let found: Option<Post> = posts.get("1").await?;
let there = posts.has("1").await?;

// Some fields, and the others stay. `false` when there is no such document.
posts.update("1", &json!({ "views": 1 })).await?;
// The same, or a new document when there is none.
posts.upsert("3", &json!({ "title": "New", "author": "grace", "views": 1 })).await?;

// `false` when there was none.
posts.remove("2").await?;
# let _ = (id, written, found, there);
# Ok(())
# }
```

A document is found by a search about a second after it is written, which is how Elasticsearch works when it is left alone, and is much the fastest. Where the next thing your code does is search for what it wrote, ask the write to wait:

```rust,no_run
# use laravel_elasticsearch::Elasticsearch;
# use serde_json::json;
# async fn example() -> Result<(), laravel_elasticsearch::Error> {
let posts = Elasticsearch::index("posts").wait_for_refresh();

posts.put("1", &json!({ "title": "Hello" })).await?;
// The search finds it.
# Ok(())
# }
```

`refresh_now` refreshes the index with each write, which suits tests and little else. `routing("tenant-7")` sends a routing value with the reads and writes of the handle, and `pipeline("clean")` runs its writes through an ingest pipeline.

### Searching

A search takes Elasticsearch's own body: a `query`, `aggs`, `sort`, `size`, `highlight` and the rest, as its documentation has them.

```rust,no_run
use laravel_elasticsearch::Elasticsearch;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
struct Post {
    title: String,
}

# async fn example() -> Result<(), laravel_elasticsearch::Error> {
let found = Elasticsearch::index("posts")
    .search(json!({
        "query": { "match": { "title": "search" } },
        "sort": ["_score", { "views": "desc" }],
        "highlight": { "fields": { "title": {} } },
        "aggs": { "authors": { "terms": { "field": "author" } } },
        "size": 20,
    }))
    .await?;

println!("{} posts, in {} ms", found.total, found.took);

for hit in &found.hits {
    let post: Post = hit.document()?;
    println!("{} {:?} {} {}", hit.id, hit.score, post.title, hit.highlight["title"][0]);
}

// Every document of the page at once.
let posts: Vec<Post> = found.documents()?;

for author in found.aggregation("authors").and_then(|authors| authors["buckets"].as_array()).into_iter().flatten() {
    println!("{}: {}", author["key"], author["doc_count"]);
}
# let _ = posts;
# Ok(())
# }
```

`found.total` is the number of documents that match. Elasticsearch stops counting at 10,000 unless the search asks for `"track_total_hits": true`: `found.total_is_exact` is `false` when there are at least that many. `found.raw` is the whole answer.

For the pages that follow, add `"from": 20` to the search: Elasticsearch leaves out the first twenty hits. `from` and `size` together go up to 10,000.

To go further, or through every hit, search in a point in time: the index as it was when you opened it, whatever is written while you read. Each search then asks for what comes after the last hit of the search before it, by that hit's `sort` values, and Elasticsearch tells apart the hits whose values are the same:

```rust,no_run
use laravel_elasticsearch::Elasticsearch;
use serde_json::{Value, json};

# async fn example() -> Result<(), laravel_elasticsearch::Error> {
let mut pit = Elasticsearch::index("posts").open_point_in_time("1m").await?;
let mut after: Option<Vec<Value>> = None;

loop {
    let mut search = json!({
        "pit": { "id": pit, "keep_alive": "1m" },
        "query": { "match": { "title": "search" } },
        "sort": [{ "views": "desc" }],
        "size": 100,
    });
    if let Some(after) = &after {
        search["search_after"] = json!(after);
    }

    // The point in time says which index: the search names none.
    let page = Elasticsearch::search(search).await?;
    if let Some(id) = &page.pit_id {
        pit = id.clone();
    }
    let Some(last) = page.hits.last() else { break };
    after = Some(last.sort.clone());

    for hit in &page.hits {
        println!("{} {}", hit.id, hit.source["title"]);
    }
}

Elasticsearch::close_point_in_time(&pit).await?;
# Ok(())
# }
```

`"1m"` is how long Elasticsearch keeps the point in time after each search that uses it. Outside a point in time, `search_after` works the same way, but two hits with the same `sort` values can then be skipped or come twice, and Elasticsearch doesn't sort by `_id` to tell them apart unless the cluster is set to allow it.

`count` and `count_where` count without fetching, and `delete_where` deletes what a query matches and says how many documents that were:

```rust,no_run
# use laravel_elasticsearch::Elasticsearch;
# use serde_json::json;
# async fn example() -> Result<(), laravel_elasticsearch::Error> {
let posts = Elasticsearch::index("posts");

let all = posts.count().await?;
let by_ada = posts.count_where(json!({ "term": { "author": "ada" } })).await?;
let deleted = posts.delete_where(json!({ "range": { "published_at": { "lt": "now-5y" } } })).await?;
# let _ = (all, by_ada, deleted);
# Ok(())
# }
```

`Elasticsearch::search(body)` searches every index the connection can read.

### Bulk requests

Many writes in one request are far quicker than a request for each:

```rust,no_run
use laravel_elasticsearch::Elasticsearch;
use serde_json::json;

# async fn example() -> Result<(), laravel_elasticsearch::Error> {
let written = Elasticsearch::index("posts")
    .bulk()
    .index("1", &json!({ "title": "Hello" }))?
    .add(&json!({ "title": "An id from Elasticsearch" }))?
    .create(Some("2"), &json!({ "title": "Only when 2 is free" }))?
    .update("1", &json!({ "views": 1 }))?
    .upsert("3", &json!({ "title": "New or changed" }))?
    .delete("4")
    .send()
    .await?;

for failed in written.failures() {
    tracing::warn!(id = %failed.id, reason = %failed.reason, "not written");
}
# Ok(())
# }
```

An action that fails doesn't stop the others and isn't an error of the call: `written.items` says what became of each, in the order they were added, and `written.failures()` gives those that failed. `written.ensure_successful()?` makes any failure an error. Deleting a document that wasn't there is not a failure.

`Elasticsearch::bulk()` starts a request for several indices, and `to` names the index of the actions that follow it:

```rust,no_run
# use laravel_elasticsearch::Elasticsearch;
# use serde_json::json;
# async fn example() -> Result<(), laravel_elasticsearch::Error> {
Elasticsearch::bulk()
    .to("posts")
    .index("1", &json!({ "title": "Hello" }))?
    .to("comments")
    .add(&json!({ "post": 1, "body": "First" }))?
    .wait_for_refresh()
    .send()
    .await?
    .ensure_successful()?;
# Ok(())
# }
```

Add as many actions as you have. They are sent as several requests of 1,000 actions or 5 MB at most, and answered as one.

### Every other API

Everything Elasticsearch's REST API has is a request away. `get`, `post`, `put` and `delete` take a path, and `request` gives you a request to add a query string, a header or lines of JSON to:

```rust,no_run
use laravel::http::Method;
use laravel_elasticsearch::Elasticsearch;
use serde_json::json;

# async fn example() -> Result<(), laravel_elasticsearch::Error> {
let health = Elasticsearch::get("/_cluster/health").await?.value()?;
let stats = Elasticsearch::get("/posts/_stats").await?.value()?;

Elasticsearch::put("/_index_template/posts", json!({
    "index_patterns": ["posts-*"],
    "template": { "settings": { "number_of_shards": 1 } },
}))
.await?;

let restored = Elasticsearch::request(Method::POST, "/_snapshot/backups/nightly/_restore")?
    .query("wait_for_completion", true)
    .json(&json!({
        "indices": "posts",
        "rename_pattern": "posts",
        "rename_replacement": "posts-restored",
    }))?
    .send()
    .await?;

let searches = Elasticsearch::request(Method::POST, "/_msearch")?
    .ndjson("{\"index\":\"posts\"}\n{\"size\":0}\n{\"index\":\"comments\"}\n{\"size\":0}")
    .send()
    .await?
    .value()?;
# let _ = (health, stats, restored, searches);
# Ok(())
# }
```

An answer has `status()`, `value()` for its JSON, `json::<T>()` to read it as a type of yours, and `text()`. The crate asks Elasticsearch for JSON, and the `_cat` APIs answer with JSON too: ask for their tables with `.header("Accept", "text/plain")`. `send_any` returns the answer whatever its status, for a call where a 404 is an answer like any other.

`Elasticsearch::info()`, `ping()` and `health()` are there without a path.

### Errors

Every call returns `laravel_elasticsearch::Error`, which turns into `laravel::Error` with `?`. When Elasticsearch answers with an error, the error has its status, its name for what went wrong, and what it said:

```rust,no_run
use laravel_elasticsearch::{Elasticsearch, Error};
use serde_json::json;

# async fn example() -> Result<(), Error> {
match Elasticsearch::index("posts").search(json!({ "query": { "match_all": {} } })).await {
    Ok(found) => println!("{} posts", found.total),
    Err(error) if error.is_not_found() => println!("there is no index yet"),
    Err(error) if error.kind() == Some("search_phase_execution_exception") => println!("{error}"),
    Err(Error::Unreachable { url, .. }) => println!("nobody answers at {url}"),
    Err(error) => return Err(error),
}
# Ok(())
# }
```

`is_not_found`, `is_conflict` and `is_unauthorized` ask about the status, `status()` and `kind()` give it and Elasticsearch's name for the error, and the `Error::Response` variant has the whole answer in `body`. The error's text is what Elasticsearch gives as the reason, with the first cause it names: a search that fails reads `all shards failed: ` and then what was wrong with it.

## Your application's log in Elasticsearch

Switch it on, and every line your application logs is written to Elasticsearch as well as to its own log channels:

```ini
ELASTICSEARCH_LOGS=true
```

| Variable | Default | What it sets |
| --- | --- | --- |
| `ELASTICSEARCH_LOGS` | `false` | Whether the log is written to Elasticsearch |
| `ELASTICSEARCH_LOGS_INDEX` | `logs-laravel-` and `APP_ENV` | The data stream, or the index, the lines are written to |
| `ELASTICSEARCH_LOGS_LEVEL` | `LOG_LEVEL` | What is written, in `LOG_LEVEL`'s words: a level such as `warn`, or a filter such as `info,my_app=debug` |
| `ELASTICSEARCH_LOGS_CONNECTION` | The default one | The connection the lines go to |
| `ELASTICSEARCH_LOGS_SERVICE_VERSION` | `APP_VERSION` | The version of your application in every line |
| `ELASTICSEARCH_LOGS_FLUSH_SECONDS` | `2` | How often the lines that wait are sent. One second at least |
| `ELASTICSEARCH_LOGS_BATCH` | `500` | How many lines one request carries at most, from 1 to 5,000 |
| `ELASTICSEARCH_LOGS_BUFFER` | `10000` | How many lines wait at most while the cluster is slow or away. 100 at least |

A line such as

```rust
tracing::info!(order = 4029, customer = "hank@globex.example", "Order placed");
```

becomes a document in the [Elastic Common Schema](https://www.elastic.co/docs/reference/ecs):

```json
{
  "@timestamp": "2026-12-16T09:41:07.123456789Z",
  "message": "Order placed",
  "log": { "level": "info", "logger": "app::orders", "origin": { "file": { "name": "src/orders.rs", "line": 42 } } },
  "labels": { "customer": "hank@globex.example" },
  "numeric_labels": { "order": 4029 },
  "http": { "request": { "id": "de1d06697c23844cf508e3981f83e2e8", "method": "POST" } },
  "url": { "path": "/orders" },
  "laravel": { "route": "/orders" },
  "service": { "name": "Shop", "environment": "production", "version": "3.1.0" },
  "host": { "name": "web-1" },
  "process": { "pid": 4711 },
  "data_stream": { "type": "logs", "dataset": "laravel", "namespace": "production" },
  "event": { "dataset": "laravel" },
  "ecs": { "version": "8.11.0" }
}
```

What a document holds:

| Field | What it is |
| --- | --- |
| `message`, `log.level`, `log.logger` | The line, its level (`trace`, `debug`, `info`, `warn` or `error`) and the module that wrote it |
| `log.origin.file` | Where in your code the line was written |
| `labels`, `numeric_labels` | The line's own fields: words and yes-or-no values under `labels`, numbers under `numeric_labels`. A dot or a space in a field's name becomes `_` |
| `http.request.id`, `http.request.method`, `url.path`, `laravel.route` | The request the line was written in |
| `http.response.status_code`, `event.duration` | On Laravel's own line for a request it has answered: the status, and how long it took in nanoseconds |
| `laravel.job` | The job the line was written in: its `name`, `id`, `queue`, `connection` and `attempt` |
| `laravel.command`, `laravel.task` | The console command and the scheduled task |
| `error.message`, `error.type`, `error.stack_trace` | On the line Laravel logs for an error: what it says, its type, and its causes, one to a line |
| `trace.id`, `span.id`, `transaction.id` | The trace the line belongs to, when a tracer [says which](#traces) |
| `service.*`, `host.name`, `process.pid` | Your application's name (`APP_NAME`), environment and version, and the process that wrote the line |

**Where the lines go.** The default name, `logs-laravel-production` in production, follows Elastic's naming scheme for data streams of logs, `logs-<dataset>-<namespace>`. Elasticsearch makes such a data stream by itself when the first line arrives, with the mappings of the common schema and its own policy for how long logs are kept. Name your own with `ELASTICSEARCH_LOGS_INDEX`. A name that doesn't follow the scheme is an index like any other: Elasticsearch creates it with mappings it works out from the lines, and you would do better to create it first with mappings of your own.

**What it costs.** Nothing your application does waits for Elasticsearch. A line is put in a queue in memory, and what is in the queue is sent every two seconds, 500 lines to a request. A process that ends sends what is left, and gives Elasticsearch three seconds to take it: a server and a queue worker when they stop, a console command when it is done.

**When the cluster is slow or away.** The queue fills up to 10,000 lines, and the lines after that are left out and counted. A cluster that didn't take the lines is left alone for two seconds, then four, and so on up to a minute, and your other log channels are told once a minute what is going on: why the lines couldn't be sent, how many wait, how many were left out, and how many Elasticsearch refused and why. A request that isn't answered in ten seconds is given up and its lines are sent again, so a line can be written twice when Elasticsearch had taken it after all. A server that is stopped while such a request is under way waits for it first.

**What stays out.** The lines Laravel itself logs with what a mail or a text message says, which its `log` mailer and its `log` sender for text messages write, are not sent. A line of your own is sent whatever its fields are called. The `debug` and `trace` lines of the libraries a request to Elasticsearch travels through, such as `hyper`, `h2` and `rustls`, are not sent either: each request that carried them would log more of them.

A level that can't be read, and a connection for the log that doesn't exist, stop the application when it starts, by the name of the variable.

On a cluster with security, the connection's API key or user needs two privileges on `logs-laravel-*`: `create_doc` to write the lines, and `auto_configure` to let the first of them create the data stream.

### Traces

Elastic's APM ties a log line to a trace by the line's `trace.id`. A tracer that knows the trace of a span says so with a `TraceContext` in the span's extensions, and every line logged in that span, or in a span inside it, carries the ids:

```rust
use laravel_elasticsearch::TraceContext;
use tracing::span::{Attributes, Id};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

struct Tracer;

impl<S: tracing::Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Tracer {
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        if attributes.metadata().name() == "request" {
            let span = context.span(id).expect("the span was just made");

            span.extensions_mut().insert(
                TraceContext::new("0af7651916cd43dd8448eb211c80319c").span("b7ad6b7169203331"),
            );
        }
    }
}
```

## Console commands

| Command | What it does |
| --- | --- |
| `elasticsearch:info` | Shows the cluster the connection reaches: its name, its version, its health. Fails when the cluster doesn't answer or is red |
| `elasticsearch:indices` | Lists the indices with their health, documents and size |
| `elasticsearch:index-exists <index>` | Says whether an index exists, and fails when it doesn't |
| `elasticsearch:index-create <index> [--body=FILE]` | Creates an index, with the settings, mappings and aliases of a JSON file if you give one |
| `elasticsearch:index-delete <index> [--force]` | Deletes an index, after asking. `--force` doesn't ask. Where nobody can answer, such as in a deploy script, it deletes nothing and fails unless you pass `--force` |
| `elasticsearch:index-mapping <index> <file>` | Creates an index with the mapping of a JSON file, or adds the file's fields to the mapping of the index that is there |
| `elasticsearch:alias-create <index> <alias>` | Gives an index an alias |
| `elasticsearch:alias-remove-index <index> <alias>` | Takes an alias away from an index |
| `elasticsearch:alias-switch-index <new-index> <old-index> <alias>` | Moves an alias from one index to another in a single step |

Every command takes `--connection=NAME` to work on another connection than the default one. A mapping file holds what Elasticsearch's mapping call takes:

```json
{
  "properties": {
    "title": { "type": "text" },
    "author": { "type": "keyword" }
  }
}
```

## Testing

The crate talks to Elasticsearch with Laravel's HTTP client, so the client's fake answers in your tests, and records what your code asked:

```rust,ignore
use laravel::http::client;
use laravel::testing::prelude::*;
use laravel_elasticsearch::Elasticsearch;
use serde_json::json;

#[laravel::test]
async fn the_search_asks_for_the_author_s_posts(_app: Application) {
    let http = client::fake().with(
        "*/posts/_search",
        json!({ "hits": { "total": { "value": 1, "relation": "eq" }, "hits": [
            { "_index": "posts", "_id": "1", "_score": 1.0, "_source": { "title": "Hello", "author": "ada" } },
        ] } }),
    );

    let found = Elasticsearch::index("posts")
        .search(json!({ "query": { "term": { "author": "ada" } } }))
        .await
        .unwrap();

    assert_eq!(found.hits[0].id, "1");
    http.assert_sent(|request| request.data()["query"]["term"]["author"] == "ada");
}
```

A pattern matches anywhere in the address and `*` matches any text, so `"*/posts/_search"` answers that search on whichever host your tests are set to, and `"*/_bulk*"` every bulk request. A request no pattern matches is answered with an empty 200, which no call of this crate can read: add `.prevent_stray_requests()` to the fake to have such a request fail by its address. An error is a response with its status: `client::response().status(404).json(json!({ "error": { "type": "index_not_found_exception", "reason": "no such index [posts]" }, "status": 404 }))`.

## Coming from the PHP package

This crate does for Laravel Rust what [mailerlite/laravel-elasticsearch](https://github.com/mailerlite/laravel-elasticsearch), and [cviebrock/laravel-elasticsearch](https://github.com/cviebrock/laravel-elasticsearch) before it, do for Laravel: connections from the configuration, a facade, and console commands for indices and aliases.

| In PHP | Here |
| --- | --- |
| `Elasticsearch::index(['index' => 'posts', 'id' => '1', 'body' => $post])` | `Elasticsearch::index("posts").put("1", &post)` |
| `Elasticsearch::get([...])`, `update`, `delete` | `get`, `update`, `remove` on the index |
| `Elasticsearch::search(['index' => 'posts', 'body' => $query])` | `Elasticsearch::index("posts").search(query)` |
| `Elasticsearch::bulk($params)` | `Elasticsearch::bulk()` and `Elasticsearch::index("posts").bulk()` |
| `Elasticsearch::connection('name')->...` | `Elasticsearch::connection("name")?...` |
| `Elasticsearch::indices()->stats(...)`, `cluster()`, `nodes()`, `snapshots()` | `Elasticsearch::get("/posts/_stats")` and [the other paths](#every-other-api) |
| `$response->asArray()`, `asObject()`, `asString()`, `asBool()` | `value()`, `json::<T>()`, `text()`, `successful()` |
| `laravel-elasticsearch:utils:index-create` and the other six commands | `elasticsearch:index-create` and [the others](#console-commands). `index-create-or-update-mapping` is `elasticsearch:index-mapping` |
| `sslVerification` | `ELASTICSEARCH_SSL_VERIFICATION` |
| `retries` | `ELASTICSEARCH_RETRIES` |
| `logging`, `logObject`, `logPath`, `logLevel` | Nothing to set: Laravel's HTTP client logs every request at `debug` |

A mapping file written for the PHP package, with its mapping under `body`, is read as it is.

Not carried over: signing requests for Amazon's Elasticsearch and OpenSearch Service (`AWS_ELASTICSEARCH_ENABLED` and the `aws_*` settings), and a Scout engine, which is another package in PHP as well.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run inside a booted Laravel Rust application, with Elasticsearch faked by the HTTP client's fake:

```shell
cargo test -p laravel-elasticsearch
cargo clippy -p laravel-elasticsearch --all-targets -- -D warnings
```

`tests/cluster.rs` and most of `tests/logs.rs` run against a real cluster when `LARAVEL_ELASTICSEARCH_URL` names one, and pass without doing anything otherwise. They create, search and delete indices of their own, send bulk requests of thousands of actions, go on to the next node when one is away, and write the application's log as documents, with a line for every part of the schema the crate fills. When that cluster wants to know who is asking, `LARAVEL_ELASTICSEARCH_USER`, `LARAVEL_ELASTICSEARCH_PASSWORD` and `LARAVEL_ELASTICSEARCH_CA` say so. With `LARAVEL_ELASTICSEARCH_SECURE_URL`, `LARAVEL_ELASTICSEARCH_SECURE_USER`, `LARAVEL_ELASTICSEARCH_SECURE_PASSWORD` and `LARAVEL_ELASTICSEARCH_SECURE_CA` the tests of signing in run as well: with a password, with an API key the cluster makes for them, and with the cluster's own certificate authority.

```shell
LARAVEL_ELASTICSEARCH_URL=http://127.0.0.1:9200 cargo test -p laravel-elasticsearch
```

These tests were run with Elasticsearch 9.6.0 without security as the cluster, and again with Elasticsearch 8.19.26 with TLS, passwords and API keys.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
