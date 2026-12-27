# DynamoDB models for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-dynamodb.svg)](https://crates.io/crates/laravel-dynamodb)
[![Documentation](https://docs.rs/laravel-dynamodb/badge.svg)](https://docs.rs/laravel-dynamodb)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Store the models of a [Laravel Rust](https://laravel.com/rust) application in [Amazon DynamoDB](https://aws.amazon.com/dynamodb/). A model is a serde struct with its table's name and key. You find it by its key, save it, update some of its attributes, and query its table with `where` conditions. The query reads with `GetItem`, `Query` or `Scan`, whichever the conditions allow, on the table or on one of its indexes:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
# async fn example() -> Result<(), laravel_dynamodb::Error> {
// Query on the `status_index` index, whose sort key is the total.
let large = Order::query()
    .where_eq("status", "paid")
    .where_gt("total", 100)
    .get()
    .await?;

let mut order = Order::find(("c-1042", "o-7")).await?.expect("the order exists");
order.update().set("status", "shipped").await?;
# Ok(()) }
```

This is a community crate. It isn't affiliated with, or endorsed by, Amazon Web Services or Laravel.

It is the Laravel Rust counterpart of [baopham/laravel-dynamodb](https://github.com/baopham/laravel-dynamodb) for PHP, and reads the same `DYNAMODB_*` variables. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what is different.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Connections](#connections)
    - [Credentials](#credentials)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Defining models](#defining-models)
    - [Finding models](#finding-models)
    - [Creating and saving](#creating-and-saving)
    - [Updating attributes](#updating-attributes)
    - [Atomic counters and sets](#atomic-counters-and-sets)
    - [Deleting](#deleting)
    - [Conditional writes](#conditional-writes)
    - [Querying](#querying)
    - [Query, Scan and indexes](#query-scan-and-indexes)
    - [Limits and pages](#limits-and-pages)
    - [Scopes](#scopes)
    - [Changing the request](#changing-the-request)
    - [Batches](#batches)
    - [Raw requests](#raw-requests)
    - [Tables](#tables)
    - [Errors](#errors)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-dynamodb@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- A DynamoDB to talk to: DynamoDB in an AWS account, or a local one such as [DynamoDB Local](https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/DynamoDBLocal.html) or [dynalite](https://github.com/architect/dynalite) for development

## Installation

Add the crate to your application, with serde to describe your models, and serde_json, which the examples of [raw requests](#raw-requests) use:

```shell
cargo add laravel-dynamodb
cargo add serde --features derive
cargo add serde_json
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_dynamodb::DynamoDbServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(DynamoDbServiceProvider);
        })
}
```

The provider reads the `DYNAMODB_*` variables, and then:

- makes the application's connections, which models find by themselves
- binds [`DynamoDb`], so a handler can ask for `Inject<DynamoDb>`
- adds the `dynamodb:migrate` and `dynamodb:tables` commands

Requests go through the framework's HTTP client, signed with AWS Signature Version 4, so they show up in its logging and tracing. Like the client, models work inside the application: in a handler, a job, a command, a scheduled task or a test that takes `app`.

## Configuration

### Connections

There are the PHP package's four connections, and `DYNAMODB_CONNECTION` picks the one models use:

| Connection | Region | Endpoint | Credentials |
| --- | --- | --- | --- |
| `aws` (the default) | `DYNAMODB_REGION` | AWS's endpoint for the region | `DYNAMODB_KEY` and `DYNAMODB_SECRET`, or AWS's chain when they aren't set |
| `aws_iam_role` | `DYNAMODB_REGION` | AWS's endpoint for the region | AWS's chain: a profile, the pod's or task's role, the instance's role |
| `local` | `stub` | `DYNAMODB_LOCAL_ENDPOINT` | `dynamodblocal` and `secret`, which a local DynamoDB accepts |
| `test` | `test` | `DYNAMODB_LOCAL_ENDPOINT` | the same |

For AWS, set the region and a key:

```ini
DYNAMODB_CONNECTION=aws
DYNAMODB_KEY=AKIAIOSFODNN7EXAMPLE
DYNAMODB_SECRET=wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY
DYNAMODB_REGION=eu-west-1
```

On your machine, start a local DynamoDB and point the `local` connection at it:

```ini
DYNAMODB_CONNECTION=local
DYNAMODB_LOCAL_ENDPOINT=http://localhost:8000
```

`npx dynalite --port 8000` starts one with Node.js, and `docker run -p 8000:8000 amazon/dynamodb-local` starts Amazon's own.

### Credentials

Without `DYNAMODB_KEY` and `DYNAMODB_SECRET`, the `aws` connection reads the variables Laravel Rust reads for S3 and SQS: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and `AWS_SESSION_TOKEN`. When those aren't set either, it looks where AWS's own SDKs look, in this order:

1. the profile `AWS_PROFILE` (or `default`) in the shared credentials file, `~/.aws/credentials` or `AWS_SHARED_CREDENTIALS_FILE`
2. a web identity token, as EKS gives a service account: `AWS_WEB_IDENTITY_TOKEN_FILE` and `AWS_ROLE_ARN`, exchanged with STS
3. the container's credentials endpoint, as ECS gives a task and EKS Pod Identity a pod: `AWS_CONTAINER_CREDENTIALS_RELATIVE_URI` or `AWS_CONTAINER_CREDENTIALS_FULL_URI`, with `AWS_CONTAINER_AUTHORIZATION_TOKEN` or its `_FILE`
4. the EC2 instance metadata service, with a session token (IMDSv2), unless `AWS_EC2_METADATA_DISABLED=true`

The `aws_iam_role` connection always looks there. Temporary credentials are kept until five minutes before they expire. A profile that uses SSO or a `credential_process` isn't read: give such credentials with [your own provider](#changing-the-configuration-in-code).

### All variables

| Variable | Default | What it sets |
| --- | --- | --- |
| `DYNAMODB_CONNECTION` | `aws` | The connection models use unless they name another |
| `DYNAMODB_KEY` | `AWS_ACCESS_KEY_ID` | The access key of the `aws` connection |
| `DYNAMODB_SECRET` | `AWS_SECRET_ACCESS_KEY` | Its secret |
| `AWS_SESSION_TOKEN` | none | The session token of temporary credentials |
| `DYNAMODB_REGION` | `AWS_DEFAULT_REGION`, then `AWS_REGION`, then `us-east-1` | The region of `aws` and `aws_iam_role` |
| `DYNAMODB_ENDPOINT` | `AWS_ENDPOINT_URL_DYNAMODB` | Where `aws` and `aws_iam_role` send requests instead of AWS's endpoint |
| `DYNAMODB_LOCAL_ENDPOINT` | `http://localhost:8000` | Where `local` and `test` send requests |
| `DYNAMODB_DEBUG` | `false` | Log every request of `aws` and `aws_iam_role` at `info`, as `local` and `test` always do |
| `DYNAMODB_TABLE_PREFIX` | none | Put before every table name, such as `staging_` |
| `DYNAMODB_TIMEOUT` | `10` | Seconds one request may take |
| `DYNAMODB_TRIES` | `3` | How many times a request is tried when DynamoDB is too busy, fails on its side, or can't be reached |

