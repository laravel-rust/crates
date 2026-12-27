# Repositories for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-repositories.svg)](https://crates.io/crates/laravel-repositories)
[![Documentation](https://docs.rs/laravel-repositories/badge.svg)](https://docs.rs/laravel-repositories)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

A repository layer over the models of a [Laravel Rust](https://laravel.com/rust) application. A repository declares which fields a request may search and sort by and which relations it may load, and then reads and writes its model: through criteria, through the query string with `RequestCriteria`, through a cache that clears itself when the repository writes, through a validator, and out through a presenter that wraps the results in a `data` and `meta.pagination` envelope. Generators write the repository, its model, migration, validator, presenter, transformer, handlers and container binding.

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Post { pub id: i64, pub title: String, pub votes: i64 }
use laravel::prelude::*;
use laravel_repositories::{Operator, Repository, RequestCriteria};

fn posts() -> Repository<Post> {
    Repository::new()
        .searchable("id", Post::id, Operator::Equals)
        .searchable("title", Post::title, Operator::Like)
        .searchable("votes", Post::votes, Operator::Equals)
        .push_criteria(RequestCriteria::new())
}

// GET /api/posts?search=title:rust&orderBy=votes&sortedBy=desc
pub async fn index() -> laravel::Result<Json<serde_json::Value>> {
    let posts = posts();
    let page = posts.paginate(None).await?;

    Ok(Json(posts.present(&page)?))
}
```

It is the Laravel Rust counterpart of [prettus/l5-repository](https://github.com/andersao/l5-repository) ("Laravel Repositories") for PHP, with the validators of [prettus/laravel-validation](https://github.com/andersao/laravel-validator) that it bundles. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what is different.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Defining a repository](#defining-a-repository)
    - [The trait, the implementation and the binding](#the-trait-the-implementation-and-the-binding)
    - [Reading](#reading)
    - [Writing](#writing)
    - [Criteria](#criteria)
    - [RequestCriteria](#requestcriteria)
    - [Caching reads](#caching-reads)
    - [Validators](#validators)
    - [Presenters and transformers](#presenters-and-transformers)
    - [Events](#events)
    - [Generators](#generators)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with the driver of your database enabled: the `database-sqlite`, `database-postgres` or `database-mysql` feature of `laravel-rust`
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-repositories@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- `serde` with its `derive` feature, and `serde_json`, which the generated code uses
- The crate's tests run on SQLite. PostgreSQL and MySQL aren't tested yet.

## Installation

Add the crate to your application:

```shell
cargo add laravel-repositories
```

The crate uses your application's database driver and doesn't choose one. If `laravel-rust` in your `Cargo.toml` has none of the driver features yet, enable the one for your database:

```shell
cargo add laravel-rust --features database-sqlite
```

Without a driver, the build stops inside `laravel-rust-database` with errors such as ``non-exhaustive patterns: type `&mut DriverConn` is non-empty``.

Models that a repository caches derive `serde::Deserialize`, and transformers build their JSON with `serde_json::json!`, so add both crates if your application doesn't have them:

```shell
cargo add serde --features derive
cargo add serde_json
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_repositories::RepositoryServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(RepositoryServiceProvider);
        })
}
```

The provider reads the `REPOSITORY_*` variables, and adds the generator commands: `make:entity`, `make:repository`, `make:criteria`, `make:presenter`, `make:transformer`, `make:validator`, `make:bindings`, `make:rest-controller` and `repository:stubs`. A variable the crate can't use, such as an unknown method in `REPOSITORY_CACHE_ONLY`, stops the application when it starts, with an error that names it.

A repository works without the provider too: it then uses the defaults below.

## Configuration

Nothing needs setting. These are the variables most applications change:

```ini
REPOSITORY_PAGINATION_LIMIT=15
REPOSITORY_CACHE_ENABLED=true
REPOSITORY_CACHE_MINUTES=30
REPOSITORY_CACHE_STORE=database
```

### All variables

| Variable | Default | What it sets |
| --- | --- | --- |
| `REPOSITORY_PAGINATION_LIMIT` | `15` | How many models a page holds when `paginate` gets `None` |
| `REPOSITORY_CACHE_ENABLED` | `false` | Whether [cacheable repositories](#caching-reads) cache their reads |
| `REPOSITORY_CACHE_MINUTES` | `30` | How long a read stays cached |
| `REPOSITORY_CACHE_STORE` | *the default store* | The cache store that holds the reads, such as `database` or `redis` |
| `REPOSITORY_CACHE_CLEAN_ENABLED` | `true` | Whether writes clear the cached reads |
| `REPOSITORY_CACHE_CLEAN_ON_CREATE` | `true` | Whether a create clears them |
| `REPOSITORY_CACHE_CLEAN_ON_UPDATE` | `true` | Whether an update clears them |
| `REPOSITORY_CACHE_CLEAN_ON_DELETE` | `true` | Whether a delete clears them |
| `REPOSITORY_CACHE_SKIP_PARAM` | `skipCache` | The query parameter that makes a request skip the cache |
| `REPOSITORY_CACHE_ONLY` | *every method* | The only methods that are cached, separated by commas, such as `all,paginate` |
| `REPOSITORY_CACHE_EXCEPT` | *none* | The methods that aren't cached, when `REPOSITORY_CACHE_ONLY` isn't set |
| `REPOSITORY_CRITERIA_ACCEPTED_CONDITIONS` | `=,like,in` | The conditions a request may ask for in `searchFields` |
| `REPOSITORY_SEARCH_PARAM` | `search` | The name of the `search` parameter |
| `REPOSITORY_SEARCH_FIELDS_PARAM` | `searchFields` | The name of the `searchFields` parameter |
| `REPOSITORY_SEARCH_JOIN_PARAM` | `searchJoin` | The name of the `searchJoin` parameter |
| `REPOSITORY_FILTER_PARAM` | `filter` | The name of the `filter` parameter |
| `REPOSITORY_ORDER_BY_PARAM` | `orderBy` | The name of the `orderBy` parameter |
| `REPOSITORY_SORTED_BY_PARAM` | `sortedBy` | The name of the `sortedBy` parameter |
| `REPOSITORY_WITH_PARAM` | `with` | The name of the `with` parameter |
| `REPOSITORY_WITH_COUNT_PARAM` | `withCount` | The name of the `withCount` parameter |
| `REPOSITORY_INCLUDE_PARAM` | `include` | The name of the parameter that asks a presenter for includes |
| `REPOSITORY_FRACTAL_SERIALIZER` | `data_array` | How presented results are wrapped: `data_array` or `array` |
| `REPOSITORY_GENERATOR_BASE_PATH` | `src` | Where the generators write: `src` or a module directory inside it |
| `REPOSITORY_GENERATOR_STUBS_PATH` | *none* | A directory of [stubs](#customising-the-stubs) that replace the crate's |

The cache methods are `all`, `paginate`, `find`, `find_by_field`, `find_where` and `get_by_criteria`; the PHP spellings, such as `findByField`, are read too.

### Changing the configuration in code

`RepositoryConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can change it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment. The modules the generators write to can only be set here:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_repositories::{CacheMethod, Operator, RepositoryConfig, RepositoryServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(RepositoryServiceProvider);
        })
        .with_config(|config, _| {
            let repositories = config.section_mut::<RepositoryConfig>();

            repositories.cache.only = Some(vec![CacheMethod::All, CacheMethod::Paginate]);
            repositories.criteria.accepted_conditions.push(Operator::Between);
            repositories.criteria.params.search = "q".to_owned();
            repositories.generator.paths.repositories = "repositories/models".to_owned();
        })
}
```

## Usage

### Defining a repository

A repository is a [`Repository`] of one model. It holds what the PHP package's repository class declares: the fields a request may search (the PHP package's `$fieldSearchable`), the relations it may load, a validator, a presenter, the cache settings, and the criteria every read applies:

```rust
use laravel::model::{BelongsTo, HasMany, model};
use laravel_repositories::{Operator, Repository, RequestCriteria};

