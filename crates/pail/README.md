# Pail for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-pail.svg)](https://crates.io/crates/laravel-pail)
[![Documentation](https://docs.rs/laravel-pail/badge.svg)](https://docs.rs/laravel-pail)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Watch your [Laravel Rust](https://laravel.com/rust) application's logs in the terminal as they are written:

```shell
laravel pail
```

```text
 INFO   14:03:25 Home page shown
        app::handlers · GET /
 ERROR  14:03:26 Payment failed
        app::billing · POST /checkout · user 7
 INFO   14:03:26 POST /checkout 200 1.7ms
        laravel::request · POST /checkout · user 7
```

It works whatever channel your application logs to, including the default, standard error, where there is no file to tail. Filters narrow it down to a level, a user or a piece of text.

This is a community package. It isn't affiliated with, or endorsed by, Laravel.

It is the Laravel Rust counterpart of [laravel/pail](https://github.com/laravel/pail) for PHP. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Switching it off](#switching-it-off)
    - [Which messages there are to see](#which-messages-there-are-to-see)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Tailing the logs](#tailing-the-logs)
    - [Seeing more of each message](#seeing-more-of-each-message)
    - [Filtering](#filtering)
    - [Filtering by user](#filtering-by-user)
    - [Stopping](#stopping)
- [What a message shows](#what-a-message-shows)
- [How it works](#how-it-works)
- [In production](#in-production)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-pail@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later

The command and your application have to see the same `storage` directory. On your own machine they always do. With containers, run the command inside the container the application runs in.

## Installation

Add the crate to your application:

```shell
cargo add laravel-pail
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_pail::PailServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(PailServiceProvider);
        })
}
```

The provider adds the `pail` command, and a logging layer that passes your application's log messages on to it. The layer does nothing until someone runs the command.

Restart your application after installing, so that it starts with the layer in place.

## Configuration

There is nothing you have to configure.

| Variable | Default | What it sets |
| --- | --- | --- |
| `PAIL_ENABLED` | `true` | `false` keeps the application from passing its logs on, and the command from running |

### Switching it off

```ini
PAIL_ENABLED=false
```

The command then says that Pail is switched off, instead of waiting for messages that will never come.

### Which messages there are to see

Pail shows what your application logs, at the level it logs at. With the default `LOG_LEVEL=info`, `debug` messages aren't logged, so they don't reach Pail either. To see them, lower the level in your `.env` file and restart the application:

```ini
LOG_LEVEL=debug
```

`LOG_LEVEL` also takes directives such as `info,app=debug`, which logs your own code's `debug` messages without the rest. Laravel's [logging guide](https://laravel.com/rust/docs/logging) has more on that.

### Changing the configuration in code

`PailConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_pail::{PailConfig, PailServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(PailServiceProvider);
        })
        .with_config(|config, _| {
            let debug = config.app.debug;

            // Only while developing.
            config.section_mut::<PailConfig>().enabled = debug;
        })
}
```

## Usage

### Tailing the logs

With your application running, start Pail in another terminal:

```shell
laravel pail
```

From then on, every message your application logs is shown as it happens: your own `tracing::info!` calls, the line Laravel writes for each request, and the errors Laravel reports. Messages logged before the command started aren't shown.

It makes no difference where your application writes its logs. `LOG_CHANNEL=stderr`, a daily file, JSON for a log collector: Pail gets the messages from the application itself, not from a file.

### Seeing more of each message

`-v` adds each message's fields, and the values your application put in the [context](https://laravel.com/rust/docs/context):

```shell
laravel pail -v
```

```text
 ERROR  14:03:26 Payment failed
        app::billing · POST /checkout · user 7
        order.id=42  reason="card declined"
        user.id=7  tenant=acme
```

`-vv` also shows where in the source the message was logged, and the spans it was logged in:

```shell
laravel pail -vv
```

```text
 ERROR  14:03:26 Payment failed
        app::billing · POST /checkout · user 7
        order.id=42  reason="card declined"
        user.id=7  tenant=acme
        at src/billing.rs:88
        in request id=4bf92f3577b34da6  method=POST  path=/checkout  route=/checkout
```

For an error that Laravel reported, the place shown is where the error was made.

### Filtering

| Option | Shows only messages |
| --- | --- |
| `--filter=TEXT` | With this text anywhere: the message, its fields, where it was logged, the request |
| `--message=TEXT` | With this text in the message itself |
| `--level=LEVEL` | Of this level: `error`, `warn`, `info`, `debug` or `trace` |
| `--user=ID` | Logged while this user was signed in. `--auth=ID` is the same |

```shell
# Everything about one order
laravel pail --filter="order.id=42"

# Everything that happened on one page
laravel pail --filter="/checkout"

# Only errors
laravel pail --level=error

# A message you are waiting for
laravel pail --message="Payment failed"
```

`--filter` and `--message` don't care about upper and lower case. Options can be combined, and a message then has to match all of them:

```shell
laravel pail --level=error --filter=billing -v
```

`--level` shows one level, not that level and above.

### Filtering by user

Laravel Rust doesn't put the signed-in user in its logs by itself. Tell it who is signed in by adding the user's ID to the context, under the name `user.id`. A middleware in the `web` group does it for every request:

```rust,ignore
use laravel::auth::Auth;
use laravel::http::{Next, Request, Response, middleware};

use crate::models::User;

#[middleware]
pub async fn remember_user(
    auth: Auth<User>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    if let Some(id) = auth.id().await? {
        laravel::context::add("user.id", id);
    }

    Ok(next.run(request).await)
}
```

```rust,ignore
.with_middleware(|middleware, _| {
    middleware.web(|web| {
        web.append(remember_user);
    });
})
```

From then on each message shows its user, and you can follow one person through the application:

```shell
laravel pail --user=7
```

Pail looks for `user.id`, `user_id`, `auth.id` or `auth_id`, on the message itself, in the context, or on a span. The context has the advantage that Laravel also writes it to your ordinary logs.

### Stopping

Press Ctrl+C. A command that is left running stops by itself after an hour. To change that, give the number of seconds:

```shell
laravel pail --timeout=600
```

## What a message shows

```text
 ERROR  14:03:26 Payment failed
        app::billing · POST /checkout · user 7
```

- The **level**, colored in a terminal: red for errors, yellow for warnings.
- The **time**, in your computer's time zone. Laravel Rust keeps time in UTC, and a terminal is read by a person.
- The **message**. One of several lines, such as a panic, keeps its lines.
- Where it was **logged**: the module, unless you named a target.
- What the application was **doing**: the request (`POST /checkout`), the command (`command reports:generate`), the queued job or the scheduled task.
- The **user**, when your application [says who it is](#filtering-by-user).

## How it works

- A running `pail` command makes two small files in `storage/pail`: one the application appends log messages to, and one the command rewrites every second as a sign of life.
- The application's logging layer looks in that directory twice a second at most. While no command is running, that look is all a log message costs, and nothing is written anywhere.
- When the command ends, it deletes its files. If it is killed before it can, the application sees ten seconds later that the sign of life has stopped. It then deletes the files itself and stops writing.
- Several commands can run at once, each with its own filters. Each gets every message.
- A file that grows past a few megabytes during a long session is replaced by a new one, so a command left running doesn't fill the disk.

`storage/pail` is created the first time the command runs, with a `.gitignore` in it, so what is in there is never committed.

## In production

Pail is on by default, as the PHP package is, and costs next to nothing while nobody is tailing. Two things are worth knowing before you use it on a server:

- Whoever can run `laravel pail` there can read your logs. That is the same person who could read your log files.
- While a command is tailing, every log message is also written to a file, which a busy application will feel a little. Stop the command when you are done.

To rule it out altogether, set `PAIL_ENABLED=false` in production.

## Testing your application

There is nothing to set up for your tests. No command is tailing while they run, so Pail does nothing.

## Coming from the PHP package

| laravel/pail | laravel-pail |
| --- | --- |
| `php artisan pail` | `laravel pail` |
| `-v` | `-v`, which shows fields and context |
| `-vv` | `-vv`, which also shows the source and the spans |
| `--filter="QueryException"` | `--filter="QueryException"` |
| `--message="User created"` | `--message="User created"` |
| `--level=error` | `--level=error` |
| `--user=1`, `--auth=1` | `--user=1`, `--auth=1`, once your application [says who is signed in](#filtering-by-user) |
| `--timeout=3600` | `--timeout=3600` |
| Files in `storage/pail` | The same directory |

Some things work differently:

- It runs on every platform Laravel Rust does. The PHP package needs the PCNTL extension, which Windows doesn't have.
- The signed-in user isn't known by itself, because Laravel Rust doesn't log it. Your application adds `user.id` to the context.
- `-v` and `-vv` show fields, the source and spans. The PHP package uses them to stop shortening messages and to show stack traces, which Rust errors don't carry.
- Times are shown in your computer's time zone, not the application's, which is always UTC.
- A command that was killed is cleaned up after within seconds.
- Messages have to pass your `LOG_LEVEL` to be shown.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run the command inside a booted Laravel Rust application:

```shell
cargo test -p laravel-pail
cargo clippy -p laravel-pail --all-targets -- -D warnings
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