Every request is logged at `debug` on the `laravel_dynamodb` target, with its operation, table and duration.

### Changing the configuration in code

`DynamoDbConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can change it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment. It is also where you register the tables `dynamodb:migrate` creates:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
# #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)] pub struct Customer { pub id: String }
# impl laravel_dynamodb::Model for Customer { const TABLE: &'static str = "customers"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("id", laravel_dynamodb::KeyType::String); }
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_dynamodb::{ConnectionConfig, CredentialSource, Credentials, DynamoDbConfig, DynamoDbServiceProvider};
# async fn vault_credentials() -> Result<(String, String), String> { Ok((String::new(), String::new())) }

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(DynamoDbServiceProvider);
        })
        .with_config(|config, _| {
            let dynamodb = config.section_mut::<DynamoDbConfig>();

            dynamodb.table::<Order>().table::<Customer>();

            // A connection of your own, to another account's tables.
            dynamodb.connections.insert(
                "reporting".to_owned(),
                ConnectionConfig::new("us-west-2").with_credentials(CredentialSource::custom(|| async {
                    let (key, secret) = vault_credentials().await?;
                    Ok(Credentials::new(key, secret))
                })),
            );
        })
}
```

`Customer` is another model of yours, and `vault_credentials` your own way of fetching a key and a secret. `CredentialSource::custom` takes a closure whose future gives `Result<Credentials, String>`, the error saying why there are no credentials. Credentials that say when they expire are kept until shortly before then; others are asked for once.

## Usage

### Defining models

A model is a struct that serde can write and read, and the [`Model`] trait says where it is stored:

```rust
use std::collections::BTreeMap;

use laravel::time::Timestamp;
use laravel_dynamodb::{Index, KeySchema, KeyType, Model};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Order {
    pub customer_id: String,
    pub order_id: String,
    pub status: String,
    pub total: u32,
    pub note: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub shipping: BTreeMap<String, String>,
    #[serde(default)]
    pub version: u32,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl Model for Order {
    const TABLE: &'static str = "orders";
    const KEY: KeySchema =
        KeySchema::hash("customer_id", KeyType::String).range("order_id", KeyType::String);
    const INDEXES: &'static [Index] = &[
        Index::global(
            "status_index",
            KeySchema::hash("status", KeyType::String).range("total", KeyType::Number),
        ),
        Index::local(
            "customer_total_index",
            KeySchema::hash("customer_id", KeyType::String).range("total", KeyType::Number),
        ),
    ];
    const TIMESTAMPS: bool = true;
}
```

| Constant | Default | What it says |
| --- | --- | --- |
| `TABLE` | required | The table's name, before the table prefix |
| `KEY` | required | The partition key, and the sort key of a composite key, with their types |
| `INDEXES` | none | The global and local secondary indexes, which queries use when their conditions fit. `.keys_only()` and `.include(&[..])` say what an index holds |
| `CONNECTION` | `None` | The connection, when it isn't the default one |
| `TIMESTAMPS` | `false` | Whether writes set `created_at` and `updated_at` |
| `CREATED_AT`, `UPDATED_AT` | `created_at`, `updated_at` | The names of those attributes |
| `BILLING` | `Billing::PayPerRequest` | How [`Schema`] bills a table it creates |

A model's methods, such as `find` and `save`, are those of the `Model` trait: write `use laravel_dynamodb::Model;` in each file that calls them. The examples below use this `Order`.