#[model]
pub struct User {
    pub id: i64,
    pub name: String,
}

#[model]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub body: String,
}

#[model]
pub struct Post {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub price: i64,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[has_many]
    pub comments: HasMany<Comment>,
}

pub fn posts() -> Repository<Post> {
    Repository::new()
        // `$fieldSearchable = ['id', 'title' => 'like', 'price' => 'between', 'user.name' => 'like']`
        .searchable("id", Post::id, Operator::Equals)
        .searchable("title", Post::title, Operator::Like)
        .searchable("price", Post::price, Operator::Between)
        .searchable_related("author.name", Post::user, User::name, Operator::Like)
        // The relations a request may load...
        .relation("comments", Post::comments)
        .push_criteria(RequestCriteria::new())
}

assert_eq!(posts().searchable_fields(), ["id", "title", "price", "author.name"]);
assert_eq!(posts().relation_names(), ["author", "comments"]);
```

A searchable field takes a typed column, so a search is read into the column's type: `search=price:100,500` compares numbers, and `search=id:abc` is a validation error. `searchable_related` declares the relation too, under the part of the name before the dot.

A repository is a value. Each method that changes it, such as `push_criteria`, `with` or `order_by`, returns a changed copy and leaves the one it was called on as it was. A repository shared between requests is therefore never changed by one of them, and a function such as `posts()` above can build it each time, or the container can hold one.

### The trait, the implementation and the binding

The PHP package's repositories come in pairs: an interface that controllers ask the container for, and an Eloquent class bound to it. `make:entity` writes the same pair. The trait derefs to the repository, so code that holds the trait has every method of `Repository<Post>`:

```rust
# use laravel::model::model;
# #[model] pub struct Post { pub id: i64, pub title: String }
use std::ops::Deref;

use laravel_repositories::{Operator, Repository, RequestCriteria};

/// The repository of posts.
pub trait PostRepository: Deref<Target = Repository<Post>> + Send + Sync {}

/// The posts, read and written through the `Post` model.
#[derive(Debug, Clone)]
pub struct PostRepositoryEloquent {
    repository: Repository<Post>,
}

impl PostRepositoryEloquent {
    #[must_use]
    pub fn new() -> Self {
        Self {
            repository: Repository::new()
                .searchable("id", Post::id, Operator::Equals)
                .searchable("title", Post::title, Operator::Like)
                .push_criteria(RequestCriteria::new()),
        }
    }
}

impl Default for PostRepositoryEloquent {
    fn default() -> Self {
        Self::new()
    }
}

impl Deref for PostRepositoryEloquent {
    type Target = Repository<Post>;

    fn deref(&self) -> &Repository<Post> {
        &self.repository
    }
}

impl PostRepository for PostRepositoryEloquent {}

/// Binds `PostRepository` to `PostRepositoryEloquent`.
#[laravel::container::singleton(as = dyn PostRepository)]
async fn post_repository() -> laravel::Result<PostRepositoryEloquent> {
    Ok(PostRepositoryEloquent::new())
}
```

Laravel finds the binding by its attribute. A handler then asks for the trait, and never names the implementation:

```rust,no_run
# use std::ops::Deref;
# use laravel::model::model;
# use laravel_repositories::Repository;
# #[model] pub struct Post { pub id: i64, pub title: String }
# pub trait PostRepository: Deref<Target = Repository<Post>> + Send + Sync {}
use laravel::prelude::*;

