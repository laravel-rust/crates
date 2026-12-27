# Changelog

All notable changes to `laravel-observe` are documented here.

## 0.9.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which version 0.8 of this crate can't be built with. Version 0.8 stays the one for applications on Laravel Rust 0.6, 0.7 for Laravel Rust 0.5, 0.6 for Laravel Rust 0.4, 0.5 for Laravel Rust 0.3, and 0.4 for Laravel Rust 0.2: `cargo add laravel-observe@0.8`.

Nothing changes in how the package is used, and no table changes: upgrade the crate together with Laravel Rust and restart.

## 0.8.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which version 0.7 of this crate can't be built with. Version 0.7 stays the one for applications on Laravel Rust 0.5, 0.6 for Laravel Rust 0.4, 0.5 for Laravel Rust 0.3, and 0.4 for Laravel Rust 0.2: `cargo add laravel-observe@0.7`.

Nothing changes in how the package is used, and no table changes: upgrade the crate together with Laravel Rust and restart.

## 0.7.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.6 can't be built with. Version 0.6 stays the one for applications on Laravel Rust 0.4, 0.5 for Laravel Rust 0.3, and 0.4 for Laravel Rust 0.2: `cargo add laravel-observe@0.6`.

Nothing changes in how the package is used, and no table changes: upgrade the crate together with Laravel Rust and restart.

- The spans that Laravel Rust 0.5's `ai` feature opens, such as `ai.prompt`, `ai.step` and `ai.tool`, are recorded like any other span and show in an execution's waterfall with their `gen_ai.` fields, which say the agent, the provider, the model and the tool. None of them repeats another field, so nothing is left out.

## 0.6.1

A correction from installing 0.6.0 from crates.io in a Laravel Rust 0.4 application.

### Fixed

- With Laravel Rust 0.4, every execution was stored with two attributes of Laravel's own telemetry export, `sentry.name` and `sentry.op`, which repeat the execution's name and kind. They are left out now, as the `otel.` fields are. Executions that 0.6.0 recorded keep the two attributes.

Nothing changes in the tables: there is no migration to run.

## 0.6.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.3, and 0.4 for Laravel Rust 0.2: `cargo add laravel-observe@0.5`.

Nothing changes in how the package is used, and no table changes: upgrade the crate together with Laravel Rust and restart.

- Executions keep their identifiers in uppercase. Laravel Rust 0.4 writes its own ULIDs in lowercase; Observe's stay as the ones already stored, so a search by `id` finds old and new executions alike.

## 0.5.1

A correction from installing 0.5.0 from crates.io in a new Laravel Rust 0.3 application and loading a long list of log lines in the browser.

### Fixed

- On the **Logs** page, a load of older lines took the page longer the more lines it already held, because the browser went over every line on the page again for each load: a seventh of a second with 1,800 lines on the page and close to a second with 11,400, on the test machine. A line far from the screen is now left out of layout and painting until it comes near. With 11,400 lines on the page a load takes the page under a fifth of a second, and a window of 12,600 lines loads to its end in under a quarter of the time. Every line is still found when the page is searched for text, selected with the rest, and printed.

Nothing changes in what is recorded or kept: there is no migration to run.

## 0.5.0

For Laravel Rust 0.3, which this version requires. An application on Laravel Rust 0.3 couldn't be built with 0.4, which brought Laravel Rust 0.2 along with it. Version 0.4 stays the one for Laravel Rust 0.2.

### Changed

- Laravel Rust 0.3 refuses a change whose token no longer goes with the session with status 403 and says why in a header, where 0.2 answered 419. An error's page still says that the session has expired when **Mark as resolved**, **Ignore** or **Open again** is refused for that reason.

Nothing changes in what is recorded or kept: there is no migration to run, and what was recorded under Laravel Rust 0.2 is shown as before.

## 0.4.1

Corrections from installing 0.4.0 from crates.io in a new application and watching it in the browser under steady traffic.

### Fixed

- On the **Logs** page, every load of older lines drew every line on the page again, twice, and so did every refresh of a list that is followed. Each load took longer than the one before it: in a window of 11,000 lines the tenth took two seconds on the test machine and the thirtieth six, and a tab that went on loading stood still. A line is now drawn once and stays where it is, and the same window loads to its end in twenty seconds.
- **Load older lines** gave up the keyboard's focus when it was pressed, so the button had to be found again for every load. The focus now stays on it, and goes to the first of the last lines when there are no more to load.
- When the level, the search or the window was changed while older lines were on their way, the button of the new list could go on reading **Loading older lines** and do nothing.
- On an error's page, **Mark as resolved**, **Ignore** and **Open again** put the page out of sight until its new state had been loaded, and gave up the keyboard's focus. The page now stays where it is and the focus stays on the button that was pressed.
- In **How durations are spread**, a tall first column covered the figures of the gridlines, and the line of one mark ran through the label of another when the median and the 95th percentile lay close together. The figures are now drawn over the columns, and a label goes on the side of its line where it reaches over no other line, wherever there is such a place.

