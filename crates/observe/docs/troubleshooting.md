# When something looks wrong

[Back to the guide](README.md)

**The dashboard says its tables are missing, or older than this version.** Run your migrations: `laravel migrate`, with `--force` in production. Until you do, your application runs as usual and Observe records nothing.

**The dashboard is empty.** What was recorded is written every few seconds (`OBSERVE_FLUSH_SECONDS`), so wait a moment. Check that `ObserveServiceProvider` is registered in the application that does the work: a queue worker or a scheduler that runs without it records nothing. Check `OBSERVE_ENABLED`, and that the paths and commands you expect aren't in `OBSERVE_IGNORE_PATHS` or `OBSERVE_IGNORE_COMMANDS`. Look at the window: a new application has nothing in the last 24 hours to compare with.

**It answers 403 in production.** That is the dashboard being closed. Set `OBSERVE_TOKEN`, or give an `allow` rule. See [Who may open the dashboard](access.md).

**My spans don't show.** Add `tracing` to your application with `cargo add tracing`. Spans at `trace` level are not recorded, and a span with the same name in the same module is one function, however many places open it.

**A job is not on the trace of the request that dispatched it.** The job was dispatched outside a request, a command or a scheduled task, or before the upgrade to 0.2. Both the process that dispatches and the one that runs the job need the provider.

**A handler or a function is listed as blocking only on my laptop.** A debug build is many times slower than a release build, and a busy machine stretches every measurement. Judge blocking in a release build, on a machine that isn't short of processor time. To switch the measurement off, set `OBSERVE_BLOCKING_MS=0`.

**An index suggestion looks wrong.** Observe reads a statement's text and the table's indexes, not its data or the query plan. Run the statement with `EXPLAIN` before you add an index to a large table, and see [how far to trust a suggestion](slow-queries.md#how-the-advice-is-made-and-how-far-to-trust-it).

**Some characters show as `?`.** On MySQL or MariaDB, the `observe_*` tables were made in a character set that can't hold them, which happens with tables made by 0.1 on a MariaDB database that defaults to `latin1`. Convert them with `alter table ... convert to character set utf8mb4`.

**SQLite says the database is locked.** Use WAL mode and a busy timeout in your `DATABASE_URL`: `?mode=rwc&journal_mode=wal&busy_timeout=5000`.

**A percentile looks a little off.** Percentiles are read from forty fixed ranges of durations, which is what lets processes and minutes be added together, so they are right to within half the width of their range. A percentile is never shown above the slowest execution that was kept.

**Something else.** [Open an issue](https://github.com/laravel-rust/crates/issues) with what you did, what you expected and what you saw.