pub async fn show(posts: Inject<dyn PostRepository>, Params(id): Params<i64>) -> laravel::Result<Json<serde_json::Value>> {
    let post = posts.find(id).await?;

    Ok(Json(posts.present(&post)?))
}
```

The binding is a singleton: since a repository never changes, one instance serves every request. Add your own methods to the trait and its implementation; the methods of `Repository` return a `Repository<Post>`, so a chain such as `posts.push_criteria(..)` continues with them.

### Reading

Every read applies, in order, the clauses you chained (`with`, `order_by`, ...), the criteria, and the scope:

```rust,no_run
# use laravel::model::{BelongsTo, HasMany, model};
# use laravel_repositories::Repository;
# #[model] pub struct User { pub id: i64, pub name: String }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub approved: bool }
# #[model] pub struct Post { pub id: i64, pub user_id: i64, pub title: String, pub votes: i64, pub state_id: i64, pub country_id: i64,
#     #[belongs_to] pub user: BelongsTo<User>, #[has_many] pub comments: HasMany<Comment> }
# async fn example(posts: Repository<Post>) -> laravel::Result<()> {
let all = posts.all().await?;
let first = posts.order_by(Post::votes.desc()).first().await?;
let ten = posts.limit(10).await?;
let page = posts.paginate(25).await?;
let simple = posts.simple_paginate(None).await?;

let post = posts.find(1).await?; // a `404` when there's none
let by_user = posts.find_by_field(Post::user_id, 7).await?;
let some = posts.find_where_in(Post::id, [1, 2, 3]).await?;
let others = posts.find_where_not_in(Post::id, [4, 5]).await?;
let middling = posts.find_where_between(Post::votes, 10, 100).await?;

let count = posts.count().await?;
let popular = posts.count_where(Post::votes.gt(100)).await?;
let titles = posts.pluck(Post::title).await?;

let loaded = posts
    .with((Post::user, Post::comments))
    .with_count(Post::comments)
    .has(Post::comments)
    .where_has(Post::comments, Comment::approved.eq(true))
    .order_by(Post::title)
    .take(5)
    .all()
    .await?;

let sorted = posts.scope_query(|query| query.order_by(Post::votes.desc())).all().await?;
# Ok(()) }
```

`paginate` reads the page from the request's `page` parameter, keeps the request's other parameters in the page links, and holds `REPOSITORY_PAGINATION_LIMIT` models when it gets `None`.

`find_where` takes the framework's typed conditions, where the PHP package takes an array of conditions. `&` joins them, as the array does:

```rust,no_run
# use laravel::model::{HasMany, model};
# use laravel::time::civil::{Date, date};
# use laravel_repositories::Repository;
# #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub approved: bool }
# #[model] pub struct Post { pub id: i64, pub state_id: i64, pub country_id: i64, pub votes: i64, pub price: i64,
#     pub status: String, pub published_on: Date, #[has_many] pub comments: HasMany<Comment> }
# async fn example(posts: Repository<Post>) -> laravel::Result<()> {
use laravel::prelude::*;

let found = posts
    .find_where(
        Post::state_id.eq(10)
            & Post::country_id.eq(15)
            & Post::votes.gt(10)
            & Post::published_on.ge(date(2021, 7, 2))
            & Post::status.is_in(["draft", "published"])
            & !Post::price.between(10, 100)
            & Post::comments.exists_where(Comment::approved.eq(true)),
    )
    .await?;
# Ok(()) }
```

| PHP condition | Rust condition |
| --- | --- |
| `'state_id' => '10'` | `Post::state_id.eq(10)` |
| `['votes', '>', '10']` | `Post::votes.gt(10)`, and `lt`, `ge`, `le`, `ne` |
| `['published_on', 'DATE', '2021-07-02']` | `Post::published_on.eq(date(2021, 7, 2))`, or `Post::created_at.date().eq(..)` on a timestamp |
| `['published_on', 'DATE >=', '2021-07-02']` | `Post::published_on.ge(..)` |
| `['created_at', 'DAY', 2]`, `MONTH`, `YEAR` | `Post::created_at.day().eq(2)`, `.month()`, `.year()` |
| `['status', 'IN', [..]]`, `NOTIN` | `Post::status.is_in([..])`, `is_not_in` |
| `['price', 'BETWEEN', [10, 100]]`, `NOTBETWEEN` | `Post::price.between(10, 100)`, `!Post::price.between(..)` |
| `['votes', 'BETWEENCOLUMNS', ['min', 'max']]` | `Post::votes.between(Post::min, Post::max)` |
| `['comments', 'HAS', fn]`, `DOESNTHAVE` | `Post::comments.exists_where(..)`, `!Post::comments.exists_where(..)` |
| `[.., 'EXISTS', fn]` | `db::exists(query)` |
| `[.., 'RAW', 'votes > 1']` | `db::raw!("votes > 1")` |

To load a relation with clauses or nested relations, pass a closure that builds the eager load, because a read builds it again each time:

```rust,no_run
# use laravel::model::{BelongsTo, HasMany, Relation, model};
# use laravel_repositories::Repository;
# #[model] pub struct User { pub id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub user_id: i64, #[belongs_to] pub user: BelongsTo<User> }
# #[model] pub struct Post { pub id: i64, #[has_many] pub comments: HasMany<Comment> }
# async fn example(posts: Repository<Post>) -> laravel::Result<()> {
let posts = posts
    .with_eager(|| Post::comments.with(Comment::user).query(|comments| comments.limit(3)))
    .all()
    .await?;
# Ok(()) }
```

### Writing

A repository writes through the model, so the model's [hooks](https://laravel.com/rust/docs/models#hooks) run and its `Created`, `Updated` and `Deleted` events are dispatched, along with the repository's [own events](#events). The input is a [fill struct](https://laravel.com/rust/docs/models#fill-structs) that also derives `Serialize`, because the [validator](#validators) checks it as JSON:

```rust,no_run
# use laravel::model::{BelongsToMany, model};
# use laravel_repositories::{FirstOrNew, Repository};
# #[model] pub struct Tag { pub id: i64 }
# #[model] pub struct Post { pub id: i64, pub title: String, pub slug: String, pub votes: i64,
#     #[belongs_to_many] pub tags: BelongsToMany<Tag> }
use serde::Serialize;

