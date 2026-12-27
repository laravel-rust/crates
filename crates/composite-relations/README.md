# Composite relations for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-composite-relations.svg)](https://crates.io/crates/laravel-composite-relations)
[![Documentation](https://docs.rs/laravel-composite-relations/badge.svg)](https://docs.rs/laravel-composite-relations)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Relations of [Laravel Rust](https://laravel.com/rust) models on keys of more than one column. The framework's `#[has_many]`, `#[has_one]` and `#[belongs_to]` join one column to one column; a composite relation joins two or more pairs, which a schema you didn't design often needs. A user's tasks are the tasks of the user's team and category:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64, pub name: String }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub title: String }
use laravel_composite_relations::{CompositeBelongsTo, CompositeHasMany};

impl User {
    pub fn tasks() -> CompositeHasMany<User, Task> {
        CompositeHasMany::new("tasks")
            .on(Task::team_id, User::team_id)
            .on(Task::category_id, User::category_id)
    }
}

impl Task {
    pub fn user() -> CompositeBelongsTo<Task, User> {
        CompositeBelongsTo::new("user")
            .on(Task::team_id, User::team_id)
            .on(Task::category_id, User::category_id)
    }
}

# async fn example(user: User) -> laravel::Result<()> {
// One user's tasks...
let tasks = User::tasks().get(&user).await?;

// Every user's tasks, with one query...
let users = User::all().await?;
let tasks = User::tasks().load(&users).await?;

// The users who have tasks...
let busy = User::query().filter(User::tasks().exists()).get().await?;

// A new task of the user's team and category...
let task = User::tasks().create(&user).title("Plan the release").await?;
# Ok(()) }
```

This crate is the counterpart of the PHP package [awobaz/compoships](https://github.com/topclaudy/compoships) by Claudin J. Daniel. Its usual crate name, `laravel-compoships`, is held by a placeholder on crates.io, so it lives under this name.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
- [Usage](#usage)
    - [Defining a composite relation](#defining-a-composite-relation)
    - [Column types and names](#column-types-and-names)
    - [One parent's related models](#one-parents-related-models)
    - [Loading for a list of parents](#loading-for-a-list-of-parents)
    - [Constraining a load](#constraining-a-load)
    - [Has one](#has-one)
    - [Belongs to](#belongs-to)
    - [Filtering parents by related rows](#filtering-parents-by-related-rows)
    - [Counting related rows](#counting-related-rows)
    - [Conditions in the definition](#conditions-in-the-definition)
    - [NULL values](#null-values)
    - [Creating and saving related rows](#creating-and-saving-related-rows)
    - [Associating and dissociating](#associating-and-dissociating)
    - [Factories](#factories)
    - [Self relations](#self-relations)
    - [What the ORM doesn't let a crate do](#what-the-orm-doesnt-let-a-crate-do)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with the driver of your database enabled: the `database-sqlite`, `database-postgres` or `database-mysql` feature of `laravel-rust` (MariaDB uses `database-mysql`)
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-composite-relations@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- SQLite, PostgreSQL, MySQL or MariaDB. The crate is tested on SQLite (the version Laravel Rust bundles), PostgreSQL 16, MySQL 8.0 and MariaDB 10.11. Loading a list of parents uses row values, as in `(team_id, category_id) in ((?, ?), ..)`, which all four read.

## Installation

Add the crate to your application:

```shell
cargo add laravel-composite-relations
```

The crate uses your application's database driver and doesn't choose one. If `laravel-rust` in your `Cargo.toml` has none of the driver features yet, enable the one for your database:

```shell
cargo add laravel-rust --features database-sqlite
```

Without a driver, the build stops inside `laravel-rust-database` with errors such as ``non-exhaustive patterns: type `&mut DriverConn` is non-empty``.

The example in [Column types and names](#column-types-and-names) stores an enum, which derives `serde::Serialize` and `serde::Deserialize` as the framework's enum columns do. That takes `serde` with its `derive` feature:

```shell
cargo add serde --features derive
```

There is no service provider to register. A composite relation is a function on your model that returns a [`CompositeHasMany`], a [`CompositeHasOne`] or a [`CompositeBelongsTo`], and the crate's queries run on your application's database connections.

## Configuration

The crate needs no configuration and reads no `.env` variables. Its queries run on the related model's connection: the one `#[model(connection = "..")]` names, or the default connection, or the one [`db::using_connection`](https://laravel.com/rust/docs/database) selects around the call.

## Usage

### Defining a composite relation

Write a function on the model that starts with `new` and adds a pair of columns with each `on`. Each `on` takes the typed columns that `#[model]` generates, so the compiler checks that a column belongs to the right model and that the two columns of a pair have the same type:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64 }
use laravel_composite_relations::{CompositeBelongsTo, CompositeHasMany, CompositeHasOne};

impl User {
    /// The tasks whose `team_id` and `category_id` are the user's.
    pub fn tasks() -> CompositeHasMany<User, Task> {
        CompositeHasMany::new("tasks")
            .on(Task::team_id, User::team_id)
            .on(Task::category_id, User::category_id)
    }

    /// The latest of those tasks.
    pub fn latest_task() -> CompositeHasOne<User, Task> {
        CompositeHasOne::new("latest_task")
            .on(Task::team_id, User::team_id)
            .on(Task::category_id, User::category_id)
            .order_by(Task::id.desc())
    }
}

impl Task {
    /// The user whose `team_id` and `category_id` are the task's.
    pub fn user() -> CompositeBelongsTo<Task, User> {
        CompositeBelongsTo::new("user")
            .on(Task::team_id, User::team_id)
            .on(Task::category_id, User::category_id)
    }
}
```

A has-many or has-one pair names the related model's column first and the parent's second, like the ORM's `foreign_key` and `local_key`. A belongs-to pair names the model's own column first and the owner's second, like `foreign_key` and `owner_key`. `new` takes the relation's name, which [`nest`](#loading-for-a-list-of-parents) puts the related models under in a response; name it as you name the function.

A relation takes as many pairs as the key has columns, and one pair works too.

### Column types and names

The two columns of a pair have one type, or one of them is an `Option` of the other's. A key may mix types, such as text and an integer, or an enum column, and the column names on each side don't have to match. Here a pickup point is a contract's numbered stop, and a desk refers to its office by region and code:

```rust,no_run
# use laravel::model::model;
use laravel::prelude::*;
use laravel_composite_relations::CompositeHasMany;
use serde::{Deserialize, Serialize};

#[model]
pub struct PickupPoint {
    pub id: i64,
    pub contract_number: String,
    pub pickup_index: i32,
}

#[model]
pub struct PickupTime {
    pub id: i64,
    pub contract_number: String,
    pub pickup_index: i32,
    pub days: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Region {
    Eu,
    Us,
}

#[model]
pub struct Office {
    pub id: i64,
    pub region: Region,
    pub code: i64,
}

#[model]
pub struct Desk {
    pub id: i64,
    pub region: Region,
    pub office_code: i64,
}

impl PickupPoint {
    pub fn pickup_times() -> CompositeHasMany<PickupPoint, PickupTime> {
        CompositeHasMany::new("pickup_times")
            .on(PickupTime::contract_number, PickupPoint::contract_number)
            .on(PickupTime::pickup_index, PickupPoint::pickup_index)
    }
}

impl Office {
    pub fn desks() -> CompositeHasMany<Office, Desk> {
        CompositeHasMany::new("desks")
            .on(Desk::region, Office::region)
            .on(Desk::office_code, Office::code)
    }
}
```

A pair may also include a model's primary key. An allocation that refers to a customer by `(customer_id, booking_id)`, which hold the customer's `(id, booking_id)`, has nullable columns where the customer's aren't:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Customer { pub id: i64, pub booking_id: i64 }
# #[model] pub struct Allocation { pub id: i64, pub customer_id: Option<i64>, pub booking_id: Option<i64> }
use laravel_composite_relations::{CompositeBelongsTo, CompositeHasMany};

impl Allocation {
    pub fn customer() -> CompositeBelongsTo<Allocation, Customer> {
        CompositeBelongsTo::new("customer")
            .on(Allocation::customer_id, Customer::id)
            .on(Allocation::booking_id, Customer::booking_id)
    }
}

impl Customer {
    pub fn allocations() -> CompositeHasMany<Customer, Allocation> {
        CompositeHasMany::new("allocations")
            .on(Allocation::customer_id, Customer::id)
            .on(Allocation::booking_id, Customer::booking_id)
    }
}
```

Columns of different types don't compile, as a `String` paired with an `i64`.

### One parent's related models

`get` returns a parent's related models: a `Vec` from a [`CompositeHasMany`], an `Option` from the others. It runs one query, `where tasks.team_id = ? and tasks.category_id = ?`:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64 }
# use laravel_composite_relations::CompositeHasMany;
# impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
#     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
# async fn example(user: User) -> laravel::Result<()> {
let tasks: Vec<Task> = User::tasks().get(&user).await?;
# Ok(()) }
```

For everything else a query does, `of` returns a [scope](https://laravel.com/rust/docs/models) for a query of the related model. It's a model query, so `filter`, `with`, `count`, `exists`, the paginators, and bulk `update` and `delete` work as on any other:

```rust,no_run
# use laravel::model::{BelongsTo, model};
# #[model] pub struct Project { pub id: i64, pub name: String }
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub project_id: i64, pub done: bool, #[belongs_to] pub project: BelongsTo<Project> }
# use laravel_composite_relations::CompositeHasMany;
# impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
#     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
use laravel::db::Builder;
use laravel::prelude::*;

pub async fn index(user: User) -> laravel::Result<Json<Vec<Task>>> {
    let tasks = Task::query()
        .scope(User::tasks().of(&user))
        .filter(Task::done.eq(false))
        .with(Task::project)
        .order_by(Task::id.desc())
        .limit(50)
        .get()
        .await?;

    Ok(Json(tasks))
}

// Or as a method of your own...
impl User {
    pub fn task_query(&self) -> Builder<Task> {
        Task::query().scope(User::tasks().of(self))
    }
}
```

### Loading for a list of parents

`load` loads a relation for every parent in a list with one query, which matches every parent's key at once:

```sql
select tasks.* from tasks where (tasks.team_id, tasks.category_id) in ((?, ?), (?, ?), (?, ?))
```

A query takes up to a thousand keys, and each further thousand takes one more, so that no query binds more values than a database accepts. Parents with the same key, as two users of one team and category, share the key's related models, and their key goes into the query once. A [`CompositeHasMany`] returns a [`Loaded`]:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64, pub name: String }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64 }
# use laravel_composite_relations::CompositeHasMany;
# impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
#     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
# async fn example() -> laravel::Result<()> {
let users = User::all().await?;
let tasks = User::tasks().load(&users).await?;

for user in &users {
    println!("{} has {} tasks", user.name, tasks.get(user).len());
}
# Ok(()) }
```

A [`CompositeHasOne`] and a [`CompositeBelongsTo`] return a [`LoadedOne`], whose `get` gives an `Option`. Both also have `get_key`, `remove`, `iter` and `into_map`, which key the models by [`CompositeKey`], the key's values, and `relation.key(&parent)` gives a parent's.

A model can't hold a composite relation in a field (see [what the ORM doesn't let a crate do](#what-the-orm-doesnt-let-a-crate-do)), so a response puts them together with `nest`. Each [`Nested`] derefs to the parent and serializes as its fields with the related models under the relation's name:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64, pub name: String }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub title: String }
# use laravel_composite_relations::CompositeHasMany;
# impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
#     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
use laravel::prelude::*;
use laravel_composite_relations::Nested;

pub async fn index() -> laravel::Result<Json<Vec<Nested<User, Vec<Task>>>>> {
    let users = User::all().await?;
    let tasks = User::tasks().load(&users).await?;

    Ok(Json(tasks.nest(users)))
}
```

```json
[{ "id": 1, "team_id": 4, "category_id": 2, "name": "Alice", "tasks": [{ "id": 7, "team_id": 4, "category_id": 2, "title": "Plan" }] }]
```

A [`LoadedOne`] nests an `Option`, which serializes as the model or `null`.

### Constraining a load

`query` adds clauses to the load's query, `with` loads relations of the related model into every related model with one more query each, and `limit_per_parent` keeps the first models of each parent:

```rust,no_run
# use laravel::model::{BelongsTo, model};
# #[model] pub struct Project { pub id: i64, pub name: String }
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub project_id: i64, pub done: bool, #[belongs_to] pub project: BelongsTo<Project> }
# use laravel_composite_relations::CompositeHasMany;
# impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
#     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
# async fn example(users: Vec<User>) -> laravel::Result<()> {
let tasks = User::tasks()
    .query(|query| query.filter(Task::done.eq(false)).order_by(Task::id.desc()))
    .with(Task::project)
    .limit_per_parent(3)
    .load(&users)
    .await?;

for task in tasks.get(&users[0]) {
    println!("{} is in {}", task.id, task.project.name);
}
# Ok(()) }
```

The clauses get a `db::Builder` of the related table, so typed conditions and orderings work. A `limit` or an `offset` there would count every parent's rows together; `limit_per_parent` counts each parent's. For a list of parents it reads every related row and keeps the first ones of each key; for one parent, `get` limits its query.

### Has one

A [`CompositeHasOne`] gives each parent the first related row in its order, which is how the PHP package's `latestOfMany`, `oldestOfMany` and `ofMany` translate: order by the column, descending for the latest.

```rust,no_run
# use laravel::model::model;
# use laravel::time::Timestamp;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub created_at: Timestamp }
use laravel_composite_relations::CompositeHasOne;

impl User {
    pub fn oldest_task() -> CompositeHasOne<User, Task> {
        CompositeHasOne::new("oldest_task")
            .on(Task::team_id, User::team_id)
            .on(Task::category_id, User::category_id)
            .order_by(Task::created_at.asc())
            .order_by(Task::id.asc())
    }
}

# async fn example(user: User) -> laravel::Result<()> {
let oldest: Option<Task> = User::oldest_task().get(&user).await?;
# Ok(()) }
```

`get` adds `limit 1`. Without an ordering, which row is first is up to the database.

### Belongs to

A [`CompositeBelongsTo`] finds the model whose columns hold the values of the model's foreign key columns. The result is an `Option`, because a foreign key may be NULL or point nowhere:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64, pub name: String }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64 }
# use laravel_composite_relations::CompositeBelongsTo;
# impl Task { pub fn user() -> CompositeBelongsTo<Task, User> {
#     CompositeBelongsTo::new("user").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
# async fn example(task: Task) -> laravel::Result<()> {
let user: Option<User> = Task::user().get(&task).await?;

let tasks = Task::query().get().await?;
let users = Task::user().load(&tasks).await?;
let name = users.get(&tasks[0]).map(|user| user.name.as_str());
# Ok(()) }
```

When more than one row has the key, the first in the relation's order wins, so give the relation an `order_by` if your data allows that.

### Filtering parents by related rows

`exists` returns the condition that a parent has a related row, for a query of the parent model, as the PHP package's `has` filters. `exists_where` adds a condition on the related rows, as `whereHas` does, and `!` negates either, as `doesntHave` does:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64, pub name: String }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub done: bool }
# use laravel_composite_relations::{CompositeBelongsTo, CompositeHasMany};
# impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
#     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
# impl Task { pub fn user() -> CompositeBelongsTo<Task, User> {
#     CompositeBelongsTo::new("user").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
# async fn example() -> laravel::Result<()> {
let busy = User::query().filter(User::tasks().exists()).get().await?;

let idle = User::query().filter(!User::tasks().exists()).get().await?;

let finishing = User::query()
    .filter(User::tasks().exists_where(Task::done.eq(true)))
    .get()
    .await?;

let orphans = Task::query().filter(!Task::user().exists()).get().await?;

let swamped = User::query()
    .filter(User::tasks().count().ge(10) | User::name.eq("Taylor"))
    .order_by(User::tasks().count_where(Task::done.eq(false)).desc())
    .get()
    .await?;
# Ok(()) }
```

The condition is a correlated `exists (select * from tasks where tasks.team_id = users.team_id and ..)`, so it combines with `&`, `|` and `!` like any condition. `count()` and `count_where(..)` give the number of related rows as a subquery to compare or order by.

### Counting related rows

`count_for` counts each parent's related rows with one grouped query, like `with_count` on a relation the ORM declares:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64, pub name: String }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64 }
# use laravel_composite_relations::CompositeHasMany;
# impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
#     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
# async fn example(users: Vec<User>) -> laravel::Result<()> {
let counts = User::tasks().count_for(&users).await?;

for user in &users {
    println!("{}: {}", user.name, counts.get(user));
}
# Ok(()) }
```

### Conditions in the definition

A condition in the definition applies to every query of the relation: `get`, `of`, `load`, the existence conditions and the counts:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub done: bool }
# use laravel_composite_relations::CompositeHasMany;
# impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
#     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
impl User {
    pub fn open_tasks() -> CompositeHasMany<User, Task> {
        User::tasks().filter(Task::done.eq(false))
    }
}
```

A relation built from another keeps the other's name, which `nest` uses, unless you write it out with its own `new`.

### NULL values

The crate follows the PHP package's rules for NULL key columns:

- In a pair of columns that can both hold NULL (both are `Option`s), NULL matches NULL. An allocation whose key is `(1, NULL)` has the tracking tasks whose key is `(1, NULL)`.
- A key that is NULL in every column matches nothing, and the relation runs no query for it.
- A NULL where the other column can't hold one matches nothing, so its parent needs no query either.

A load puts the keys with a NULL in branches of their own, `(tracking_tasks.booking_id = ? and tracking_tasks.vehicle_id is null)`, because NULL never matches inside `in (..)`. The same rules apply to the existence conditions and the counts, whose PHP counterparts compare with `=` only.

For SQL's rules, where any NULL matches nothing, call `nulls_never_match` in the definition:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Allocation { pub id: i64, pub booking_id: Option<i64>, pub vehicle_id: Option<i64> }
# #[model] pub struct TrackingTask { pub id: i64, pub booking_id: Option<i64>, pub vehicle_id: Option<i64> }
use laravel_composite_relations::CompositeHasMany;

impl Allocation {
    pub fn tracking_tasks() -> CompositeHasMany<Allocation, TrackingTask> {
        CompositeHasMany::new("tracking_tasks")
            .on(TrackingTask::booking_id, Allocation::booking_id)
            .on(TrackingTask::vehicle_id, Allocation::vehicle_id)
            .nulls_never_match()
    }
}
```

### Creating and saving related rows

`create` starts the create of a related row with every key column set to the parent's value, as the PHP package's `create` does. Set the other columns and await it:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub title: String, #[default] pub done: bool }
# use laravel_composite_relations::CompositeHasMany;
# impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
#     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
use laravel::model::{create, row, update};

# async fn example(user: User, mut task: Task) -> laravel::Result<()> {
let planned = User::tasks().create(&user).title("Plan the release").await?;

// The key columns as a fill, for `create!`, `row!` and `update!`...
let noted = create!(Task { title: "Write the notes", ..User::tasks().keys(&user) }).await?;

let tasks = create!([
    Task { title: "Build", ..User::tasks().keys(&user) },
    Task { title: "Ship", ..User::tasks().keys(&user) },
])
.await?;

let inserted = Task::insert([
    row!(Task { title: "Review", ..User::tasks().keys(&user) }),
    row!(Task { title: "Announce", ..User::tasks().keys(&user) }),
])
.await?;

// With a unique index on (team_id, category_id, title)...
let written = Task::upsert(
    ["Review", "Retire"].map(|title| row!(Task { title, done: true, ..User::tasks().keys(&user) })),
    (Task::team_id, Task::category_id, Task::title),
    [Task::done],
)
.await?;

// An existing task, moved to the user's team and category...
update!(task { ..User::tasks().keys(&user) }).await?;
# Ok(()) }
```

`keys` returns a [`Keys`], a fill like the framework's [fill structs](https://laravel.com/rust/docs/models), so it also goes into `upsert`, a create's `fill` and an update's `fill`. In `create!` the fill comes first, so a field for a key column replaces the parent's value. An upsert's rows have to set the columns it updates, as these set `done`: on MySQL the update takes its values from the inserted rows, and a column that they leave out fails with ``Unknown column 'excluded.done'``.

`save` moves an existing row to the parent: it sets the row's key columns to the parent's values and writes them, with `updated_at`, the model's `updating` hook and the `Updated` event, as `update!` does:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64 }
# use laravel_composite_relations::CompositeHasMany;
# impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
#     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
# async fn example(user: User, mut task: Task) -> laravel::Result<()> {
User::tasks().save(&user, &mut task).await?;

assert_eq!((task.team_id, task.category_id), (user.team_id, user.category_id));
# Ok(()) }
```

A NULL goes into a nullable column as NULL. It can't go into a column whose type isn't an `Option`: the write fails with [`Error::NullKey`] before anything reaches the database.

### Associating and dissociating

A [`CompositeBelongsTo`] sets the model's own foreign key columns. `associate` makes it belong to an owner and `dissociate` to nothing, and each writes the columns at once, as the PHP package's `associate` or `dissociate` followed by `save`:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Allocation { pub id: i64, pub booking_id: Option<i64>, pub vehicle_id: Option<i64> }
# #[model] pub struct TrackingTask { pub id: i64, pub booking_id: Option<i64>, pub vehicle_id: Option<i64> }
use laravel_composite_relations::CompositeBelongsTo;

impl TrackingTask {
    pub fn allocation() -> CompositeBelongsTo<TrackingTask, Allocation> {
        CompositeBelongsTo::new("allocation")
            .on(TrackingTask::booking_id, Allocation::booking_id)
            .on(TrackingTask::vehicle_id, Allocation::vehicle_id)
    }
}

# async fn example(mut task: TrackingTask, allocation: Allocation) -> laravel::Result<()> {
TrackingTask::allocation().associate(&mut task, &allocation).await?;

TrackingTask::allocation().dissociate(&mut task).await?;
assert_eq!((task.booking_id, task.vehicle_id), (None, None));
# Ok(()) }
```

`dissociate` needs every foreign key column to be an `Option`; otherwise it fails with [`Error::NotNullable`] and writes nothing. To set the columns while creating the row, use the relation's `keys`: `create!(TrackingTask { note: "Late", ..TrackingTask::allocation().keys(&allocation) })`.

### Factories

`state_for` is a [factory state](https://laravel.com/rust/docs/factories) that sets the key columns, for the factory of the model that holds them. `creating` is a callback for the parent's factory that creates related rows for each new parent in the same transaction, as the PHP package's factory `has` does:

```rust,no_run
# use laravel::model::{Faker, IntoCreate, create, factory, model};
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub title: String }
# #[factory(User)] pub struct UserFactory;
# impl UserFactory { fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
#     create!(User { team_id: fake.number(1..100_i64), category_id: fake.number(1..10_i64) })
# } }
# #[factory(Task)] pub struct TaskFactory;
# impl TaskFactory { fn definition(fake: &mut Faker) -> impl IntoCreate<Task> {
#     create!(Task { team_id: 0, category_id: 0, title: fake.sentence() })
# } }
# use laravel_composite_relations::{CompositeBelongsTo, CompositeHasMany};
# impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
#     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
# impl Task { pub fn user() -> CompositeBelongsTo<Task, User> {
#     CompositeBelongsTo::new("user").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
# } }
# async fn example(user: User) -> laravel::Result<()> {
// Three tasks of an existing user...
let tasks = Task::factory()
    .count(3)
    .state(User::tasks().state_for(&user))
    .create()
    .await?;

