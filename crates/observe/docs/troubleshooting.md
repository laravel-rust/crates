# When something looks wrong

[Back to the guide](README.md)

**The dashboard says its tables are missing, or older than this version.** Run your migrations: `laravel migrate`, with `--force` in production. Until you do, your application runs as usual and Observe records nothing. With a database of Observe's own (`OBSERVE_DATABASE_URL` or `OBSERVE_DB_CONNECTION`), the command is `laravel observe:migrate`, and the dashboard names it. Applications that are running find the tables within half a minute, without a restart.

**The application stops when it starts, and names `OBSERVE_DATABASE_URL`.** The address is of a database the application has no driver for. Add the feature the message names to `laravel-rust` in the application's `Cargo.toml`, such as `database-postgres`: an application needs the driver of Observe's database also when its own database is another kind.

**The dashboard says it has no database to read from.** `OBSERVE_DB_CONNECTION` names a connection the application's database configuration doesn't define, or the application has no database at all. The message says which.

**The dashboard is empty.** What was recorded is written every few seconds (`OBSERVE_FLUSH_SECONDS`), so wait a moment. Check that `ObserveServiceProvider` is registered in the application that does the work: a queue worker or a scheduler that runs without it records nothing. Check `OBSERVE_ENABLED`, and that the paths and commands you expect aren't in `OBSERVE_IGNORE_PATHS` or `OBSERVE_IGNORE_COMMANDS`. Look at the window: a new application has nothing in the last 24 hours to compare with.

**It answers 403 in production.** That is the dashboard being closed. Set `OBSERVE_TOKEN`, or give an `allow` rule. See [Who may open the dashboard](access.md).

**A service is missing from the dashboard.** It appears once it has recorded something into the database the dashboard reads: check that both have the same `OBSERVE_DATABASE_URL`, that the service runs with `OBSERVE_MODE=record` or `standalone`, and that `OBSERVE_SERVICES` of the dashboard, if it is set, names it. Two services with the same `APP_NAME` are one service: give them different names, or set `OBSERVE_APPLICATION`.

**A request to another service starts a new trace there.** The trace goes along with requests made through Laravel's HTTP client. An application that registers a `Client` of its own adds `.before_sending(laravel_observe::propagate)` to it. Check `OBSERVE_PROPAGATE` on both sides: `false` sends nothing, and `outgoing` or `false` continues nothing. A proxy between the two has to pass the `traceparent` and `tracestate` headers on.

**Both ends of a call are recorded, and the trace shows only one.** Single executions are kept by trace, so the two services keep the same traces when they have the same `OBSERVE_SAMPLE_RATE`. A service that keeps a smaller share has gaps.

**The Instances page shows no processor time or memory.** They are read from `/proc`, which is there on Linux. A process is pointed out for growing memory after thirty readings in the window you are looking at: half an hour in the window of an hour, longer in a longer one.

**My spans don't show.** Add `tracing` to your application with `cargo add tracing`. Spans at `trace` level are not recorded, and a span with the same name in the same module is one function, however many places open it.

**A job is not on the trace of the request that dispatched it.** The job was dispatched outside a request, a command or a scheduled task, or before the upgrade to 0.2. Both the process that dispatches and the one that runs the job need the provider.

**A handler or a function is listed as blocking only on my laptop.** A debug build is many times slower than a release build, and a busy machine stretches every measurement. Judge blocking in a release build, on a machine that isn't short of processor time. To switch the measurement off, set `OBSERVE_BLOCKING_MS=0`.

**An index suggestion looks wrong.** Observe reads a statement's text and the table's indexes, not its data or the query plan. Run the statement with `EXPLAIN` before you add an index to a large table, and see [how far to trust a suggestion](slow-queries.md#how-the-advice-is-made-and-how-far-to-trust-it).

**Some characters show as `?`.** On MySQL or MariaDB, the `observe_*` tables were made in a character set that can't hold them, which happens with tables made by 0.1 on a MariaDB database that defaults to `latin1`. Convert them with `alter table ... convert to character set utf8mb4`.

**SQLite says the database is locked.** Use WAL mode and a busy timeout in your `DATABASE_URL`: `?mode=rwc&journal_mode=wal&busy_timeout=5000`.

**A percentile looks a little off.** Percentiles are read from forty fixed ranges of durations, which is what lets processes and minutes be added together, so they are right to within half the width of their range. A percentile is never shown above the slowest execution that was kept.

**Something else.** [Open an issue](https://github.com/laravel-rust/crates/issues) with what you did, what you expected and what you saw.