#[laravel::input(fills = Post)]
#[validate(anyone)]
#[derive(Serialize)]
pub struct StorePost {
    #[validate(required, max_length(255))]
    pub title: String,
    #[validate(required)]
    pub slug: String,
    pub votes: i64,
}

# async fn example(posts: Repository<Post>, input: StorePost, edit: StorePost, values: StorePost, more: StorePost, new: StorePost) -> laravel::Result<()> {
let post = posts.create(input).await?;
let post = posts.update(edit, post.id).await?;
let post = posts.update_or_create(Post::slug.eq("hello"), values).await?;
let post = posts.first_or_create(Post::slug.eq("hello"), more).await?;

match posts.first_or_new(Post::slug.eq("draft"), new).await? {
    FirstOrNew::Found(post) => { /* it exists */ }
    FirstOrNew::New(create) => {
        let post = create.votes(1).await?; // the row is inserted here
    }
}

posts.delete(post.id).await?;
let deleted = posts.delete_where(Post::votes.lt(0)).await?;

let changes = posts.sync(post.id, Post::tags, [1, 2, 3]).await?;
let changes = posts.sync_without_detaching(post.id, Post::tags, [4]).await?;
# Ok(()) }
```

Some writes look the model up through the repository, as in the PHP package: `delete` and `sync` apply the criteria and the scope, `update` applies only the scope, and `delete_where` deletes with one statement, applying the scope and no criteria. A model that isn't found is a `404`. `delete_where` deletes rows without loading them, so it runs no model hooks or events, as the framework's query `delete` doesn't.

`first_or_create`, `first_or_new` and `update_or_create` need a condition that is always there, as a model's own `first_or_create` does: an optional one, such as `Post::slug.eq_if_some(slug)`, doesn't compile. `delete_where` takes any condition a query's `filter` takes. One that isn't there leaves the statement without a filter, so it deletes every model in the scope.

`first_or_new` returns the model's create builder when no row matches, which inserts nothing until you await it. Unlike `first_or_create`, it doesn't copy the condition's comparisons into the create, so the values set every column the row needs.

An input for a partial update holds [`Sometimes`](https://laravel.com/rust/docs/validation#fields-a-request-may-leave-out) fields, which the framework doesn't serialize. Mark them with [`sometimes::serialize`], and a field the request left out is left out of the JSON too:

```rust
use laravel::validation::Sometimes;
use serde::Serialize;

#[laravel::input]
#[derive(Serialize)]
pub struct EditPost {
    #[serde(skip_serializing_if = "Sometimes::is_missing", serialize_with = "laravel_repositories::sometimes::serialize")]
    pub title: Sometimes<String>,
}
```

### Criteria

A criterion is a reusable change to a repository's query, such as "only the signed-in user's posts". Implement [`Criterion`] for it, or write `make:criteria Published`:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Post { pub id: i64, pub user_id: i64, pub published: bool }
use laravel::db::Builder;
use laravel_repositories::{Criterion, Repository};

pub struct OwnedBy(pub i64);

impl Criterion<Post> for OwnedBy {
    fn apply(&self, query: Builder<Post>, _repository: &Repository<Post>) -> laravel::Result<Builder<Post>> {
        Ok(query.filter(Post::user_id.eq(self.0)))
    }
}

# async fn example(posts: Repository<Post>) -> laravel::Result<()> {
let mine = posts.push_criteria(OwnedBy(7));
let published = mine.push_criteria(|query: Builder<Post>| query.filter(Post::published.eq(true)));

let posts = published.all().await?;
let all_of_mine = published.pop_criteria::<OwnedBy>().all().await?;
let everything = published.skip_criteria(true).all().await?;
let none_pushed = published.reset_criteria();
assert_eq!(published.get_criteria().len(), 2);

// Only this criterion, without the pushed ones...
let owned = published.get_by_criteria(OwnedBy(9)).await?;
# Ok(()) }
```

A criterion may return an error, which the read returns instead of running: `RequestCriteria` returns validation errors this way. A closure from a query to a query is a criterion too. Pushed criteria apply to every read until they are popped; `pop_criteria` removes them by type.

### RequestCriteria

[`RequestCriteria`] searches, filters, sorts and loads relations as the query string asks. `RequestCriteria::new()` reads the request that is current when a read applies it, so a repository may push it once, as the PHP package's repositories do in `boot`. `RequestCriteria::from_query("search=..")` reads a given string instead, and a handler may also take `RequestCriteria` as an argument.