Nothing changes in what is recorded or kept: there is no migration to run.

## 0.4.0

Several services in one place: every pod of every service records into one database, one dashboard shows them all, and a trace follows a request from service to service.

### Added

- Three modes, set with `OBSERVE_MODE`. `standalone` records and serves the dashboard, as before, and is the default. `record` only records, for the pods of a service. `dashboard` only serves, for the one application people open to look at all of them.
- A database of Observe's own: `OBSERVE_DATABASE_URL` names it, or `OBSERVE_DB_CONNECTION` a connection the application defines. Observe's tables are then kept there and not in the application's database, and the new `observe:migrate` command creates them and brings them up to date. Applications that are already running find the new tables within half a minute. One built without Laravel's driver for that database stops when it starts and names the feature to add. A single application can use it too.
- A dashboard shows every service that records into its database, one at a time, chosen from a list at the head of the navigation. `OBSERVE_SERVICES` limits which. An application that records can show other services beside its own data the same way.
- The **Services** page: each service with its requests, server errors, response times, job runs, open errors and how many of its processes are up, and a map and a table of which service calls which.
- The **Instances** page: every server and queue worker of a service, and every command that keeps running, under its cluster and namespace, with its pod, container, node and release, whether it is up or when it was last heard from, what it ran, and the processor time and memory it used against the limits of its container, or of the service systemd runs it as. Memory is what a process holds of its own, its heap and its stacks; what it holds with the files it has mapped is there on pointing at it. On Linux.
- Memory that keeps growing is pointed out: a process whose own memory climbs along a line up to its latest reading, by a tenth and 8 MB at least, and gives none of it back. The page says how fast it grows and when it reaches its limit. What a process takes when it starts is not counted, and neither is memory that is given back. It is counted on the overview and beside the Instances link.
- Where a process runs: `OBSERVE_CLUSTER`, `OBSERVE_NAMESPACE`, `OBSERVE_POD`, `OBSERVE_CONTAINER` and `OBSERVE_NODE`. In Kubernetes the pod and the namespace are found without them, and OpenTelemetry's `OTEL_RESOURCE_ATTRIBUTES` is read when it is set.
- A trace across services. Requests made with Laravel's HTTP client carry `traceparent` and `tracestate` headers (W3C Trace Context), and a request that arrives with them continues that trace, under the request, job or command that made the call. `OBSERVE_PROPAGATE` is `true`, `outgoing` (send, and continue nothing: for a service strangers can call) or `false`. A service traced by something else that speaks the standard is on the same trace. `laravel_observe::propagate` is the hook for a `Client` an application registers or builds itself.
- **On the same trace** now draws the whole trace: every execution that was kept of it, in every service the dashboard shows, with a lifeline for each service and a link to each execution. In the waterfall, the graph and the sequence of an execution, a request another service answered names that service and leads to what it did.
- Search fields for where something ran, on executions and log lines: `pod`, `container`, `namespace` (or `ns`), `cluster`, `node` and `role`, which is `server`, `worker`, `command` or `daemon` (a command that keeps running). A console command that ran is no instance of its service, and what it ran knows where it ran all the same.
- An execution says where it ran: its pod, container, namespace, cluster and node, each a link to the executions that ran there.
- A dashboard that only serves clears out the old data of services that have recorded nothing for two hours, which nobody else would.
- In the JSON API: `service` on every call, `GET /observe/api/services`, `GET /observe/api/instances`, an execution's `service`, `place` and `related_cut`, and `memory` among the findings.

### Changed

- With `OBSERVE_SAMPLE_RATE` below `1`, which ordinary executions are kept is decided by their trace, so a request, the jobs it dispatched and the requests it made to other services are kept together or not at all, and services with the same rate keep the same traces. It used to be every so-manyth execution of a process.
- In the search, `pod` is the pod a process runs in. It used to be another name for `instance`, which still goes by `host` and `hostname`.
- The dashboard's addresses carry `service=` when it shows more than the application itself.

### Fixed

- In the sequence view, the name of a call the application makes to its own code could run past the right edge of the drawing when the execution talked to nothing else.
- The bar of the minute that is passing was cut by the right edge of a chart for part of each minute. A chart over time now spans whole slots, from the start of its first to the end of its last.
- Pointing at a bar showed the figures of the bar beside it over part of the bar's width.
- When a queue worker stopped, the write it makes as it ends could be listed among the application's background tasks.
- On a touch screen, a tap on a value at the right edge of a list could search for that value at once: its two buttons come up over the value's end there, under the finger. The tap that brings them up now chooses nothing.
- What Observe writes every few seconds came in any number of rows, and a database connection prepares and keeps a statement for each number of rows it was ever asked to write at once. On SQLite, which holds those statements in the application's own memory, a server's memory climbed by tens of megabytes over its first hours. Rows are now written 1, 2, 4, 8 and so on at a time, so a table has a handful of statements.

