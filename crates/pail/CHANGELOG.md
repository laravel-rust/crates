# Changelog

All notable changes to `laravel-pail` are documented here.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-pail@0.3`.

Nothing changes in how the package is used.

- At `-vv`, a line written inside one of the spans that Laravel Rust 0.5's `ai` feature opens, such as `ai.prompt`, `ai.step` and `ai.tool`, shows the span with its `gen_ai.` fields, which say the agent, the provider, the model and the tool. None of them repeats another field, so nothing is left out.

## 0.3.1

A correction from installing 0.3.0 from crates.io in a Laravel Rust 0.4 application.

### Fixed

- With Laravel Rust 0.4, `-vv` showed `sentry.name` and `sentry.op` on the line of every span. Laravel adds both to its spans for its telemetry export, and they repeat the span's name and kind, as the `otel.` fields do. They are left out now.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-pail@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-pail@0.1`.

Nothing changes in how the package is used.

## 0.1.0

- The `pail` command, which shows the application's log messages in the terminal as they are written, whatever channel they go to.
- Filters: `--filter`, `--message`, `--level`, and `--user` or `--auth`.
- `-v` for each message's fields and context, and `-vv` for its source and spans.
- A logging layer that passes messages on only while a command is tailing, and cleans up after a command that was killed.
- `PailServiceProvider`, which reads `PAIL_ENABLED`.