| Parameter | Example | What it does |
| --- | --- | --- |
| `search` | `John`, `name:John;email:john@example.com` | Searches every searchable field for the value, or each named field for its own value |
| `searchFields` | `name:like;email:=` | Searches only these fields, with these conditions |
| `searchJoin` | `and` | Requires every field to match, instead of any |
| `filter` | `id;name` | Keeps only these columns in what [`present`](#presenters-and-transformers) returns |
| `orderBy` | `name;created_at`, `author\|name` | Sorts by searchable fields, or by a related model's column |
| `sortedBy` | `desc`, `desc;asc` | The direction of each sort; one direction serves every sort |
| `with` | `author;comments` | Loads declared relations |
| `withCount` | `comments` | Counts declared relations |
| `include` | `author,comments.author` | Asks the presenter for [includes](#presenters-and-transformers) |

With the repository of [Defining a repository](#defining-a-repository), these requests read as follows:

```text
/posts?search=rust                      title like %rust%, or id = rust (skipped: not a number), ...
/posts?search=title:rust;id:4           title like %rust% or id = 4
/posts?search=title:rust;id:4&searchJoin=and
/posts?search=rust&searchFields=title:= title = 'rust'
/posts?search=price:100,500             price between 100 and 500
/posts?search=author.name:Taylor        posts whose author's name contains Taylor
/posts?orderBy=price;id&sortedBy=desc;asc
/posts?orderBy=author|name&sortedBy=desc
/posts?filter=id;title&with=comments&withCount=comments
```

A list parameter is separated by `;`, or sent as an array: `searchFields[]=title&searchFields[]=id`. A value for every field (`search=rust`) applies to each field whose type it fits, except `in` and `between` fields; a field it doesn't fit can't match. An entry `field:value` names a field only when `field` is searchable, so `search=12:30` searches for `12:30`. With `like`, the value matches anywhere in the field, ignoring case, and `%` and `_` in it match only themselves. `=` compares as the database does: it ignores case with MySQL's default collations, and not on PostgreSQL or SQLite.

A relation in `orderBy` is a declared relation, by its name or its table, as in the PHP package's `posts|title`. The join's keys are the relation's own foreign key, or the ones the parameter names: `author:user_id|name`, `author:user_id,id|name`. The column must be searchable through that relation (`author.name` above).

The request may name only what the repository declares: searchable fields in `search`, `searchFields` and `orderBy`, the model's columns in `filter`, and declared relations in `with`, `withCount` and `orderBy`. Each value is read into its column's type and bound, never written into the SQL. Anything else is a validation error, which answers an API client with a `422` that lists each parameter's errors, rather than the database errors the PHP package can run into:

```json
{
    "message": "The orderBy parameter names `password`, which isn't searchable. (and 1 more error)",
    "errors": {
        "orderBy": ["The orderBy parameter names `password`, which isn't searchable."],
        "sortedBy": ["The sortedBy parameter must be asc or desc, not `up`."]
    }
}
```

A list parameter has at most 50 entries, and an `in` search at most 1000 values. The conditions `searchFields` may ask for are `=`, `like` and `in` unless `REPOSITORY_CRITERIA_ACCEPTED_CONDITIONS` says otherwise; a searchable field's own condition may be any [`Operator`]: `=`, `!=`, `<`, `<=`, `>`, `>=`, `like`, `in` or `between`.

### Caching reads

Make a repository cacheable, as the PHP package's `CacheableRepository` trait does, and turn the cache on with `REPOSITORY_CACHE_ENABLED=true`. The cache holds the models as JSON, so the model derives `Deserialize` too:

```rust,no_run
use laravel::model::model;
use laravel_repositories::{CacheMethod, Repository};

#[model]
#[derive(serde::Deserialize)]
pub struct Post {
    pub id: i64,
    pub title: String,
}

# async fn example() -> laravel::Result<()> {
let posts = Repository::<Post>::new()
    .cacheable()
    .cache_minutes(90) // instead of REPOSITORY_CACHE_MINUTES
    .cache_except([CacheMethod::Find]);

let all = posts.all().await?; // runs the query
let all = posts.all().await?; // reads the cache
let fresh = posts.skip_cache(true).all().await?;
posts.clear_cache().await?;
# Ok(()) }
```

The reads of `all`, `paginate`, `find`, `find_by_field`, `find_where` and `get_by_criteria` are cached, as in the PHP package, and `?skipCache=true` makes a request skip the cache. `simple_paginate` isn't cached: the framework offers no way to rebuild a simple page from the cache.

A read's key covers what decides its models: the method, the SQL, its bindings and any text that Laravel embeds for it, the relations it loads and counts, and each criterion's [`Criterion::cache_key`]. Criteria, scopes and `with_eager` loads written as closures are named by where they are written, as the PHP package names a closure by its code; when a closure loads relations depending on a value it captures, skip the cache for that read. Loaded relations and counts come back from the cache with the models.

A create, an update, a delete or a sync through any repository of a model clears every cached read of that model, as the `REPOSITORY_CACHE_CLEAN_*` settings say. Each model has a generation in the cache, a token that every key of its reads includes; clearing replaces the token, so the old reads are never read again and expire on their own. With the `memory` store each process has its own cache, so a write in one process clears only that process's reads; use the `database` or `redis` store to share the cache and its clearing between servers and workers. Writes that don't go through a repository, such as `update!` on a model, don't clear the cache.

### Validators

A validator holds the rules a repository's writes must pass, the counterpart of the PHP package's `LaravelValidator`. Its rules are the framework's own [`Rules`](https://laravel.com/rust/docs/validation), so a failed write answers like any failed validation: a `422` with the errors for an API client. Write one with `make:validator Post`, or implement [`Validator`]:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Post { pub id: i64, pub title: String, pub slug: String }
use laravel::validation::{DatabaseRules, Rule, Rules};
use laravel_repositories::{Action, Repository, Validator};

pub struct PostValidator;

impl Validator<Post> for PostValidator {
    fn rules(&self, action: Action<'_, Post>) -> Rules {
        let slug = match action {
            Action::Create => Rule::unique(Post::slug),
            Action::Update(id) => Rule::unique(Post::slug).ignore(*id),
        };

        Rules::new()
            .field("title", [Rule::required(), Rule::min_length(3)])
            .field("slug", (Rule::required(), slug))
    }
}

let posts = Repository::<Post>::new().validator(PostValidator);
```

`create` and `update_or_create` check the create rules, and `update` the update rules, which get the updated model's key so that `unique` can ignore its row, as the PHP package's `setId` does. A closure from an [`Action`] to `Rules` does the same, as the PHP package's `$rules` property: `Repository::new().rules(|action| ..)`. To check input without a repository, call [`validate`]`(&PostValidator, Action::Create, &input)`.

### Presenters and transformers

`present` turns results into JSON: a model, a `Vec` or slice of models, or a page. The PHP package's reads return the presenter's output; here reads return models, which you may still change, and `present` makes the JSON when you're ready.

A transformer turns one model into JSON, and a presenter wraps the transformed results as the PHP package's Fractal presenter does. Write both with `make:presenter Post`:

```rust
# use laravel::model::{BelongsTo, model};
# #[model] pub struct User { pub id: i64, pub name: String }
# #[model] pub struct Post { pub id: i64, pub user_id: i64, pub title: String, #[belongs_to] pub user: BelongsTo<User> }
use laravel_repositories::{FractalPresenter, Repository, Scope, Transformer};
use serde_json::{Value, json};

pub struct UserTransformer;

impl Transformer<User> for UserTransformer {
    fn transform(&self, user: &User) -> Value {
        json!({ "id": user.id, "name": user.name })
    }
}

pub struct PostTransformer;

impl Transformer<Post> for PostTransformer {
    fn transform(&self, post: &Post) -> Value {
        json!({ "id": post.id, "title": post.title })
    }

    fn available_includes(&self) -> &[&'static str] {
        &["author"]
    }

    fn include(&self, name: &str, post: &Post, scope: &Scope<'_>) -> laravel::Result<Option<Value>> {
        match (name, post.user.try_loaded()) {
            ("author", Some(user)) => Ok(Some(scope.item(user, &UserTransformer)?)),
            _ => Ok(None),
        }
    }
}

pub struct PostPresenter;

impl FractalPresenter<Post> for PostPresenter {
    type Transformer = PostTransformer;

    fn transformer(&self) -> PostTransformer {
        PostTransformer
    }
}

let posts = Repository::<Post>::new().presenter(PostPresenter);
```

A page presents as Fractal's `DataArraySerializer` writes it, and `?include=author` with `?with=author` adds each post's author:

```json
{
    "data": [
        { "id": 1, "title": "Hello", "author": { "data": { "id": 7, "name": "Taylor" } } }
    ],
    "meta": {
        "pagination": {
            "total": 31,
            "count": 15,
            "per_page": 15,
            "current_page": 1,
            "total_pages": 3,
            "links": { "next": "https://example.com/api/posts?with=author&include=author&page=2" }
        }
    }
}
```

An item is `{"data": {..}}` and a list `{"data": [..]}`. With `REPOSITORY_FRACTAL_SERIALIZER=array`, an item and an included item aren't wrapped. A simple page's `pagination` has no `total` or `total_pages`.

`include` builds an include with `scope.item`, `scope.collection` or `scope.null`, which wrap it as the rest of the presentation and add its own includes, so `?include=comments.author` nests. `available_includes` lists what a client may ask for, `default_includes` what every presentation gets, and an include nobody offers is left out, as in Fractal. Relations are never loaded behind your back in Laravel Rust, so `include` reads relations that the read loaded, with `with` or `?with=`, and leaves an include out when its relation isn't loaded.

A model may present itself instead: implement [`Transformable`] for it (the default serializes the model) and use [`ModelPresenter`], the PHP package's `ModelFractalPresenter`.

Without a presenter, or with `skip_presenter(true)`, `present` returns each model's own JSON, and a page keeps the framework's paginator JSON. `?filter=id;title` and `visible([..])` keep only the columns they name, and `hidden([..])` leaves its columns out; loaded relations and counts stay.

### Events

A repository dispatches these events on the framework's [event bus](https://laravel.com/rust/docs/events), besides the model's own:

| Event | When | Carries |
| --- | --- | --- |
| `RepositoryEntityCreating<M>` | Before `create` and `update_or_create` write | The input as JSON, in `attributes` |
| `RepositoryEntityCreated<M>` | After `create`, and `update_or_create` when it created | The model |
| `RepositoryEntityUpdating<M>` | Before `update` writes | The model as it was |
| `RepositoryEntityUpdated<M>` | After `update`, and `update_or_create` when it updated | The model |
| `RepositoryEntityDeleting<M>` | Before `delete` and `delete_where` | The model, or `None` for `delete_where` |
| `RepositoryEntityDeleted<M>` | After them | The model or `None`, and how many rows were deleted |

Each carries the repository's name too, the model's unless [`Repository::named`] set another. A listener names the model:

```rust
# use laravel::model::model;
# #[model] pub struct Post { pub id: i64 }
use laravel::event::{Event, listener};
use laravel_repositories::events::RepositoryEntityCreated;

#[listener]
pub async fn announce_post(event: Event<RepositoryEntityCreated<Post>>) -> laravel::Result<()> {
    println!("{} created post {}", event.repository, event.model.id);

    Ok(())
}
```

### Generators

| Command | Writes |
| --- | --- |
| `make:entity Post` | Asks whether to write a presenter, a validator and handlers, then runs `make:repository` and `make:bindings` |
| `make:repository Post` | The migration, the model, the `PostRepository` trait and `PostRepositoryEloquent` |
| `make:bindings Post` | The container binding of `PostRepository` to `PostRepositoryEloquent` |
| `make:criteria Published` | `PublishedCriteria`, a criterion for any model |
| `make:validator Post` | `PostValidator` |
| `make:presenter Post` | `PostPresenter`, and `PostTransformer` when it doesn't exist |
| `make:transformer Post` | `PostTransformer` |
| `make:rest-controller Post` | The `posts` handlers: `index`, `store`, `show`, `update` and `destroy`, and their inputs |
| `repository:stubs` | Copies the stubs into `stubs/repositories`, to change what the commands write |

```shell
laravel make:entity Post \
    --fillable="title:string,body:text:nullable,votes:integer:default(0),slug:string:unique" \
    --rules="title=>required|min:3, slug=>required|unique, body=>nullable|max:2000" \
    --presenter --validator --controller
```

`--fillable` takes the PHP package's `name:type:modifier` syntax: the types of the schema builder in either spelling (`bigInteger` or `big_integer`, `decimal(8,2)`, `foreignId`, `timestamp`, `json`, `uuid` and the others), and the modifiers `nullable`, `unique`, `index`, `unsigned` and `default(..)`. A column without a type is a string. `--rules` takes the PHP package's `field=>rule|rule:argument` syntax and turns each rule into its `Rule`: `required`, `in:a,b` as `one_of`, `unique` as `Rule::unique(Post::slug)` (which ignores the updated row on update), and the others. `min`, `max`, `between` and `size` measure what they measure in Laravel: a number with `integer`, `numeric` or `decimal` among the field's rules (`min_value`), a list with `array` (`min_items`), a file's kilobytes with `file` or `image`, and the length of a string otherwise (`min_length`). `integer`, `numeric`, `boolean` and `array` add no rule of their own, because the input's field types check them. A rule with no counterpart is left as a comment in the validator. `--validator`, `--presenter` and `--controller` answer the questions; `--validator=no` declines. `--force` overwrites, and `--skip-migration` and `--skip-model` leave those out.

The files go to `src/models`, `src/repositories`, `src/validators`, `src/presenters`, `src/transformers`, `src/criteria` and `src/http/handlers`, and each module is declared as it's written: `mod post; pub use post::Post;` in `src/models/mod.rs`, and `pub mod repositories;` in `src/lib.rs`. `make:repository Blog/Post` writes into a `blog` module of each. The migration goes to `database/migrations`. The repository declares the key and the columns of `--fillable` as searchable, text with `like`, pushes `RequestCriteria`, and gets the validator and the presenter that `make:entity` writes with it. The bindings go to `src/repositories/bindings.rs`. The handlers' input for a create may leave out a column that has a default, as a `Sometimes` field, and their input for an update takes every column. Add their routes to `src/routes/api.rs`, as the top of their file shows. A command that fails part of the way, such as on a file that exists, puts the files it wrote before the error back as they were.

<a name="customising-the-stubs"></a>
To change what the commands write, run `repository:stubs`, set `REPOSITORY_GENERATOR_STUBS_PATH=stubs/repositories`, and edit the stubs there; a stub you delete comes from the crate again. A stub is Rust with placeholders such as `$CLASS$` and `$MODEL$`.

## Testing your application

Repositories are queries, so test them as you test your other queries, in tests that [`refresh_database`](https://laravel.com/rust/docs/testing#refreshing-the-database). `RequestCriteria::from_query` runs a query string without a request, and the framework's `event::fake()` records the repository's events. This test makes its own table in SQLite, so that it runs as it is, in a file such as `tests/repositories.rs`; yours would get the table from your migrations. It needs the `database-sqlite` feature of `laravel-rust`; with only another driver, set `DB_CONNECTION` and `DATABASE_URL` in `app()` to a test database of yours instead:

```rust,test_harness
use laravel::Application;
use laravel::db;
use laravel::event;
use laravel::model::{Fill, model};
use laravel_repositories::events::RepositoryEntityCreated;
use laravel_repositories::{Operator, Repository, RequestCriteria};
use serde::Serialize;

#[model]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub votes: i64,
}

#[derive(Serialize, Fill)]
#[fills(Post)]
pub struct NewPost {
    pub title: String,
    pub votes: i64,
}

fn posts() -> Repository<Post> {
    Repository::new()
        .searchable("title", Post::title, Operator::Like)
        .searchable("votes", Post::votes, Operator::Equals)
}

fn database() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("repositories-readme-{}.sqlite", std::process::id()))
}

