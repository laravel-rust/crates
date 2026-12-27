# Changelog

All notable changes to `laravel-salesforce` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-salesforce@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-salesforce@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-salesforce@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-salesforce@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-salesforce@0.1`.

Nothing changes in how the package is used.

## 0.1.1

Fixes from installing 0.1.0 in a new application and following its README:

- `Token::api_version()` gives the configured version when `SF_API_VERSION` or `with_config` names one. It gave `None`, so the README's sign-in check printed `API version None`.
- Installation adds serde and serde_json, which the examples use.
- A `database` cache store needs one of Laravel Rust's database features and the cache table: the README says so, and where the cache guide shows the migration.
- The token example no longer says `token()`, `instance_url()` and `base_url()` don't sign in. Only `has_token()` doesn't; the others sign in first when a flow can.
- The sObject Collections upsert example matches records by an external ID field, `External_Id__c`, rather than `Email`.
- Testing your application shows the handler its test needs, and says that under the fake an API route needs no `SF_STORAGE=cache`.
- More than one org keeps the second client in a service, with a type of its own, since the provider binds `Salesforce` already.
- The tests use plainly fake tokens and signatures.

## 0.1.0

- `SalesforceServiceProvider`, which reads Forrest's `SF_*` variables (also as `SALESFORCE_*`), binds the `Salesforce` client, and checks the configuration at boot.
- Signing in with the OAuth 2.0 web server flow, with a state and a PKCE code challenge kept in the session, and two routes for it: `GET /salesforce/authenticate` and the callback. `authorize()` and `callback(&request)` serve them from your own handlers.
- Signing in with the username-password, JWT bearer (RS256, with a PKCS#8 or PKCS#1 key) and client credentials flows, on the first call.
- Tokens encrypted with the application's key, and kept in the session, the cache or the client itself. An expired session is renewed with the refresh token, or by signing in again, and the request sent once more.
- A sign-in Salesforce refuses isn't tried again with the same credentials for `SF_LOGIN_RETRY_SECONDS` (60 by default, `0` switches it off), so that a wrong password doesn't get the user locked out. Calls meanwhile fail with Salesforce's error without reaching it, calls that need a token together make one attempt, and changed credentials or a successful sign-in end the wait. A refusal of the application's own account is kept in the cache, under a fingerprint of its settings, whatever `SF_STORAGE` says, so that every session and every process sharing the store waits. A refusal of a person's own password, from `authenticate_user`, is kept with their token.
- SOQL queries with `query` and `query_all`: the first page, every page through `nextRecordsUrl`, a stream of pages, batch sizes, counts, `explain`, and `quote` for values from people. SOSL searches with `search`.
- Records with `sobject(..)`: create, find, find by external ID, update, upsert by external ID, delete, describe, and sObject Collections for up to 200 records.
- Composite and batch requests, limits, versions, resources, identity, Apex REST endpoints with `custom`, and requests to any other resource.
- `Error`, with Salesforce's error codes and an HTTP status for each kind of failure.
- `fake()`, an in-memory org for your application's tests, with assertions.
