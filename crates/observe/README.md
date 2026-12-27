# Observe for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-observe.svg)](https://crates.io/crates/laravel-observe)
[![Documentation](https://docs.rs/laravel-observe/badge.svg)](https://docs.rs/laravel-observe)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

See what your [Laravel Rust](https://laravel.com/rust) application is doing: every request, job, command and scheduled task, the queries and outgoing calls inside them, the errors they hit and the lines they logged. There is nothing to instrument. Add the provider, run your migrations, and open `/observe`.

![The overview page of the dashboard](https://raw.githubusercontent.com/laravel-rust/crates/main/crates/observe/art/overview.png)

Everything is stored in your own database and served by your own application. There is no service to sign up for, and nothing leaves your servers.

One application, or a system of many: every pod of every service can record into one database, and one dashboard shows them all, with each trace followed from service to service.

It also points at what to fix: the statements that are slow or that run once for every row of a list, each with the index it is missing, and the functions of yours that are slow or that hold a thread up. [The guide](https://github.com/laravel-rust/crates/blob/main/crates/observe/docs/README.md) walks through every screen, with pictures.

This is a community package. It isn't affiliated with, or endorsed by, Laravel.

- [What you get](#what-you-get)
- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
- [Usage](#usage)
- [Several services, one dashboard](#several-services-one-dashboard)
- [What is recorded, and what is not](#what-is-recorded-and-what-is-not)
- [How it works](#how-it-works)
- [In production](#in-production)
- [Upgrading](#upgrading)
- [Testing your application](#testing-your-application)
- [Coming from Telescope, Pulse or Nightwatch](#coming-from-telescope-pulse-or-nightwatch)
- [What comes next](#what-comes-next)
- [Development](#development)
- [Changelog](#changelog)
- [Security vulnerabilities](#security-vulnerabilities)
- [Author](#author)
- [License](#license)

## What you get

A dashboard with a page for each kind of work your application does, a page for the processes it runs in, two pages that point at what to fix, and three for looking into things.

| Page | What it shows |
| --- | --- |
| Overview | One sentence about the window you are looking at, then requests, server errors, median and 95th percentile response time, the slowest and the busiest routes, where request time goes, what stands out among statements and functions, and the open errors |
| Services | When the dashboard shows more than one service: each with its requests, failures, response times, job runs, open errors and how many of its processes are up, and a map of which service calls which |
| Instances | Every server and queue worker of the service: its pod, namespace and cluster, whether it is up, its release, what it ran, and the processor time and memory it used. A process whose memory keeps growing is pointed out, with its rate and when it reaches its limit |
| Requests | Every route with its calls, failures, median, 95th percentile and total time. A route's own page adds how its durations are spread and its latest, slowest and failed executions |
| Jobs, Commands, Scheduled tasks | The same figures per job, per console command and per scheduled task. Ticks, background tasks and workflows get a page as soon as your application runs one |
| Queries | Every statement your application runs, grouped by its text with the values taken out |
| Outgoing requests | Calls made with Laravel's HTTP client, grouped by method and host |
| Cache, Redis, Mail, Views | Each appears once your application uses it |
| Your spans | Spans you open in your own code with `tracing` |
| Slow queries | The statements that are slow, that take a large share of all database time, or that one execution runs again and again (once per row of a list, usually). Each shows where it runs and whether an index serves it, and if none does, the index to add, as SQL and as a line for a migration |
| Slow functions | Your own functions that are slow or that hold a thread up without letting other work run, and the handlers whose own code, outside the queries and calls they make, takes the time |
| Errors | Reported errors grouped by type and place, with a state (open, resolved, ignored), how often and how recently each happened, and the executions it happened in. A resolved error that comes back opens again by itself |
| Traces | Single executions, searched by anything they have: kind, status, duration, user, path, error, trace. Each opens as a waterfall of everything it did with its log lines on the same clock, as a graph of what called what, or as a sequence of its calls. A job is on the trace of the request, command or scheduled task that dispatched it, and so is the request another service answered: the whole trace is drawn with a lifeline for each service |
| Logs | The lines your application logged, searched by level, text, module and their own fields, each linked to the execution it was written in |

Every list has a search bar that reads the Kibana Query Language, so `status >= 500 and duration > 1s` or `level >= warn and fields.order: 349` is all it takes to find something. The bar suggests fields and values as you type, says what is wrong with a search it can't read, and remembers your recent ones. The values in a list add themselves to the search at a click, and **Export** saves what you found as a CSV file.

![A search of the executions](https://raw.githubusercontent.com/laravel-rust/crates/main/crates/observe/art/search.png)

Above every page runs the tape: the last day, week or month at a glance, with the window you are looking at marked on it. Drag across it to look at another stretch of time.

![One request as a waterfall](https://raw.githubusercontent.com/laravel-rust/crates/main/crates/observe/art/trace.png)

The dashboard follows new activity every few seconds while the window ends at now, has a light and a dark theme, and offers every chart as a table.

## Requirements

- Rust 1.99 or later
- Laravel Rust 0.7. For Laravel Rust 0.6, use version 0.8 of this crate (`cargo add laravel-observe@0.8`); for Laravel Rust 0.5, version 0.7; for Laravel Rust 0.4, version 0.6; for Laravel Rust 0.3, version 0.5; for Laravel Rust 0.2, version 0.4
- A database connection. Observe stores what it records in your application's default database, or in [a database of its own](#a-database-of-its-own), so your application needs one of Laravel's `database-sqlite`, `database-postgres` or `database-mysql` features
- Processor time and memory of a process are read from `/proc`, so they are shown for processes that run on Linux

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

The provider does six things:

- adds a logging layer that turns the spans Laravel already opens into what the dashboard shows
- adds its migrations, for tables whose names all start with `observe_`
- serves the dashboard and its JSON under `/observe`
- writes what was recorded every few seconds, and once more as the process stops
- sends the trace along with the requests your application makes with Laravel's HTTP client, and continues the trace of a request that arrives with one
- clears out old data once an hour, and adds the `observe:prune` command to do it by hand

Queue workers and the scheduler record their work the same way, as long as they run the same application. There is nothing extra to start.

That is one application that records and shows its own data. For a system of several services, see [Several services, one dashboard](#several-services-one-dashboard).

## Configuration

Everything has a default. These are the variables you can set in `.env`:

```ini
OBSERVE_ENABLED=true
OBSERVE_MODE=standalone
OBSERVE_PATH=/observe
OBSERVE_TOKEN=
OBSERVE_APPLICATION=
OBSERVE_INSTANCE=
OBSERVE_RELEASE=
OBSERVE_DATABASE_URL=
OBSERVE_DB_CONNECTION=
OBSERVE_SERVICES=
OBSERVE_PROPAGATE=true
OBSERVE_CLUSTER=
OBSERVE_NAMESPACE=
OBSERVE_POD=
OBSERVE_CONTAINER=
OBSERVE_NODE=
OBSERVE_SAMPLE_RATE=1
OBSERVE_SLOW_MS=1000
OBSERVE_SLOW_QUERY_MS=100
OBSERVE_SLOW_FUNCTION_MS=100
OBSERVE_BLOCKING_MS=50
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
| `OBSERVE_MODE` | What this application does: `standalone` records and serves the dashboard, `record` only records, `dashboard` only serves. See [Several services, one dashboard](#several-services-one-dashboard) | `standalone` |
| `OBSERVE_PATH` | Where the dashboard is served | `/observe` |
| `OBSERVE_TOKEN` | A secret, at least 16 characters, that opens the dashboard outside the `local` environment | none |
| `OBSERVE_APPLICATION` | The name this application's data is stored under: the name of the service, when several share one database | `APP_NAME` |
| `OBSERVE_INSTANCE` | The name of this process in the data. Two processes with one name are shown as one, so give each its own | the host name and the process identifier |
| `OBSERVE_RELEASE` | The version of your application that is running. It is stored with every execution and every error | none |
| `OBSERVE_DATABASE_URL` | A database for Observe alone, as a URL. Its tables are kept there and not in your application's database, and `observe:migrate` creates them | none |
| `OBSERVE_DB_CONNECTION` | The name of a database connection your application defines, to keep Observe's tables on. Set this or `OBSERVE_DATABASE_URL`, not both | the default connection |
| `OBSERVE_SERVICES` | The services the dashboard shows, by name and separated by commas. A trailing `*` matches every name that starts with the text before it, and `*` alone matches all | its own application, or every service for `OBSERVE_MODE=dashboard` |
| `OBSERVE_PROPAGATE` | Whether a trace crosses to other services: `true` sends it along with outgoing requests and continues the one a request arrives with, `outgoing` only sends, `false` does neither | `true` |
| `OBSERVE_CLUSTER`, `OBSERVE_NAMESPACE`, `OBSERVE_POD`, `OBSERVE_CONTAINER`, `OBSERVE_NODE` | Where this process runs. In Kubernetes the pod and the namespace are found without them | what `OTEL_RESOURCE_ATTRIBUTES` says, if it is set |
| `OBSERVE_SAMPLE_RATE` | The share of ordinary executions that are kept one by one, from `0` to `1`. Failed and slow executions are always kept, and every execution is counted in the figures whatever this says. A trace is kept whole or not at all | `1` |
| `OBSERVE_SLOW_MS` | Executions that take at least this long are always kept | `1000` |
| `OBSERVE_SLOW_QUERY_MS` | A statement whose 95th percentile is at least this long is listed as slow on the Slow queries page | `100` |
| `OBSERVE_SLOW_FUNCTION_MS` | A function of yours whose 95th percentile is at least this long, or a handler whose own code takes this long on average, is listed as slow on the Slow functions page | `100` |
| `OBSERVE_BLOCKING_MS` | A stretch at least this long on a thread, without giving the thread back, counts as holding it up. `0` switches the measurement off | `50` |
| `OBSERVE_FLUSH_SECONDS` | How often what was recorded is written to the database | `5` |
| `OBSERVE_KEEP_DAYS` | How many days single executions and log lines are kept. A day at least: `0` is read as `1` | `7` |
| `OBSERVE_HISTORY_DAYS` | How many days the figures behind the charts are kept. A day at least: `0` is read as `1` | `90` |
| `OBSERVE_LOGS` | Whether log lines are recorded | `true` |
| `OBSERVE_IGNORE_PATHS` | Requests whose path starts with one of these are not recorded. Separate them with commas. The dashboard's own path is always ignored | none |
| `OBSERVE_IGNORE_COMMANDS` | Console commands that are not recorded, separated by commas. A trailing `*` matches every command that starts with the text before it. They are added to the defaults | `migrate*`, `db:*`, `observe:*`, `make:*`, `key:generate` |

A setting that cannot work, such as a sample rate of `3`, a token of five characters or a mode that doesn't exist, stops your application at boot with a message that names it.

### Who may open the dashboard

In the `local` environment, everyone, until you set a rule of your own. Elsewhere, nobody, until you choose one of two ways in.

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
            if !config.app.env.is_local() {
                config.section_mut::<ObserveConfig>().allow(|request| async move {
                    Ok(request.user::<User>().await?.is_some_and(|user| user.is_admin))
                });
            }
        })
}
```

The dashboard's routes are in the `web` group, so the session, and with it the signed-in user, is there for your rule to read. A visitor who is turned away gets a `403`.

A rule is asked in every environment, `local` too. That is why the example sets it only outside `local`: without the `if`, the dashboard on your own machine opens for your administrators and for nobody else.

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

An execution opens as a waterfall, and the tabs above it show the same execution as a graph of what called what, or as a sequence of its calls. In any of them, select a span to see its details. A database span shows its statement, an outgoing request its address and status, a span of your own its fields and where it was opened.

A job runs later, often in another process, and still it stays on the trace of the request, command or scheduled task that dispatched it. Its waterfall names what started it, and the trace shows them together.

Under the views, **On the same trace** draws the whole trace: every execution that was kept of it, from the first request to the last job, with a lifeline for each service it passed through. Each line leads to that execution's own page.

### Searching

Every list has a search bar. It reads the Kibana Query Language:

| On | Write | To find |
| --- | --- | --- |
| Traces | `status >= 500 and duration > 1s` | Slow requests that failed |
| Traces | `kind: job and failed: true` | Job runs that failed |
| Traces | `user: taylor@example.com and path: /checkout/*` | What one user did in the checkout |
| Traces | `trace: 4bf92f3577b34da6a3ce929d0e0e4736` | A trace, whenever it ran |
| Traces | `namespace: shop and not pod: checkout-7c9b4-*` | What ran in a namespace, outside some pods |
| Logs | `cluster: eu-1 and level >= warn` | Warnings and errors from one cluster |
| Logs | `level >= warn and target: app::jobs` | Warnings and errors from one module |
| Logs | `fields.order: 349` | Every line about one order |
| Requests | `name: /checkout/* and p95 > 200ms` | Slow routes of the checkout |
| Queries | `statement: orders and calls > 100` | Busy statements on one table |
| Errors | `type: *HttpError and count > 10` | Frequent errors of one type |
| Slow queries | `why: repeated` | Statements that run once per row |
| One execution | `kind: query and duration > 10ms` | Its slow statements, highlighted in the waterfall, the graph and the sequence |

A field, a colon and a value; `<`, `<=`, `>` and `>=` for numbers, durations and times; `and`, `or`, `not` and parentheses; `*` for any characters; quotes around a phrase. Words without a field are looked for in names and messages. Routes and Rust paths are written as they are: `name: /products/{slug}`, `target: app::jobs`.

Press **Syntax** beside the bar for the fields of the list you are on, or point at a value in the list and press **+** to search for it. The search is part of the page's address, so a link opens the same search. [Searching](https://github.com/laravel-rust/crates/blob/main/crates/observe/docs/search.md) in the guide has every field of every list, and the same search through the JSON API.

### Saying who is using the application

Observe shows a user beside each execution when it knows one. Tell it wherever the user is known, for example in a middleware that runs after the session starts:

```rust
laravel_observe::identify(42);
laravel_observe::identify("taylor@example.com");
```

The name can be anything that tells your users apart. It is stored as text, and you can search executions by it on the Traces page.

If your application already adds the user to Laravel's context, with `laravel::context::add("user_id", user.id)` for example, Observe finds it there and you don't need to call `identify`. It looks for the keys `user.id`, `user_id`, `auth.id` and `auth_id`.

### Your own spans

Laravel opens spans for requests, jobs, queries and the rest. To see a part of your own code as a span in the waterfall and on the **Your spans** page, open one with [`tracing`](https://docs.rs/tracing), which you add to your application with `cargo add tracing`:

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

For work that isn't a function of its own, such as a call into another crate or a block in the middle of a handler, `measure` wraps a future and `measure_sync` a closure in a span with the name you give it:

```rust
async fn price_cart(order: i64) -> laravel::Result<i64> {
    Ok(order * 100)
}

fn render_receipt(order: i64, total: i64) -> String {
    format!("Order {order}: {total}")
}

async fn checkout(order: i64) -> laravel::Result<String> {
    let total = laravel_observe::measure("price_cart", price_cart(order)).await?;
    let receipt = laravel_observe::measure_sync("render_receipt", || render_receipt(order, total));

    Ok(receipt)
}
```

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

### Slow queries and the indexes they need

The **Slow queries** page lists the statements worth a look in the window you are looking at, and says why with a flag:

- **Slow**: its 95th percentile is at least `OBSERVE_SLOW_QUERY_MS`.
- **Heavy**: it takes a fifth or more of all the time your application spends in the database, over ten runs or more.
- **Repeated**: one execution ran it five times or more. That is usually a statement run once for every row of a list, the N+1 problem, and the fix is one statement for the whole list.

For each statement, Observe reads its text and the indexes of the tables it reads, and says whether an index serves it. When none does, it suggests one, as SQL to run and as a line for a migration:

```text
create index `visits_customer_visited_at_index` on `visits` (`customer`, `visited_at`)

tx.schema().alter("visits", |table| { table.index(["customer", "visited_at"]); }).await?;
```

The columns come in the order an index can use them: the ones compared with `=` first, then one that is compared by range or sorted by. When the suggestion starts with the columns of an index you already have, the page says so: the new index can take the old one's place. When a longer suggestion covers a shorter one on the same table, only the longer one is listed. A statement's own page shows the same advice, the executions that run it and how often each one did.

Treat a suggestion as a lead, not a verdict. Observe doesn't know how many rows a table has, how many distinct values a column holds, or how your database will plan the statement, and an index on a column with two values rarely helps. A statement it could not follow completely, because of an `or`, a subquery or a union, is marked as such. Before you add an index to a large table in production, run the statement with `EXPLAIN`, and add the index in a way your database can do without holding the table for long.

### Slow functions and blocked threads

The **Slow functions** page is about your own code. A function there is a span you opened yourself, with `#[tracing::instrument]`, a span macro or `measure` (see [Your own spans](#your-own-spans)). Functions are told apart by module and name, and each shows the place in your code where its span is opened. A function is **slow** when its 95th percentile is at least `OBSERVE_SLOW_FUNCTION_MS`.

The page also lists your handlers, jobs and commands by their **own time**: how long they took, less the queries, outgoing calls and other spans inside them. A handler with a lot of own time does work of its own, such as rendering, computing or waiting on a lock. It is slow when its own time is `OBSERVE_SLOW_FUNCTION_MS` or more on average.

An async runtime runs many tasks on a few threads, and a task gives its thread back every time it waits. A task that computes for long, or calls something that blocks, such as `std::thread::sleep`, a synchronous file read or a heavy hash, keeps the thread from every other task until it is done. Observe times every stretch your code keeps a thread. A stretch of `OBSERVE_BLOCKING_MS` or longer holds the thread up, and a function that does so at least twice, and in at least one run in two hundred, is listed as **blocking**. Move such work to `laravel::task::spawn_blocking`, or break it into parts.

The stretches are measured by the clock. On a machine that is short of processor time, a stretch includes the time the system gave the thread to another process, which is why a single long stretch does not make a function blocking. A debug build is many times slower than a release build, so judge blocking in a release build. Statements and calls made by Laravel's drivers are not judged: the drivers do their work on threads of their own.

### What is kept, and for how long

Observe keeps two kinds of data.

**Figures** are counts and durations per operation and per minute. They are what the charts, the percentiles and the lists are made of, they count every execution, and they are small. Figures older than two days are folded into one row per hour, and they are kept for `OBSERVE_HISTORY_DAYS`.

**Single executions** are the rows you open as a waterfall, with their spans and log lines. They are kept for `OBSERVE_KEEP_DAYS`. On a busy application you don't need all of them: `OBSERVE_SAMPLE_RATE=0.1` keeps one ordinary execution in ten, and still keeps every failed one and every one slower than `OBSERVE_SLOW_MS`. Which ones are kept is decided by the trace: a request, the jobs it dispatched and the requests it made to other services are kept together or not at all, and services with the same share keep the same traces.

**What each process did and used** is one row per process and minute: how much it ran, the processor time it took and the most memory it held. It is kept for `OBSERVE_KEEP_DAYS`, and a process that has been silent for that long is forgotten.

The server and the queue workers clear out old data once an hour. To do it by hand, or from the scheduler of an application that runs neither for long:

```shell
laravel observe:prune
```

### Releases

Set `OBSERVE_RELEASE` when you deploy, for example to a version number or a commit:

```ini
OBSERVE_RELEASE=1.4.2
```

Every execution then says which release ran it, and every error says in which release it was first and last seen.

## Several services, one dashboard

A system of many services is watched from one place. Every process of every service records into one database, and one application serves the dashboard for all of them. It is the same crate everywhere, told what to do by `OBSERVE_MODE`:

| Mode | Records | Serves the dashboard | For |
| --- | --- | --- | --- |
| `standalone` | yes | yes | One application on its own. The default |
| `record` | yes | no | Every pod of every service of a system |
| `dashboard` | no | yes | The one application people open to look at all of them |

![The services of a system, and which calls which](https://raw.githubusercontent.com/laravel-rust/crates/main/crates/observe/art/services.png)

### A database of its own

Services that are watched together keep what they record in one database, apart from their own. Give every service and the dashboard the same address:

```ini
OBSERVE_DATABASE_URL=postgres://observe:secret@observe-db:5432/observe
```

Observe opens a connection named `observe` to it and keeps its tables there. Your application's own database is left alone: `laravel migrate` no longer creates Observe's tables. One command creates them, and brings them up to date after an upgrade. Run it once when you deploy, from any one of the applications:

```shell
laravel observe:migrate
```

In production it asks first, as `migrate` does; add `--force` to run it from a script. Until it has run, the services run as before, nothing is recorded, and the dashboard says which command is missing. Services that are already running find the tables within half a minute and record from then on: nothing needs a restart.

The database is a PostgreSQL, MySQL, MariaDB or SQLite database like any other, and an application needs Laravel's driver for it: `database-postgres` for the address above, also when its own database is another kind. An application built without the driver stops when it starts, and says which feature to add. If your application already defines a second connection in its database configuration, name it with `OBSERVE_DB_CONNECTION` instead of giving an address.

A single application can use this too, to keep Observe's tables and its writes away from its own database.

### The services

Each service records under its name, which is `OBSERVE_APPLICATION` and defaults to `APP_NAME`. Every pod of a service has the same name, and their figures add up to the service's.

```ini
# Every pod of the orders service
APP_NAME=Orders
OBSERVE_MODE=record
OBSERVE_DATABASE_URL=postgres://observe:secret@observe-db:5432/observe
```

A service in `record` mode serves no dashboard: there is nothing under `/observe` to protect on it.

### The dashboard

One application serves the dashboard. It can be an application made for it, with nothing but the provider:

```ini
APP_NAME=Operations
OBSERVE_MODE=dashboard
OBSERVE_DATABASE_URL=postgres://observe:secret@observe-db:5432/observe
OBSERVE_TOKEN=a-long-random-secret
```

It records nothing of its own. It shows every service that has recorded into the database, one at a time: the list at the top of the navigation chooses which, and the Services page lists them all with a map of who calls whom. To show only some, name them: `OBSERVE_SERVICES=Orders,Billing,Shop*`.

[Who may open the dashboard](#who-may-open-the-dashboard) is decided by the application that serves it, for all the services it shows.

An application that records can show other services beside its own data: leave it in `standalone` mode and name them in `OBSERVE_SERVICES`, its own name among them.

### Pods, namespaces and clusters

Every process says where it runs, and the Instances page lists a service's servers and queue workers under their cluster and namespace. In Kubernetes the pod's name and its namespace are found without any setting. The rest is yours to say, for example with the Downward API:

```yaml
env:
  - name: OBSERVE_CLUSTER
    value: eu-1
  - name: OBSERVE_CONTAINER
    value: app
  - name: OBSERVE_NODE
    valueFrom:
      fieldRef:
        fieldPath: spec.nodeName
```

If the pod already sets OpenTelemetry's `OTEL_RESOURCE_ATTRIBUTES`, its `k8s.cluster.name`, `k8s.namespace.name`, `k8s.pod.name`, `k8s.container.name` and `k8s.node.name` are read from there. Outside Kubernetes, set what applies and leave the rest.

All of them are fields of the search on the Traces and Logs pages: `pod`, `container`, `namespace`, `cluster`, `node`, and `role`, which is `server`, `worker`, `command` for a console command, or `daemon` for a command that keeps running.

![The processes of a service](https://raw.githubusercontent.com/laravel-rust/crates/main/crates/observe/art/instances.png)

The page lists the processes that stay: servers, queue workers, and commands that keep running because Laravel gives them ticks. Each says that it is alive every half minute, and one that has been silent for a minute and a half is shown as silent, with when it was last heard from. A console command, a run of the scheduler among them, is not listed: it runs and ends. Where it ran is on its own page, and `role: command` finds the commands on the Traces page.

On Linux, each process also reads its processor time and its memory from `/proc` with every write, and its limits from the control groups it is in: the limits of its container, or the ones systemd gives a service. The page shows both against the limit.

Memory is what a process holds of its own: its heap and its stacks, which is what it asked for and has not given back. The files it has mapped, its own program among them, are left out, because the system takes those back whenever memory is short. With them it is the larger figure that `ps` and `top` show; point at a process's memory and the page says that one too.

### Memory that keeps growing

A process whose memory only grows runs out in the end, usually at night. Observe points such a process out on the Instances page, on the overview and beside the Instances link, with how fast it grows and when it reaches its limit:

> billing-5b8d6-m3n7v has gained 164.4 MB in 1 hour, 164.4 MB an hour, and has not given any of it back. At this rate it reaches its limit of 6 GB in about 35 hours.

A process is pointed out when, in the window you are looking at, the memory it holds of its own climbs along a line up to its latest reading, gains at least a tenth and at least 8 MB, and never comes back down by more than a twentieth. A process that has stopped is still pointed out in a window that holds its climb: one that was killed for running out of memory is the one you are looking for. That takes thirty readings: half an hour in the window of an hour, where there is a reading a minute, and longer in a longer window, where they are further apart. The last hour shows it soonest. What a process takes when it starts is not counted as growth, and memory that climbs and is given back, as a cache that is cleared does, is not pointed out.

It says that memory is being kept, not where. The usual places are a cache or a map with no limit, a list that is added to and never cleared, and tasks that are started and never end.

### One trace across services

A request one service makes to another with Laravel's HTTP client takes its trace along, in the `traceparent` and `tracestate` headers of the W3C's Trace Context. The other service continues that trace, and its request is shown under the request, job or command that made the call. Only two identifiers are sent, and nothing about your application.

![A trace that passes through four services](https://raw.githubusercontent.com/laravel-rust/crates/main/crates/observe/art/trace-services.png)

Nothing needs to be set for this, with two exceptions.

If your application registers a `Client` of its own with `app.instance(..)`, or builds one where it needs it, add the hook to it:

```rust
use laravel::http::client::Client;

let client = Client::new()
    .user_agent("Acme/1.0")
    .before_sending(laravel_observe::propagate);
# let _ = client;
```

And a service that strangers can call should not continue the traces they send: whoever chooses a trace's identifier chooses whether it is among those kept. Give such a service `OBSERVE_PROPAGATE=outgoing`. It then starts a trace of its own for every request and still sends it on to the services behind it. `OBSERVE_PROPAGATE=false` sends and continues nothing.

Because the headers are the standard's, a service traced by something else that speaks it, such as OpenTelemetry, is on the same trace: Observe continues the trace it sends, and passes on what its tracer wrote into `tracestate`.

A few things to know:

- A trace is kept whole when every service on it keeps the same share: set the same `OBSERVE_SAMPLE_RATE` everywhere. With different shares, a service that keeps less has gaps in the traces of a service that keeps more.
- The map of who calls whom is drawn from the calls whose two ends were both kept, so with a share below `1` it counts fewer calls than were made.
- Each service reads its own clock. Two executions that started a few milliseconds apart on two machines may be listed out of order.
- A job that another service's worker runs stays on the trace of what dispatched it, as a job of the same service does.
- With Laravel's own `opentelemetry` feature exporting traces, Laravel writes its own `traceparent` into outgoing requests, in place of Observe's. The service that is called then continues OpenTelemetry's trace, and the two services' executions are on two traces in Observe.

### Who clears old data

Each service that records clears its own data once an hour, by its own `OBSERVE_KEEP_DAYS` and `OBSERVE_HISTORY_DAYS`. The dashboard clears the data of services that have recorded nothing for two hours, by its own settings: a service that was renamed or taken away leaves nobody else to do it.

## What is recorded, and what is not

Observe records what Laravel's own spans carry, which was designed to be safe to export:

- A request's method, path, route, status and duration. Not its headers, cookies, query string or body
- A database statement's text with every value replaced by `?`. Never the values
- An outgoing request's method and address, with the values in its query string replaced by `REDACTED`. Not its headers or body
- A cache operation's store and key
- That an email was rendered and sent, by which mailer, and to how many recipients. Not the addresses, the subject or the body
- Log lines as your application wrote them, and the fields of the spans you open yourself
- The values your application added to Laravel's context with `context::add`, which Laravel also writes to your log. Not the ones added with `add_hidden`
- How long each span kept a thread busy, and its longest stretch on one
- For each process: its host name and process identifier, where it runs as far as it is told, the limits of its container, the processor time it used and the memory it held

Observe adds one hidden value of its own to the context of each execution, `observe.trace`. Laravel sends it along with the jobs the execution dispatches, which is how a job joins the trace of what dispatched it. It holds two identifiers and nothing else, and it is not written to your log. The same two identifiers are what the `traceparent` and `tracestate` headers of an outgoing request carry.

**A request's path, a cache key, your context values, your own span fields and your own log messages are stored as written.** Don't put secrets in them.

## How it works

Laravel opens a [tracing](https://laravel.com/rust/docs/tracing) span for every request, command, job attempt, scheduled task and tick, and inside those for every database statement, outgoing request, cache operation and email. Observe adds a layer to Laravel's logger that listens to them. That is why there is nothing to instrument: the instrumentation is already there.

The layer builds each execution in memory, on the span it belongs to. It also times every stretch a span of your own spends on a thread, which takes two readings of a monotonic clock each time the span is entered and left, and counts which statements each operation ran and how many times per execution. When Laravel says the execution has ended, the layer adds it to the figures of its minute and puts it in a buffer. Every few seconds a tick writes the buffer to the database in a handful of statements, off the request path. A console command writes as it finishes, so short-lived processes lose nothing.

Durations are counted into forty fixed ranges, from under 0.2 milliseconds to over two hours. Fixed ranges are what lets counts from different processes, minutes and operations be added together, and percentiles are read from them. A percentile is therefore an estimate: it is right to within half the width of its range. Up to thirty seconds that is about a fifth of the value. Above that the ranges are wider and the estimate is rougher.

Index advice is worked out when you open a page, not while recording. The statement's text is read for the tables and the columns it filters, joins, sorts and groups on, and compared with the indexes your database reports for those tables. What the database reports is kept for a minute.

A request that arrives with a `traceparent` header is put on that trace by a middleware that runs before everything else of the request. An outgoing request gets its headers from a hook on Laravel's HTTP client. Which traces are kept is read from the last seven bytes of a trace's identifier, which every tracer is asked to make random, so every service comes to the same answer without asking another.

The dashboard is a page and a JSON API that your application serves. Its scripts, styles and fonts are embedded in the crate, so it needs no build step and loads nothing from other hosts.

## In production

**Close the dashboard.** Outside `local` it is closed by default. Open it with `OBSERVE_TOKEN` or with `allow`, as [described above](#who-may-open-the-dashboard).

**Mind the volume.** Figures cost a few rows per operation per minute. Single executions cost a row each, plus their spans, so on a busy application set `OBSERVE_SAMPLE_RATE` below `1` and keep fewer days.

**Mind the database.** Observe writes to your application's default connection, unless you give it [a database of its own](#a-database-of-its-own). On PostgreSQL and MySQL that is one short burst of writes every few seconds per process. On SQLite, every writer takes turns: use WAL mode and a busy timeout in your `DATABASE_URL` (`?mode=rwc&journal_mode=wal&busy_timeout=5000`).

**A database that is away costs you charts, not requests.** Recording never touches the database on the request path. If a write fails, Observe says so in your log at most once every five minutes, keeps the last ten minutes of figures for the next attempt, and drops the rest.

**Outgoing requests carry two headers.** Requests made with Laravel's HTTP client get `traceparent` and `tracestate`, also when they go to someone else's service. They hold two random identifiers. `OBSERVE_PROPAGATE=false` leaves them out.

**Queue workers and the scheduler** record their work as long as they run with the provider registered. One-off commands write what they recorded as they finish, and give up after three seconds if the database doesn't answer.

**MySQL and MariaDB.** Observe's tables are created in `utf8mb4`, so a log line in any language fits, whatever your database's default is. Tables made in another character set, by an earlier version on a MariaDB database that defaults to `latin1` for example, keep working: characters they can't hold are stored as `?`, and your log says so once. To keep them, convert the tables with `alter table ... convert to character set utf8mb4`.

**The log level.** Laravel's database, cache and mail spans are `debug` spans. With Observe installed they are created whatever your `LOG_LEVEL` says, which costs a little on every query. Your log output doesn't change.

## Upgrading

### From 0.8 to 0.9

Version 0.9 is version 0.8 for Laravel Rust 0.7, which it requires. Take it when you upgrade Laravel Rust: Observe 0.8 brings Laravel Rust 0.6 along with it, and two versions of Laravel don't compile together in one application.

It changes no table and nothing in what is recorded, so there is no migration to run. What was recorded before the upgrade is shown as it was.

### From 0.7 to 0.8

Version 0.8 is version 0.7 for Laravel Rust 0.6, which it requires. Take it when you upgrade Laravel Rust: Observe 0.7 brings Laravel Rust 0.5 along with it, and two versions of Laravel don't compile together in one application.

It changes no table and nothing in what is recorded, so there is no migration to run. What was recorded before the upgrade is shown as it was.

### From 0.6 to 0.7

Version 0.7 is version 0.6 for Laravel Rust 0.5, which it requires. Take it when you upgrade Laravel Rust: Observe 0.6 brings Laravel Rust 0.4 along with it, and two versions of Laravel don't compile together in one application.

It changes no table and nothing in what is recorded, so there is no migration to run. What was recorded before the upgrade is shown as it was.

### From 0.5 to 0.6

Version 0.6 is version 0.5 for Laravel Rust 0.4, which it requires. Take it when you upgrade Laravel Rust: Observe 0.5 brings Laravel Rust 0.3 along with it, and two versions of Laravel don't compile together in one application.

It changes no table and nothing in what is recorded, so there is no migration to run. Executions keep their identifiers in uppercase, as before, though Laravel Rust 0.4 writes its own ULIDs in lowercase.

### From 0.4 to 0.5

Version 0.5 is version 0.4 for Laravel Rust 0.3, which it requires. Take it when you upgrade Laravel Rust: an application can't have Observe 0.4 and Laravel Rust 0.3 at once, because Observe 0.4 brings Laravel Rust 0.2 along with it and the two don't compile together.

It changes no table and nothing in what is recorded, so there is no migration to run. What was recorded before the upgrade is shown as it was.

### From 0.3 to 0.4

Version 0.4 adds two tables. Run your migrations after you upgrade, with `--force` in production:

```shell
laravel migrate --force
```

Until you do, your application runs as before, Observe records nothing, and the dashboard says that its tables need migrating. An application you leave as it is keeps working as it did: one application that records and shows its own data.

Four things behave differently:

- Requests made with Laravel's HTTP client now carry `traceparent` and `tracestate` headers, and a request that arrives with them continues that trace. Set `OBSERVE_PROPAGATE=false` to keep things as they were, or `outgoing` on a service that strangers can call. An application that registers its own `Client` adds [the hook](#one-trace-across-services) to it.
- With `OBSERVE_SAMPLE_RATE` below `1`, which executions are kept is now decided by the trace, not by counting. The share is the same, a request and its jobs are kept together, and over a few executions the share is less even than it was.
- In the search, `pod` is now the pod a process runs in. It used to be another name for `instance`, which still goes by `host` and `hostname`.
- An execution's JSON has a `service`, and the dashboard's addresses carry `service=` when it shows more than its own application.

### From 0.2 to 0.3

Version 0.3 changes no table: upgrade the crate and restart.

The filter boxes of the lists are now search bars, and the selects of the Traces page (kind, failed, at least so many milliseconds, user, trace) are fields of its search. Addresses you saved or shared before the upgrade still open: the page rewrites them as the search they stand for.

If you read the dashboard's JSON API yourself: every list takes the search as `q`, and still reads `search` as a phrase to look for. A search longer than 2000 characters is answered with status 422, where 0.2 cut a filter at 200. The list of log lines now covers whole minutes, like the count above it.

### From 0.1 to 0.2

Version 0.2 adds a table and a few columns. Run your migrations after you upgrade. In production, where Laravel asks before it migrates, add `--force`:

```shell
laravel migrate --force
```

Until you do, your application runs as before, Observe records nothing, and the dashboard says that its tables need migrating.

Spans of your own are now told apart by module as well as by name, so their figures on the Your spans page start again from the upgrade.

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
| Pulse's slow requests, slow queries, slow jobs and slow outgoing requests cards | The Slow queries and Slow functions pages, and each page's list sorted by 95th percentile or total time, with every operation counted, not only the slow ones |
| Pulse's exceptions card | The Errors page |
| Pulse's servers card | The Instances page: every server and queue worker with its processor time and memory, against its container's limits |
| Nightwatch's and Pulse's view of several applications | `OBSERVE_MODE`: every service records into one database, and one dashboard shows them all |
| Pulse's `Pulse::record` for your own measurements | Not yet. See [What comes next](#what-comes-next) |
| Nightwatch's timeline of a single request, job or command | The Traces page, and each execution's waterfall |
| Nightwatch's exceptions and issue tracking | The Errors page, with the states open, resolved and ignored |
| Nightwatch's hosted service | Nothing to sign up for: your database, your application |
| Kibana's query bar | The search bar of every list, in the same query language |

Request bodies, headers and session data, which Telescope can show, are not recorded.

## What comes next

Observe records, shows, and points at what to fix; it does not yet act on its own. Planned, in this order:

- Elasticsearch and MongoDB as the store, beside the SQL databases, and a page for searching everything that is in it
- Deep monitoring of each process: its threads, open files, database connections and running tasks, and how much memory each request, job and function takes, so that growing memory points at the code that keeps it
- Query plans: `EXPLAIN` for a statement from its page, to confirm an index before you add it
- A page per user, releases compared before and after, and counters and gauges of your own
- Alerts, service level objectives, and rules about how production should behave
- Page views, Web Vitals and JavaScript errors from the browser, tied to the server's traces
- A server for coding agents to read all of it

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests feed the recorder spans shaped like Laravel's, and run the whole package inside a booted Laravel Rust application with a database:

```shell
cargo test -p laravel-observe
cargo clippy -p laravel-observe --all-targets -- -D warnings
```

The tests run on SQLite. To run them on PostgreSQL, MySQL or MariaDB too, name a database whose user may create others beside it. Laravel gives every thread of the tests one of its own, named after it:

```shell
LARAVEL_OBSERVE_TEST_DATABASE_URL=postgres://app:secret@127.0.0.1:5432/observe_tests cargo test -p laravel-observe
```

The tests of a database of Observe's own keep its tables in a second database, named after the first with `_store` at its end. Create it before you run them: `observe_tests_store` for the address above.

The dashboard is plain HTML, CSS and JavaScript modules in `resources/dashboard`, embedded as they are. In a debug build Laravel reads them from disk, so you can edit them while your application runs.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## Author

Observe is written and maintained by [Muhammad Usama Riaz](https://www.linkedin.com/in/muhammad-usama-riaz-b0a778b1/) ([GitHub](https://github.com/muhammad-usama-riaz)).

## License

MIT. See [LICENSE.md](LICENSE.md).

The dashboard's two typefaces, Instrument Sans and Fragment Mono, are embedded under the SIL Open Font License 1.1. Their license texts are in `resources/dashboard/fonts`.
