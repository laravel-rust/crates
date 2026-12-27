# Changelog

All notable changes to `laravel-rollbar` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-rollbar@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-rollbar@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-rollbar@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-rollbar@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-rollbar@0.1`.

Nothing changes in how the package is used.

## 0.1.0

- `RollbarServiceProvider`, which sends to Rollbar's item API every error Laravel's error handler reports: errors that fail a request, queued jobs that fail for good, failed commands, scheduled tasks, ticks and background work, and errors passed to `laravel::report`, as `error` items, and panics as `critical` ones.
- Logged messages as items of their own from `ROLLBAR_LEVEL`, which is `error` unless set. `none` turns Rollbar off.
- Items with the error and its causes, the route, job or command they happened in, the request (its URL without the query string, method, route, request ID and client address), the person, Laravel's context and your custom data, the environment, the code version and the server.
- The person from the signed-in user with `RollbarConfig::person_from`, from `set_person`, or from Laravel's context. Email addresses and usernames are sent only with `ROLLBAR_CAPTURE_EMAIL` and `ROLLBAR_CAPTURE_USERNAME`.
- Telemetry: the start of the work, the matched route, logged messages, database queries, outgoing HTTP requests and earlier items.
- Scrubbing of secret fields with `ROLLBAR_SCRUB_FIELDS` and `ROLLBAR_SCRUB_SAFELIST`, query strings in any text included. Request headers and query parameters only when switched on, and never the body.
- `report`, `report_with`, `log`, `log_with`, and `critical` to `debug` for reporting yourself, and `add_custom`, `remove_custom` and `set_context` for the rest of a request or job.
- `before_send` callbacks that change or drop an item.
- The `rollbar:deploy` command and `Rollbar::deploy` for Rollbar's deploy API.
- Delivery in the background, with a timeout, retries, a limit of items per request, job or command, payloads trimmed under 128 KB, items dropped while Rollbar answers `429`, and a flush when the server, a queue worker or a command ends.
- `laravel_rollbar::fake()` for tests, and `RollbarLayer` for a `tracing` subscriber of your own.
