# Changelog

All notable changes to `laravel-bugsnag` are documented here.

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