// The same from the task's side...
let task = Task::factory()
    .state(Task::user().state_for(&user))
    .create()
    .await?;

// A new user with two tasks...
let user = User::factory()
    .after_creating(User::tasks().creating(Task::factory().count(2)))
    .create()
    .await?;
# Ok(()) }
```

### Self relations

A relation may join a table to itself, as tracking tasks with the same booking and vehicle:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct TrackingTask { pub id: i64, pub booking_id: Option<i64>, pub vehicle_id: Option<i64>, pub note: String }
use laravel_composite_relations::CompositeHasMany;

impl TrackingTask {
    pub fn siblings() -> CompositeHasMany<TrackingTask, TrackingTask> {
        CompositeHasMany::new("siblings")
            .on(TrackingTask::booking_id, TrackingTask::booking_id)
            .on(TrackingTask::vehicle_id, TrackingTask::vehicle_id)
    }
}

# async fn example() -> laravel::Result<()> {
let shared = TrackingTask::query()
    .filter(TrackingTask::siblings().exists_where(TrackingTask::note.eq("urgent")))
    .get()
    .await?;
# Ok(()) }
```

A task is its own sibling here, as in SQL. The existence conditions and counts of a self relation read the related rows from a derived table named `laravel_composite`, so that their conditions, which name the table by its own name, apply to the related rows and not to the outer query's.

