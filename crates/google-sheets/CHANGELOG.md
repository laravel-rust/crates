# Changelog

All notable changes to `laravel-google-sheets-api` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-google-sheets-api@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-google-sheets-api@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-google-sheets-api@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-google-sheets-api@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-google-sheets-api@0.1`.

Nothing changes in how the package is used.

## 0.1.1

Fixes in the README, from installing 0.1.0 from crates.io into a new application, following the README, and running every example as a route against a local stand-in for Google:

- The example of rows keyed by the header row printed each name and address in JSON's quotes, as `"name1" <"mail1">`, since a cell is a `serde_json::Value`. It now prints their text with `as_str`.
- How to listen for the `TokenRefreshed` event, and what it holds, with a listener example. The event's API docs use the same example, without `tracing`, which the installation doesn't add.
- `authorize()` asks for the `openid`, `email` and `profile` scopes of social login besides the configured ones, as the README now says.

## 0.1.0

- `SheetsServiceProvider`, which reads the PHP package's `GOOGLE_*` variables, binds the `Sheets` client, and checks the configuration and the service account's key at boot.
- Service accounts, from a JSON key file or the JSON itself in `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION`, signing in with an assertion signed with RS256, with scopes and domain-wide delegation; or from Google's application default credentials: `GOOGLE_APPLICATION_CREDENTIALS`, the Google Cloud CLI's credentials, and the metadata server.
- Users' OAuth tokens with `with_token`, refreshed with their refresh token when they expire or Google refuses them, with an `on_refresh` callback and a `TokenRefreshed` event to store the new one. Tokens from Laravel Rust's social login convert both ways, and `authorize()` asks Google for the configured scopes and a refresh token.
- API keys for spreadsheets anyone with the link can view.
- Access tokens kept in the cache, encrypted with the application's key, until 30 seconds before they expire; calls that need a token at once wait for one request.
- The PHP package's fluent API: `spreadsheet`, `spreadsheet_by_title`, `sheet`, `sheet_by_id`, `range`, `major_dimension`, `value_render_option`, `date_time_render_option`, `all`, `first`, `get` (rows keyed by the header row, into `Row` or your own type), `collection`, `update`, `append` (with keyed rows put in the header row's order), `clear`, `sheet_list`, `add_sheet`, `delete_sheet`, `spreadsheet_properties` as `properties`, `sheet_properties` as `Sheet::properties`, and `spreadsheet_list` from Google Drive, every page of it.
- Value input and insert data options, renaming sheets, creating spreadsheets, batch reads, writes and clears of values, batch updates of a spreadsheet, and `request` and `drive_request` for any other endpoint.
- Errors that carry Google's HTTP status, status name, reason and message.
- Retries of `429`, `408`, `5xx`, rate-limit `403` answers and lost connections, waiting as Google recommends, honouring `Retry-After`, and a timeout for each attempt.
- `fake()`, an in-memory Google for application tests, with assertions.
