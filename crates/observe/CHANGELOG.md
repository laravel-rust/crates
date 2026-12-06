# Changelog

All notable changes to `laravel-observe` are documented here.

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
