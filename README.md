# Laravel Rust packages

Community packages for [Laravel Rust](https://laravel.com/rust). Each crate lives in [`crates/`](crates) and is published on crates.io on its own, so you install only the ones you need.

> [!NOTE]
> These packages are maintained by the community. They are not affiliated with, or endorsed by, Laravel.

| Crate | What it does |
| --- | --- |
| [`laravel-apn`](crates/apn) | Apple Push Notification service channel: push to iPhone, iPad, Mac and Apple Watch over HTTP/2, with VoIP and Live Activities |
| [`laravel-app-modules`](crates/app-modules) | Modules for large applications: crates in your workspace with their own routes, views, translations, config, migrations, seeders and commands, enabled or disabled without recompiling, with `module:*` commands and generators |
| [`laravel-bugsnag`](crates/bugsnag) | Bugsnag error reporting: unhandled errors, panics and failed jobs, with breadcrumbs, request data, sessions and build notifications |
| [`laravel-charts`](crates/charts) | Charts built in Rust and drawn by Chart.js, ECharts, Highcharts, ApexCharts, Billboard.js, Frappe Charts, FusionCharts or Lightweight Charts |
| [`laravel-chunk-upload`](crates/chunk-upload) | Chunked and resumable uploads from Resumable.js, Dropzone, Flow.js, Plupload, jQuery File Upload and others, assembled without holding the file in memory |
| [`laravel-composite-relations`](crates/composite-relations) | Relations on keys of more than one column: has-one, has-many and belongs-to with eager loading in one query, existence filters, counts, and writes that set every key column |
| [`laravel-cookie-consent`](crates/cookie-consent) | Cookie banner: one include in your layout, the answer stored in an encrypted cookie and available to views and handlers |
| [`laravel-deep-relations`](crates/deep-relations) | Relations through any number of tables: has-many-deep, has-one-deep and belongs-to-through, with eager loading in one query, pivots and polymorphic steps |
| [`laravel-dusk`](crates/dusk) | Browser tests: your application served on a real port inside the test and Chrome driven over the DevTools Protocol, with Dusk's steps, waits and assertions, pages, components, `login_as` and failure screenshots |
| [`laravel-dynamodb`](crates/dynamodb) | DynamoDB models: keys, a query builder that chooses Get, Query or Scan, conditional writes, counters, batches and paging, with requests signed for AWS and an in-memory fake |
| [`laravel-elasticsearch`](crates/elasticsearch) | Elasticsearch: connections from your `.env`, indices, documents, searches and bulk writes through one facade, console commands for indices and aliases, and your application's log written in the Elastic Common Schema |
| [`laravel-geospatial`](crates/geospatial) | Spatial columns and queries on PostgreSQL with PostGIS, MySQL and MariaDB: points, lines and polygons with WKT, WKB and GeoJSON, distance and within/contains filters, and geometry columns in migrations |
| [`laravel-google-sheets-api`](crates/google-sheets) | Google Sheets: read, write, append and clear values, manage sheets and spreadsheets, list spreadsheets through Drive, with service accounts, OAuth user tokens or an API key, and an in-memory fake for tests |
| [`laravel-heroicons`](crates/heroicons) | Heroicons for views: all 1,288 icons embedded |
| [`laravel-html`](crates/html) | Painless HTML: a fluent element builder, and form fields that fill themselves in from old input, a model or a starting value, in Rust and in templates |
| [`laravel-icons`](crates/icons) | SVG icons in views: icon sets, default classes and attributes, and an `svg()` template function |
| [`laravel-imap-client`](crates/imap-client) | IMAP: accounts from `.env` over TLS, STARTTLS or plain with a password or XOAUTH2, folders, a query builder for messages, attachments, flags, threads, IDLE with an `imap:idle` command and events, and in-memory mailboxes for tests |
| [`laravel-kafka`](crates/kafka) | Kafka: publish with a fluent builder, consume with groups, middlewares, retries and a dead letter queue, `kafka:consume` workers that stop gracefully, SASL and TLS, and a fake for tests |
| [`laravel-ldap`](crates/ldap) | LDAP: named connections, a query builder, entries, users and groups, and signing users in against OpenLDAP or Active Directory |
| [`laravel-livewire`](crates/livewire) | Livewire components: state on the server, pages kept in step by the official livewire.js, with actions, `wire:model`, validation, events, nested and full-page components, query-string properties, pagination, downloads, `wire:navigate` and a testing API, hardened over five rounds of independent security review |
| [`laravel-microsoft-teams`](crates/microsoft-teams) | Microsoft Teams notification channel: Adaptive Cards through Workflows webhooks |
| [`laravel-observe`](crates/observe) | Self-hosted observability: requests, jobs, commands, queries, errors, traces and logs, recorded with no code changes and shown in a dashboard your application serves. Points at slow queries with the indexes they need, and at slow functions and blocked threads. Every list is searched in the Kibana Query Language, and a trace opens as a waterfall, a graph or a sequence |
| [`laravel-onesignal-channel`](crates/onesignal) | OneSignal notification channel: push to users, devices, segments and tags |
| [`laravel-pail`](crates/pail) | Tail the application's logs in the terminal, live, with filters, whatever channel they are written to |
| [`laravel-postgresql-enhanced`](crates/postgresql-enhanced) | PostgreSQL in migrations and queries: extensions, views and materialized views, functions, triggers, domains, index options, extra column types, zero-downtime migrations, full-text search and CTEs |
| [`laravel-query-cte`](crates/query-cte) | Common table expressions (`WITH` and `WITH RECURSIVE`) for the query builder on SQLite, PostgreSQL, MySQL and MariaDB, in selects, inserts, updates and deletes |
| [`laravel-repositories`](crates/repositories) | Repositories for models: criteria, a RequestCriteria that searches, filters, sorts and eager-loads from the query string, cached reads that clear themselves on writes, validators, transformers and generators |
| [`laravel-rollbar`](crates/rollbar) | Rollbar error reporting: errors, panics, failed jobs and logged errors, with the person, the request, telemetry and deploy notifications |
| [`laravel-salesforce`](crates/salesforce) | Salesforce's REST API: the web server, username-password, JWT bearer and client credentials sign-ins, SOQL and SOSL, records, composite and batch requests, with tokens kept encrypted |
| [`laravel-saml`](crates/saml) | SAML 2.0 single sign-on as a service provider for several identity providers: signed and encrypted messages checked in pure Rust, single logout, metadata, and login and logout events, hardened over three rounds of independent security review |
| [`laravel-scout-algolia`](crates/scout-algolia) | Algolia engine for Laravel Rust's search: models indexed and searched through Algolia, with filters, replicas for ordering, index settings kept in code and secured search keys |
| [`laravel-short-url`](crates/short-url) | Short URLs: custom keys, single-use and scheduled links, query forwarding and visit tracking |
| [`laravel-zipstream`](crates/zipstream) | Streaming zip downloads built from files, storage disks, URLs and raw data |

## Benchmarks

[Livewire: PHP and Rust](benchmarks/livewire/README.md) serves the same components from PHP Livewire 3.8.13 on Laravel 12 and from `laravel-livewire` on Laravel Rust, on one GitHub-hosted machine, and checks every answer before it measures. In the published run, the Rust version answered 4.4 to 12.3 times as many requests per second as PHP's faster setup, Octane on FrankenPHP. Anyone can run it again from the repository's Actions tab.

## Compatibility

A package is released for one minor version of Laravel Rust. Cargo treats 0.6 and 0.7 as different crates, so a package built for Laravel Rust 0.6 doesn't compile in an application on 0.7. Each package's README says which Laravel Rust it needs.

| Package | For Laravel Rust 0.7 | For Laravel Rust 0.6 | For Laravel Rust 0.5 | For Laravel Rust 0.4 | For Laravel Rust 0.3 | For Laravel Rust 0.2 |
| --- | --- | --- | --- | --- | --- | --- |
| `laravel-apn` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-app-modules` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-bugsnag` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-charts` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-chunk-upload` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-composite-relations` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-cookie-consent` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-deep-relations` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-dusk` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-dynamodb` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-elasticsearch` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-geospatial` | not released yet | 0.2 | none | none | none | 0.1 |
| `laravel-google-sheets-api` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-heroicons` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-html` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-icons` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-imap-client` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-kafka` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-ldap` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-livewire` | 0.8 | 0.7 | 0.6 | 0.5 | 0.4 | 0.3 |
| `laravel-microsoft-teams` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-observe` | 0.9 | 0.8 | 0.7 | 0.6 | 0.5 | 0.4 |
| `laravel-onesignal-channel` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-pail` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-postgresql-enhanced` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-query-cte` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-repositories` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-rollbar` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-salesforce` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-saml` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-scout-algolia` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-short-url` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |
| `laravel-zipstream` | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 | 0.1 |

To take a package's version for an earlier Laravel Rust, name it: `cargo add laravel-observe@0.8` for Laravel Rust 0.6. `laravel-geospatial` has no version for Laravel Rust 0.3, 0.4 and 0.5, which give a package no way to read a geometry column. All packages need Rust 1.99 or later.

## Installing a package

Every package is a normal crate with a service provider. Add the crate, then register its provider in `src/app.rs`:

```shell
cargo add laravel-microsoft-teams
```

```rust
use laravel::Application;
use laravel_microsoft_teams::TeamsServiceProvider;

Application::configure()
    .with_providers(|providers| {
        providers.add(TeamsServiceProvider);
    })
```

Each crate's README covers its configuration and usage.

## Development

```shell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

Tests run inside a booted Laravel Rust application, with the HTTP client and the notification system faked, so they need no network and no services.

[MAINTAINING.md](MAINTAINING.md) describes how the packages follow each release of Laravel Rust, the tests that need a database or a browser, and how a release is made.

## License

MIT. See [LICENSE.md](LICENSE.md).