fn app() -> Application {
    let _ = std::fs::remove_file(database());

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", format!("sqlite://{}?mode=rwc", database().display()))
        .create()
}

#[laravel::test(app = app)]
async fn a_request_searches_and_sorts_the_posts() -> laravel::Result<()> {
    db::default_connection()?
        .schema()
        .create("posts", |table| {
            table.id();
            table.string("title");
            table.integer("votes");
        })
        .await?;
    let events = event::fake();

    for (title, votes) in [("Rust repositories", 3), ("Laravel criteria", 9), ("Rust caching", 5)] {
        posts().create(NewPost { title: title.to_owned(), votes }).await?;
    }
    events.assert_dispatched_times::<RepositoryEntityCreated<Post>>(3);

    let found = posts()
        .push_criteria(RequestCriteria::from_query("search=rust&orderBy=votes&sortedBy=desc"))
        .all()
        .await?;
    let titles: Vec<&str> = found.iter().map(|post| post.title.as_str()).collect();
    assert_eq!(titles, ["Rust caching", "Rust repositories"]);

    let error = posts()
        .push_criteria(RequestCriteria::from_query("orderBy=password"))
        .all()
        .await
        .unwrap_err();
    assert_eq!(error.status(), 422);

    let _ = std::fs::remove_file(database());
    Ok(())
}
```

## Coming from the PHP package

| prettus/l5-repository | laravel-repositories |
| --- | --- |
| `class PostRepository extends BaseRepository` with `model()` | `Repository::<Post>::new()`, or the trait and `PostRepositoryEloquent` that `make:entity` writes |
| `App::bind(PostRepository::class, PostRepositoryEloquent::class)` | `#[laravel::container::singleton(as = dyn PostRepository)]`, which `make:bindings` writes |
| `protected $fieldSearchable = ['name' => 'like', 'email']` | `.searchable("name", User::name, Operator::Like).searchable("email", User::email, Operator::Equals)` |
| `'product.name'` in `$fieldSearchable` | `.searchable_related("product.name", Post::product, Product::name, ..)` |
| `boot()` with `$this->pushCriteria(..)` | `.push_criteria(..)` where the repository is built |
| `all()`, `get()`, `first()`, `limit($n)` | `all()`, `get()`, `first()`, `limit(n)` |
| `paginate($limit)`, `simplePaginate($limit)` | `paginate(limit)`, `simple_paginate(limit)`, with `None` for the configured limit |
| `find($id)` | `find(id)`, a `404` when missing |
| `findByField('country_id', 15)` | `find_by_field(Post::country_id, 15)` |
| `findWhere([...])` | `find_where(condition)`, [with typed conditions](#reading) |
| `findWhereIn`, `findWhereNotIn`, `findWhereBetween` | `find_where_in`, `find_where_not_in`, `find_where_between(column, low, high)` |
| `create($attributes)`, `update($attributes, $id)` | `create(input)`, `update(input, id)`, with a fill struct that derives `Serialize` |
| `updateOrCreate($attributes, $values)` | `update_or_create(condition, values)` |
| `firstOrCreate($attributes)`, `firstOrNew($attributes)` | `first_or_create(condition, values)`, `first_or_new(condition, values)` |
| `delete($id)`, `deleteWhere([...])` | `delete(id)`, `delete_where(condition)` |
| `count($where)`, `pluck($column)` | `count()`, `count_where(condition)`, `pluck(column)` |
| `sync($id, 'tags', $ids)`, `syncWithoutDetaching` | `sync(id, Post::tags, ids)`, `sync_without_detaching` |
| `with(['state'])`, `withCount`, `has`, `whereHas` | `with(Post::state)`, `with_count`, `has`, `where_has(relation, condition)`, and `with_eager(..)` |
| `orderBy('title', 'desc')`, `take($n)` | `order_by(Post::title.desc())`, `take(n)` |
| `scopeQuery(fn)`, `resetScope()` | `scope_query(fn)`, `reset_scope()` |
| `hidden([..])`, `visible([..])` | `hidden([..])`, `visible([..])`, which change what `present` returns |
| `pushCriteria`, `popCriteria`, `getCriteria`, `skipCriteria`, `resetCriteria`, `getByCriteria` | `push_criteria`, `pop_criteria::<C>()`, `get_criteria`, `skip_criteria`, `reset_criteria`, `get_by_criteria` |
| `CriteriaInterface::apply($model, $repository)` | `Criterion::apply(&self, query, repository)` |
| `RequestCriteria` | `RequestCriteria::new()` |
| `CacheableInterface` and `use CacheableRepository` | `.cacheable()` |
| `$cacheMinutes`, `$cacheOnly`, `$cacheExcept`, `skipCache()` | `cache_minutes(..)`, `cache_only([..])`, `cache_except([..])`, `skip_cache(true)` |
| `LaravelValidator` with `$rules` for `RULE_CREATE` and `RULE_UPDATE` | `impl Validator<Post>`, matching on `Action::Create` and `Action::Update(id)` |
| `$rules` on the repository | `.rules(\|action\| ..)` |
| `ValidatorException` | The framework's validation error: a `422` |
| `FractalPresenter` with `getTransformer()` | `impl FractalPresenter<Post>` with `transformer()` |
| `TransformerAbstract` with `transform()` and `include{Name}()` | `impl Transformer<Post>` with `transform` and `include` |
| `Transformable`, `TransformableTrait`, `ModelFractalPresenter` | `Transformable` (its default serializes the model), `ModelPresenter` |
| `setPresenter(..)`, `skipPresenter()`, `parserResult` | `presenter(..)`, `skip_presenter(true)`, `present(&data)` |
| `RepositoryEntityCreated` and the other events | The same names, generic over the model |
| `config/repository.php` | `RepositoryConfig` and the `REPOSITORY_*` variables |
| `php artisan make:entity` and the other generators | `laravel make:entity` and the others, plus `repository:stubs` |

Some things work differently:

- The request may only name what the repository declares. In PHP, `orderBy` and `filter` take any column, `with` any relation, and a mistake is a database error; here it is a `422`. `orderBy` takes searchable fields only, so declare `id` searchable to sort by it.
- A search value is read into the column's type and bound. `like` matches `%` and `_` literally. A `field:value` pair names a field only when the field is searchable, so a value may hold a colon.
- Reads return models, and `present` makes the JSON; in PHP, a repository with a presenter returns the presenter's output from every read.
- A repository is a value: its methods return a changed copy, so there is nothing to reset after a read.
- The cache is cleared by a per-model generation token, for every repository of the model, and the cache keys include the relations a read loads, which the PHP package's keys leave out. `REPOSITORY_CACHE_CLEAN_ON_*` take effect; the PHP listener reads them under the wrong names (`created` instead of `create`), so they never do there.
- `update_or_create` dispatches `RepositoryEntityCreated` when it creates. The PHP package dispatches `RepositoryEntityUpdated` either way.
- The validator checks the input as its JSON, not the model's attributes after a fill.
- A searchable field's condition is one of `=`, `!=`, `<`, `<=`, `>`, `>=`, `like`, `in` and `between`. `like` ignores case on every database, as the framework's `like` does: PostgreSQL compares with `ilike`, MySQL's default collations ignore case, and SQLite ignores the case of ASCII letters. So `ilike` is read as `like`. In the PHP package, `like` tells case apart on PostgreSQL.
- `make:criteria Published` writes `PublishedCriteria`; PHP writes `PublishedCriteria` too, but `make:criteria PublishedCriteria` writes `PublishedCriteriaCriteria` there, and only `PublishedCriteria` here.

Not carried over: `lists` (the old name of `pluck`) and `pluck`'s key column; the model's own presenter (`Presentable` and `PresentableTrait`), since a model holds only its columns; Fractal's JSON API serializer, include parameters such as `comments:limit(5|1)` and excludes; the controller's HTML views, since the generated handlers answer JSON; the Lumen provider. `simple_paginate` isn't cached.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run repositories inside a booted Laravel Rust application on SQLite, with requests through the router, the cache, the event fake and the generators:

```shell
cargo test -p laravel-repositories
cargo clippy -p laravel-repositories --all-targets -- -D warnings
```

The crate has been run on SQLite only. The SQL it builds is the framework's, and the joins of `orderBy` are plain left joins, but PostgreSQL and MySQL haven't been tried. If something reads differently there, please open an issue.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
