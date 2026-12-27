# Algolia search for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-scout-algolia.svg)](https://crates.io/crates/laravel-scout-algolia)
[![Documentation](https://docs.rs/laravel-scout-algolia/badge.svg)](https://docs.rs/laravel-scout-algolia)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

An [Algolia](https://www.algolia.com) engine for the [search](https://laravel.com/rust/docs/search) built into [Laravel Rust](https://laravel.com/rust). Your models keep their `#[search(..)]` marks, and your searches stay as they are. With `SEARCH_ENGINE=algolia`, Laravel keeps each model's rows in an Algolia index and runs the searches there:

```rust,no_run
use laravel::model::model;
use laravel::search::Searchable;
use laravel::time::Timestamp;

#[model(searchable)]
pub struct Post {
    pub id: i64,
    #[search(weight = 3)]
    pub title: String,
    #[search]
    pub body: String,
    #[search(filterable)]
    pub published: bool,
    #[search(filterable, sortable)]
    pub published_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Searchable for Post {}

# async fn example() -> laravel::Result<()> {
// Algolia finds the posts, with its typo tolerance, and Laravel loads them.
let posts = Post::search("rust ownership")
    .filter(Post::published.eq(true))
    .latest(Post::published_at)
    .paginate(15)
    .await?;
# Ok(()) }
```

It is the Laravel Rust counterpart of the Algolia engine of [laravel/scout](https://github.com/laravel/scout) and of [algolia/scout-extended](https://github.com/algolia/scout-extended), and it reads the same `ALGOLIA_APP_ID` and `ALGOLIA_SECRET` variables. [Coming from the PHP packages](#coming-from-the-php-packages) lists what maps to what.

This is a community package. It isn't affiliated with, or endorsed by, Algolia or Laravel.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Credentials](#credentials)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [What goes into the index](#what-goes-into-the-index)
    - [Index settings](#index-settings)
    - [Settings of your own](#settings-of-your-own)
    - [Changes made in the Algolia dashboard](#changes-made-in-the-algolia-dashboard)
    - [Filtering](#filtering)
    - [Ordering](#ordering)
    - [Pagination](#pagination)
    - [Engine options and raw answers](#engine-options-and-raw-answers)
    - [Searching from the browser](#searching-from-the-browser)
    - [What the engine can't do](#what-the-engine-cant-do)
    - [A second Algolia application](#a-second-algolia-application)
- [Testing your application](#testing-your-application)
- [Coming from the PHP packages](#coming-from-the-php-packages)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with its `search` feature and a database driver
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-scout-algolia@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- An Algolia application, for its application ID and API keys

## Installation

Add the crate to your application:

```shell
cargo add laravel-scout-algolia
```

The examples below write settings and search options with `serde_json`'s `json!`, so add `serde_json` too if your application doesn't have it:

```shell
cargo add serde_json
```

Laravel's search is a feature of `laravel-rust`. Add it to the features your application already has, such as your database driver's, which `cargo add` keeps:

```shell
cargo add laravel-rust --features search
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_scout_algolia::AlgoliaServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(AlgoliaServiceProvider);
        })
}
```

The provider reads the `ALGOLIA_*` variables into [`AlgoliaConfig`], registers the engine as the `algolia` search driver, and adds the `algolia:sync` command.

Choose the engine and give it your credentials, as the next section shows. Then create the indexes with their settings, and send Algolia the rows you already have:

```shell
laravel search:index
laravel search:import Post
```

From then on Laravel sends each model write to Algolia once its transaction commits.

## Configuration

### Credentials

Your application ID and API keys are on the **API Keys** page of the Algolia dashboard. Add them to your `.env` file:

```ini
SEARCH_ENGINE=algolia
ALGOLIA_APP_ID=YourApplicationID
ALGOLIA_SECRET=YourAdminAPIKey
ALGOLIA_SEARCH_KEY=YourSearchOnlyAPIKey
```

The admin key writes records and settings. Searches use the search-only key when you set one, and the admin key otherwise. The search-only key is also what [keys for the browser](#searching-from-the-browser) are made from.

An application without credentials still starts, so your tests and local work need none. The first search or sync then fails with an error that names the variable to set.

### All variables

| Variable | Default | What it sets |
| --- | --- | --- |
| `SEARCH_ENGINE` | `database` | Laravel's own variable. `algolia` chooses this engine |
| `SEARCH_PREFIX` | *none* | Laravel's own variable. Text before every index name, such as `staging_` |
| `SEARCH_QUEUE` | `false` | Laravel's own variable. Whether model writes reach Algolia from a queued job |
| `ALGOLIA_APP_ID` | *none* | The application ID |
| `ALGOLIA_SECRET` | *none* | The admin API key |
| `ALGOLIA_SEARCH_KEY` | *none* | A search-only API key, for searches and for keys for the browser |
| `ALGOLIA_HOSTS` | Algolia's hosts | URLs to send every request to instead, separated by commas, such as a proxy's: `https://search.example.com` |
| `ALGOLIA_READ_TIMEOUT` | `5` | How many seconds to wait for a search |
| `ALGOLIA_WRITE_TIMEOUT` | `30` | How many seconds to wait for anything else |
| `ALGOLIA_BATCH_SIZE` | `1000` | How many records go in one batch request, up to 1000 |
| `ALGOLIA_REPLICAS` | `standard` | Whether the replicas that sort results are `standard` or `virtual` |

Without `ALGOLIA_HOSTS`, searches go to `{APP_ID}-dsn.algolia.net` and everything else to `{APP_ID}.algolia.net`. When a host can't be reached, times out, or answers with a server error, the engine tries Algolia's three fallback hosts in a random order, as Algolia's own clients do. A `429` is tried again on the same host once the wait Algolia asks for is over.

### Changing the configuration in code

[`AlgoliaConfig`] is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can change it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment. It is also where you give a model's index [settings of your own](#settings-of-your-own):

```rust,no_run
# use laravel::model::model;
# use laravel::search::Searchable;
# #[model(searchable)]
# pub struct Post { pub id: i64, #[search] pub title: String, #[search(filterable)] pub likes: i64 }
# impl Searchable for Post {}
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_scout_algolia::{AlgoliaConfig, AlgoliaServiceProvider, IndexSettings, Replicas};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(AlgoliaServiceProvider);
        })
        .with_config(|config, _| {
            let algolia = config.section_mut::<AlgoliaConfig>();

            algolia.replicas = Replicas::Virtual;
            algolia.index::<Post>(IndexSettings::new().custom_ranking(["desc(likes)"]));
        })
}
```

Laravel's search guide shows `EngineConfig::custom("algolia").settings(..)` for a custom engine. This engine takes its settings from `AlgoliaConfig` only, so that `search:index`, `algolia:sync` and the keys for the browser all see the same ones. `EngineConfig::custom("algolia")` without settings chooses it in code, as `SEARCH_ENGINE=algolia` does.

## Usage

### What goes into the index

Each row becomes a record that holds the fields you marked with `#[search(..)]`, the key under its own name, and the key as text in `objectID`, which is how Algolia names records. A post becomes:

```json
{ "objectID": "42", "id": 42, "title": "Rust tips", "body": "...", "published": true, "published_at": 1765065600 }
```

Times are Unix seconds, so they filter and sort as numbers. A filterable field that may be empty and is gets listed under `_nulls`, because Algolia can't filter on `null`: that's what makes [`is_null`](#filtering) work. A model's embeddings stay out of its records.

Laravel decides when rows are sent: after each `create!`, `update!`, `delete` and `destroy` commits, or from a queued job with `SEARCH_QUEUE=true`, and for whole tables with `search:import`. The engine sends records in batches of up to 1,000, and removes the rows that are gone. Algolia applies writes in the background, so a search right after a write may not find it yet.

`search:flush` empties an index, which empties its replicas too, and `search:delete-index` deletes an index with the replicas the engine made for it.

### Index settings

`search:index` creates each model's index and sends it the settings its marks need:

| Mark | Setting |
| --- | --- |
| `#[search]`, `#[search(weight = 3)]` | `searchableAttributes`, heaviest first. Fields of the same weight share a level |
| `#[search(filterable)]` on text, a `bool` or an ID | `attributesForFaceting`. Numbers and times filter without it |
| `#[search(sortable)]` | Two [replicas](#ordering), such as `posts_published_at_asc` and `posts_published_at_desc` |
| A key that isn't a number | `filterOnly(id)` in `attributesForFaceting` |
| A filterable `Option` field | `filterOnly(_nulls)` in `attributesForFaceting` |

Run it on every deploy, before `search:import`. Algolia filters text and booleans only once they're declared for faceting, and sorts only through replicas, so until `search:index` has run, such a filter finds nothing and an order fails. When nothing changed, `search:index` only reads the settings. When something did, it waits until Algolia has applied the new settings, so the searches right after a deploy use them.

### Settings of your own

Give a model's index any other [Algolia setting](https://www.algolia.com/doc/rest-api/search/) with [`IndexSettings`], registered in `with_config` as in [Changing the configuration in code](#changing-the-configuration-in-code):

```rust
use laravel_scout_algolia::IndexSettings;
use serde_json::json;

let settings = IndexSettings::new()
    .searchable_attributes(["title", "unordered(body)"])
    .attributes_for_faceting(["searchable(category)"])
    .custom_ranking(["desc(likes)", "desc(published_at)"])
    .set("typoTolerance", "min")
    .set("paginationLimitedTo", 5000)
    .set("distinct", json!(1));
# assert_eq!(settings.get("typoTolerance"), Some(&json!("min")));
```

A setting given here replaces the one the marks derive. Faceting attributes are the exception: yours are added to the ones your filters need, and an entry with a modifier, such as `searchable(category)`, replaces the plain one. Replicas you list with `set("replicas", ..)` are kept beside the ones the engine makes. Standard replicas get the same settings, with their sort first.

Settings work only on attributes the records have, and a record holds only the fields you marked. So mark each field your settings name: `desc(likes)` ranks by `likes` once the model has `#[search(filterable)] pub likes: i64`, the mark that puts a number in the records without adding a setting. Algolia accepts a setting that names an attribute no record has, and ignores it, so `search:index` and `algolia:sync` warn about one.

### Changes made in the Algolia dashboard

The Algolia dashboard is a good place to try relevance settings. To keep what you find, put it in your code, because your code is what `search:index` sends.

Each time the engine sends an index its settings, it notes what it sent in the index's `userData`. When `search:index` finds that someone changed one of those settings since, even back to Algolia's default, it still sends your code's values, and logs a warning that names the settings it replaced.

`algolia:sync` is the careful way, as `scout:sync` is in Scout Extended. For each model registered with `AlgoliaConfig::index`, it compares the index with your code and with what was last sent. It works on the `algolia` engine, and fails when `SEARCH_ENGINE` chooses another:

```shell
laravel algolia:sync
laravel algolia:sync Post --dry-run
```

- An index that doesn't exist is created with your settings.
- Settings that only your code changed are sent.
- Settings someone changed in the dashboard are listed beside your code's values, with the `IndexSettings` lines that keep the dashboard's values. Without `--dry-run`, the command then asks whether to replace them, and leaves them when nobody answers:

```text
$ laravel algolia:sync --dry-run
These settings of index `posts` were changed in the Algolia dashboard:
┌──────────────────────┬────────────────────────┬───────────────────────────┐
│ Setting              ┆ In Algolia             ┆ In your code              │
╞══════════════════════╪════════════════════════╪═══════════════════════════╡
│ searchableAttributes ┆ ["body","title"]       ┆ ["title","body,category"] │
│ customRanking        ┆ ["desc(published_at)"] ┆ ["desc(views)"]           │
└──────────────────────┴────────────────────────┴───────────────────────────┘
To keep Algolia's values, add them to the settings of `Post` in your code:
    .set("searchableAttributes", json!(["body","title"]))
    .set("customRanking", json!(["desc(published_at)"]))
```

`--force` replaces them without asking, and `--dry-run` changes nothing and exits with status 1 when an index differs from your code, which suits a check in CI. Settings your code doesn't set are never compared or changed.

### Filtering

Filters are Laravel's own, and the engine turns them into Algolia's `filters` expression:

```rust,no_run
# use laravel::model::model;
# use laravel::search::Searchable;
# use laravel::time::Timestamp;
# #[model(searchable)]
# pub struct Post {
#     pub id: i64,
#     #[search]
#     pub title: String,
#     #[search(text, filterable)]
#     pub category: String,
#     #[search(filterable)]
#     pub published: bool,
#     #[search(filterable, sortable)]
#     pub views: i64,
#     #[search(filterable, sortable)]
#     pub published_at: Option<Timestamp>,
# }
# impl Searchable for Post {}
# async fn example() -> laravel::Result<()> {
let posts = Post::search("rust")
    .filter(Post::published.eq(true))
    .filter(Post::views.ge(100))
    .filter(Post::category.is_in(["tutorials", "news"]))
    .filter(Post::published_at.is_not_null())
    .get()
    .await?;
// published:true AND views >= 100 AND (category:'tutorials' OR category:'news')
//     AND NOT _nulls:'published_at'
# Ok(()) }
```

| Filter | Algolia's filter |
| --- | --- |
| `eq`, `ne`, `lt`, `le`, `gt`, `ge` on a number or a time | `views >= 100` |
| `eq` and `ne` on text or a `bool` | `category:'news'`, `NOT published:true` |
| `is_in`, `is_not_in` | `(category:'a' OR category:'b')`, `NOT category:'a' AND NOT category:'b'` |
| `is_null`, `is_not_null` | `_nulls:'published_at'`, `NOT _nulls:'published_at'` |
| `is_in` an empty list | Nothing is asked of Algolia, and nothing is found |

Text is quoted with `\` and `'` escaped, as Laravel Scout writes it. Algolia compares only numbers by size, so `lt`, `le`, `gt` and `ge` on text fail with an error that says so.

### Ordering

Algolia sorts through replicas: copies of the index that rank by one field first. `search:index` makes two for each field marked `#[search(sortable)]`, and `order_by`, `latest` and `oldest` search the one they need:

```rust,no_run
# use laravel::model::model;
# use laravel::search::Searchable;
# use laravel::time::Timestamp;
# #[model(searchable)]
# pub struct Post { pub id: i64, #[search] pub title: String, #[search(sortable)] pub published_at: Option<Timestamp> }
# impl Searchable for Post {}
# async fn example() -> laravel::Result<()> {
// Searches the replica `posts_published_at_desc`.
let newest = Post::search("rust").latest(Post::published_at).get().await?;
# Ok(()) }
```

- A search orders by one field. Two orders fail with an error, because a replica sorts by one.
- Laravel lets you order by the key without a mark, but Algolia needs a replica for it too. Mark the key `#[search(sortable)]` to order by it.
- `ALGOLIA_REPLICAS=standard`, the default, makes standard replicas: every result is in order, and each replica's records count toward your Algolia plan. `virtual` makes [virtual replicas](https://www.algolia.com/doc/guides/managing-results/refine-results/sorting/in-depth/replicas/), which add no records, but sort only the relevant results, so the order is relevance first. Your plan must have them.
- A replica exists once `search:index` has run. Ordering before then fails with an error that says to run it, unless the index doesn't exist either, which finds nothing.

### Pagination

`paginate` and `simple_paginate` work as on every engine. `paginate` reads the total from Algolia's `nbHits`. Algolia returns the first 1,000 results of a search, so the pages after them are empty. Raise its `paginationLimitedTo` setting with `IndexSettings::set` when you need more. A window of more than 1,000 results takes several requests.

### Engine options and raw answers

`options` merges search parameters into the request, each replacing the engine's value of the same name. The engine asks only for each hit's `objectID`, with highlighting off, so ask for more when you read the raw answer:

```rust,no_run
# use laravel::model::model;
# use laravel::search::Searchable;
# #[model(searchable)]
# pub struct Post { pub id: i64, #[search] pub title: String, #[search(filterable)] pub category: String }
# impl Searchable for Post {}
use serde_json::json;

# async fn example(user_id: i64) -> laravel::Result<()> {
let answer = Post::search("rust")
    .options(json!({
        "attributesToRetrieve": ["title"],
        "attributesToHighlight": ["title"],
        "facets": ["category"],
        "userToken": user_id.to_string(),
    }))
    .raw()
    .await?;

let categories = &answer["facets"]["category"];
let first_title = answer["hits"][0]["_highlightResult"]["title"]["value"].as_str();
# Ok(()) }
```

Passing `filters` replaces the expression the engine builds, which is how you write an `OR` across fields. `userToken` ties searches to a user in Algolia's analytics.

### Searching from the browser

Algolia's InstantSearch and autocomplete libraries search Algolia from the browser. [`search_key`] makes a secured key for one model's index and its replicas from your search-only key, valid for 25 hours, as Scout Extended's `Algolia::searchKey` does. It's made without a request to Algolia, so you can make one for each page:

```rust,no_run
# use laravel::model::model;
# use laravel::search::Searchable;
# #[model(searchable)]
# pub struct Post { pub id: i64, #[search] pub title: String }
# impl Searchable for Post {}
use laravel::http::Json;
use laravel_scout_algolia::SearchKey;

pub async fn search_key() -> laravel::Result<Json<SearchKey>> {
    Ok(Json(laravel_scout_algolia::search_key::<Post>()?))
}
```

The JSON has Algolia's names: `{ "appId": "..", "apiKey": "..", "indexName": "posts", "validUntil": 1765152000 }`. To restrict a key further, such as to one team's records, start from [`SearchKey::builder`]:

```rust,no_run
# use laravel::model::model;
# use laravel::search::Searchable;
# #[model(searchable)]
# pub struct Post { pub id: i64, #[search] pub title: String, #[search(filterable)] pub team_id: i64 }
# impl Searchable for Post {}
use laravel::time::ToSpan;
use laravel_scout_algolia::SearchKey;

# fn example(team_id: i64, user_id: i64) -> Result<(), laravel_scout_algolia::Error> {
let key = SearchKey::builder::<Post>()
    .filters(format!("team_id = {team_id}"))
    .user_token(user_id.to_string())
    .valid_for(1.hour())
    .generate()?;
# Ok(()) }
```

The filters apply to every search made with the key, joined with the browser's own by `AND`.

### What the engine can't do

- Semantic and hybrid searches fail: Algolia doesn't search by your application's embeddings. Its NeuralSearch is turned on for an index in the dashboard, when your plan has it, and then serves the index's text searches.
- A search orders by one field at a time, through its replica.
- Text and booleans compare by equality only.
- A search whose terms aren't blank needs a text field to match them against.

Errors for these say what to do instead.

### A second Algolia application

The provider registers one engine, configured by `AlgoliaConfig`. For another Algolia application, register an [`AlgoliaEngine`] under a driver name of your own, and choose it with `SEARCH_ENGINE`:

```rust,no_run
use laravel::Application;
use laravel_scout_algolia::{AlgoliaConfig, AlgoliaEngine};

Application::configure().with_services(|app| {
    app.search().extend("algolia-eu", |_app, _definition| async {
        let mut config = AlgoliaConfig::default();
        config.app_id = Some("EU12345678".into());
        config.admin_key = std::env::var("ALGOLIA_EU_SECRET").ok();

        Ok(AlgoliaEngine::new(config)?)
    });
});
```

`search:index` sends this engine its settings, from the `AlgoliaConfig` you make it from, so register a model's [settings](#settings-of-your-own) there with `config.index::<Post>(..)`. `algolia:sync` and [`search_key`] keep to the provider's `AlgoliaConfig`: `algolia:sync` fails while `SEARCH_ENGINE` chooses this engine, and keys are made for the application of the `ALGOLIA_*` variables.

## Testing your application

Laravel's search guide suggests the `database` engine for most tests, and that still holds. To test what your application sends to Algolia, fake it: the fake keeps the records, settings and searches in memory, answers the engine as Algolia would, and needs no credentials and no network. Run `search:index` in the test, as you would on a deploy, before you filter, order or facet:

```rust,ignore
use laravel::model::create;
use laravel::testing::prelude::*;

use app::models::Post;

fn on_algolia() -> Application {
    app::testing::configure()
        .with_env("SEARCH_ENGINE", "algolia")
        .create()
}

#[laravel::test(app = on_algolia)]
async fn published_posts_are_found_on_algolia(app: Application) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();
    app.command("search:index").await.assert_successful();

    let post = create!(Post { title: "Rust tips", body: "Ownership and borrowing", published: true }).await?;

    algolia.assert_indexed::<Post>(&post.id);
    assert_eq!(
        Post::search("rust").filter(Post::published.eq(true)).keys().await?,
        [post.id]
    );
    algolia.assert_searched(|search| search.filters() == Some("published:true"));

    Ok(())
}
```

| Method | What it does |
| --- | --- |
| `records::<Post>()`, `record::<Post>(&key)` | The records of a model's index, as the engine sent them |
| `settings::<Post>()`, `settings_of("posts_views_desc")` | The settings of an index or a replica |
| `index_names()` | The indexes that exist, replicas included |
| `searches()`, `requests()` | Every search, and every request, the fake answered |
| `assert_indexed::<Post>(&key)`, `assert_not_indexed::<Post>(&key)` | Pass when the index holds, or doesn't hold, the record |
| `assert_searched(\|search\| ..)` | Passes when a search matches |
| `edit_settings::<Post>(json!({ .. }))` | Changes settings as someone would in the dashboard |
| `fail_with(503)`, `recover()` | Answers every request with an error status, and stops |

The fake matches whole words and the last word as a prefix, as Algolia does by default, without typo tolerance. It filters and facets only the attributes the settings declare, as Algolia does, and sorts replicas by their ranking. It doesn't go through the HTTP client, so a test's own `http::client::fake()` is unaffected. Dropping the fake ends it.

## Coming from the PHP packages

| laravel/scout and algolia/scout-extended | laravel-scout-algolia |
| --- | --- |
| `SCOUT_DRIVER=algolia` | `SEARCH_ENGINE=algolia` |
| `SCOUT_PREFIX`, `SCOUT_QUEUE` | `SEARCH_PREFIX`, `SEARCH_QUEUE` |
| `ALGOLIA_APP_ID`, `ALGOLIA_SECRET` | The same |
| `use Searchable;` and `toSearchableArray()` | `#[model(searchable)]` and the `#[search(..)]` marks |
| `searchableAs()` | `#[model(searchable(index = "articles"))]` |
| `shouldBeSearchable()` | `Searchable::indexed` |
| `Post::search('rust')->where('published', true)` | `Post::search("rust").filter(Post::published.eq(true))` |
| `->whereIn(..)`, `->whereNotIn(..)` | `.filter(Post::category.is_in(..))`, `is_not_in` |
| `->orderBy('views', 'desc')` | `.latest(Post::views)`, through a replica |
| `->paginate(15)`, `->raw()`, `->options([..])` | `.paginate(15)`, `.raw()`, `.options(json!({ .. }))` |
| `config('scout.algolia.index-settings')` and `scout:sync-index-settings` | `AlgoliaConfig::index::<Post>(IndexSettings)` and `search:index` |
| `php artisan scout:import`, `scout:flush`, `scout:delete-index` | `laravel search:import`, `search:flush`, `search:delete-index` |
| `php artisan scout:sync` | `laravel algolia:sync` |
| `scout:optimize` and the `config/scout-posts.php` files | The marks, and `IndexSettings` in code |
| `Algolia::searchKey(Post::class)` | `laravel_scout_algolia::search_key::<Post>()` |
| `SCOUT_IDENTIFY` | `options(json!({ "userToken": .. }))` |
| `scout.soft_delete` | `Searchable::indexed` leaves trashed rows out |

Some things work differently:

- Sorting needs `search:index` to have made the replicas, and uses one field at a time. Scout lets you declare replicas in the settings and search them by name.
- `algolia:sync` doesn't write settings files: settings live in your code, so it prints the lines that keep the dashboard's values. Settings your code doesn't set are left alone.
- The engine writes records with `updateObject`, which adds or replaces a whole record.
- Search keys are made from `ALGOLIA_SEARCH_KEY`. Scout Extended finds or creates a search key through the API with the admin key.

Not carried over: aggregators and `scout:make-aggregator` (Laravel Rust gives each model an index of its own), splitters, `scout:reimport` (`search:import --fresh` empties the index first), `scout:status`, `searchable()` and `unsearchable()` on collections (use `search::sync`), the `__soft_deleted` attribute, the `X-Forwarded-For` header of `SCOUT_IDENTIFY`, and direct access to Algolia's API clients.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests index and search real models on SQLite, with Algolia answered by the fake, and check what goes over HTTP with the framework's HTTP fake:

```shell
cargo test -p laravel-scout-algolia
cargo clippy -p laravel-scout-algolia --all-targets -- -D warnings
```

The crate has not been run against Algolia's own service. What it sends was checked against a local stand-in written from [Algolia's OpenAPI description of the Search API](https://github.com/algolia/api-clients-automation/tree/main/specs/search): the hosts and headers, the batch, search, settings, clear, delete and task requests, the filter syntax, and secured search keys, whose output matches Algolia's PHP client byte for byte. If Algolia answers something differently from what you expect, please open an issue.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

[`AlgoliaConfig`]: https://docs.rs/laravel-scout-algolia/latest/laravel_scout_algolia/struct.AlgoliaConfig.html
[`AlgoliaEngine`]: https://docs.rs/laravel-scout-algolia/latest/laravel_scout_algolia/struct.AlgoliaEngine.html
[`IndexSettings`]: https://docs.rs/laravel-scout-algolia/latest/laravel_scout_algolia/struct.IndexSettings.html
[`search_key`]: https://docs.rs/laravel-scout-algolia/latest/laravel_scout_algolia/fn.search_key.html
[`SearchKey::builder`]: https://docs.rs/laravel-scout-algolia/latest/laravel_scout_algolia/struct.SearchKey.html#method.builder