### What the ORM doesn't let a crate do

Laravel Rust's ORM declares relations through `#[model]` fields, and offers no way for a crate to add a kind of relation. These parts of the PHP package can't be done through its API, and this is what the crate offers instead:

- **`with`, `load`, `load_missing`, `has`, `has_where`, `doesnt_have` and `with_count` on a model query take only relations that `#[model]` declares.** The ORM resolves a relation from the method that `#[model]` generates for a field, and its loaders and `IntoHas` are internal. So `User::query().with(User::tasks())` doesn't compile; call `User::tasks().load(&users)`, `.filter(User::tasks().exists())`, `.filter(User::tasks().exists_where(..))`, `.filter(!User::tasks().exists())`, `count()` and `count_for` instead.
- **A model can't hold a composite relation in a field.** Every field of a `#[model]` struct is a column or a relation it declares. Loaded models come back in a [`Loaded`] or [`LoadedOne`], whose `nest` puts them beside each parent for a response.
- **There's no relation query for a parent, as `user.posts()` is for a declared relation.** A query of the related model starts only through the model's own `query()`, so a parent's query is `Task::query().scope(User::tasks().of(&user))`, and creates go through `User::tasks().create(&user)` and `keys`.
- **The ORM's own writes and route bindings use a model's one `#[key]` column.** `update!`, `delete`, `refresh`, `find` and queued jobs find a row by that column, and a crate can't add columns to their `where`. The PHP package's composite primary keys (`$compositeKey`) and their queue serialization have no counterpart; a bulk update or delete through `Task::query().filter(..)` names every column you need.
- **`limit_per_parent` trims in memory** for a list of parents. The ORM ranks rows with a window function for its own eager loads, but the ordering a load's clauses set can't be read back to put into one.