### Upgrading

Two tables are new. Run your migrations after you upgrade, with `--force` in production:

```shell
laravel migrate --force
```

Requests made with Laravel's HTTP client now carry two headers with random identifiers. Set `OBSERVE_PROPAGATE=false` if they must not. An application that registers its own `Client` adds `.before_sending(laravel_observe::propagate)` to it to send them.

## 0.3.1

Corrections from installing 0.3.0 in a new application by its README.

### Fixed

- The README said that in the `local` environment the dashboard is open to everyone. That holds only until you set a rule with `allow`: a rule is asked in every environment, `local` too. The README, the guide and the documentation of `allow` now say so, and the README's example sets its rule outside `local` only, which keeps the dashboard open on your own machine. Nothing changed in who is let in.
- `OBSERVE_KEEP_DAYS=0` and `OBSERVE_HISTORY_DAYS=0` were read as one day without saying so. The README says it now, and `GET /observe/api/meta` reports the days that apply.
- The README counted six migrations. There are nine, since 0.2.
- The guide said that signing in with the token is remembered in your session. It is remembered in the browser for thirty days, and changing the token signs everyone out.

### Upgrading

Nothing to migrate. Upgrade the crate and restart.

## 0.3.0

Finding things: a search bar on every list, in the Kibana Query Language, and one execution as a waterfall, a graph or a sequence.

### Added

- A search bar on every list: requests, jobs, commands and the other kinds of work, slow queries, slow functions, errors, traces and logs. It reads the Kibana Query Language: `status >= 500 and duration > 1s`, `kind: job and not user: *`, `path: /checkout/*`, `error: "timed out"`. Fields hold keywords, text, numbers, HTTP statuses, durations, times, levels and true or false, and each is matched as what it is. The charts and the sentence above a list follow the search.
- The fields of a log line and the attributes of a span are searched by their own names: `fields.order: 349`, `cache.hit: false`.
- Suggestions under the bar for fields, their values and the words that join tests, worked with the arrow keys; the last eight searches of each list, kept in the browser; and a **Syntax** panel with the fields of the list and examples made of them.
- A search that can't be read is answered in a sentence, with the place selected in the bar and, for a misspelt field, the name that was probably meant. The list goes on showing the last search that could be read.
- Two buttons beside a value in a list, to add it to the search or to leave it out. On the Logs page every field of a line has them.
- **Show more** under the lists of executions and operations, 50 rows at a time up to 500, and **Export**, which saves the rows on the page as a CSV file. A cell that would start like a formula is written as text.
- The **Graph** view of an execution: what called what, with calls of the same thing from the same place as one box that says how often it ran, and the executions on the same trace beside it.
- The **Sequence** view of an execution: a lifeline for the application and for each database, host, cache or mail server it called, and its calls in the order they were made.
- A search among the spans of one execution, which highlights what it finds in the waterfall, the graph and the sequence.
- A trace or an execution named in full, `trace: 4bf9...` or `id: 01M9...`, is found whenever it ran, not only in the window on screen.
- Links into the search: an execution's user, instance, release and trace each open the Traces page searched for the executions that share it, and the page of a route, job or command opens its executions there.
- In the JSON API: `q` on every list, `tz` for the time zone of dates written without one, `limit` on executions and operations, `GET /observe/api/fields` for what each list is searched by, and `GET /observe/api/entries/{id}/spans` for the spans of an execution that match a search.

### Changed

- The selects of the Traces page (kind, failed, at least so many milliseconds, user, trace) are fields of its search. An address from before, with `kind=`, `min=`, `user=`, `trace=` or `search=` in it, opens as the search it stands for.
- A search may be 2000 characters long, and a longer one is refused instead of cut. A search too long for an address runs like any other and stays out of the address.
- The list of log lines covers whole minutes, as the count above it always did, so the two agree at the edges of a window.
- On the Slow queries and Slow functions pages, the sentence at the top counts what stands out in the window whatever is searched for.
- The trail in the heading keeps to one line, so a long route name no longer moves the page when it arrives on a phone. Fields are 16 pixels on a touch screen, so a phone no longer zooms into them.

### Fixed

- A dashboard opened just after the application started could say that its tables were missing: every request but the first was answered 503 while the first was still looking for them.

### Upgrading

Nothing to migrate. Upgrade the crate and restart.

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
