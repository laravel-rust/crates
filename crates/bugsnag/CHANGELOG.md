# Changelog

All notable changes to `laravel-bugsnag` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-bugsnag@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-bugsnag@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-bugsnag@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-bugsnag@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-bugsnag@0.1`.

Nothing changes in how the package is used.

## 0.1.1

- `laravel_bugsnag::fake()` keeps what the application reports whatever its API key and its release stage. Before, an application that names its reporting stages in `BUGSNAG_NOTIFY_RELEASE_STAGES`, as the README advises, reported nothing to the fake, because tests run in the `testing` stage. `Bugsnag::should_notify` is `true` while a fake is active.
- Session counts say which kind of process counted them: `HTTP` for the server, `Queue` for a queue worker and `Console` for a command. Before, they always said `HTTP`.
- With backtraces on, the frames of the C library at the bottom of every stack, such as `nptl/pthread_create.c`, are no longer marked as your application's own.
- The README said that an attempt of a job that is tried again leaves a warning on the trail of the attempt that fails for good. It doesn't: every attempt has a trail of its own.

## 0.1.0

- `BugsnagServiceProvider`, which reports every error Laravel's error handler reports: errors that fail a request, panics, queued jobs that fail for good, failed commands, scheduled tasks, ticks and background work as unhandled, and errors passed to `laravel::report` as handled.
- Events with the error and its causes, the route, job or command it happened in, the request with its query string, the user, Laravel's context, the application's version, release stage and type, the hostname, and the versions of Rust and Laravel Rust.
- Breadcrumbs for the start of a request, job, command or scheduled task, for logged messages, database queries, outgoing HTTP requests and earlier errors, and `leave_breadcrumb` for your own.
- `notify`, `notify_with` and `notify_error` for reporting by hand, and `set_user`, `set_context`, `add_metadata` and feature flags for the rest of a request or job.
- Logged messages as events of their own from `BUGSNAG_LOGGER_LEVEL`.
- Release stages and `BUGSNAG_NOTIFY_RELEASE_STAGES`, redacted keys, discarded error types, and `on_error` callbacks that change or discard an event.
- Session tracking with `BUGSNAG_CAPTURE_SESSIONS` and `start_session`.
- The `bugsnag:deploy` command and `Bugsnag::build` for build notifications.
- Delivery in the background, in batches, with a timeout and retries, and a flush when the server or a queue worker shuts down.
- `laravel_bugsnag::fake()` for tests, and `BugsnagLayer` for a `tracing` subscriber of your own.
