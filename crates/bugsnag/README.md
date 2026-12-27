# Bugsnag error reporting for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-bugsnag.svg)](https://crates.io/crates/laravel-bugsnag)
[![Documentation](https://docs.rs/laravel-bugsnag/badge.svg)](https://docs.rs/laravel-bugsnag)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Report the errors of a [Laravel Rust](https://laravel.com/rust) application to [Bugsnag](https://www.bugsnag.com). Once the provider is registered, an error that fails a request, a queued job, a scheduled task or a command is reported by itself, with the request, the user and the trail of what led to it:

```rust,no_run
# #[derive(Debug, thiserror::Error)]
# #[error("The card was declined")]
# struct CardDeclined;
# async fn charge(_order: i64) -> Result<(), CardDeclined> { Err(CardDeclined) }
async fn checkout() -> laravel::Result<&'static str> {
    // When this fails, Bugsnag gets an unhandled `CardDeclined` for `POST /checkout`.
    charge(1042).await?;

    Ok("paid")
}
```

This is an unofficial notifier written by the community. It isn't affiliated with, or endorsed by, Bugsnag, SmartBear or Laravel.

It is the Laravel Rust counterpart of [bugsnag/bugsnag-laravel](https://github.com/bugsnag/bugsnag-laravel) for PHP, and reads the same `BUGSNAG_*` variables. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what is different.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [API key](#api-key)
    - [Release stages](#release-stages)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [What is reported by itself](#what-is-reported-by-itself)
    - [Reporting an error yourself](#reporting-an-error-yourself)
    - [Logged errors](#logged-errors)
    - [What an event says](#what-an-event-says)
    - [The user](#the-user)
    - [Metadata](#metadata)
    - [Breadcrumbs](#breadcrumbs)
    - [Feature flags](#feature-flags)
    - [Keeping secrets out](#keeping-secrets-out)
    - [Changing and discarding events](#changing-and-discarding-events)
    - [Sessions](#sessions)
    - [Announcing a build](#announcing-a-build)
    - [Stack traces](#stack-traces)
    - [How events are sent](#how-events-are-sent)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-bugsnag@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- A Bugsnag project, for its notifier API key

## Installation

Add the crate to your application:

```shell
cargo add laravel-bugsnag
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_bugsnag::BugsnagServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(BugsnagServiceProvider);
        })
}
```

The provider reads the `BUGSNAG_*` variables, and then:

- reports every error Laravel's error handler reports, which covers requests, panics, queued jobs, scheduled tasks, commands and background work
- adds a middleware to every request that keeps the request's details for the event
- follows your application's logging, so events come with breadcrumbs and with the route, job or command they happened in
- sends events in the background, and what is still waiting when the server or a queue worker shuts down
- adds the `bugsnag:deploy` command
- binds the [`Bugsnag`] client, so a handler can ask for `Inject<Bugsnag>`

Without an API key it does none of the sending, so local work and tests need no setup.

## Configuration

### API key

The notifier API key is in your Bugsnag project's settings. Add it to your `.env` file:

```ini
BUGSNAG_API_KEY=0123456789abcdef0123456789abcdef
BUGSNAG_NOTIFY_RELEASE_STAGES=production,staging
BUGSNAG_APP_VERSION=1.4.0
```

Only the key is needed. A key that starts with `00000` belongs to a project on `app.bugsnag.smartbear.com`, and its events go to that service's addresses without further setup.

### Release stages

Every event says which release stage it comes from. That is your `APP_ENV` unless you set `BUGSNAG_RELEASE_STAGE`.

Every stage reports unless you name the ones that do in `BUGSNAG_NOTIFY_RELEASE_STAGES`. If your `.env` has the key on your own machine too, name them, or errors from local work and from your tests are sent as well:

```ini
BUGSNAG_NOTIFY_RELEASE_STAGES=production,staging
```

In a stage that doesn't report, nothing is sent and nothing is counted.

### All variables

| Variable | Default | What it sets |
| --- | --- | --- |
| `BUGSNAG_API_KEY` | *none* | The project's notifier API key. Without it nothing is sent |
| `BUGSNAG_RELEASE_STAGE` | `APP_ENV` | The release stage on every event |
| `BUGSNAG_NOTIFY_RELEASE_STAGES` | *every stage* | The stages that report, separated by commas |
| `BUGSNAG_APP_VERSION` | *none* | Your application's version, which Bugsnag ties events and releases to |
| `BUGSNAG_APP_TYPE` | `HTTP`, `Queue` or `Console` | What the process does. Left unset, it follows where the error happened |
| `BUGSNAG_HOSTNAME` | The machine's name | The hostname on every event |
| `BUGSNAG_REDACTED_KEYS` | `password,cookie,authorization,secret,token` | Keys whose values are [never sent](#keeping-secrets-out) |
| `BUGSNAG_DISCARD_CLASSES` | *none* | Error types that are [never reported](#changing-and-discarding-events) |
| `BUGSNAG_LOGGER_LEVEL` | `error` | From which level a [logged message](#logged-errors) is an event of its own: `error`, `warn`, `info` or `off` |
| `BUGSNAG_QUERY` | `true` | Whether database queries are breadcrumbs |
| `BUGSNAG_MAX_BREADCRUMBS` | `50` | How many breadcrumbs an event carries, up to 100 |
| `BUGSNAG_USER` | `true` | Whether the [user is worked out](#the-user) when your code doesn't say who it is |
| `BUGSNAG_CALLBACKS` | `true` | Whether events carry the request, the job or command, and Laravel's context |
| `BUGSNAG_CAPTURE_SESSIONS` | `false` | Whether every request counts as a [session](#sessions) |
| `BUGSNAG_SEND_CODE` | `true` | Whether the lines of code around a stack frame are sent, when the source is on the machine |
| `BUGSNAG_PROJECT_ROOT` | Your application's directory | Files under it count as [your own code](#stack-traces) |
| `BUGSNAG_STRIP_PATH` | The project root | The directory taken off the front of file paths |
| `BUGSNAG_ENDPOINT` | `https://notify.bugsnag.com` | Where events go. Bugsnag On-premise needs its own |
| `BUGSNAG_SESSION_ENDPOINT` | `https://sessions.bugsnag.com` | Where session counts go |
| `BUGSNAG_BUILD_ENDPOINT` | `https://build.bugsnag.com` | Where build notifications go |
| `BUGSNAG_TIMEOUT` | `10` | How many seconds to wait for Bugsnag to answer |
| `BUGSNAG_TRIES` | `3` | How often a delivery is tried, from 1 to 10 |
| `BUGSNAG_QUEUE_SIZE` | `100` | How many events may wait to be sent. More than that are dropped |

### Changing the configuration in code

`BugsnagConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_bugsnag::{BugsnagConfig, BugsnagServiceProvider, FeatureFlag};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(BugsnagServiceProvider);
        })
        .with_config(|config, _| {
            let bugsnag = config.section_mut::<BugsnagConfig>();

            bugsnag.notify_release_stages = Some(vec!["production".to_owned(), "staging".to_owned()]);
            bugsnag.redacted_keys.push("iban".to_owned());
            bugsnag.feature_flags.push(FeatureFlag::with_variant("checkout", "one-page"));
        })
}
```

Feature flags for every event and [callbacks](#changing-and-discarding-events) can only be set here.

## Usage

### What is reported by itself

Whatever Laravel's error handler reports reaches Bugsnag. What decides between *unhandled* and *handled* is whether the error ended what your application was doing:

| What happened | Reported as |
| --- | --- |
| A handler returned an error that became a `500` response | Unhandled, severity `error` |
| A handler panicked | Unhandled, with the class `Panic` |
| A queued job failed for good | Unhandled, once |
| A command, a scheduled task, a tick or `task::background` work failed | Unhandled |
| Your code called `laravel::report(error)` and carried on | Handled, severity `warning` |

Errors that are an expected answer, such as a `404` or a failed validation, aren't reported, because Laravel doesn't report them either.

A job is reported when it has no attempts left. An attempt that will be tried again isn't reported: the worker shows it as `retrying`, and Bugsnag hears of the job when its last attempt fails. Every attempt has a trail of its own, so that event carries the breadcrumbs of the last attempt only.

### Reporting an error yourself

`laravel::report` logs an error and tells Bugsnag. To tell Bugsnag alone, whatever the error's status, use `notify`:

```rust,no_run
# async fn refresh_rates() -> laravel::Result<()> { Ok(()) }
async fn rates() -> &'static str {
    if let Err(error) = refresh_rates().await {
        // Bugsnag hears about it, and the page shows yesterday's rates.
        laravel_bugsnag::notify(error);
    }

    "rates"
}
```

`notify_with` lets you change the event first:

```rust,no_run
use laravel_bugsnag::Severity;

# async fn refresh_rates() -> laravel::Result<()> { Ok(()) }
# async fn rates(account: i64) {
if let Err(error) = refresh_rates().await {
    laravel_bugsnag::notify_with(error, |event| {
        event.set_severity(Severity::Info);
        event.add_metadata("account", "id", account);
        event.set_grouping_hash("rates-refresh");
    });
}
# }
```

For something that isn't a Rust error, report a name and a message. Bugsnag groups by the name, so keep the details in the message:

```rust,no_run
# fn example(sku: &str) {
laravel_bugsnag::notify_error("StockMismatch", format!("{sku} is sold out in the warehouse"));
# }
```

The same methods are on the client, for code that has it injected:

```rust,no_run
use laravel::prelude::*;
use laravel_bugsnag::Bugsnag;

async fn status(bugsnag: Inject<Bugsnag>) -> String {
    format!("{} reports: {}", bugsnag.release_stage(), bugsnag.should_notify())
}
```

### Logged errors

A message your application logs at `error` is an event of its own, named `Log error`, with the message's fields in a `log` tab. Quieter messages are breadcrumbs.

```ini
BUGSNAG_LOGGER_LEVEL=warn
```

`warn` and `info` report from those levels, and `off` keeps every logged message a breadcrumb. The line Laravel's error handler writes for an error isn't reported a second time.

### What an event says

- The error: its type, its message and its causes, each as an exception of its own
- Where it happened: `GET /orders/{order}` for a request, the job's name for a job, the command's name for a command. `laravel_bugsnag::set_context("checkout")` replaces it
- The request: URL, method, headers, client address and referer, with the query string's values in a `request` tab
- The job, command, scheduled task or tick, in a tab of its own
- [Who was affected](#the-user)
- [The trail](#breadcrumbs) of what happened before
- The values of Laravel's context, in a `Laravel Context` tab
- The application's version, release stage and type, the hostname, the operating system, and the versions of Rust and Laravel Rust
- [Metadata](#metadata) and [feature flags](#feature-flags) your code attached

### The user

Tell Bugsnag who is signed in, and it counts how many people an error affects:

```rust,no_run
use laravel_bugsnag::User;

# fn example() {
laravel_bugsnag::set_user(User::new(42).name("Sara Lee").email("sara@example.com"));
# }
```

That holds for the rest of the request or job. When your code says nothing, the user is the value of `user.id`, `user_id`, `auth.id` or `auth_id` in Laravel's context, and failing that the client's address, as in Bugsnag's own notifiers. `BUGSNAG_USER=false` turns that off.

### Metadata

Metadata shows as tabs on the event. What you attach holds for the rest of the request, job or command:

```rust,no_run
# fn example() {
laravel_bugsnag::add_metadata("account", "plan", "pro");
laravel_bugsnag::add_metadata("account", "seats", 12);

// Take the tab away again.
laravel_bugsnag::clear_metadata("account");
# }
```

### Breadcrumbs

An event carries the newest breadcrumbs of the request, job or command it happened in. These are left for you:

| Breadcrumb | When |
| --- | --- |
| `Request started`, `Job started`, `Command started`, `Scheduled task started` | The work begins |
| `Log info`, `Log warning`, ... | Your application logs a message that passes its `LOG_LEVEL` |
| `Query executed` | A database query runs. It has the statement as it was prepared, without the values bound to it, and how long it took |
| `HTTP request` | Your application calls another service with Laravel's HTTP client. It has the method, the URL without its query values, the status and the time |
| The error's type | An earlier error of the same request or job was reported |

Leave your own wherever something worth knowing happens:

```rust,no_run
use laravel_bugsnag::{Breadcrumb, BreadcrumbType};

# fn example() {
laravel_bugsnag::leave_breadcrumb("Coupon applied");
laravel_bugsnag::leave_breadcrumb_with(
    Breadcrumb::new("Cart updated", BreadcrumbType::State).with("items", 3),
);
# }
```

### Feature flags

```rust,no_run
# fn example() {
laravel_bugsnag::add_feature_flag("new-checkout", None);
laravel_bugsnag::add_feature_flag("pricing", Some("b"));

laravel_bugsnag::clear_feature_flag("pricing");
laravel_bugsnag::clear_feature_flags();
# }
```

Flags hold for the rest of the request or job. Flags that are on for the whole application go in [`BugsnagConfig`](#changing-the-configuration-in-code).

### Keeping secrets out

The values of keys that hold secrets are replaced with `[FILTERED]` before an event leaves your application: in request headers, in query strings, including those of the URL and the referer, in metadata and in breadcrumbs.

```ini
BUGSNAG_REDACTED_KEYS=password,cookie,authorization,secret,token,iban
```

An entry matches wherever it appears in a key, in any letter case, so `token` covers `api_token` and `X-CSRF-Token`. An entry between slashes is a regular expression, as in `/^card_/i`. Setting the variable replaces the default list, so repeat the entries you still want.

Request bodies are never sent.

### Changing and discarding events

A callback sees every event before it is sent. It may change the event, and returning `false` discards it:

```rust,no_run
use laravel_bugsnag::{BugsnagConfig, Severity};
# use laravel::Application;
# use laravel::foundation::ApplicationBuilder;
# #[derive(Debug, thiserror::Error)]
# #[error("Too many requests")]
# struct RateLimited;

# pub fn configure() -> ApplicationBuilder {
# Application::configure()
.with_config(|config, _| {
    let bugsnag = config.section_mut::<BugsnagConfig>();

    bugsnag.on_error(|event| {
        event.add_metadata("deploy", "region", "eu-west-1");
        true
    });
    bugsnag.on_error(|event| {
        if event.context.as_deref() == Some("reports:nightly") {
            event.set_severity(Severity::Info);
        }

        // The error itself is at hand, so an event can be dropped by its type.
        !event.original_error().is_some_and(|error| error.is::<RateLimited>())
    });
})
# }
```

Callbacks run in the order they were added. One that panics is skipped, and the event is sent.

To drop error types without code, name them. An entry is a type's whole name, or a regular expression between slashes, and it also matches a cause of the error:

```ini
BUGSNAG_DISCARD_CLASSES=app::errors::RateLimited,/Timeout$/
```

### Sessions

Sessions let Bugsnag show how many requests ran without an error. Turn them on, and every request counts as one:

```ini
BUGSNAG_CAPTURE_SESSIONS=true
```

A job or a command counts when it says so:

```rust,no_run
# fn example() {
laravel_bugsnag::start_session();
# }
```

Counts are added up per minute and sent every 30 seconds by the server and by queue workers, and once more when they shut down. The server's counts are of the type `HTTP` and a queue worker's of the type `Queue`, unless `BUGSNAG_APP_TYPE` says otherwise.

### Announcing a build

Tell Bugsnag about a release from your deploy script, so it can tie errors to the release that introduced them. It needs `BUGSNAG_APP_VERSION`:

```shell
laravel bugsnag:deploy --repository=https://github.com/acme/shop --revision=4f9c2e1
```

| Option | What it says |
| --- | --- |
| `--repository` | The URL of the repository the code is in |
| `--revision` | The commit that was built |
| `--provider` | Where the repository is hosted, when its URL doesn't say: `github`, `gitlab`, `bitbucket` and their self-hosted editions |
| `--builder` | Who or what made the build. It is the user running the command when left out |

Bugsnag links a build to source code only when both the repository and the revision are given. The same from code, where metadata can go along:

```rust,no_run
use laravel_bugsnag::{Bugsnag, BuildInfo};

# async fn example(bugsnag: Bugsnag) -> Result<(), laravel_bugsnag::Error> {
bugsnag
    .build(
        BuildInfo::new()
            .repository("https://github.com/acme/shop")
            .revision("4f9c2e1")
            .builder("deploy-bot")
            .metadata("pipeline", "1042"),
    )
    .await?;
# Ok(())
# }
```

Unlike reporting an error, this fails loudly: without a key or a version, or when Bugsnag refuses the request, the command exits with an error.

### Stack traces

A Rust error doesn't record a stack trace unless the process is told to. Without one, an event has a single frame: the place in your code where the error became a Laravel error, which is where `?` or `.into()` was written. A panic always has a single frame, the place it happened.

For whole stack traces, run your application with backtraces on:

```ini
RUST_BACKTRACE=1
```

Recording them costs a little time for every error that is created, reported or not.

Frames in your own code are marked as such, which is what Bugsnag groups by. With backtraces on, that is decided by the paths the compiler recorded, so when you build in one directory and run in another, say where it was built:

```ini
BUGSNAG_PROJECT_ROOT=/build/app
```

The lines of code around a frame are sent when the source files are on the machine that runs the application, which a production image often doesn't have.

### How events are sent

Reporting an error never slows a response down and never fails your code. Events wait in memory and are sent in the background, up to 25 in one request and never more than a megabyte. A delivery waits `BUGSNAG_TIMEOUT` seconds and is tried `BUGSNAG_TRIES` times when Bugsnag can't be reached or answers `408`, `429` or a server error. What can't be delivered is dropped, with a warning in your log, and so are events beyond `BUGSNAG_QUEUE_SIZE` when errors arrive faster than they can be sent.

The server and queue workers send what is still waiting when they shut down, and a one-off command waits for its events before it exits. To send right away, for instance before a long pause:

```rust,no_run
# async fn example() {
laravel_bugsnag::flush().await;
# }
```

## Testing your application

Your tests run in the `testing` release stage. Without a key nothing is sent, and with `BUGSNAG_NOTIFY_RELEASE_STAGES` naming your real stages nothing is sent either. If neither is the case, your tests report real errors.

To check what your application reports, fake it. Events are kept instead of sent, and the application reports whatever its key and its release stage, so this test passes with the `.env` file above too:

```rust,ignore
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_declined_card_is_reported(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.post("/checkout").await.assert_server_error();

    bugsnag.assert_notified(|event| {
        event.unhandled
            && event.error_class().ends_with("CardDeclined")
            && event.context.as_deref() == Some("POST /checkout")
    });
}
```

| Method | What it does |
| --- | --- |
| `events()` | Every event so far, oldest first, as it would have been sent: after your callbacks, with secrets replaced |
| `assert_notified(\|event\| ..)` | Passes when an event matches |
| `assert_not_notified(\|event\| ..)` | Passes when no event matches |
| `assert_notified_count(n)` | Passes when exactly `n` events were reported |
| `assert_nothing_notified()` | Passes when nothing was reported |
| `sessions_started()` | How many sessions were counted |
| `builds()` | The build notifications that were asked for |

An event's fields are public, and `event.to_json()` is the event as Bugsnag would receive it. The fake stops when it is dropped.

A test's application doesn't install its logging, so the fake follows the application for the test's thread itself. Events therefore have their breadcrumbs, and a failed command or job is unhandled, as in production. If your test installs a `tracing` subscriber of its own, add [`BugsnagLayer`] to it.

## Coming from the PHP package

| bugsnag/bugsnag-laravel | laravel-bugsnag |
| --- | --- |
| `Bugsnag\BugsnagLaravel\BugsnagServiceProvider` | `BugsnagServiceProvider` |
| `Bugsnag::notifyException($exception)` | `laravel_bugsnag::notify(error)` |
| `Bugsnag::notifyException($exception, function ($report) { .. })` | `laravel_bugsnag::notify_with(error, \|event\| ..)` |
| `Bugsnag::notifyError('Name', 'Message')` | `laravel_bugsnag::notify_error("Name", "Message")` |
| `Bugsnag::registerCallback(function ($report) { .. })` | `config.section_mut::<BugsnagConfig>().on_error(\|event\| ..)` |
| Returning `false` from a callback | The same |
| `$report->setSeverity('info')` | `event.set_severity(Severity::Info)` |
| `$report->setUser([..])` | `event.set_user(User::new(id).name(..).email(..))`, or `laravel_bugsnag::set_user(..)` for the whole request |
| `$report->setMetaData(['account' => ['plan' => 'pro']])` | `event.add_metadata("account", "plan", "pro")`, or `laravel_bugsnag::add_metadata(..)` |
| `$report->setContext(..)`, `$report->setGroupingHash(..)` | `event.set_context(..)`, `event.set_grouping_hash(..)` |
| `$report->getOriginalError()` | `event.original_error()` |
| `Bugsnag::leaveBreadcrumb('Name', Breadcrumb::STATE_TYPE, [..])` | `laravel_bugsnag::leave_breadcrumb_with(Breadcrumb::new("Name", BreadcrumbType::State).with(..))` |
| `Bugsnag::addFeatureFlag('name', 'variant')`, `clearFeatureFlag`, `clearFeatureFlags` | `add_feature_flag("name", Some("variant"))`, `clear_feature_flag`, `clear_feature_flags` |
| `Bugsnag::startSession()` | `laravel_bugsnag::start_session()` |
| `Bugsnag::flush()` | `laravel_bugsnag::flush().await` |
| `Bugsnag::setAppVersion(..)` and the other setters | Fields of `BugsnagConfig` |
| The `bugsnag` channel in `config/logging.php` | Nothing to set up: [logged errors](#logged-errors) are reported |
| `php artisan bugsnag:deploy` | `laravel bugsnag:deploy` |
| `config/bugsnag.php` | `BugsnagConfig` |
| `BUGSNAG_API_KEY` and the other variables | The same names |
| `BUGSNAG_FILTERS` | Still read, as more entries for `BUGSNAG_REDACTED_KEYS` |
| `BUGSNAG_LOGGER_LEVEL=notice` | PHP's level names are read: `notice` and `warning` as `warn`, `critical` and above as `error` |

Some things work differently:

- Stack traces are [off unless backtraces are on](#stack-traces), because that is how Rust errors work. An error's type takes the place of the exception class, as in `app::billing::CardDeclined`.
- Logged messages are reported from `error`. The PHP package's logger reports from `notice`.
- A job is reported once, when it fails for good, because that is when Laravel Rust reports it. In PHP every failed attempt is reported.
- Events are always sent in the background and in batches, so there is no `BUGSNAG_BATCH_SENDING`.
- Redacted keys match anywhere in a key, as the PHP package's older `filters` do. Its `redacted_keys` match a whole key.
- Request bodies and session data aren't sent. The query string is.
- Query breadcrumbs never have the bound values, so there is no `BUGSNAG_QUERY_BINDINGS`.
- `bugsnag:deploy` has no `--branch`, which the PHP command only keeps as a deprecated option.

Not carried over: `proxy`, `project_root_regex` and `strip_path_regex`, `attach_hidden_context` (Laravel Rust has no way to list hidden context), `octane_breadcrumbs`, the out-of-memory bootstrapper, and middleware registered on the client. Callbacks do what that middleware is used for.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run the notifier inside a booted Laravel Rust application, with Bugsnag's API faked, and with a real queue worker and real queries on SQLite:

```shell
cargo test -p laravel-bugsnag
cargo clippy -p laravel-bugsnag --all-targets -- -D warnings
```

The crate has not been run against Bugsnag's own service. What it sends was checked against a local stand-in built from Bugsnag's public API descriptions: the address, the `Bugsnag-Api-Key`, `Bugsnag-Payload-Version` and `Bugsnag-Sent-At` headers, and the shape of event, session and build payloads. If Bugsnag shows something differently from what you expect, please open an issue.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

[`Bugsnag`]: https://docs.rs/laravel-bugsnag/latest/laravel_bugsnag/struct.Bugsnag.html
[`BugsnagLayer`]: https://docs.rs/laravel-bugsnag/latest/laravel_bugsnag/struct.BugsnagLayer.html
