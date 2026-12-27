# Changelog

All notable changes to `laravel-scout-algolia` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-scout-algolia@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-scout-algolia@0.4`.

Nothing changes in how the package is used.

- The README says that `ALGOLIA_HOSTS` takes URLs, such as `https://search.example.com`: a bare host name stops the application as it starts. It also adds Laravel's `search` feature with `cargo add laravel-rust --features search`, which keeps the features an application has, where the line it showed for `Cargo.toml` dropped them.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-scout-algolia@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-scout-algolia@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-scout-algolia@0.1`.

Nothing changes in how the package is used.

## 0.1.1

- `algolia:sync` fails with an error that says so when `SEARCH_ENGINE` chooses another engine, such as one registered for a second Algolia application, instead of comparing the indexes of the application in `AlgoliaConfig`.
- The warning `search:index` logs when it replaces settings changed outside your code now names every one of them, including a setting put back to Algolia's default. When both the dashboard and your code changed since the last sync, it says so.
- `search:index` and `algolia:sync` warn about settings that name attributes the records don't have, such as a field without a `#[search(..)]` mark, which Algolia accepts and ignores.
- The errors for a missing application ID or admin key also name the `AlgoliaConfig` field to set, for an engine made with `AlgoliaEngine::new`.
- README: add `serde_json`, which the examples use; mark the fields that settings name, as `likes` in the ranking example; and say which commands and keys work with a second Algolia application.

## 0.1.0

- `AlgoliaServiceProvider`, which registers the `algolia` search engine that `SEARCH_ENGINE=algolia` chooses, reads `ALGOLIA_APP_ID`, `ALGOLIA_SECRET`, `ALGOLIA_SEARCH_KEY` and the other `ALGOLIA_*` variables into `AlgoliaConfig`, and adds the `algolia:sync` command.
- Records with the marked fields, the key in its own type, and the key as text in `objectID`, sent in batches of up to 1,000 with `updateObject`, and removed with `deleteObject`.
- Searches with Laravel's filters as Algolia's `filters` expression: numbers and times compared, text, booleans and IDs as facets, lists as alternatives, and `is_null` and `is_not_null` through a `_nulls` attribute.
- Orders through replicas that `search:index` makes for each sortable field, standard or virtual with `ALGOLIA_REPLICAS`.
- Pages from `page` and `hitsPerPage`, or `offset` and `length`, with the total from `nbHits`, `options` merged into each search, and `raw` for Algolia's answer.
- `search:index` sends each index the settings its marks derive, and the settings registered with `AlgoliaConfig::index`, only when they changed, and waits until Algolia has applied them. It keeps replicas the engine didn't make and deletes the ones it no longer needs.
- `algolia:sync`, which compares each registered model's index with your code and with what was last sent, sends your settings, and shows settings changed in the Algolia dashboard with the code that keeps them.
- `search_key` and `SearchKey::builder` for secured API keys restricted to a model's index and its replicas.
- Requests to the read or write host, then Algolia's fallback hosts, with timeouts, and waits for `429` answers. `ALGOLIA_HOSTS` sends them to hosts of your own.
- `laravel_scout_algolia::fake()`, an Algolia in memory for tests.