Writes through a relation set columns that the crate only knows as typed `Column`s, which the framework's documented API doesn't offer for code that isn't generated by `#[model]`. The crate uses the framework's hidden helpers that `#[model]`, `create!` and `update!` expand to, all in one module, so a framework release that changes them breaks the crate in one place.

## Testing your application

Composite relations are queries, so test them as you test your other queries, in tests that [`refresh_database`](https://laravel.com/rust/docs/testing). A test can also count the statements a page or a load sends with `db::listen`, to keep an N+1 from coming back. This test makes its own tables in SQLite, so that it runs as it is, in a file such as `tests/composite_relations.rs`; yours would get them from your migrations. It needs the `database-sqlite` feature of `laravel-rust`; with only another driver, set `DB_CONNECTION` and `DATABASE_URL` in `app()` to a test database of yours instead:

```rust,test_harness
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::Application;
use laravel::db;
use laravel::model::model;
use laravel_composite_relations::CompositeHasMany;

#[model]
pub struct User {
    pub id: i64,
    pub team_id: i64,
    pub category_id: i64,
    pub name: String,
}

#[model]
pub struct Task {
    pub id: i64,
    pub team_id: i64,
    pub category_id: i64,
    pub title: String,
}

impl User {
    pub fn tasks() -> CompositeHasMany<User, Task> {
        CompositeHasMany::new("tasks")
            .on(Task::team_id, User::team_id)
            .on(Task::category_id, User::category_id)
    }
}

fn app() -> Application {
    let file = std::env::temp_dir().join(format!("composite-relations-readme-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&file);

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", format!("sqlite://{}?mode=rwc", file.display()))
        .create()
}

#[laravel::test(app = app)]
async fn every_users_tasks_load_with_one_query() -> laravel::Result<()> {
    let connection = db::default_connection()?;
    connection.schema().create("users", |table| {
        table.id();
        table.big_integer("team_id");
        table.big_integer("category_id");
        table.string("name");
    }).await?;
    connection.schema().create("tasks", |table| {
        table.id();
        table.big_integer("team_id");
        table.big_integer("category_id");
        table.string("title");
    }).await?;

    let mut users = Vec::new();
    for (name, team, category) in [("Alice", 1, 1), ("Bob", 1, 2), ("Carol", 2, 1)] {
        let user = User::create().name(name).team_id(team).category_id(category).await?;
        User::tasks().create(&user).title("Plan").await?;
        User::tasks().create(&user).title("Ship").await?;
        users.push(user);
    }

    let queries = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&queries);
    db::listen(move |query| {
        if query.sql.starts_with("select") {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });

    let tasks = User::tasks().load(&users).await?;

    assert_eq!(queries.load(Ordering::SeqCst), 1);
    for user in &users {
        assert_eq!(tasks.get(user).len(), 2);
        assert!(tasks.get(user).iter().all(|task| (task.team_id, task.category_id) == (user.team_id, user.category_id)));
    }
    Ok(())
}
```

## Coming from the PHP package

| awobaz/compoships | laravel-composite-relations |
| --- | --- |
| `use \Awobaz\Compoships\Compoships;`, or extending its `Model` | Nothing: a composite relation is a function that returns one |
| `$this->hasMany(Task::class, ['team_id', 'category_id'], ['team_id', 'category_id'])` | `CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)` |
| `$this->hasOne(..)` with arrays | `CompositeHasOne::new(..).on(..).on(..)` |
| `$this->belongsTo(User::class, ['team_id', 'category_id'], ['team_id', 'category_id'])` | `CompositeBelongsTo::new("user").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)` |
| `->latestOfMany()`, `->oldestOfMany()`, `->ofMany('id', 'min')` | `CompositeHasOne::new(..)..order_by(Task::id.desc())`, `.asc()` |
| `$user->tasks` | `User::tasks().get(&user).await?` |
| `$user->tasks()->where('done', false)->paginate()` | `Task::query().scope(User::tasks().of(&user)).filter(Task::done.eq(false)).paginate(15)` |
| `User::with('tasks')->get()`, `$users->load('tasks')` | `User::tasks().load(&users).await?`, and `nest` for a response |
| `User::with(['tasks' => fn ($query) => $query->where(..)->limit(3)])` | `User::tasks().query(\|query\| query.filter(..)).limit_per_parent(3).load(&users)` |
| `User::has('tasks')`, `whereHas('tasks', ..)`, `doesntHave('tasks')` | `.filter(User::tasks().exists())`, `exists_where(..)`, `!User::tasks().exists()` |
| `withCount('tasks')` | `User::tasks().count_for(&users)`; `count()` in a condition or an ordering |
| `$user->tasks()->create([..])`, `->make([..])` | `User::tasks().create(&user).title("..")` (it inserts when awaited) |
| `$user->tasks()->createMany([..])` | `create!([Task { title: "Build", ..User::tasks().keys(&user) }, ..])` |
| `$user->tasks()->save($task)`, `saveMany(..)` | `User::tasks().save(&user, &mut task)`, once for each |
| `$user->tasks()->upsert($rows, ['team_id', 'category_id', 'title'], ['done'])` | `Task::upsert(titles.map(\|title\| row!(Task { title, done: true, ..User::tasks().keys(&user) })), (Task::team_id, Task::category_id, Task::title), [Task::done])` |
| `$task->user()->associate($user); $task->save();` | `Task::user().associate(&mut task, &user).await?` |
| `$task->user()->dissociate(); $task->save();` | `Task::user().dissociate(&mut task).await?` |
| Nullable key columns | The same rules, in loads and in `exists` and the counts too; `nulls_never_match()` for SQL's |
| Backed enum key columns | Enum columns that derive `Enum` |
| `use ComposhipsFactory;` and `->has(Task::factory()->count(2))` | `User::factory().after_creating(User::tasks().creating(Task::factory().count(2)))` |
| `Task::factory()->for($user)` | `Task::factory().state(Task::user().state_for(&user))` |
| `with('tasks:id,title')` keeping the key columns | Nothing to do: a load reads whole models |
| `Model::whereIn(['team_id', 'category_id'], [[1, 2], [3, 4]])` | `.filter(db::any(pairs.map(\|(team, category)\| Task::team_id.eq(team) & Task::category_id.eq(category))))` |
| `belongsToMany(..)` with composite pivot keys | Not in this crate (see below) |
| `$compositeKey` for `save`, `delete`, `refresh` and queued models | Not possible: [the ORM writes by one key column](#what-the-orm-doesnt-let-a-crate-do) |

Some things work differently:

- Keys are typed columns, so a column of the wrong model or of another type doesn't compile, and there are no raw expressions as keys.
- A composite relation's models load into a [`Loaded`] or [`LoadedOne`] rather than into the parents, keyed by the parents' keys, and are counted into [`Counts`] rather than into a `tasks_count` attribute.
- The existence conditions and counts follow the same NULL rules as loading, where the PHP package's `has` and `withCount` compare with `=`.
- `create`, `save`, `associate` and `dissociate` write at once; there are no unsaved models to save later.

Not carried over: many-to-many relations whose join table holds composite keys, which this version doesn't have. A composite many-to-many reads through [laravel-deep-relations](https://crates.io/crates/laravel-deep-relations), whose steps take keys of several columns with `and_on`, or through a model of the join table and two composite relations; write join rows with `db::table`.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests boot a Laravel Rust application and run every relation on SQLite, and also on PostgreSQL, MySQL and MariaDB when these variables name a database that the user may copy, as `refresh_database` does:

```shell
export LARAVEL_COMPOSITE_RELATIONS_PGSQL_URL=postgres://composite:secret@127.0.0.1:5432/composite_tests
export LARAVEL_COMPOSITE_RELATIONS_MYSQL_URL=mysql://composite:secret@127.0.0.1:3306/composite_tests
export LARAVEL_COMPOSITE_RELATIONS_MARIADB_URL=mariadb://composite:secret@127.0.0.1:3307/composite_tests
cargo test -p laravel-composite-relations
cargo clippy -p laravel-composite-relations --all-targets -- -D warnings
```

The tests check the rows each relation finds, the statements it sends, including that a load for a list of parents is one statement for each thousand keys, and the rows its writes leave.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

[`CompositeHasMany`]: https://docs.rs/laravel-composite-relations/latest/laravel_composite_relations/type.CompositeHasMany.html
[`CompositeHasOne`]: https://docs.rs/laravel-composite-relations/latest/laravel_composite_relations/type.CompositeHasOne.html
[`CompositeBelongsTo`]: https://docs.rs/laravel-composite-relations/latest/laravel_composite_relations/type.CompositeBelongsTo.html
[`CompositeKey`]: https://docs.rs/laravel-composite-relations/latest/laravel_composite_relations/struct.CompositeKey.html
[`Loaded`]: https://docs.rs/laravel-composite-relations/latest/laravel_composite_relations/struct.Loaded.html
[`LoadedOne`]: https://docs.rs/laravel-composite-relations/latest/laravel_composite_relations/struct.LoadedOne.html
[`Counts`]: https://docs.rs/laravel-composite-relations/latest/laravel_composite_relations/struct.Counts.html
[`Nested`]: https://docs.rs/laravel-composite-relations/latest/laravel_composite_relations/struct.Nested.html
[`Keys`]: https://docs.rs/laravel-composite-relations/latest/laravel_composite_relations/struct.Keys.html
[`Error::NullKey`]: https://docs.rs/laravel-composite-relations/latest/laravel_composite_relations/enum.Error.html#variant.NullKey
[`Error::NotNullable`]: https://docs.rs/laravel-composite-relations/latest/laravel_composite_relations/enum.Error.html#variant.NotNullable
