# Changelog

All notable changes to `laravel-scout-algolia` are documented here.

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
