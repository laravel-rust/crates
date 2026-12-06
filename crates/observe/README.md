# Observe for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-observe.svg)](https://crates.io/crates/laravel-observe)
[![Documentation](https://docs.rs/laravel-observe/badge.svg)](https://docs.rs/laravel-observe)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

See what your [Laravel Rust](https://laravel.com/rust) application is doing: every request, job, command and scheduled task, the queries and outgoing calls inside them, the errors they hit and the lines they logged. There is nothing to instrument. Add the provider, run your migrations, and open `/observe`.

![The overview page of the dashboard](https://raw.githubusercontent.com/laravel-rust/crates/main/crates/observe/art/overview.png)

Everything is stored in your own database and served by your own application. There is no service to sign up for, and nothing leaves your servers.

This is a community package. It isn't affiliated with, or endorsed by, Laravel.

- [What you get](#what-you-get)
- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
- [Usage](#usage)
- [What is recorded, and what is not](#what-is-recorded-and-what-is-not)
- [How it works](#how-it-works)
- [In production](#in-production)
- [Testing your application](#testing-your-application)
- [Coming from Telescope, Pulse or Nightwatch](#coming-from-telescope-pulse-or-nightwatch)
- [What comes next](#what-comes-next)
- [Development](#development)
- [Changelog](#changelog)
- [Security vulnerabilities](#security-vulnerabilities)
- [License](#license)

## What you get

A dashboard with a page for each kind of work your application does, and three pages for looking into things.

| Page | What it shows |
| --- | --- |
| Overview | One sentence about the window you are looking at, then requests, server errors, median and 95th percentile response time, the slowest and the busiest routes, where request time goes, and the open errors |
| Requests | Every route with its calls, failures, median, 95th percentile and total time. A route's own page adds how its durations are spread and its latest, slowest and failed executions |
| Jobs, Commands, Scheduled tasks | The same figures per job, per console command and per scheduled task. Ticks, background tasks and workflows get a page as soon as your application runs one |
| Queries | Every statement your application runs, grouped by its text with the values taken out |
| Outgoing requests | Calls made with Laravel's HTTP client, grouped by method and host |
| Cache, Redis, Mail, Views | Each appears once your application uses it |
| Your spans | Spans you open in your own code with `tracing` |
| Errors | Reported errors grouped by type and place, with a state (open, resolved, ignored), how often and how recently each happened, and the executions it happened in. A resolved error that comes back opens again by itself |
| Traces | A search over single executions by kind, outcome, duration, user, text or trace. Each execution opens as a waterfall of everything it did, with its log lines on the same clock |
| Logs | The lines your application logged, filtered by level and text, each linked to the execution it was written in |

Above every page runs the tape: the last day, week or month at a glance, with the window you are looking at marked on it. Drag across it to look at another stretch of time.

![One request as a waterfall](https://raw.githubusercontent.com/laravel-rust/crates/main/crates/observe/art/trace.png)

The dashboard follows new activity every few seconds while the window ends at now, has a light and a dark theme, and offers every chart as a table.

## Requirements

- Rust 1.99 or later
- Laravel Rust 0.2
- A database connection. Observe stores what it records in your application's default database, so your application needs one of Laravel's `database-sqlite`, `database-postgres` or `database-mysql` features

Its tests run on SQLite, and the whole package has been run under real traffic on SQLite, PostgreSQL 16, MySQL 8.0 and MariaDB 10.11.

On MariaDB, declare the connection as MariaDB, with `DB_CONNECTION=mariadb` and a `mariadb://` URL. With a `mysql://` URL Laravel writes MySQL's statements, and MariaDB refuses some of them.

## Installation

Add the crate to your application:

```shell
cargo add laravel-observe
```

Register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_observe::ObserveServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ObserveServiceProvider);
        })
}
```

Create its tables with your application's migrations:

```shell
laravel migrate
```

Restart your application and open `/observe`. In the `local` environment the dashboard is open to everyone. Everywhere else it is closed until you [say who may open it](#who-may-open-the-dashboard).

The provider does five things:

- adds a logging layer that turns the spans Laravel already opens into what the dashboard shows
- adds six migrations, for tables whose names all start with `observe_`
- serves the dashboard and its JSON under `/observe`
- writes what was recorded every few seconds, and once more as the process stops
- clears out old data once an hour, and adds the `observe:prune` command to do it by hand

Queue workers and the scheduler record their work the same way, as long as they run the same application. There is nothing extra to start.

## Configuration

Everything has a default. These are the variables you can set in `.env`:

```ini
OBSERVE_ENABLED=true
OBSERVE_PATH=/observe
OBSERVE_TOKEN=
OBSERVE_APPLICATION=
OBSERVE_INSTANCE=
OBSERVE_RELEASE=
OBSERVE_SAMPLE_RATE=1
OBSERVE_SLOW_MS=1000
OBSERVE_FLUSH_SECONDS=5
OBSERVE_KEEP_DAYS=7
OBSERVE_HISTORY_DAYS=90
OBSERVE_LOGS=true
OBSERVE_IGNORE_PATHS=
OBSERVE_IGNORE_COMMANDS=
```

| Variable | What it does | Default |
| --- | --- | --- |
| `OBSERVE_ENABLED` | Whether anything is recorded and the dashboard is served | `true` |
| `OBSERVE_PATH` | Where the dashboard is served | `/observe` |
| `OBSERVE_TOKEN` | A secret, at least 16 characters, that opens the dashboard outside the `local` environment | none |
| `OBSERVE_APPLICATION` | The name this application's data is stored under, so that several applications can share one database | `APP_NAME` |
| `OBSERVE_INSTANCE` | The name of this process in the data | the host name and the process identifier |
| `OBSERVE_RELEASE` | The version of your application that is running. It is stored with every execution and every error | none |
| `OBSERVE_SAMPLE_RATE` | The share of ordinary executions that are kept one by one, from `0` to `1`. Failed and slow executions are always kept, and every execution is counted in the figures whatever this says | `1` |
| `OBSERVE_SLOW_MS` | Executions that take at least this long are always kept | `1000` |
| `OBSERVE_FLUSH_SECONDS` | How often what was recorded is written to the database | `5` |
| `OBSERVE_KEEP_DAYS` | How many days single executions and log lines are kept | `7` |
| `OBSERVE_HISTORY_DAYS` | How many days the figures behind the charts are kept | `90` |
| `OBSERVE_LOGS` | Whether log lines are recorded | `true` |
| `OBSERVE_IGNORE_PATHS` | Requests whose path starts with one of these are not recorded. Separate them with commas. The dashboard's own path is always ignored | none |
| `OBSERVE_IGNORE_COMMANDS` | Console commands that are not recorded, separated by commas. A trailing `*` matches every command that starts with the text before it. They are added to the defaults | `migrate*`, `db:*`, `observe:*`, `make:*`, `key:generate` |

A setting that cannot work, such as a sample rate of `3` or a token of five characters, stops your application at boot with a message that names it.

### Who may open the dashboard

In the `local` environment, everyone. Elsewhere, nobody, until you choose one of two ways in.

The first is a token. Set `OBSERVE_TOKEN` to a long random value, and the dashboard asks for it once per browser:

```ini
OBSERVE_TOKEN=3f9c1d7a52e84b0e9a6d2c8f41b7e035
```

The second is a rule of your own. `allow` takes a closure that gets the request and answers whether it may see the dashboard. Use it to let in your signed-in administrators:

```rust,ignore
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_observe::{ObserveConfig, ObserveServiceProvider};

use crate::models::User;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ObserveServiceProvider);
        })
        .with_config(|config, _| {
            config.section_mut::<ObserveConfig>().allow(|request| async move {
                Ok(request.user::<User>().await?.is_some_and(|user| user.is_admin))
            });
        })
}
```

The dashboard's routes are in the `web` group, so the session, and with it the signed-in user, is there for your rule to read. A visitor who is turned away gets a `403`.

Both ways can be set at once: a visitor who signed in with the token is let in without asking your rule.

### Changing the configuration in code

`ObserveConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_observe::{ObserveConfig, ObserveServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ObserveServiceProvider);
        })
        .with_config(|config, _| {
            let local = config.app.env.is_local();
            let observe = config.section_mut::<ObserveConfig>();

            // Keep every execution while developing, a tenth of them in production.
            observe.sample_rate = if local { 1.0 } else { 0.1 };
            observe.ignore_paths.push("/healthz".to_owned());
            observe.max_spans = 1_000;
        })
}
```

Two settings exist only in code: `max_spans`, how many spans are listed per execution (500), and `max_logs`, how many log lines are tied to one execution (200). What goes beyond them is still counted.

## Usage

### Reading the dashboard

Start with the overview. Its first sentence says how the window went, and the figures under it compare the window with the one before it.

Every page reads the same window. Choose a length at the top right, or drag across the tape to pick any stretch of the last month. A window that ends at now follows new activity every few seconds; press **Live** to pause it.

From any list you can go one level down: a route to its own page, an execution to its waterfall, an error to the executions it happened in, a log line to the execution it was written in.

In a waterfall, select a span to see its details. A database span shows its statement, an outgoing request its address and status, a span of your own its fields and where it was opened.

### Saying who is using the application

Observe shows a user beside each execution when it knows one. Tell it wherever the user is known, for example in a middleware that runs after the session starts:

```rust
laravel_observe::identify(42);
laravel_observe::identify("taylor@example.com");
```

The name can be anything that tells your users apart. It is stored as text, and you can search executions by it on the Traces page.

If your application already adds the user to Laravel's context, with `laravel::context::add("user_id", user.id)` for example, Observe finds it there and you don't need to call `identify`. It looks for the keys `user.id`, `user_id`, `auth.id` and `auth_id`.

### Your own spans

Laravel opens spans for requests, jobs, queries and the rest. To see a part of your own code as a span in the waterfall and on the **Your spans** page, open one with [`tracing`](https://docs.rs/tracing):

```rust
use tracing::Instrument;

#[tracing::instrument(skip_all, fields(order = order_id))]
async fn reserve_stock(order_id: i64) {
    // ...
}

async fn checkout(order_id: i64) {
    reserve_stock(order_id).await;

    async {
        // ...
    }
    .instrument(tracing::info_span!("charge_card", order = order_id))
    .await;
}
```

A span's fields are kept with it, so don't put secrets in them. Spans at `trace` level are not recorded.

### Log lines

Observe records the lines your application logs at its own log level, `LOG_LEVEL`. A line written inside a request, a job or a command is tied to that execution and shows up in its waterfall as a tick at the moment it was written.

```rust
tracing::info!(order = 7, total = 4_900, "Starting checkout");
```

To record nothing from the log, set `OBSERVE_LOGS=false`. Errors are still recorded.

### Errors

Every error Laravel reports becomes an occurrence of an error on the Errors page: a handler that returns a `500`, a panic, a job that fails, anything you pass to `laravel::report`. Errors of one type from one place in your code are one error, whatever their message says.

Responses your application returns on purpose, such as a `404` from `abort!` or a `422` from validation, are not errors. They are counted as client errors on the route.

Mark an error as resolved once you have fixed it. If it is reported again, it opens again by itself. Ignore an error you don't mean to fix; it stays out of the open list however often it happens.

### What is kept, and for how long

Observe keeps two kinds of data.

**Figures** are counts and durations per operation and per minute. They are what the charts, the percentiles and the lists are made of, they count every execution, and they are small. Figures older than two days are folded into one row per hour, and they are kept for `OBSERVE_HISTORY_DAYS`.

**Single executions** are the rows you open as a waterfall, with their spans and log lines. They are kept for `OBSERVE_KEEP_DAYS`. On a busy application you don't need all of them: `OBSERVE_SAMPLE_RATE=0.1` keeps one ordinary execution in ten, and still keeps every failed one and every one slower than `OBSERVE_SLOW_MS`.

The server and the queue workers clear out old data once an hour. To do it by hand, or from the scheduler of an application that runs neither for long:

```shell
laravel observe:prune
```

### Several applications, one database

Applications that share a database each see their own data, told apart by `OBSERVE_APPLICATION`, which defaults to `APP_NAME`. Give two deployments of one application the same name and they add up to one; give them different names and each gets its own dashboard.

### Releases

Set `OBSERVE_RELEASE` when you deploy, for example to a version number or a commit:

```ini
OBSERVE_RELEASE=1.4.2
```

Every execution then says which release ran it, and every error says in which release it was first and last seen.

## What is recorded, and what is not

Observe records what Laravel's own spans carry, which was designed to be safe to export:

- A request's method, path, route, status and duration. Not its headers, cookies, query string or body
- A database statement's text with every value replaced by `?`. Never the values
- An outgoing request's method and address, with the values in its query string replaced by `REDACTED`. Not its headers or body
- A cache operation's store and key
- That an email was rendered and sent, by which mailer, and to how many recipients. Not the addresses, the subject or the body
- Log lines as your application wrote them, and the fields of the spans you open yourself
- The values your application added to Laravel's context with `context::add`, which Laravel also writes to your log. Not the ones added with `add_hidden`

**A request's path, a cache key, your context values, your own span fields and your own log messages are stored as written.** Don't put secrets in them.

## How it works

Laravel opens a [tracing](https://laravel.com/rust/docs/tracing) span for every request, command, job attempt, scheduled task and tick, and inside those for every database statement, outgoing request, cache operation and email. Observe adds a layer to Laravel's logger that listens to them. That is why there is nothing to instrument: the instrumentation is already there.

The layer builds each execution in memory, on the span it belongs to. When Laravel says the execution has ended, the layer adds it to the figures of its minute and puts it in a buffer. Every few seconds a tick writes the buffer to the database in a handful of statements, off the request path. A console command writes as it finishes, so short-lived processes lose nothing.

Durations are counted into forty fixed ranges, from under 0.2 milliseconds to over two hours. Fixed ranges are what lets counts from different processes, minutes and operations be added together, and percentiles are read from them. A percentile is therefore an estimate: it is right to within half the width of its range. Up to thirty seconds that is about a fifth of the value. Above that the ranges are wider and the estimate is rougher.

The dashboard is a page and a JSON API that your application serves. Its scripts, styles and fonts are embedded in the crate, so it needs no build step and loads nothing from other hosts.

## In production

**Close the dashboard.** Outside `local` it is closed by default. Open it with `OBSERVE_TOKEN` or with `allow`, as [described above](#who-may-open-the-dashboard).

**Mind the volume.** Figures cost a few rows per operation per minute. Single executions cost a row each, plus their spans, so on a busy application set `OBSERVE_SAMPLE_RATE` below `1` and keep fewer days.

**Mind the database.** Observe writes to your application's default connection. On PostgreSQL and MySQL that is one short burst of writes every few seconds per process. On SQLite, every writer takes turns: use WAL mode and a busy timeout in your `DATABASE_URL` (`?mode=rwc&journal_mode=wal&busy_timeout=5000`).

**A database that is away costs you charts, not requests.** Recording never touches the database on the request path. If a write fails, Observe says so in your log at most once every five minutes, keeps the last ten minutes of figures for the next attempt, and drops the rest.

**Queue workers and the scheduler** record their work as long as they run with the provider registered. One-off commands write what they recorded as they finish, and give up after three seconds if the database doesn't answer.

**The log level.** Laravel's database, cache and mail spans are `debug` spans. With Observe installed they are created whatever your `LOG_LEVEL` says, which costs a little on every query. Your log output doesn't change.

## Testing your application

Laravel installs no logging layers in tests, so Observe records nothing while your tests run, and they run as before.

The dashboard's routes do exist in tests. If your tests assert on your application's full list of routes, or you want Observe out of the way entirely, switch it off for the test application:

```rust,no_run
use laravel::Application;
use laravel_observe::ObserveServiceProvider;

fn create() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ObserveServiceProvider);
        })
        .with_env("OBSERVE_ENABLED", "false")
        .create()
}
```

## Coming from Telescope, Pulse or Nightwatch

Observe is not a port of one PHP package. It covers ground that Laravel for PHP splits between three tools, and stores everything in your own database the way Telescope and Pulse do.

| In Laravel for PHP | In Observe |
| --- | --- |
| Telescope's request, command, job and schedule watchers | The Requests, Commands, Jobs and Scheduled tasks pages, and each execution's waterfall |
| Telescope's query, cache, mail and HTTP client watchers | The Queries, Cache, Mail and Outgoing requests pages, and the spans inside a waterfall |
| Telescope's exception and log watchers | The Errors and Logs pages |
| Telescope's `filter` and `tag` callbacks | `OBSERVE_SAMPLE_RATE`, `OBSERVE_IGNORE_PATHS`, `OBSERVE_IGNORE_COMMANDS` and `identify` |
| `telescope:prune` | `observe:prune`, which also runs by itself once an hour |
| The `viewTelescope` and `viewPulse` gates | `ObserveConfig::allow`, or `OBSERVE_TOKEN` |
| Pulse's slow requests, slow queries, slow jobs and slow outgoing requests cards | Each page's list sorted by 95th percentile or total time, with every operation counted, not only the slow ones |
| Pulse's exceptions card | The Errors page |
| Pulse's `Pulse::record` for your own measurements | Not yet. See [What comes next](#what-comes-next) |
| Nightwatch's timeline of a single request, job or command | The Traces page, and each execution's waterfall |
| Nightwatch's exceptions and issue tracking | The Errors page, with the states open, resolved and ignored |
| Nightwatch's hosted service | Nothing to sign up for: your database, your application |

Request bodies, headers and session data, which Telescope can show, are not recorded.

## What comes next

This is the first release. It records and shows; it does not yet act. Planned, in this order:

- A page per user, releases compared before and after, runtime figures per process, and counters and gauges of your own
- Alerts, service level objectives, and rules about how production should behave
- Page views, Web Vitals and JavaScript errors from the browser, tied to the server's traces
- One trace across several applications, and a server for coding agents to read all of it

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests feed the recorder spans shaped like Laravel's, and run the whole package inside a booted Laravel Rust application with a database:

```shell
cargo test -p laravel-observe
cargo clippy -p laravel-observe --all-targets -- -D warnings
```

The dashboard is plain HTML, CSS and JavaScript modules in `resources/dashboard`, embedded as they are. In a debug build Laravel reads them from disk, so you can edit them while your application runs.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

The dashboard's two typefaces, Instrument Sans and Fragment Mono, are embedded under the SIL Open Font License 1.1. Their license texts are in `resources/dashboard/fonts`.