Fields become attributes through serde: strings are `S`, numbers `N`, booleans `BOOL`, lists `L` and structs and maps `M`. A `None` field is left out of the item when it is saved, so a sparse index never sees a `NULL` key. `#[serde(with = "serde_bytes")]` stores bytes as binary, and the [`serde_dynamo`] helpers this crate re-exports store sets, as the `tags` of this `Article`:

```rust
use laravel_dynamodb::{Index, KeySchema, KeyType, Model};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Article {
    pub id: String,
    pub title: String,
    pub author_name: String,
    #[serde(default)]
    pub views: u32,
    #[serde(with = "laravel_dynamodb::serde_dynamo::string_set", default)]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

impl Model for Article {
    const TABLE: &'static str = "articles";
    const KEY: KeySchema = KeySchema::hash("id", KeyType::String);
    const INDEXES: &'static [Index] = &[Index::global(
        "author_index",
        KeySchema::hash("author_name", KeyType::String),
    )];
}
```

Timestamps are written in UTC to the microsecond, as `2026-12-07T09:30:00.123456Z`, so they sort as text, and read into a `Timestamp` or a `String`. DynamoDB has no auto-increment: give each item its key, such as a UUID.

### Finding models

`find` reads one item with `GetItem`, with strong consistency, as the PHP package does. A composite key is a pair:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
# async fn example() -> Result<(), laravel_dynamodb::Error> {
let order: Option<Order> = Order::find(("c-1042", "o-7")).await?;

// A missing item is `Error::NotFound`, which answers 404 from a handler.
let order: Order = Order::find_or_fail(("c-1042", "o-7")).await?;

// Up to 100 keys a request with BatchGetItem, returned in the order of the keys.
let orders: Vec<Order> = Order::find_many([("c-1042", "o-7"), ("c-1042", "o-8")]).await?;

// Some attributes only, into a type of your own, or more cheaply.
#[derive(serde::Deserialize)]
struct Status {
    status: String,
}
let status: Option<Status> = Order::find(("c-1042", "o-7")).select_as(["status"]).await?;
let order = Order::find(("c-1042", "o-7")).eventually_consistent().await?;
# Ok(()) }
```

A key is one value for a simple key, a pair for a composite key, or an [`Item`] holding the key attributes. Strings and integers are key values.

### Creating and saving

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
# async fn example() -> Result<(), laravel_dynamodb::Error> {
let order = Order {
    customer_id: "c-1042".into(),
    order_id: "o-9".into(),
    status: "open".into(),
    total: 120,
    ..Default::default()
};

// Refuses to replace an item with the same key, with `Error::ConditionFailed`.
let mut order = Order::create(order).await?;

// Writes the whole item, replacing what is there, as the PHP package's `save` does.
order.total = 150;
order.save().await?;

// Up to 25 items a request with BatchWriteItem.
let mut more = vec![order.clone(), order.clone()];
more[1].order_id = "o-10".into();
Order::save_many(&mut more).await?;
# Ok(()) }
```

`create(..).or_replace()` replaces an item with the same key, as the PHP package's `create` does. With `TIMESTAMPS`, `create` sets `created_at` and `updated_at` unless the model has them, and `save` sets `updated_at`, and `created_at` when the model has none, on the model too.

### Updating attributes

`update` changes some attributes with `UpdateItem` and reads the item back into the model. It changes only an item that exists:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
# async fn example(mut order: Order) -> Result<(), laravel_dynamodb::Error> {
order
    .update()
    .set("status", "paid")
    .set("shipping.city", "Lisbon")
    .set_if_missing("paid_at", "2026-12-07")
    .append("history", ["paid"])
    .remove("coupon")
    .await?;

// Without reading the item first; the new item comes back.
let order = Order::update_by_key(("c-1042", "o-7"))
    .set("status", "shipped")
    .await?;

// `upsert` creates the item when it doesn't exist.
Order::update_by_key(("c-1042", "o-11"))
    .set("status", "draft")
    .set("total", 0)
    .upsert()
    .await?;
# Ok(()) }
```

| Method | What it does |
| --- | --- |
| `set(path, value)` | Set an attribute, or a key of a map, or an element of a list |
| `set_if_missing(path, value)` | Set it only when the item doesn't have it |
| `remove(path)` | Remove it |
| `append(path, values)`, `prepend(path, values)` | Add elements to a list, which starts empty when missing |
| `increment(path, n)`, `decrement(path, n)` | Change a number atomically, from 0 when missing |
| `add(path, value)`, `delete_from_set(path, set)` | DynamoDB's `ADD` and `DELETE`, for numbers and sets |
| `when(condition)` | Change the item only when the condition holds |
| `upsert()` | Create the item when it doesn't exist |
| `without_touching()` | Leave `updated_at` as it is |

Paths are written as in the PHP package: `shipping.city`, `tags[0]`. A path into a map or a list needs the map or the list to exist, which is why every `Order` has a `shipping` map, even an empty one. `remove_attributes` removes several, as `removeAttribute` does, and `refresh` reads the model again:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
# async fn example(mut order: Order) -> Result<(), laravel_dynamodb::Error> {
order.remove_attributes(["note", "shipping.instructions", "tags[0]"]).await?;
order.refresh().await?;
# Ok(()) }
```

