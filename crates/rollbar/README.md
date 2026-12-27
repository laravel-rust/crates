# Rollbar error reporting for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-rollbar.svg)](https://crates.io/crates/laravel-rollbar)
[![Documentation](https://docs.rs/laravel-rollbar/badge.svg)](https://docs.rs/laravel-rollbar)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Report the errors of a [Laravel Rust](https://laravel.com/rust) application to [Rollbar](https://rollbar.com). Once the provider is registered, an error that fails a request, a queued job, a scheduled task or a command is sent by itself, with the request, the person who made it and what happened before:

```rust,no_run
# #[derive(Debug, thiserror::Error)]
# #[error("The card was declined")]
# struct CardDeclined;
# async fn charge(_order: i64) -> Result<(), CardDeclined> { Err(CardDeclined) }
async fn checkout() -> laravel::Result<&'static str> {
    // When this fails, Rollbar gets a `CardDeclined` error for `POST /checkout`.
    charge(1042).await?;

    Ok("paid")
}
```

This is an unofficial integration written by the community. It isn't affiliated with, or endorsed by, Rollbar or Laravel.

It is the Laravel Rust counterpart of [rollbar/rollbar-laravel](https://github.com/rollbar/rollbar-php-laravel) for PHP, and reads the same `ROLLBAR_TOKEN` and `ROLLBAR_LEVEL` variables. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what is different.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Access token](#access-token)
    - [Level](#level)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [What is reported by itself](#what-is-reported-by-itself)
    - [Reporting yourself](#reporting-yourself)
    - [Logged messages](#logged-messages)
    - [What an item says](#what-an-item-says)
    - [The person](#the-person)
    - [Custom data](#custom-data)
    - [Telemetry](#telemetry)
    - [Keeping secrets out](#keeping-secrets-out)
    - [Changing and dropping items](#changing-and-dropping-items)
    - [Deploys](#deploys)
    - [Stack traces](#stack-traces)
    - [How items are sent](#how-items-are-sent)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-rollbar@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- A Rollbar project, for an access token with the `post_server_item` scope

## Installation

Add the crate to your application:

```shell
cargo add laravel-rollbar
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_rollbar::RollbarServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(RollbarServiceProvider);
        })
}
```

The provider reads the `ROLLBAR_*` variables, and then:

- reports every error Laravel's error handler reports, which covers requests, panics, queued jobs, scheduled tasks, commands and background work
- reports the messages your application logs from `ROLLBAR_LEVEL` up, and keeps the quieter ones as [telemetry](#telemetry)
- adds a middleware to the `web` and `api` groups that keeps the request's details for its items
- follows your application's logging, so items come with the route, job or command they happened in
- sends items in the background, and what is still waiting when the server or a queue worker shuts down
- adds the `rollbar:deploy` command
- binds the [`Rollbar`] client, so a handler can ask for `Inject<Rollbar>`

Without an access token it sends nothing, so local work needs no setup.

## Configuration

### Access token

A Rollbar project's access tokens are in its settings. Use one with the `post_server_item` scope, and add it to your `.env` file:

```ini
ROLLBAR_TOKEN=aaaabbbbccccddddeeeeffff00001111
ROLLBAR_CODE_VERSION=4f9c2e1
```

Only the token is needed. The environment on every item is your `APP_ENV`, unless you set `ROLLBAR_ENVIRONMENT`.

### Level

`ROLLBAR_LEVEL` decides what is sent, as the level of the PHP package's log channel does. It is the least severe level that is sent: `critical`, `error`, `warning`, `info` or `debug`.

```ini
ROLLBAR_LEVEL=warning
```

Errors Laravel reports are `error` items and panics are `critical`, so the default, `error`, sends both and the messages your application logs at `error`. At `critical`, only panics are sent. At `warning`, logged warnings are sent too. `none` turns Rollbar off.

What you [report yourself](#reporting-yourself) is sent whatever the level, unless it is `none`.

### All variables

| Variable | Default | What it sets |
| --- | --- | --- |
| `ROLLBAR_TOKEN` | *none* | The project access token. Without it nothing is sent. `ROLLBAR_ACCESS_TOKEN` is read too |
| `ROLLBAR_ENVIRONMENT` | `APP_ENV` | The environment on every item |
| `ROLLBAR_ENABLED` | `true` | Whether anything is sent. `false` keeps the token but sends nothing |
| `ROLLBAR_LEVEL` | `error` | The least severe [level](#level) of logged messages and reported errors that is sent, or `none` |
| `ROLLBAR_CODE_VERSION` | *none* | The version of your code, such as a git SHA or `1.4.0`, up to 40 characters |
| `ROLLBAR_ENDPOINT` | `https://api.rollbar.com/api/1/` | The address of Rollbar's API. Items go to its `item/` and deploys to its `deploy/` |
| `ROLLBAR_HOST` | The machine's name | The server's name on every item |
| `ROLLBAR_ROOT` | Your application's directory | Where your code is. Rollbar folds the [frames](#stack-traces) outside it |
| `ROLLBAR_BRANCH` | *none* | The branch the running code was built from |
| `ROLLBAR_CAPTURE_IP` | `true` | Whether the client's IP address is sent: `true`, `false` or `anonymize` |
| `ROLLBAR_CAPTURE_EMAIL` | `false` | Whether the [person's](#the-person) email address is sent |
| `ROLLBAR_CAPTURE_USERNAME` | `false` | Whether the person's username is sent |
| `ROLLBAR_CAPTURE_HEADERS` | `false` | Whether the request's headers are sent, with secret ones scrubbed |
| `ROLLBAR_CAPTURE_QUERY` | `false` | Whether the request's query parameters are sent, with secret ones scrubbed |
| `ROLLBAR_INCLUDE_CODE_CONTEXT` | `false` | Whether the lines of code around your frames are sent, when the source is on the machine |
| `ROLLBAR_SCRUB_FIELDS` | The PHP SDK's list and the usual credential headers | Fields whose values are [never sent](#keeping-secrets-out) |
| `ROLLBAR_SCRUB_SAFELIST` | *none* | Fields that are never scrubbed, by their path in the item |
| `ROLLBAR_TELEMETRY` | `true` | Whether items carry the [trail](#telemetry) that led to them |
| `ROLLBAR_TELEMETRY_QUERIES` | `true` | Whether database queries are part of the trail |
| `ROLLBAR_TELEMETRY_MAX_EVENTS` | `100` | How many events of the trail an item carries, up to 100 |
| `ROLLBAR_MAX_ITEMS` | `10` | How many items one request, job or command sends at most. `0` means no limit |
| `ROLLBAR_TIMEOUT` | `3` | How many seconds to wait for Rollbar to answer |
| `ROLLBAR_TRIES` | `3` | How often a delivery is tried, from 1 to 10 |
| `ROLLBAR_QUEUE_SIZE` | `100` | How many items may wait to be sent. More than that are dropped |

### Changing the configuration in code

`RollbarConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_rollbar::{RollbarConfig, RollbarServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(RollbarServiceProvider);
        })
        .with_config(|config, _| {
            let rollbar = config.section_mut::<RollbarConfig>();

            rollbar.custom.insert("region".to_owned(), "eu-west-1".into());
            rollbar.scrub_fields.push("iban".to_owned());
        })
}
```

Data for every item, [the signed-in user](#the-person) and [callbacks](#changing-and-dropping-items) can only be set here.

## Usage

### What is reported by itself

Whatever Laravel's error handler reports reaches Rollbar:

| What happened | Level |
| --- | --- |
| A handler returned an error that became a `500` response | `error` |
| A handler panicked | `critical`, with the class `Panic` |
| A queued job failed for good | `error`, once |
| A command, a scheduled task, a tick or `task::background` work failed | `error` |
| Your code called `laravel::report(error)` and carried on | `error` |

Errors that are an expected answer, such as a `404` or a failed validation, aren't reported, because Laravel doesn't report them either.

A job is reported when it has no attempts left. An attempt that will be tried again isn't reported: the worker shows it as `retrying`, and Rollbar hears of the job when its last attempt fails.

### Reporting yourself

`laravel::report` logs an error and reports it. To tell Rollbar alone, whatever the error's status, use `report`:

```rust,no_run
# async fn refresh_rates() -> laravel::Result<()> { Ok(()) }
async fn rates() -> &'static str {
    if let Err(error) = refresh_rates().await {
        // Rollbar hears about it, and the page shows yesterday's rates.
        laravel_rollbar::report(error);
    }

    "rates"
}
```

`report_with` lets you change the item first:

```rust,no_run
use laravel_rollbar::Level;

# async fn refresh_rates() -> laravel::Result<()> { Ok(()) }
# async fn rates(account: i64) {
if let Err(error) = refresh_rates().await {
    laravel_rollbar::report_with(error, |item| {
        item.level = Level::Warning;
        item.add_custom("account", account);
        item.fingerprint = Some("rates-refresh".to_owned());
    });
}
# }
```

Messages go with a level:

```rust,no_run
use laravel_rollbar::Level;

# fn example(rows: usize) {
laravel_rollbar::info("The nightly export finished");
laravel_rollbar::log(Level::Warning, "The import is slower than usual");
laravel_rollbar::log_with(Level::Warning, "The import skipped rows", |item| {
    item.add_custom("skipped", rows);
});
# }
```

`critical`, `error`, `warning`, `info` and `debug` send a message with their level. A message item names the file and line it was sent from.

The same methods are on the client, for code that has it injected:

```rust,no_run
use laravel::prelude::*;
use laravel_rollbar::Rollbar;

async fn status(rollbar: Inject<Rollbar>) -> String {
    format!("{} reports: {}", rollbar.environment(), rollbar.enabled())
}
```

### Logged messages

A message your application logs at `ROLLBAR_LEVEL` or above is an item of its own, with the message's fields beside its text, and `target` and `location` saying where it came from:

```rust,no_run
# fn example() {
// With the default level, this is an item.
tracing::error!(order = 7, "The warehouse didn't answer");

// This one is on the trail of the next item instead.
tracing::warn!(attempt = 2, "The warehouse is slow");
# }
```

Quieter messages are [telemetry](#telemetry), as long as they pass your `LOG_LEVEL`. The line Laravel's error handler writes for an error isn't sent a second time.

### What an item says

- The error: its type, its message and its causes, as a `trace`, or a `trace_chain` when there are causes. Or the message, with its data
- Where it happened: `GET /orders/{order}` for a request, the job's name for a job, the command's name for a command. `laravel_rollbar::set_context("checkout")` replaces it
- The request: its URL without the query string, its method, its route, its `X-Request-Id`, and the client's IP address
- [The person](#the-person) who made it
- [The trail](#telemetry) of what happened before
- Laravel's context values, the job, command or scheduled task, and [your own data](#custom-data), under `custom`
- The environment, the code version, the server's name, root and branch, the operating system, and the language `rust` with the framework `laravel-rust 0.7.0`

The request's headers, query parameters and body aren't sent. `ROLLBAR_CAPTURE_HEADERS=true` and `ROLLBAR_CAPTURE_QUERY=true` send the headers and the query parameters, with their secrets scrubbed. The body is never sent.

### The person

Tell Rollbar who made the request, and it counts how many people an item affects. The usual way is to say how the user your application signs in becomes a person:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_rollbar::{Person, RollbarConfig};
# #[derive(Clone)]
# pub struct User { pub id: i64, pub name: String, pub email: String }
# impl laravel::auth::Authenticatable for User {
#     type Id = i64;
#     fn auth_id(&self) -> i64 { self.id }
#     fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
#     fn remember_token(&self) -> Option<&str> { None }
# }

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_config(|config, _| {
            config
                .section_mut::<RollbarConfig>()
                .person_from::<User>(|user| {
                    Person::new(user.id).username(&user.name).email(&user.email)
                });
        })
}
```

Once a request's handler is done, and only when the request reported something, the user is asked for the way `request.user::<User>()` asks for it. A handler that already loaded the user costs nothing more. The items of the request wait for that, a moment at most.

On a route that a request guard protects with `Authenticate::via`, the guard finds the user after this crate's middleware has run. There the person is known when the handler asked for the user, as `Authenticated<User>`, `Auth<User>` and `request.user()` do. Routes that use the session always have it.

Code that knows better says so, for the rest of the request, job or command:

```rust,no_run
use laravel_rollbar::Person;

# fn example() {
laravel_rollbar::set_person(Person::new(42).username("sara").email("sara@example.com"));
# }
```

When neither says, the person is the value of `user.id`, `user_id`, `auth.id` or `auth_id` in Laravel's context, with `user.email` and `user.username` when they are there. A job starts with the context of the request that queued it, so its items have the same person.

Rollbar receives only the person's ID unless `ROLLBAR_CAPTURE_EMAIL=true` and `ROLLBAR_CAPTURE_USERNAME=true` say otherwise, as in the PHP SDK.

### Custom data

Data under `custom` shows on every occurrence. What you add holds for the rest of the request, job or command:

```rust,no_run
# fn example() {
laravel_rollbar::add_custom("plan", "pro");
laravel_rollbar::add_custom("seats", 12);

// Take it back.
laravel_rollbar::remove_custom("seats");
# }
```

Data for every item goes in [`RollbarConfig`](#changing-the-configuration-in-code)'s `custom`. Laravel's context values come along by themselves, and so does a `job`, `command`, `scheduled_task` or `tick` object that names the work.

### Telemetry

An item carries the trail of the request, job or command it happened in, newest last. Rollbar shows it on the occurrence as telemetry:

| Event | Type | When |
| --- | --- | --- |
| `Request started`, `Job started`, `Command started`, `Scheduled task started` | `manual` | The work begins |
| `Route matched` | `manual` | The router found the request's route |
| The message itself | `log` | Your application logs a message that passes its `LOG_LEVEL`, below `ROLLBAR_LEVEL` |
| `Query executed` | `manual` | A database query runs. It has the statement as it was prepared, without the values bound to it, the connection and the time in milliseconds |
| The request | `network` | Your application calls another service with Laravel's HTTP client. It has the method, the URL without its query values, the status and the times |
| The earlier item | `error` or `log` | An earlier item of the same request or job was sent. It has the item's `uuid` |

`ROLLBAR_TELEMETRY=false` leaves the trail off, and `ROLLBAR_TELEMETRY_QUERIES=false` leaves the queries off it.

### Keeping secrets out

The values of fields that hold secrets are replaced with `********` before an item leaves your application: in custom data, in the data of a message, in telemetry, in captured headers and query parameters, and in query strings inside any text, such as a URL in an error's message.

```ini
ROLLBAR_SCRUB_FIELDS=passwd,password,secret,token,authorization,cookie,iban
```

An entry matches a whole field name, in any letter case, as in the PHP SDK. An entry between slashes is a regular expression, as in `/^card_/i` or `/token/i`. Setting the variable replaces the default list, so repeat the entries you still want. The default list is the PHP SDK's (`passwd`, `password`, `secret`, `confirm_password`, `password_confirmation`, `auth_token`, `csrf_token`, `access_token`) with `api_key`, `api_token`, `token`, and the `Authorization`, `Proxy-Authorization`, `Cookie`, `Set-Cookie`, `X-CSRF-Token`, `X-XSRF-Token` and `X-Api-Key` headers.

A field that must stay is named by its path in the item:

```ini
ROLLBAR_SCRUB_SAFELIST=custom.token_count
```

### Changing and dropping items

A callback sees every item before it is sent. It may change the item, and returning `false` drops it:

```rust,no_run
use laravel_rollbar::{Level, RollbarConfig};
# use laravel::Application;
# use laravel::foundation::ApplicationBuilder;
# #[derive(Debug, thiserror::Error)]
# #[error("Too many requests")]
# struct RateLimited;

# pub fn configure() -> ApplicationBuilder {
# Application::configure()
.with_config(|config, _| {
    let rollbar = config.section_mut::<RollbarConfig>();

    rollbar.before_send(|item| {
        item.add_custom("deploy_region", "eu-west-1");
        true
    });
    rollbar.before_send(|item| {
        if item.context.as_deref() == Some("reports:nightly") {
            item.level = Level::Warning;
        }

        // The error itself is at hand, so an item can be dropped by its type.
        !item.original_error().is_some_and(|error| error.is::<RateLimited>())
    });
})
# }
```

Callbacks run in the order they were added, after the person is known and before secrets are scrubbed. One that panics is skipped, and the item is sent.

### Deploys

Tell Rollbar about a deploy from your deploy script. It shows deploys in the environment's history, and which deploy an item first appeared after:

```shell
laravel rollbar:deploy --revision=4f9c2e1 --comment="Checkout in one page"
```

| Option | What it says |
| --- | --- |
| `--revision` | The revision that was deployed, such as a git SHA. It is `ROLLBAR_CODE_VERSION` when left out |
| `--environment` | The environment it was deployed to. It is the application's when left out |
| `--comment` | What the deploy is about |
| `--rollbar-username` | The Rollbar user who deployed |
| `--local-username` | The user on the machine who deployed. It is the user running the command when left out |
| `--status` | How the deploy went: `started`, `succeeded`, `failed` or `timed_out` |

The same from code:

```rust,no_run
use laravel_rollbar::{Deploy, DeployStatus, Rollbar};

# async fn example(rollbar: Rollbar) -> Result<(), laravel_rollbar::Error> {
let deploy_id = rollbar
    .deploy(
        Deploy::new()
            .revision("4f9c2e1")
            .comment("Checkout in one page")
            .status(DeployStatus::Succeeded),
    )
    .await?;
# Ok(())
# }
```

Unlike reporting an error, this fails loudly: without a token or a revision, or when Rollbar refuses the request, the command exits with an error that says why.

### Stack traces

A Rust error doesn't record a stack trace unless the process is told to. Without one, an item has a single frame: the place in your code where the error became a Laravel error, which is where `?` or `.into()` was written. A panic always has a single frame, the place it happened.

For whole stack traces, run your application with backtraces on:

```ini
RUST_BACKTRACE=1
```

Recording them costs a little time for every error that is created, reported or not.

Rollbar folds the frames that aren't your code, and it knows your code by the server's root, `ROLLBAR_ROOT`. The compiler records your files relative to the directory it built in, so your frames are written under the root, as in `/srv/shop/src/http/handlers/orders.rs`. If your application is a member of a Cargo workspace, set `ROLLBAR_ROOT` to the workspace's directory. Frames of your dependencies and of Rust itself keep shorter paths, such as `tokio-1.48.0/src/runtime/task/harness.rs`.

`ROLLBAR_INCLUDE_CODE_CONTEXT=true` sends the lines around each of your frames, when the source files are on the machine that runs the application, which a production image often doesn't have.

### How items are sent

Reporting an error never slows a response down and never fails your code. Items wait in memory and are sent one at a time in the background, to `POST /api/1/item/` with the token in the `X-Rollbar-Access-Token` header. A delivery waits `ROLLBAR_TIMEOUT` seconds and is tried `ROLLBAR_TRIES` times when Rollbar can't be reached or answers `408` or a server error.

When Rollbar answers `429`, the project is over its rate limit and Rollbar drops what it receives, so the items waiting at that moment are dropped as well, with one warning. An item larger than 128 KB loses the middle of its stack, then its older telemetry, then the end of its longest texts, as Rollbar's own SDKs trim theirs. What can't be delivered is dropped, with a warning in your log, and so are items beyond `ROLLBAR_QUEUE_SIZE` when errors arrive faster than they can be sent.

The server and queue workers send what is still waiting when they shut down, and a one-off command waits for its items before it exits. To send right away, for instance before a long pause:

```rust,no_run
# async fn example() {
laravel_rollbar::flush().await;
# }
```

## Testing your application

Your tests read your `.env` file. If it holds a token, keep tests from reporting by adding this override to `with_envs` in `src/testing.rs`:

```rust,ignore
("ROLLBAR_ENABLED", "false"),
```

To check what your application reports, fake it. Items are kept instead of sent, and the application reports whatever its token and `ROLLBAR_ENABLED`, so this test passes with that override too:

```rust,ignore
use laravel::testing::prelude::*;
use laravel_rollbar::Level;

#[laravel::test]
async fn a_declined_card_is_reported(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.post("/checkout").await.assert_server_error();

    rollbar.assert_reported(|item| {
        item.level == Level::Error
            && item.class().is_some_and(|class| class.ends_with("CardDeclined"))
            && item.context.as_deref() == Some("POST /checkout")
    });
}
```

| Method | What it does |
| --- | --- |
| `items()` | Every item so far, oldest first, as it would have been sent: after your callbacks, with secrets scrubbed |
| `assert_reported(\|item\| ..)` | Passes when an item matches |
| `assert_not_reported(\|item\| ..)` | Passes when no item matches |
| `assert_reported_count(n)` | Passes when exactly `n` items were reported |
| `assert_nothing_reported()` | Passes when nothing was reported |
| `deploys()` | The deploy notifications that were asked for |

An item's fields are public, and `item.to_json()` is the item as Rollbar's API receives it, under `data`. `ROLLBAR_LEVEL` still applies to the fake, since it decides what your application reports. The fake stops when it is dropped.

A test's application doesn't install its logging, so the fake follows the application on the test's thread itself. Items therefore have their telemetry and the job or command they happened in, as in production. If your test installs a `tracing` subscriber of its own, add [`RollbarLayer`] to it.

## Coming from the PHP package

| rollbar/rollbar-laravel | laravel-rollbar |
| --- | --- |
| `Rollbar\Laravel\RollbarServiceProvider` | `RollbarServiceProvider` |
| The `rollbar` channel in `config/logging.php` | Nothing to set up: errors and [logged messages](#logged-messages) are reported |
| `ROLLBAR_TOKEN` | The same |
| `'level' => env('ROLLBAR_LEVEL', 'debug')` | `ROLLBAR_LEVEL`, from `error` unless set. PHP's level names are read: `notice` as `info`, `alert` and `emergency` as `critical` |
| `Rollbar::log(Level::ERROR, $exception)` | `laravel_rollbar::report(error)` |
| `Rollbar::log(Level::INFO, 'Message', $extra)` | `laravel_rollbar::log(Level::Info, "Message")`, or `log_with` to add data |
| `Rollbar::critical(..)`, `error`, `warning`, `info`, `debug` | `laravel_rollbar::critical(..)` and the others, for messages |
| `'person_fn' => fn () => Auth::user()` | `RollbarConfig::person_from::<User>(\|user\| ..)` |
| `Rollbar::configure(['person' => [..]])` | `laravel_rollbar::set_person(Person::new(id))` |
| `capture_ip`, `capture_email`, `capture_username` | `ROLLBAR_CAPTURE_IP`, `ROLLBAR_CAPTURE_EMAIL`, `ROLLBAR_CAPTURE_USERNAME`, with the same defaults |
| `scrub_fields`, `scrub_safelist` | `ROLLBAR_SCRUB_FIELDS`, `ROLLBAR_SCRUB_SAFELIST` |
| `environment`, `code_version`, `host`, `root`, `branch`, `enabled`, `timeout`, `max_items` | `ROLLBAR_ENVIRONMENT`, `ROLLBAR_CODE_VERSION`, `ROLLBAR_HOST`, `ROLLBAR_ROOT`, `ROLLBAR_BRANCH`, `ROLLBAR_ENABLED`, `ROLLBAR_TIMEOUT`, `ROLLBAR_MAX_ITEMS` |
| `endpoint`, `base_api_url`, `ROLLBAR_ENDPOINT` | `ROLLBAR_ENDPOINT`, as the API's address or as its `item/` address |
| `custom`, `Rollbar::addCustom($key, $data)`, `removeCustom` | `RollbarConfig::custom`, `laravel_rollbar::add_custom(..)`, `remove_custom` |
| `check_ignore`, `transformer` | `RollbarConfig::before_send` |
| `telemetry`, with `capture_logs`, `capture_routing`, `capture_db_queries` | `ROLLBAR_TELEMETRY`, `ROLLBAR_TELEMETRY_QUERIES`, `ROLLBAR_TELEMETRY_MAX_EVENTS` |
| `include_exception_code_context` | `ROLLBAR_INCLUDE_CODE_CONTEXT` |
| `Rollbar::flush()` | `laravel_rollbar::flush().await` |

Some things work differently:

- Errors Laravel reports are `error` items and panics are `critical`, which is how the PHP SDK reports exceptions and fatal errors.
- `ROLLBAR_LEVEL` is `error` unless you set it. The PHP package's handler is `debug` unless set, which makes every logged message an item.
- The request is sent without its headers, query parameters and body, unless you switch the first two on. The PHP SDK sends the headers and the query and form parameters.
- Session data isn't sent, and a guest isn't named by a session ID. The PHP package adds the whole session to the person.
- `ROLLBAR_MAX_ITEMS` counts per request, job or command. The PHP SDK counts per process, which for a queue worker means it stops reporting after ten items.
- Query telemetry never has the bound values, so there is no `capture_db_query_parameters`.
- Items are always sent in the background, so there is no `handler` setting and no agent or Fluentd sender.

The PHP package has no deploy command. `rollbar:deploy` calls Rollbar's deploy API, as Rollbar's Ruby SDK does from Capistrano.

Not carried over: `proxy`, `verbose`, `log_payload`, `raise_on_error`, `report_suppressed`, `use_error_reporting`, `local_vars_dump`, the sample rates, `custom_data_method` and `send_message_trace`.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run the integration inside a booted Laravel Rust application, with Rollbar's API faked, and with a real queue worker and real queries on SQLite:

```shell
cargo test -p laravel-rollbar
cargo clippy -p laravel-rollbar --all-targets -- -D warnings
```

The crate has not been run against Rollbar's own service. What it sends was checked against a local stand-in built from the item format and the deploy API as Rollbar's SDKs document and use them: the addresses, the `X-Rollbar-Access-Token` header, and the shape of item and deploy payloads. If Rollbar shows something differently from what you expect, please open an issue.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

[`Rollbar`]: https://docs.rs/laravel-rollbar/latest/laravel_rollbar/struct.Rollbar.html
[`RollbarLayer`]: https://docs.rs/laravel-rollbar/latest/laravel_rollbar/struct.RollbarLayer.html
