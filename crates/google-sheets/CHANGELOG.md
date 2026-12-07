# Changelog

All notable changes to `laravel-google-sheets-api` are documented here.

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