### Atomic counters and sets

`increment` and `decrement` change a number in one request, so concurrent requests lose nothing. `PageView` is a model with a `path` key and a `views` number:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)] pub struct PageView { pub path: String, #[serde(default)] pub views: i64 }
# impl laravel_dynamodb::Model for PageView { const TABLE: &'static str = "page_views"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("path", laravel_dynamodb::KeyType::String); }
use laravel_dynamodb::serde_dynamo::string_set::StringSet;

# async fn example(mut page: PageView) -> Result<(), laravel_dynamodb::Error> {
page.increment("views", 1).await?;
assert!(page.views > 0);

// A counter that may not exist yet.
PageView::update_by_key("/pricing").increment("views", 1).upsert().await?;

// Sets: add and remove elements.
PageView::update_by_key("/pricing")
    .add("referrers", StringSet(vec!["news.ycombinator.com"]))
    .await?;
PageView::update_by_key("/pricing")
    .delete_from_set("referrers", StringSet(vec!["news.ycombinator.com"]))
    .await?;
# Ok(()) }
```

### Deleting

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
# async fn example(order: Order) -> Result<(), laravel_dynamodb::Error> {
order.delete().await?;
Order::destroy(("c-1042", "o-8")).await?;
Order::destroy_many([("c-1042", "o-9"), ("c-1042", "o-10")]).await?;
# Ok(()) }
```

Deleting an item that doesn't exist does nothing, unless `.if_exists()` asks for `Error::ConditionFailed`.

### Conditional writes

Every write takes a condition with `when`, and does nothing when it doesn't hold. Optimistic locking, for example, writes only over the version that was read:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
use laravel_dynamodb::{Error, attr};

# async fn example(mut order: Order) -> Result<(), Error> {
let read = order.version;
order.version += 1;
match order.save().when(attr("version").eq(read)).await {
    Ok(()) => {}
    Err(error) if error.is_condition_failed() => {
        // Someone else saved it first: read it again and retry, or tell the user.
    }
    Err(error) => return Err(error),
}

// Deletes the order only while it is a draft. Otherwise this fails with
// `Error::ConditionFailed`, and nothing is deleted.
order.delete().when(attr("status").eq("draft")).await?;

// Pays an open order under 1000, and fails otherwise.
Order::update_by_key(("c-1042", "o-7"))
    .when(attr("status").eq("open") & attr("total").lt(1000))
    .set("status", "paid")
    .await?;
# Ok(()) }
```

`save().if_exists()` and `save().unless_exists()` write only over an existing item, or only a new one. A failed condition is `Error::ConditionFailed`, which answers `409` from a handler.

### Querying

`query()` starts a query, and `where_*` methods add conditions, as the PHP package's `where` does:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
# async fn example() -> Result<(), laravel_dynamodb::Error> {
let orders = Order::query()
    .where_eq("customer_id", "c-1042")
    .where_begins_with("order_id", "2026-")
    .where_between("total", 100, 500)
    .where_in("status", ["paid", "shipped"])
    .where_not_exists("cancelled_at")
    .get()
    .await?;

// `or_where_*` joins with or, and a group keeps its conditions together.
let orders = Order::query()
    .where_eq("customer_id", "c-1042")
    .where_group(|query| query.where_eq("status", "open").or_where_gt("total", 1000))
    .get()
    .await?;

// Nested attributes.
let lisbon = Order::query().where_eq("shipping.city", "Lisbon").where_eq("lines[0].sku", "A-1").get().await?;
# Ok(()) }
```

| Method | Condition |
| --- | --- |
| `where_eq`, `where_ne` | `=`, `<>` (an item without the attribute matches `<>`) |
| `where_gt`, `where_ge`, `where_lt`, `where_le` | `>`, `>=`, `<`, `<=` |
| `where_between(path, low, high)` | `BETWEEN`, both ends included |
| `where_begins_with(path, prefix)` | `begins_with` |
| `where_contains`, `where_not_contains` | `contains`: a substring, or an element of a set or list |
| `where_in(path, values)` | `IN`, up to 100 values |
| `where_exists`, `where_not_exists` | `attribute_exists`, `attribute_not_exists` |
| `where_group(..)` | Its conditions in parentheses |

Each has an `or_` twin. For more, write conditions with [`attr`] and combine them with `&`, `|` and `!`, as the framework's query builder does:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
use laravel_dynamodb::{AttributeType, Condition, attr};

# async fn example() -> Result<(), laravel_dynamodb::Error> {
let orders = Order::query()
    .filter(attr("status").eq("paid") & (attr("total").gt(100) | attr("tags").contains("vip")))
    .filter(!attr("lines").size().lt(3))
    .filter(attr("discount").is_type(AttributeType::Number))
    .filter(
        Condition::raw("#r_stock > #r_reserved")
            .with_name("#r_stock", "stock")
            .with_name("#r_reserved", "reserved"),
    )
    .get()
    .await?;
# Ok(()) }
```

Names and values always go through placeholders, so reserved words such as `status` or `name` need no care. `first()` returns the first match, `first_or_fail()` answers `404` without one, `count()` counts with `Select: COUNT`, and `get_as::<T>()` reads items into another type. `Order::all()` scans the whole table.

### Query, Scan and indexes

A query reads with:

- `GetItem`, when its conditions are the table's whole key compared with `=`, and nothing else
- `Query`, when a partition key is compared with `=`: the table's, or that of one of the model's `INDEXES`. The sort key's condition, if it has one that DynamoDB takes as a key condition (`=`, `<`, `<=`, `>`, `>=`, `between`, `begins_with`), goes with it, and the other conditions become the filter
- `Scan` otherwise, and whenever an `or` joins conditions at the top of the query

When several keys fit, a key whose sort key is constrained wins over one whose sort key isn't, then the table's key, then the indexes in the order you declare them. A key can't be used when one of its attributes would also be in the filter, because DynamoDB refuses key attributes in a query's filter. `with_index` picks an index yourself.

`to_dynamodb_query()` shows the request a query sends, as the PHP package's `toDynamoDbQuery` does, and `operation()` only the operation:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
use laravel_dynamodb::Operation;

# fn example() -> Result<(), laravel_dynamodb::Error> {
let raw = Order::query()
    .where_eq("status", "paid")
    .where_gt("total", 100)
    .where_contains("note", "gift")
    .to_dynamodb_query()?;

assert_eq!(raw.op, Operation::Query);
assert_eq!(raw.query["IndexName"], "status_index");
assert_eq!(raw.query["KeyConditionExpression"], "#status = :v1 AND #total > :v2");
assert_eq!(raw.query["FilterExpression"], "contains(#note, :v3)");

assert_eq!(Order::query().where_gt("total", 100).operation(), Operation::Scan);
# Ok(()) }
```

### Limits and pages

`limit(n)` returns at most `n` items. Unlike DynamoDB's own `Limit`, which counts the items it reads before the filter, it counts the items that match, and reads on until it has them. A page carries the key the next page starts after, DynamoDB's `LastEvaluatedKey`:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
# async fn example() -> Result<(), laravel_dynamodb::Error> {
let recent = Order::query().where_eq("customer_id", "c-1042").descending().limit(10).get().await?;

let first = Order::query().where_eq("customer_id", "c-1042").page(25).await?;
if first.has_more() {
    let second = Order::query()
        .where_eq("customer_id", "c-1042")
        .after_key(first.last_key().cloned())
        .page(25)
        .await?;

    // Or after the last model of the previous page, as `after($model)` does.
    if let Some(last) = second.items().last() {
        let third = Order::query().where_eq("customer_id", "c-1042").after(last).limit(25).get().await?;
    }
}
# Ok(()) }
```

`last_key()` is `None` on the last page, and `after_key(None)` starts again from the beginning, so ask `has_more()` before you ask for the next page.

For an API, a page serializes as `{"data": [..], "next_cursor": ".."}`, and `after_cursor` reads the cursor back from the next request:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
use laravel::prelude::*;
use laravel_dynamodb::{Model, Page};

#[laravel::query]
pub struct Listing {
    cursor: Option<String>,
}

pub async fn index(
    Params(customer): Params<String>,
    Query(listing): Query<Listing>,
) -> laravel::Result<Json<Page<Order>>> {
    let page = Order::query()
        .where_eq("customer_id", customer)
        .after_cursor(listing.cursor.as_deref())
        .page(20)
        .await?;

    Ok(Json(page))
}
```

`chunk(n)` streams every match `n` at a time, as `chunk` does, reading each chunk when the stream gets to it:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
use laravel::stream::TryStreamExt;

# async fn example() -> Result<(), laravel_dynamodb::Error> {
let mut chunks = Order::query().where_eq("status", "open").chunk(100);
while let Some(orders) = chunks.try_next().await? {
    // ...
}
# Ok(()) }
```

There is no `offset`: DynamoDB can only start after a key.

### Scopes

A model's `global_scope` is added to every query of it, as the PHP package's global scopes are. A scope of your own is a function that takes a query and returns it. `laravel::prelude` has a `Query` too, the handlers' query string, so in a file that uses both, write this crate's in full, `laravel_dynamodb::Query`:

```rust,no_run
use laravel_dynamodb::{KeySchema, KeyType, Model, Query};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Post {
    pub id: String,
    pub votes: u32,
    pub archived: bool,
}

impl Model for Post {
    const TABLE: &'static str = "posts";
    const KEY: KeySchema = KeySchema::hash("id", KeyType::String);

    fn global_scope(query: Query<Self>) -> Query<Self> {
        query.where_eq("archived", false)
    }
}

impl Post {
    pub fn popular(query: Query<Post>) -> Query<Post> {
        query.where_gt("votes", 100)
    }
}

# async fn example() -> Result<(), laravel_dynamodb::Error> {
let popular = Post::query().scope(Post::popular).get().await?;
let everything = Post::query().without_global_scope().get().await?;
# Ok(()) }
```

### Changing the request

`decorate` changes a request just before it is sent, as the PHP package's `decorate` does. It gets the operation and the body, in DynamoDB's JSON:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
use laravel_dynamodb::{Operation, RawDynamoDbQuery};

# async fn example(order: Order) -> Result<(), laravel_dynamodb::Error> {
let newest_first = Order::query()
    .where_eq("customer_id", "c-1042")
    .decorate(|raw: &mut RawDynamoDbQuery| raw.query["ScanIndexForward"] = false.into())
    .get()
    .await?;

// A parallel scan's segment.
let segment = Order::query()
    .decorate(|raw| {
        if raw.op == Operation::Scan {
            raw.query["Segment"] = 0.into();
            raw.query["TotalSegments"] = 4.into();
        }
    })
    .get()
    .await?;

// Writes take decorators too.
Order::create(order)
    .decorate(|raw| raw.query["ReturnConsumedCapacity"] = "TOTAL".into())
    .await?;
# Ok(()) }
```

### Batches

`find_many`, `save_many` and `destroy_many` read and write many items of one model, 100 keys or 25 items a request, sending again what DynamoDB leaves unprocessed. `batch_write` mixes models and tables. Here it saves an order and deletes a cart, `Cart` being a model of yours whose key is a string:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
# #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)] pub struct Cart { pub id: String }
# impl laravel_dynamodb::Model for Cart { const TABLE: &'static str = "carts"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("id", laravel_dynamodb::KeyType::String); }
# async fn example(order: Order) -> Result<(), laravel_dynamodb::Error> {
laravel_dynamodb::batch_write()
    .put(&order)
    .delete::<Cart>("cart-7")
    .await?;
# Ok(()) }
```

The PHP package's `saveAsync` and `deleteAsync` are ordinary futures here: run several at once with `laravel::task::try_join!`.

### Raw requests

For what models don't cover, `table` starts a raw request as the PHP package's `DynamoDb::table` does. Its `set` methods take the fields of DynamoDB's API reference, and an operation method sends it. These requests use the table of the `Article` model above:

```rust,no_run
use laravel_dynamodb::marshal_item;
use serde_json::json;

# async fn example() -> Result<(), laravel_dynamodb::Error> {
laravel_dynamodb::table("articles")
    .set("Item", marshal_item(&json!({ "id": "ae025ed8", "title": "Hello", "author_name": "Bao" }))?)
    .put_item()
    .await?;

let found = laravel_dynamodb::table("articles")
    .set("IndexName", "author_index")
    .set("KeyConditionExpression", "#name = :name")
    .set("ProjectionExpression", "id, #name")
    .set_expression_attribute_name("#name", "author_name")
    .set_expression_attribute_value(":name", "Bao")
    .query()
    .await?;

laravel_dynamodb::table("articles")
    .set("Key", marshal_item(&json!({ "id": "ae025ed8" }))?)
    .set("UpdateExpression", "REMOVE #c, #t")
    .set_expression_attribute_name("#c", "comments")
    .set_expression_attribute_name("#t", "tags")
    .update_item()
    .await?;

// Any operation, on any connection.
let ttl = laravel_dynamodb::connection(Some("aws"))?
    .call("DescribeTimeToLive", json!({ "TableName": "articles" }))
    .await?;
# Ok(()) }
```

The answer is DynamoDB's JSON. `marshal_item`, `marshal_value`, `unmarshal_item` and `unmarshal_value` convert between your types and DynamoDB's attribute values, as the PHP package's helpers of the same names do. `table` puts the table prefix before the name; `set_table_name` doesn't.

### Tables

[`Schema`] creates and drops tables from what a model says about them, and waits until DynamoDB has finished:

```rust,no_run
# use laravel_dynamodb::Model as _;
# #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Order { pub customer_id: String, pub order_id: String, pub status: String, pub total: u32, pub note: Option<String>, #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub shipping: std::collections::BTreeMap<String, String>, #[serde(default)] pub version: u32, pub created_at: Option<laravel::time::Timestamp>, pub updated_at: Option<laravel::time::Timestamp> }
# impl laravel_dynamodb::Model for Order { const TABLE: &'static str = "orders"; const KEY: laravel_dynamodb::KeySchema = laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("order_id", laravel_dynamodb::KeyType::String); const INDEXES: &'static [laravel_dynamodb::Index] = &[laravel_dynamodb::Index::global("status_index", laravel_dynamodb::KeySchema::hash("status", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number)), laravel_dynamodb::Index::local("customer_total_index", laravel_dynamodb::KeySchema::hash("customer_id", laravel_dynamodb::KeyType::String).range("total", laravel_dynamodb::KeyType::Number))]; const TIMESTAMPS: bool = true; }
use laravel_dynamodb::Schema;

# async fn example() -> Result<(), laravel_dynamodb::Error> {
Schema::create_if_missing::<Order>().await?;
let exists = Schema::has::<Order>().await?;
let names = Schema::tables(None).await?;
Schema::drop_if_exists::<Order>().await?;
# Ok(()) }
```

Tables registered with `table::<Order>()` in [`with_config`](#changing-the-configuration-in-code) are created by the `dynamodb:migrate` command, which leaves existing tables alone. `--fresh` drops them first, and asks before it does in production unless `--force` is given. `dynamodb:tables` lists them and whether they exist:

```shell
laravel dynamodb:migrate
laravel dynamodb:tables
```

### Errors

Every fallible call returns [`Error`]. From a handler, `NotFound` answers `404`, `ConditionFailed` `409`, `InvalidCursor` `400`, and the rest `500`.

| Error | When |
| --- | --- |
| `NotFound` | `find_or_fail` or `first_or_fail` found nothing |
| `ConditionFailed` | A write's condition didn't hold, including `create` over an existing key and `update` of a missing item |
| `Service { code, message, .. }` | DynamoDB answered with an error, such as `ValidationException` or `ResourceNotFoundException` |
| `Unreachable` | DynamoDB couldn't be reached, after the retries |
| `Credentials` | No credentials were found, with where they were looked for |
| `InvalidCursor` | A cursor given to `after_cursor` that the application didn't make |
| `InvalidKey`, `InvalidRequest` | A key or a query that can't be sent |
| `Marshal`, `Unmarshal` | A value that can't be stored, or an item that doesn't fit its type |

`error.code()` gives DynamoDB's name for the error, and `is_condition_failed()`, `is_throttled()` and `is_missing_table()` answer the common questions.

## Testing your application

Your tests don't need a DynamoDB. `laravel_dynamodb::fake()` swaps every connection for tables kept in memory until it is dropped. Registered tables exist from the start, empty. The fake reads and applies key conditions, filters, conditions, updates and projections, pages queries and scans with `Limit` and `LastEvaluatedKey`, and refuses what DynamoDB refuses with DynamoDB's error names, such as a reserved word written without a placeholder or a placeholder that isn't used.

Take a handler that counts the views of the `Article` model above:

```rust,ignore
// src/http/handlers/articles.rs
use laravel::prelude::*;
use laravel_dynamodb::Model;

use crate::models::Article;

pub async fn view(Params(id): Params<String>) -> laravel::Result<Json<Article>> {
    let article = Article::update_by_key(id).increment("views", 1).await?;

    Ok(Json(article))
}
```

Its route is `route.post("/articles/{id}/view", articles::view)` in your API routes, and its table is registered with `table::<Article>()` in [`with_config`](#changing-the-configuration-in-code). This test checks it without a DynamoDB:

```rust,ignore
// tests/articles.rs
use app::models::Article;
use laravel::testing::prelude::*;
use laravel_dynamodb::{AttributeValue, Model};

#[laravel::test]
async fn viewing_an_article_counts_the_view(app: Application) {
    let dynamodb = laravel_dynamodb::fake();
    let article = Article {
        id: "a-1".to_owned(),
        title: "Hello".to_owned(),
        author_name: "Bao".to_owned(),
        views: 0,
        tags: Vec::new(),
    };
    Article::create(article).await.unwrap();

    app.post("/api/articles/a-1/view")
        .await
        .assert_ok()
        .assert_json_path("views", 1);
    app.post("/api/articles/a-2/view").await.assert_status(409);

    dynamodb
        .assert_exists::<Article>("a-1")
        .assert_missing::<Article>("a-2")
        .assert_sent(|request| request.operation == "UpdateItem")
        .assert_not_sent(|request| request.operation == "Scan");
    assert_eq!(dynamodb.item::<Article>("a-1").unwrap().views, 1);
    assert_eq!(
        dynamodb.raw_items::<Article>()[0]["title"],
        AttributeValue::S("Hello".to_owned())
    );
}
```

| Method | What it does |
| --- | --- |
| `items::<M>()`, `raw_items::<M>()` | Every item of the model's table, in key order, as models or as stored |
| `item::<M>(key)` | The item with this key |
| `assert_exists::<M>(key)`, `assert_missing::<M>(key)` | Whether the table holds an item with this key |
| `requests()` | Every request sent, with its connection, operation and body |
| `assert_sent(\|request\| ..)`, `assert_not_sent(..)`, `assert_sent_count(n)` | Assertions on those requests |
| `create_table::<M>()` | Create the table of a model that isn't registered |
| `fail_next(operation, code)` | Make the next request of an operation fail, such as with `ProvisionedThroughputExceededException` |

Each connection has tables of its own in the fake, and tables are active as soon as they are created. `UpdateTable`, transactions, PartiQL, streams and time to live aren't faked.

To test against a real DynamoDB instead, start a local one, point the `test` connection at it, and create the tables in the test with [`Schema`]. Give each test run a table prefix of its own, so tests that run at the same time don't share tables:

```ini
DYNAMODB_CONNECTION=test
DYNAMODB_LOCAL_ENDPOINT=http://localhost:8000
DYNAMODB_TABLE_PREFIX=test_
```

## Coming from the PHP package

| baopham/laravel-dynamodb | laravel-dynamodb |
| --- | --- |
| `BaoPham\DynamoDb\DynamoDbServiceProvider` | `DynamoDbServiceProvider` |
| `class Order extends DynamoDbModel` | `impl Model for Order` on a serde struct |
| `protected $table`, `$primaryKey`, `$compositeKey` | `const TABLE`, `const KEY: KeySchema` |
| `protected $dynamoDbIndexKeys` | `const INDEXES: &[Index]` |
| `protected $connection` | `const CONNECTION` |
| `$model->find($id)`, `find(['id' => .., 'id2' => ..])` | `Order::find(id)`, `Order::find((id, id2))` |
| `findMany`, `findOrFail`, `firstOrFail` | `find_many`, `find_or_fail`, `first_or_fail` |
| `$model->find($id, ['name'])` | `Order::find(id).select_as(["name"])` |
| `all()`, `first()`, `get()`, `count()` | The same, in snake case |
| `where('count', '>', 0)` | `where_gt("count", 0)`, or `filter(attr("count").gt(0))` |
| `orWhere`, `whereIn`, `where(function ($q) { .. })` | `or_where_*`, `where_in`, `where_group(\|q\| ..)` |
| `whereNull('name')`, `whereNotNull('name')` | `where_not_exists("name")`, `where_exists("name")` |
| `where('count', 'between', [0, 100])`, `'begins_with'`, `'contains'`, `'not_contains'` | `where_between`, `where_begins_with`, `where_contains`, `where_not_contains` |
| `withIndex('count_index')` | `with_index("count_index")` |
| `limit(2)`, `take(2)` | `limit(2)`, `take(2)` |
| `after($last)`, `afterKey($items->lastKey())` | `after(&last)`, `after_key(page.last_key().cloned())` |
| `chunk(10, function ($records) { .. })` | `chunk(10)`, a stream |
| `save()`, `update($attributes)`, `delete()` | `save()`, `update().set(..)`, `delete()` |
| `create($attributes)` | `Order::create(order).or_replace()` |
| `saveAsync()`, `updateAsync()`, `deleteAsync()` | The same futures, run at once with `task::try_join!` |
| `refresh()` | `refresh()` |
| `removeAttribute('a', 'b.c')` | `remove_attributes(["a", "b.c"])`, on a model or a query |
| `toDynamoDbQuery()` | `to_dynamodb_query()` |
| `decorate(function (RawDynamoDbQuery $raw) { .. })` | `decorate(\|raw\| ..)` |
| `addGlobalScope`, `scopeCountUnder` | `fn global_scope`, `.scope(f)` |
| `DynamoDb::table('articles')->setX(..)->prepare()->scan()` | `laravel_dynamodb::table("articles").set("X", ..).scan()` |
| `DynamoDb::marshalItem`, `marshalValue`, `unmarshalItem` | `marshal_item`, `marshal_value`, `unmarshal_item` |
| `DynamoDb::client('test')` | `laravel_dynamodb::connection(Some("test"))` |
| `config/dynamodb.php` | `DynamoDbConfig` |
| `DYNAMODB_CONNECTION` and the other variables | The same names |

Some things work differently:

- `create` refuses to replace an item with the same key, as a database insert does. `.or_replace()` gives the PHP behaviour.
- An update changes only an item that exists, so it never leaves an item with only a key behind. `.upsert()` creates the item.
- `limit` counts the items that match. In PHP it is DynamoDB's `Limit`, which counts items read before the filter, so a filtered query may return fewer.
- An index is used when its partition key is compared with `=`, even without a condition on its sort key, and a key whose sort key is constrained wins. In PHP an index is used only when all of its keys have conditions, the first declared one wins, and the table's key loses to any index that fits.
- An `or` at the top of a query makes it a scan, and a key attribute that would also be in the filter keeps its key from being used. The PHP package builds a key condition from such queries, which DynamoDB answers wrongly or refuses.
- Attribute names always go through placeholders, nested paths included, so reserved words work everywhere.
- A `None` field is left out of a saved item instead of being written as `NULL`.
- Timestamps are written as `2026-12-07T09:30:00.123456Z` rather than PHP's `2026-12-07T09:30:00+00:00`.
- There is no `offset` or `skip`, as in PHP, where it throws.

Not carried over: the `ModelTrait` that copies Eloquent models to DynamoDB (use a model event listener of your own), `getIterator` (use `chunk`), and the `debug` option's AWS SDK logging, which `DYNAMODB_DEBUG` replaces with one log line per request.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests boot a Laravel Rust application and run against the fake. With `DYNAMODB_TEST_ENDPOINT` set, the integration tests run against that DynamoDB instead, with the `test` connection, or with the `aws` connection signed for `DYNAMODB_TEST_REGION` when that is set too:

```shell
cargo test -p laravel-dynamodb
DYNAMODB_TEST_ENDPOINT=http://127.0.0.1:8000 cargo test -p laravel-dynamodb
cargo clippy -p laravel-dynamodb --all-targets -- -D warnings
```

The integration tests pass against the fake, against [dynalite](https://github.com/architect/dynalite) 4.0 and against [moto](https://github.com/getmoto/moto) 5.2's server. The tests of edge cases in `tests/behaviour.rs`, which hold the fake to what DynamoDB does, pass against the fake and dynalite; moto accepts some of the requests DynamoDB refuses. Every request of the test runs against dynalite also went through a stand-in that recomputes its signature with botocore, AWS's Python SDK, and refuses it unless they agree. The crate has not been run against DynamoDB in an AWS account. If something behaves differently there, please open an issue.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

[`DynamoDb`]: https://docs.rs/laravel-dynamodb/latest/laravel_dynamodb/struct.DynamoDb.html
[`Model`]: https://docs.rs/laravel-dynamodb/latest/laravel_dynamodb/trait.Model.html
[`Item`]: https://docs.rs/laravel-dynamodb/latest/laravel_dynamodb/struct.Item.html
[`Schema`]: https://docs.rs/laravel-dynamodb/latest/laravel_dynamodb/struct.Schema.html
[`Error`]: https://docs.rs/laravel-dynamodb/latest/laravel_dynamodb/enum.Error.html
[`attr`]: https://docs.rs/laravel-dynamodb/latest/laravel_dynamodb/fn.attr.html
[`serde_dynamo`]: https://docs.rs/serde_dynamo
