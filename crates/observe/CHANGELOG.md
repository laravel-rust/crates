# Changelog

All notable changes to `laravel-observe` are documented here.

## 0.2.0

Pointing at what to fix: slow queries with the indexes they need, slow functions and blocked threads, and jobs on the trace of what dispatched them.

### Added

- The Slow queries page. A statement is flagged as slow when its 95th percentile reaches `OBSERVE_SLOW_QUERY_MS`, as heavy when it takes a fifth of all database time, and as repeated when one execution runs it five times or more, the N+1 pattern. Each shows the executions that run it and how often.
- Index advice for every flagged statement: whether an index serves it, and if not, the index to add, as SQL and as a line for a migration. It is read from the statement's text and the indexes the database reports, on SQLite, PostgreSQL, MySQL and MariaDB.
- The Slow functions page: functions of your own that are slow (`OBSERVE_SLOW_FUNCTION_MS`) or that hold a thread up (`OBSERVE_BLOCKING_MS`), and handlers, jobs and commands by their own time.
- `laravel_observe::measure` and `measure_sync`, to time a future or a closure under a name of your choosing.
- How long each span kept a thread, and its longest stretch on one, in the waterfall. "What stands out" on the overview, and how many statements and functions stand out beside their pages in the navigation.
- A job is on the trace of the request, command or scheduled task that dispatched it. A hidden value in Laravel's context carries the trace along with the job.
- Security headers on every page of the dashboard: a content security policy, `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff` and `Referrer-Policy: same-origin`.
- Dashboard fixes from testing every page in a browser: back, forward and reload bring a page back with its filters, order, window and scroll position; a phone layout with one row of sections; the keyboard focus stays put when a page refreshes itself; long values wrap instead of widening the page; chart labels and time ticks stay readable; the dark theme's greys meet contrast.

### Changed

- Spans of your own are told apart by module as well as by name. Their figures start again from the upgrade.
- Observe's tables are created in `utf8mb4` on MySQL and MariaDB, whatever the database's default.
- A percentile is never shown above the slowest execution that was kept.
- Search terms and filters are cut to 200 characters.

### Fixed

- On PostgreSQL, two spans of one name in different modules could make a write fail with "ON CONFLICT DO UPDATE command cannot affect row a second time".
- A statement that SQLite's driver let go of a moment after its execution ended could be left out of that execution.
- A scheduled task is recorded when the scheduler says it has finished, not only once its span has closed, which could be after the write it belonged in.
- A character that the tables can't hold no longer fails a whole write. It is stored as `?`, and the log says so once.
- A NUL character or an overlong value in a filter no longer makes the API fail. An address that can't name an execution is answered with 404.
- Changing an error's state with a missing or malformed body is answered with 422, in JSON.
- Figures, statement counts and errors are written in one transaction, tried twice, so a failure can't count anything twice.
- The dashboard's own requests no longer become the page Laravel goes back to, and a very long address no longer fails with the cookie session driver.

### Upgrading

Run your migrations (`laravel migrate`, with `--force` in production): there is a new table, `observe_edges`, and new columns on `observe_rollups` and `observe_entries`. Until then nothing is recorded, and the dashboard says why.

## 0.1.0

The first release: recording, storage and the dashboard.

- A logging layer that turns the spans Laravel already opens into executions, with nothing to instrument: requests, jobs, console commands, scheduled tasks, ticks, background tasks and workflows, and inside them database statements, outgoing requests, cache and Redis operations, emails, views and your own `tracing` spans.
- Figures per operation and per minute, with durations counted into forty fixed ranges so that percentiles can be read across processes and over any window. Minutes older than two days are folded into hours.
- Single executions with their spans, log lines and error, kept for `OBSERVE_KEEP_DAYS`. `OBSERVE_SAMPLE_RATE` keeps a share of the ordinary ones, and always the failed and the slow ones.
- Errors grouped by type and place, with the states open, resolved and ignored. A resolved error that is reported again opens again.
- Log lines, tied to the execution they were written in.
- The dashboard, served by the application under `/observe`: an overview, a page per kind of work, Errors, Traces and Logs, with a tape of the last day, week or month above every page for choosing the window. Light and dark themes, a phone layout, and a table for every chart.
- Access: open in the `local` environment, closed elsewhere until `OBSERVE_TOKEN` or `ObserveConfig::allow` opens it.
- `laravel_observe::identify`, to say who is using the application.
- `observe:prune`, which also runs by itself once an hour in the server and in queue workers.
- `ObserveServiceProvider` and `ObserveConfig`, read from the `OBSERVE_*` variables.
- Run under real traffic on SQLite, PostgreSQL 16, MySQL 8.0 and MariaDB 10.11.
