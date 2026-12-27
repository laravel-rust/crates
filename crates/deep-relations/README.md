# Deep relations for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-deep-relations.svg)](https://crates.io/crates/laravel-deep-relations)
[![Documentation](https://docs.rs/laravel-deep-relations/badge.svg)](https://docs.rs/laravel-deep-relations)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Relations of [Laravel Rust](https://laravel.com/rust) models through any number of tables. The framework's `#[has_many_through]` takes two steps; a deep relation takes as many as your schema has, and they may be has-many, belongs-to, many-to-many and polymorphic steps in any order. A country's comments, through its users and their posts:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Country { pub id: i64, pub name: String }
# #[model] pub struct User { pub id: i64, pub country_id: i64 }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub body: String }
use laravel_deep_relations::HasManyDeep;

impl Country {
    pub fn comments() -> HasManyDeep<Country, Comment> {
        HasManyDeep::new("comments")
            .has_many(User::country_id)
            .has_many(Post::user_id)
            .has_many(Comment::post_id)
    }
}

# async fn example(country: Country) -> laravel::Result<()> {
// One country's comments...
let comments = Country::comments().get(&country).await?;

// Every country's comments, with one query...
let countries = Country::all().await?;
let comments = Country::comments().load(&countries).await?;

// The countries that have comments...
let commented = Country::query().filter(Country::comments().exists()).get().await?;
# Ok(()) }
```

It also does the inverse, a model's ancestor through the models it belongs to, such as a comment's country.

This one crate is the counterpart of two PHP packages by Jonas Staudenmeir, [staudenmeir/eloquent-has-many-deep](https://github.com/staudenmeir/eloquent-has-many-deep) and [staudenmeir/belongs-to-through](https://github.com/staudenmeir/belongs-to-through). Their usual crate names, `laravel-has-many-deep` and `laravel-belongs-to-through`, are held by placeholders on crates.io, so both live here.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
- [Usage](#usage)
    - [Defining a deep relation](#defining-a-deep-relation)
    - [Steps](#steps)
    - [Custom keys](#custom-keys)
    - [Has one deep](#has-one-deep)
    - [Belongs to through](#belongs-to-through)
    - [Reversing a relation](#reversing-a-relation)
    - [One parent's related models](#one-parents-related-models)
    - [Loading for a list of parents](#loading-for-a-list-of-parents)
    - [Constraining a load](#constraining-a-load)
    - [Join table and intermediate columns](#join-table-and-intermediate-columns)
    - [Conditions on intermediate tables](#conditions-on-intermediate-tables)
    - [Filtering parents by related rows](#filtering-parents-by-related-rows)
    - [Counting related rows](#counting-related-rows)
    - [Table aliases](#table-aliases)
    - [Unique results](#unique-results)
    - [Soft deletes](#soft-deletes)
    - [What the ORM doesn't let a crate do](#what-the-orm-doesnt-let-a-crate-do)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with the driver of your database enabled: the `database-sqlite`, `database-postgres` or `database-mysql` feature of `laravel-rust`
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-deep-relations@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- SQLite, PostgreSQL or MySQL. The crate is tested on SQLite (as Laravel Rust bundles it), PostgreSQL 16 and MySQL 8.0. MariaDB isn't tested.

## Installation

Add the crate to your application:

```shell
cargo add laravel-deep-relations
```

The crate uses your application's database driver and doesn't choose one. If `laravel-rust` in your `Cargo.toml` has none of the three features yet, enable the one for your database:

```shell
cargo add laravel-rust --features database-sqlite
```

Without a driver, the build stops inside `laravel-rust-database` with errors such as ``non-exhaustive patterns: type `&mut DriverConn` is non-empty``.

The example in [Join table and intermediate columns](#join-table-and-intermediate-columns) derives `serde::Serialize` for a struct of its own, so that the struct can go in a response. That takes `serde` with its `derive` feature:

```shell
cargo add serde --features derive
```

There is no service provider to register. A deep relation is a function on your model that returns a [`HasManyDeep`], a [`HasOneDeep`] or a [`BelongsToThrough`], and the crate's queries run on your application's database connections.

## Configuration

The crate needs no configuration and reads no `.env` variables. Its queries run on the related model's connection: the one `#[model(connection = "..")]` names, or the default connection, or the one [`db::using_connection`](https://laravel.com/rust/docs/database) selects around the call.

## Usage

### Defining a deep relation

Write a function on the parent model that starts with `new` and adds one step for each table on the way to the related model. Each step names the typed columns that `#[model]` generates, so the compiler checks that two joined columns have the same type, and that a column of the current model, such as the foreign key of a `belongs_to` step, belongs to the model the previous step reached:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Country { pub id: i64 }
# #[model] pub struct User { pub id: i64, pub country_id: i64 }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64 }
use laravel_deep_relations::HasManyDeep;

impl Country {
    /// Country → has many → User → has many → Post → has many → Comment.
    pub fn comments() -> HasManyDeep<Country, Comment> {
        HasManyDeep::new("comments")
            .has_many(User::country_id)
            .has_many(Post::user_id)
            .has_many(Comment::post_id)
    }
}
```

`new` takes the relation's name, which [`nest`](#loading-for-a-list-of-parents) puts the related models under in a response. Name it as you name the function.

### Steps

| Step | From the current model `C` to `N` | Example |
| --- | --- | --- |
| `has_many(foreign)` | `N`'s `foreign` column holds `C`'s key | `.has_many(Post::user_id)` |
| `has_one(foreign)` | The same, for a `#[has_one]` relation | `.has_one(Profile::user_id)` |
| `belongs_to(foreign, owner)` | `C`'s `foreign` column holds `N`'s `owner` column | `.belongs_to(Post::user_id, User::id)` |
| `belongs_to_many::<N>(pivot)` | A join table holds both keys | `.belongs_to_many::<Role>(Pivot::new())` |
| `morph_many(type, id)` | `N`'s `type` and `id` columns hold `C`'s morph name and key | `.morph_many(Like::likeable_type, Like::likeable_id)` |
| `morph_one(type, id)` | The same, for a `#[morph_one]` relation | `.morph_one(Image::imageable_type, Image::imageable_id)` |
| `morph_to(type, id, key)` | `C`'s `type` and `id` columns hold `N`'s morph name and `key` | `.morph_to(Like::likeable_type, Like::likeable_id, Post::id)` |
| `morph_to_many::<N>(pivot)` | A join table holds `C`'s morph name and key, and `N`'s key | `.morph_to_many::<Tag>(MorphPivot::new("taggables", "taggable"))` |
| `morphed_by_many::<N>(pivot)` | A join table holds `C`'s key, and `N`'s morph name and key | `.morphed_by_many::<Post>(MorphPivot::new("taggables", "taggable"))` |

The steps mix freely. A user's permissions through the `role_user` join table and the roles; a user's tags through the posts and the polymorphic `taggables` table; and the authors of the posts that carry a tag:

```rust,no_run
# use laravel::model::{MorphType, model, morph};
# #[model] pub struct User { pub id: i64 }
# #[model] pub struct Role { pub id: i64 }
# #[model] pub struct Permission { pub id: i64, pub role_id: i64 }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Tag { pub id: i64 }
# #[model] pub struct Video { pub id: i64 }
# #[morph] pub enum Likeable { Post(Post), Video(Video) }
# #[model] pub struct Like { pub id: i64, pub likeable_type: MorphType<Likeable>, pub likeable_id: i64 }
use laravel_deep_relations::{HasManyDeep, MorphPivot, Pivot};

impl User {
    /// User → many to many → Role → has many → Permission.
    pub fn permissions() -> HasManyDeep<User, Permission> {
        HasManyDeep::new("permissions")
            .belongs_to_many::<Role>(Pivot::new())
            .has_many(Permission::role_id)
    }

    /// User → has many → Post → morph many → Like.
    pub fn post_likes() -> HasManyDeep<User, Like> {
        HasManyDeep::new("post_likes")
            .has_many(Post::user_id)
            .morph_many(Like::likeable_type, Like::likeable_id)
    }

    /// User → has many → Post → morph to many → Tag.
    pub fn post_tags() -> HasManyDeep<User, Tag> {
        HasManyDeep::new("post_tags")
            .has_many(Post::user_id)
            .morph_to_many::<Tag>(MorphPivot::new("taggables", "taggable"))
    }
}

impl Tag {
    /// Tag → morphed by many → Post → belongs to → User.
    pub fn post_authors() -> HasManyDeep<Tag, User> {
        HasManyDeep::new("post_authors")
            .morphed_by_many::<Post>(MorphPivot::new("taggables", "taggable"))
            .belongs_to(Post::user_id, User::id)
    }
}
```

A polymorphic step compares the type column with the model's morph name, its snake-case struct name or the name `#[model(morph = "..")]` gives it, so a video's likes never show up among a post's likes with the same key.

[`Pivot`] names a join table the way `#[belongs_to_many]` does: the two models' snake-case names in alphabetical order (`role_user`), with columns named after the models (`user_id`, `role_id`). [`MorphPivot`] takes the table and the morph name, whose `_type` and `_id` columns it reads, and names the other column after the model on the side that isn't polymorphic (`tag_id` for `Tag`).

### Custom keys

Each step's columns are its keys, so a step that doesn't follow the conventions names its columns:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Customer { pub id: i64, pub email: String }
# #[model] pub struct Order { pub id: i64, pub customer_email: String }
# #[model] pub struct LineItem { pub id: i64, pub order_number: i64 }
# #[model] pub struct Member { pub id: i64 }
# #[model] pub struct Team { pub id: i64, pub uuid: String }
use laravel_deep_relations::{HasManyDeep, Pivot};

impl Customer {
    /// The orders hold the customer's email rather than their key.
    pub fn line_items() -> HasManyDeep<Customer, LineItem> {
        HasManyDeep::new("line_items")
            .has_many_on(Order::customer_email, Customer::email)
            .has_many_on(LineItem::order_number, Order::id)
    }
}

impl Member {
    /// A join table with its own name and columns, which refer to the teams by `uuid`.
    pub fn teams() -> HasManyDeep<Member, Team> {
        HasManyDeep::new("teams").belongs_to_many::<Team>(
            Pivot::table("memberships")
                .foreign_join_key("member_id")
                .related_join_key("team_uuid")
                .related_key("uuid"),
        )
    }
}
```

`has_many_on(foreign, local)` joins `foreign` to a column of the current model other than its key, and `belongs_to(foreign, owner)` names the owner's column outright. [`Pivot`] takes `foreign_join_key` and `related_join_key` for the join table's columns, and `local_key` and `related_key` for the models' columns they hold.

A key of more than one column joins on one pair of columns in the step, and on each other pair with `and_on`, which names the last step's column first and the previous table's second:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
# #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub project_id: i64 }
# #[model] pub struct Project { pub id: i64 }
use laravel_deep_relations::HasManyDeep;

impl User {
    /// The tasks of the user's team and category, and their projects.
    pub fn projects() -> HasManyDeep<User, Project> {
        HasManyDeep::new("projects")
            .has_many_on(Task::team_id, User::team_id)
            .and_on("category_id", "category_id")
            .belongs_to(Task::project_id, Project::id)
    }
}
```

### Has one deep

A [`HasOneDeep`] takes the same steps and gives each parent the first related model in its order, such as a country's latest comment:

```rust,no_run
# use laravel::model::model;
# use laravel::time::Timestamp;
# #[model] pub struct Country { pub id: i64 }
# #[model] pub struct User { pub id: i64, pub country_id: i64 }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub created_at: Timestamp }
use laravel_deep_relations::HasOneDeep;

impl Country {
    pub fn latest_comment() -> HasOneDeep<Country, Comment> {
        HasOneDeep::new("latest_comment")
            .has_many(User::country_id)
            .has_many(Post::user_id)
            .has_many(Comment::post_id)
            .order_by(Comment::created_at.desc())
            .order_by(Comment::id.desc())
    }
}

# async fn example(country: Country) -> laravel::Result<()> {
let latest: Option<Comment> = Country::latest_comment().get(&country).await?;
# Ok(()) }
```

### Belongs to through

A [`BelongsToThrough`] goes the other way, from a model to the model it belongs to through other models it belongs to. It takes `belongs_to` and `morph_to` steps, from the child to the ancestor:

```rust,no_run
# use laravel::model::{MorphType, model, morph};
# #[model] pub struct Country { pub id: i64, pub code: String }
# #[model] pub struct User { pub id: i64, pub country_id: Option<i64> }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64 }
# #[model] pub struct Video { pub id: i64 }
# #[morph] pub enum Likeable { Post(Post), Video(Video) }
# #[model] pub struct Like { pub id: i64, pub likeable_type: MorphType<Likeable>, pub likeable_id: i64 }
use laravel_deep_relations::BelongsToThrough;

impl Comment {
    /// Comment → belongs to → Post → belongs to → User → belongs to → Country.
    pub fn country() -> BelongsToThrough<Comment, Country> {
        BelongsToThrough::new("country")
            .belongs_to(Comment::post_id, Post::id)
            .belongs_to(Post::user_id, User::id)
            .belongs_to(User::country_id, Country::id)
    }
}

impl Like {
    /// The country of a liked post's author. A like of a video has none.
    pub fn country() -> BelongsToThrough<Like, Country> {
        BelongsToThrough::new("country")
            .morph_to(Like::likeable_type, Like::likeable_id, Post::id)
            .belongs_to(Post::user_id, User::id)
            .belongs_to(User::country_id, Country::id)
    }
}

# async fn example(comment: Comment, comments: Vec<Comment>) -> laravel::Result<()> {
let country: Option<Country> = Comment::country().get(&comment).await?;

let countries = Comment::country().load(&comments).await?;
let code = countries.get(&comments[0]).map(|country| country.code.as_str());
# Ok(()) }
```

The result is an `Option`, because any step's foreign key may be NULL or point nowhere.

### Reversing a relation

`reverse` turns a relation around: every `has_many` step becomes a `belongs_to` step, a join table is crossed the other way, and a `morph_many` becomes a `morph_to`. The type you give the result decides whether it's a [`HasManyDeep`] or a [`HasOneDeep`]:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Country { pub id: i64 }
# #[model] pub struct User { pub id: i64, pub country_id: i64 }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64 }
# #[model] pub struct Role { pub id: i64 }
# #[model] pub struct Permission { pub id: i64, pub role_id: i64 }
use laravel_deep_relations::{HasManyDeep, HasOneDeep, Pivot};

# impl Country { pub fn comments() -> HasManyDeep<Country, Comment> {
#     HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)
# } }
# impl User { pub fn permissions() -> HasManyDeep<User, Permission> {
#     HasManyDeep::new("permissions").belongs_to_many::<Role>(Pivot::new()).has_many(Permission::role_id)
# } }
impl Comment {
    /// The country that `Comment::country` above reaches, from `Country::comments` turned around.
    pub fn post_author_country() -> HasOneDeep<Comment, Country> {
        Country::comments().reverse("country")
    }
}

impl Permission {
    pub fn users() -> HasManyDeep<Permission, User> {
        User::permissions().reverse("users")
    }
}
```

The filters of the relation stay, and its ordering doesn't.

### One parent's related models

`get` returns a parent's related models: a `Vec` from a [`HasManyDeep`], an `Option` from the others. It runs one query:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Country { pub id: i64 }
# #[model] pub struct User { pub id: i64, pub country_id: i64 }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64 }
# use laravel_deep_relations::HasManyDeep;
# impl Country { pub fn comments() -> HasManyDeep<Country, Comment> {
#     HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)
# } }
# async fn example(country: Country) -> laravel::Result<()> {
let comments: Vec<Comment> = Country::comments().get(&country).await?;
# Ok(()) }
```

For everything else a query does, `of` returns a [scope](https://laravel.com/rust/docs/models) for a query of the related model. The query joins the path's tables, so it may filter on their columns, and it's a model query, so `with`, `count`, `exists` and the paginators work as on any other:

```rust,no_run
# use laravel::model::{BelongsTo, model};
# #[model] pub struct Country { pub id: i64 }
# #[model] pub struct User { pub id: i64, pub country_id: i64, pub active: bool }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub user_id: i64, #[belongs_to] pub user: BelongsTo<User> }
# use laravel_deep_relations::HasManyDeep;
# impl Country { pub fn comments() -> HasManyDeep<Country, Comment> {
#     HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)
# } }
use laravel::db::Builder;
use laravel::prelude::*;

pub async fn index(country: Country) -> laravel::Result<Json<Vec<Comment>>> {
    let comments = Comment::query()
        .scope(Country::comments().of(&country))
        .filter(User::active.eq(true))
        .with(Comment::user)
        .order_by(Comment::id.desc())
        .limit(50)
        .get()
        .await?;

    Ok(Json(comments))
}

// Or as a method of your own...
impl Country {
    pub fn comment_query(&self) -> Builder<Comment> {
        Comment::query().scope(Country::comments().of(self))
    }
}
```

### Loading for a list of parents

`load` loads a relation for every parent in a list with one query for up to a thousand parents, and one more for each further thousand, so that no query binds more values than a database accepts. A [`HasManyDeep`] returns a [`Loaded`], which gives each parent's models:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Country { pub id: i64, pub name: String }
# #[model] pub struct User { pub id: i64, pub country_id: i64 }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub body: String }
# use laravel_deep_relations::HasManyDeep;
# impl Country { pub fn comments() -> HasManyDeep<Country, Comment> {
#     HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)
# } }
# async fn example() -> laravel::Result<()> {
let countries = Country::all().await?;
let comments = Country::comments().load(&countries).await?;

for country in &countries {
    println!("{} has {} comments", country.name, comments.get(country).len());
}
# Ok(()) }
```

A [`HasOneDeep`] and a [`BelongsToThrough`] return a [`LoadedOne`], whose `get` gives an `Option`. Both also have `get_key`, `remove`, `iter` and `into_map`.

A model can't hold a deep relation in a field (see [what the ORM doesn't let a crate do](#what-the-orm-doesnt-let-a-crate-do)), so a response puts them together with `nest`. Each [`Nested`] derefs to the parent and serializes as its fields with the related models under the relation's name:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Country { pub id: i64, pub name: String }
# #[model] pub struct User { pub id: i64, pub country_id: i64 }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub body: String }
# use laravel_deep_relations::HasManyDeep;
# impl Country { pub fn comments() -> HasManyDeep<Country, Comment> {
#     HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)
# } }
use laravel::prelude::*;
use laravel_deep_relations::Nested;

pub async fn index() -> laravel::Result<Json<Vec<Nested<Country, Vec<Comment>>>>> {
    let countries = Country::all().await?;
    let comments = Country::comments().load(&countries).await?;

    Ok(Json(comments.nest(countries)))
}
```

```json
[{ "id": 1, "name": "Norway", "comments": [{ "id": 7, "post_id": 3, "body": "First!" }] }]
```

### Constraining a load

`query` adds clauses to the load's query, `with` loads relations of the related model into every related model with one more query each, and `limit_per_parent` keeps the first models of each parent:

```rust,no_run
# use laravel::model::{BelongsTo, model};
# #[model] pub struct Country { pub id: i64 }
# #[model] pub struct User { pub id: i64, pub country_id: i64, pub name: String }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub user_id: i64, pub approved: bool, #[belongs_to] pub user: BelongsTo<User> }
# use laravel_deep_relations::HasManyDeep;
# impl Country { pub fn comments() -> HasManyDeep<Country, Comment> {
#     HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)
# } }
# async fn example(countries: Vec<Country>) -> laravel::Result<()> {
let comments = Country::comments()
    .query(|query| query.filter(Comment::approved.eq(true)).order_by(Comment::id.desc()))
    .with(Comment::user)
    .limit_per_parent(3)
    .load(&countries)
    .await?;

for comment in comments.get(&countries[0]) {
    println!("{} wrote {}", comment.user.name, comment.id);
}
# Ok(()) }
```

The clauses get a `db::Builder` of the related table joined to the path's tables, so typed conditions and orderings on any of them work. A `limit` or an `offset` there would count every parent's rows together; `limit_per_parent` counts each parent's. The query still reads every related row, and the load keeps the first ones of each parent in the query's order.

### Join table and intermediate columns

`with_columns` selects more columns with each related row, from a join table or any table on the path, and reads them into a struct of yours that derives `db::FromRow`. Select each column under an alias the related table doesn't have, and read it under that alias. Each item is then a [`Joined`](https://docs.rs/laravel-rust/latest/laravel/model/struct.Joined.html), as with the ORM's join rows: it derefs to the model, its `join` field holds your struct, and it serializes with the struct under `join`:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64 }
# #[model] pub struct Role { pub id: i64 }
# #[model] pub struct Permission { pub id: i64, pub role_id: i64, pub name: String }
# use laravel_deep_relations::{HasManyDeep, Pivot};
# impl User { pub fn permissions() -> HasManyDeep<User, Permission> {
#     HasManyDeep::new("permissions").belongs_to_many::<Role>(Pivot::new()).has_many(Permission::role_id)
# } }
use laravel::db;
use laravel::model::Joined;
use laravel::time::Timestamp;

#[derive(Clone, Debug, serde::Serialize, db::FromRow)]
pub struct Grant {
    #[db(rename = "grant_level")]
    pub level: String,
    #[db(rename = "grant_expires_at")]
    pub expires_at: Option<Timestamp>,
    #[db(rename = "role_name")]
    pub role: String,
}

# async fn example(user: User) -> laravel::Result<()> {
let permissions: Vec<Joined<Permission, Grant>> = User::permissions()
    .with_columns::<Grant>([
        "role_user.level as grant_level",
        "role_user.expires_at as grant_expires_at",
        "roles.name as role_name",
    ])
    .get(&user)
    .await?;

for permission in &permissions {
    println!("{} through {} ({})", permission.name, permission.join.role, permission.join.level);
}
# Ok(()) }
```

A load whose row has a column name twice fails with [`Error::RepeatedColumn`], which is what happens when an alias is one of the related table's column names.

### Conditions on intermediate tables

A condition in the definition applies to every query of the relation, and may name any table on the path:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Country { pub id: i64 }
# #[model] pub struct User { pub id: i64, pub country_id: i64, pub active: bool }
# #[model] pub struct Post { pub id: i64, pub user_id: i64, pub published: bool }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64 }
# use laravel_deep_relations::HasManyDeep;
# impl Country { pub fn comments() -> HasManyDeep<Country, Comment> {
#     HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)
# } }
impl Country {
    pub fn published_comments() -> HasManyDeep<Country, Comment> {
        Country::comments().filter(Post::published.eq(true))
    }
}

# async fn example(country: Country) -> laravel::Result<()> {
// Or for one query...
let from_active_users = Country::comments()
    .query(|query| query.filter(User::active.eq(true)))
    .get(&country)
    .await?;
# Ok(()) }
```

The conditions name the tables of the path. The parent's own table usually isn't in these queries, because a column of the first step's table holds the parent's key, so filter the parents in their own query instead.

### Filtering parents by related rows

`exists` returns the condition that a parent has a related row, for a query of the parent model. It combines with `&`, `|` and `!` like any condition:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Country { pub id: i64, pub code: String }
# #[model] pub struct User { pub id: i64, pub country_id: i64 }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub approved: bool }
# use laravel_deep_relations::HasManyDeep;
# impl Country { pub fn comments() -> HasManyDeep<Country, Comment> {
#     HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)
# } }
# async fn example() -> laravel::Result<()> {
let commented = Country::query().filter(Country::comments().exists()).get().await?;

let quiet = Country::query().filter(!Country::comments().exists()).get().await?;

let moderated = Country::query()
    .filter(Country::comments().exists_where(Comment::approved.eq(false)))
    .get()
    .await?;

let busy = Country::query()
    .filter(Country::comments().count().ge(10) | Country::code.eq("NO"))
    .order_by(Country::comments().count().desc())
    .get()
    .await?;
# Ok(()) }
```

The condition is the parent's key `in` a subquery of the keys that the path reaches, which leaves out NULL keys, so `!exists()` also keeps the parents that no row reaches. `count()` and `count_where(..)` give the number of related rows as a subquery to compare or order by.

### Counting related rows

`count_for` counts each parent's related rows with one grouped query, like `with_count` on a relation the ORM declares:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Country { pub id: i64, pub name: String }
# #[model] pub struct User { pub id: i64, pub country_id: i64 }
# #[model] pub struct Post { pub id: i64, pub user_id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64 }
# use laravel_deep_relations::HasManyDeep;
# impl Country { pub fn comments() -> HasManyDeep<Country, Comment> {
#     HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)
# } }
# async fn example(countries: Vec<Country>) -> laravel::Result<()> {
let counts = Country::comments().count_for(&countries).await?;

for country in &countries {
    println!("{}: {}", country.name, counts.get(country));
}
# Ok(()) }
```

### Table aliases

A path that reads one table twice needs a second name for one of them. `alias` names the last step's table, and the conditions on it then use the alias. The related table keeps its own name. Here the replies to a post's comments read `comments` twice:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct Post { pub id: i64 }
# #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub parent_id: Option<i64>, pub approved: bool }
use laravel::db::col;
use laravel_deep_relations::HasManyDeep;

impl Post {
    pub fn replies() -> HasManyDeep<Post, Comment> {
        HasManyDeep::new("replies")
            .has_many(Comment::post_id)
            .alias("parents")
            .has_many(Comment::parent_id)
            .filter(col("parents.approved").eq(true))
    }
}
```

Without an alias, the earlier of the two gets one by itself, `laravel_deep_<position>` counting steps from 1, such as `laravel_deep_1` here. A join table takes its alias from [`Pivot::alias`] or [`MorphPivot::alias`].

### Unique results

A path through a join table can reach one model more than once, as a user reaches a permission through two roles. Every row comes back, as in SQL. To get each model once, ask for distinct rows:

```rust,no_run
# use laravel::model::model;
# #[model] pub struct User { pub id: i64 }
# #[model] pub struct Role { pub id: i64 }
# #[model] pub struct Permission { pub id: i64, pub role_id: i64 }
# use laravel_deep_relations::{HasManyDeep, Pivot};
# impl User { pub fn permissions() -> HasManyDeep<User, Permission> {
#     HasManyDeep::new("permissions").belongs_to_many::<Role>(Pivot::new()).has_many(Permission::role_id)
# } }
# async fn example(user: User) -> laravel::Result<()> {
let permissions = User::permissions().query(|query| query.distinct()).get(&user).await?;

let page = Permission::query()
    .scope(User::permissions().of(&user))
    .distinct()
    .paginate(20)
    .await?;
# Ok(()) }
```

On PostgreSQL, `distinct` compares every column, and a `json` column has no equality; use `jsonb`.

### Soft deletes

Laravel Rust 0.7 has no soft deletes, so there are no soft-deleted intermediate rows to leave out and nothing like the PHP packages' `withTrashed`. A table that keeps a `deleted_at` column of its own is filtered like any other column: `.filter(User::deleted_at.is_null())` in the definition.

### What the ORM doesn't let a crate do

Laravel Rust's ORM declares relations through `#[model]` fields, and offers no way for a crate to add a kind of relation. These parts of the PHP packages can't be done through its public API, and this is what the crate offers instead:

- **`with`, `load`, `has`, `has_where` and `with_count` on a model query take only relations that `#[model]` declares.** The ORM resolves a relation from the method that `#[model]` generates for a field, and its loaders and its `IntoHas` method are internal. So a deep relation loads with its own `load` and filters with `filter(..exists())`, `count()` and `count_for`, as above.
- **A model can't hold a deep relation in a field.** Every field of a `#[model]` struct is a column or a relation it declares. Loaded models come back in a [`Loaded`] or [`LoadedOne`], whose `nest` puts them beside each parent for a response.
- **A relation can't be built from existing relations, as `hasManyDeepFromRelations` does.** The ORM doesn't expose the keys of the relations it declares, so a deep relation names its columns. When all you need is to filter by related rows and every step is a relation you've declared, the ORM nests them without this crate: `Country::users.exists_where(User::posts.exists_where(Post::comments.exists()))`.
- **A `#[join_row]` struct can't be read from a deep relation's rows**, because reading one is internal to the ORM. [`with_columns`](#join-table-and-intermediate-columns) reads the same columns into a struct that derives `db::FromRow`.
- **A query of the related model can't start inside the crate**, because the ORM starts one only through the model's own `query()`. That's why one parent's query is `Comment::query().scope(Country::comments().of(&country))`, and why `get`, `load` and the conditions read through `db::table` and the models' `FromRow`.
- **A loaded model doesn't remember the connection it was read from.** The ORM records that through an internal method. The crate's queries run on the related model's connection, or the one [`db::using_connection`](https://laravel.com/rust/docs/database) selects, which is where a model's later writes go too unless it names its own.
- **`limit_per_parent` trims in memory.** The ORM ranks rows with a window function for its own eager loads, but the ordering a load's clauses set can't be read back to put into one.

## Testing your application

Deep relations are queries, so test them as you test your other queries, in tests that [`refresh_database`](https://laravel.com/rust/docs/testing). A test can also count the statements a page or a load sends with `db::listen`, to keep an N+1 from coming back. This test makes its own tables in SQLite, so that it runs as it is, in a file such as `tests/deep_relations.rs`; yours would get them from your migrations. It needs the `database-sqlite` feature of `laravel-rust`; with only another driver, set `DB_CONNECTION` and `DATABASE_URL` in `app()` to a test database of yours instead:

```rust,test_harness
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::Application;
use laravel::db;
use laravel::model::model;
use laravel_deep_relations::HasManyDeep;

#[model]
pub struct Country {
    pub id: i64,
    pub name: String,
}

#[model]
pub struct User {
    pub id: i64,
    pub country_id: i64,
}

#[model]
pub struct Post {
    pub id: i64,
    pub user_id: i64,
}

#[model]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
}

impl Country {
    pub fn comments() -> HasManyDeep<Country, Comment> {
        HasManyDeep::new("comments")
            .has_many(User::country_id)
            .has_many(Post::user_id)
            .has_many(Comment::post_id)
    }
}

fn app() -> Application {
    let file = std::env::temp_dir().join(format!("deep-relations-readme-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&file);

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", format!("sqlite://{}?mode=rwc", file.display()))
        .create()
}

#[laravel::test(app = app)]
async fn every_countrys_comments_load_with_one_query() -> laravel::Result<()> {
    let connection = db::default_connection()?;
    connection.schema().create("countries", |table| { table.id(); table.string("name"); }).await?;
    connection.schema().create("users", |table| { table.id(); table.foreign_id("country_id"); }).await?;
    connection.schema().create("posts", |table| { table.id(); table.foreign_id("user_id"); }).await?;
    connection.schema().create("comments", |table| { table.id(); table.foreign_id("post_id"); }).await?;

    let mut countries = Vec::new();
    for name in ["Norway", "Sweden", "Denmark"] {
        let country = Country::create().name(name).await?;
        let user = User::create().country_id(country.id).await?;
        let post = Post::create().user_id(user.id).await?;
        Comment::create().post_id(post.id).await?;
        Comment::create().post_id(post.id).await?;
        countries.push(country);
    }

    let queries = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&queries);
    db::listen(move |query| {
        if query.sql.starts_with("select") {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });

    let comments = Country::comments().load(&countries).await?;

    assert_eq!(queries.load(Ordering::SeqCst), 1);
    for country in &countries {
        assert_eq!(comments.get(country).len(), 2);
    }
    Ok(())
}
```

## Coming from the PHP package

| staudenmeir/eloquent-has-many-deep, staudenmeir/belongs-to-through | laravel-deep-relations |
| --- | --- |
| `use HasRelationships;`, `use BelongsToThrough;` | Nothing: a deep relation is a function that returns one |
| `$this->hasManyDeep(Comment::class, [User::class, Post::class])` | `HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)` |
| Foreign and local key arrays, `null` for a default | The columns of each step: `has_many(..)`, `has_many_on(foreign, local)`, `belongs_to(foreign, owner)` |
| A join table in the intermediate models, `'role_user'` | `.belongs_to_many::<Role>(Pivot::table("role_user"))` |
| `['commentable_type', 'commentable_id']` as a foreign key | `.morph_many(Comment::commentable_type, Comment::commentable_id)` |
| `'taggables'` with polymorphic keys | `.morph_to_many::<Tag>(MorphPivot::new("taggables", "taggable"))`, `.morphed_by_many::<Post>(..)` |
| A `BelongsTo` step with swapped keys | `.belongs_to(Post::user_id, User::id)` |
| `hasOneDeep(..)->latest('comments.created_at')` | `HasOneDeep::new(..)..order_by(Comment::created_at.desc())` |
| `new CompositeKey('team_id', 'category_id')` | `.has_many_on(Task::team_id, User::team_id).and_on("category_id", "category_id")` |
| `hasManyDeepFromRelations(..)`, `..WithConstraints(..)` | Not possible: [the ORM doesn't expose relation keys](#what-the-orm-doesnt-let-a-crate-do); name the steps, and put constraints in `.filter(..)` |
| `->withIntermediate(Post::class, ['id', 'title'])` | `.with_columns::<PostColumns>(["posts.id as post_id", "posts.title as post_title"])` |
| `->withPivot('role_user', ['expires_at'])` | `.with_columns::<Grant>(["role_user.expires_at as grant_expires_at"])` |
| `$country->comments()->where('users.active', true)->get()` | `Comment::query().scope(Country::comments().of(&country)).filter(User::active.eq(true)).get()` |
| `Comment::class . ' as alias'` with `HasTableAlias` | `.alias("alias")`; `Pivot::alias(..)` for a join table |
| `->withTrashed('users.deleted_at')` | Nothing: Laravel Rust 0.7 has no soft deletes |
| `->get()->unique()`, `->distinct()` | `.query(\|query\| query.distinct())`, or `.distinct()` on the scoped query |
| `hasManyDeepFromReverse(..)`, `hasOneDeepFromReverse(..)` | `.reverse("name")`, typed as a `HasManyDeep` or a `HasOneDeep` |
| `$country->comments` | `Country::comments().get(&country).await?` |
| `Country::with('comments')->get()` | `Country::comments().load(&countries).await?`, and `nest` for a response |
| `Country::has('comments')`, `whereHas(..)`, `doesntHave(..)` | `.filter(Country::comments().exists())`, `exists_where(..)`, `!..exists()` |
| `withCount('comments')` | `Country::comments().count_for(&countries)`; `count()` in a condition or an ordering |
| `$this->belongsToThrough(Country::class, [User::class, Post::class])` | `BelongsToThrough::new("country").belongs_to(Comment::post_id, Post::id).belongs_to(Post::user_id, User::id).belongs_to(User::country_id, Country::id)` |
| `foreignKeyLookup`, `localKeyLookup` | The columns of each `belongs_to` step |
| The IDE helper model hook and its config | Not needed: the types are in the code |

Some things work differently:

- Keys are typed columns, so a step of the wrong model or a key of another type doesn't compile.
- A deep relation's models load into a [`Loaded`] rather than into the parents, and are counted into [`Counts`] rather than into a `comments_count` attribute.
- [`BelongsToThrough`] takes `morph_to` steps narrowed to one model, which the PHP package doesn't have.
- `limit_per_parent` reads every related row and keeps the first ones; see [above](#what-the-orm-doesnt-let-a-crate-do).

Not carried over: the third-party relations the PHP package concatenates (compoships, JSON relations, adjacency lists), which have no Laravel Rust counterparts, and the IDE helper.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests boot a Laravel Rust application and run every relation on SQLite, and also on PostgreSQL and MySQL when these variables name a database that the user may copy, as `refresh_database` does:

```shell
export LARAVEL_DEEP_RELATIONS_PGSQL_URL=postgres://deep:secret@127.0.0.1:5432/deep_tests
export LARAVEL_DEEP_RELATIONS_MYSQL_URL=mysql://deep:secret@127.0.0.1:3306/deep_tests
cargo test -p laravel-deep-relations
cargo clippy -p laravel-deep-relations --all-targets -- -D warnings
```

The tests check the rows each relation finds and the statements it sends, including that a load for a list of parents is one statement.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

[`HasManyDeep`]: https://docs.rs/laravel-deep-relations/latest/laravel_deep_relations/type.HasManyDeep.html
[`HasOneDeep`]: https://docs.rs/laravel-deep-relations/latest/laravel_deep_relations/type.HasOneDeep.html
[`BelongsToThrough`]: https://docs.rs/laravel-deep-relations/latest/laravel_deep_relations/type.BelongsToThrough.html
[`Pivot`]: https://docs.rs/laravel-deep-relations/latest/laravel_deep_relations/struct.Pivot.html
[`Pivot::alias`]: https://docs.rs/laravel-deep-relations/latest/laravel_deep_relations/struct.Pivot.html#method.alias
[`MorphPivot`]: https://docs.rs/laravel-deep-relations/latest/laravel_deep_relations/struct.MorphPivot.html
[`MorphPivot::alias`]: https://docs.rs/laravel-deep-relations/latest/laravel_deep_relations/struct.MorphPivot.html#method.alias
[`Loaded`]: https://docs.rs/laravel-deep-relations/latest/laravel_deep_relations/struct.Loaded.html
[`LoadedOne`]: https://docs.rs/laravel-deep-relations/latest/laravel_deep_relations/struct.LoadedOne.html
[`Counts`]: https://docs.rs/laravel-deep-relations/latest/laravel_deep_relations/struct.Counts.html
[`Nested`]: https://docs.rs/laravel-deep-relations/latest/laravel_deep_relations/struct.Nested.html
[`Error::RepeatedColumn`]: https://docs.rs/laravel-deep-relations/latest/laravel_deep_relations/enum.Error.html#variant.RepeatedColumn
