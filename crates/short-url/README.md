# Short URLs for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-short-url.svg)](https://crates.io/crates/laravel-short-url)
[![Documentation](https://docs.rs/laravel-short-url/badge.svg)](https://docs.rs/laravel-short-url)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Make short URLs in your [Laravel Rust](https://laravel.com/rust) application, serve them, and see who visited:

```rust,no_run
use laravel_short_url::shorten;

# async fn example() -> laravel::Result<()> {
let short_url = shorten("https://destination.com/a/very/long/address").make().await?;

// https://your-app.com/short/x7Kp2
println!("{}", short_url.default_short_url);
# Ok(())
# }
```

A short URL can have a key of your own, work only once or only between two dates, pass query parameters on, and record each visitor's browser, device, IP address and referrer.

This is a community package. It isn't affiliated with, or endorsed by, Laravel.

It is the Laravel Rust counterpart of [ashallendesign/short-url](https://github.com/ash-jc-allen/short-url) for PHP. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [The address of short URLs](#the-address-of-short-urls)
    - [Keys](#keys)
    - [Destinations](#destinations)
    - [Tracking](#tracking)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Making a short URL](#making-a-short-url)
    - [Custom keys](#custom-keys)
    - [Single use](#single-use)
    - [Activation and deactivation times](#activation-and-deactivation-times)
    - [Forwarding query parameters](#forwarding-query-parameters)
    - [Redirect status](#redirect-status)
    - [HTTPS](#https)
- [Tracking visitors](#tracking-visitors)
    - [Choosing what is recorded](#choosing-what-is-recorded)
    - [Reading visits](#reading-visits)
    - [The visited event](#the-visited-event)
- [Serving short URLs yourself](#serving-short-urls-yourself)
- [Finding short URLs](#finding-short-urls)
- [Errors](#errors)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with a [database](https://laravel.com/rust/docs/database)
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-short-url@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later

Your application chooses the database driver, as every new application does, by enabling `database-postgres`, `database-mysql` or `database-sqlite` on `laravel-rust`. The package works with all three.

## Installation

Add the crate to your application:

```shell
cargo add laravel-short-url
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_short_url::ShortUrlServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ShortUrlServiceProvider);
        })
}
```

The provider adds two migrations, for the `short_urls` and `short_url_visits` tables. Run them with the rest of your migrations:

```shell
laravel migrate
```

It also registers the route that serves short URLs, `GET /short/{key}`, in the `web` group.

## Configuration

The package works without any configuration. These variables change its defaults in your `.env` file:

| Variable | Default | What it sets |
| --- | --- | --- |
| `SHORT_URL_PREFIX` | `/short` | What comes before the key in a short URL's path. `/` for nothing |
| `SHORT_URL_DEFAULT_URL` | Your `APP_URL` | The address short URLs are built on |
| `SHORT_URL_DEFAULT_ROUTE` | `true` | `false` stops the package from registering its route |
| `SHORT_URL_KEY_LENGTH` | `5` | How many characters a generated key has, from 3 to 64 |
| `SHORT_URL_ALPHABET` | Letters and digits | The characters generated keys are made of |
| `SHORT_URL_ENFORCE_HTTPS` | `true` | Stores an `http://` destination as `https://` |
| `SHORT_URL_FORWARD_QUERY_PARAMS` | `false` | Passes a visit's query string on to the destination |
| `SHORT_URL_TRACK_VISITS` | `true` | Records details about each visitor |
| `SHORT_URL_TRACK_IP_ADDRESS` | `true` | Records the IP address |
| `SHORT_URL_TRACK_OPERATING_SYSTEM` | `true` | Records the operating system |
| `SHORT_URL_TRACK_OPERATING_SYSTEM_VERSION` | `true` | Records its version |
| `SHORT_URL_TRACK_BROWSER` | `true` | Records the browser |
| `SHORT_URL_TRACK_BROWSER_VERSION` | `true` | Records its version |
| `SHORT_URL_TRACK_REFERER_URL` | `true` | Records the page the visitor came from |
| `SHORT_URL_TRACK_DEVICE_TYPE` | `true` | Records whether it was a desktop, a phone, a tablet or a robot |

These are the defaults for short URLs you make from then on. Each short URL keeps the options it was made with, so changing a variable doesn't change the short URLs you already have.

A setting the package can't work with, such as a key length of 2, stops your application at startup with an error that names the variable.

### The address of short URLs

A short URL is your application's URL, the prefix, and the key: `https://your-app.com/short/x7Kp2`. To use a shorter path:

```ini
SHORT_URL_PREFIX=/s
```

To have no prefix at all, so that short URLs sit at the root of the site, set it to a slash. An empty value would count as not set:

```ini
SHORT_URL_PREFIX=/
```

Your application's own routes are matched first. A key that equals one of your paths, such as `login`, would never be reached, so pick keys with that in mind.

If short URLs are served from another domain that points at the same application, name it:

```ini
SHORT_URL_DEFAULT_URL=https://exm.pl
```

### Keys

A generated key is random, 5 characters long, and made of letters and digits, which gives over 900 million keys. Raise the length for more:

```ini
SHORT_URL_KEY_LENGTH=7
```

To leave out characters that are easy to confuse when read aloud or typed, give your own alphabet of at least 10 letters, digits, `-` or `_`:

```ini
SHORT_URL_ALPHABET=abcdefghjkmnpqrstuvwxyz23456789
```

When nearly every key of the configured length is taken, a longer one is used.

### Destinations

A destination has to start with `http://` or `https://`. Anything else, such as `javascript:` or a bare domain, is refused when the short URL is made. To change what is allowed, set `allowed_url_schemes` [in code](#changing-the-configuration-in-code).

### Tracking

Out of the box, every visit is recorded with everything the package can tell about the visitor, including their IP address. An IP address is personal data under laws such as the GDPR. If you don't need it, turn it off:

```ini
SHORT_URL_TRACK_IP_ADDRESS=false
```

Or record nothing about visitors unless a short URL asks for it:

```ini
SHORT_URL_TRACK_VISITS=false
```

A visit is still counted then, with its time and nothing else.

### Changing the configuration in code

`ShortUrlConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_short_url::{ShortUrlConfig, ShortUrlServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ShortUrlServiceProvider);
        })
        .with_config(|config, _| {
            let short_urls = config.section_mut::<ShortUrlConfig>();

            short_urls.prefix = "/s".to_owned();
            short_urls.tracking.ip_address = false;
            short_urls.allowed_url_schemes = vec!["https://".to_owned()];
        })
}
```

## Usage

### Making a short URL

`shorten` starts a short URL for a destination, and `make` stores it and returns the `ShortUrl` model:

```rust,no_run
use laravel_short_url::shorten;

pub async fn share(link: String) -> laravel::Result<String> {
    let short_url = shorten(link).make().await?;

    Ok(short_url.default_short_url)
}
```

| Field | What it holds |
| --- | --- |
| `default_short_url` | The whole short URL, such as `https://your-app.com/short/x7Kp2` |
| `url_key` | The key, `x7Kp2` |
| `destination_url` | Where visitors are sent |

Everything between `shorten` and `make` is optional.

### Custom keys

Give a short URL a key that means something:

```rust,no_run
# use laravel_short_url::shorten;
# async fn example() -> laravel::Result<()> {
let short_url = shorten("https://destination.com/summer-sale-2027")
    .url_key("summer")
    .make()
    .await?;

// https://your-app.com/short/summer
# Ok(())
# }
```

A key may hold letters, digits, `-`, `_`, `.` and `~`. Keys are unique, so `make` fails with `Error::KeyTaken` when another short URL has it.

### Single use

A single-use short URL redirects its first visitor. Everyone after that gets a `404`:

```rust,no_run
# use laravel_short_url::shorten;
# async fn example() -> laravel::Result<()> {
let invitation = shorten("https://destination.com/invitations/8d1f")
    .single_use()
    .make()
    .await?;
# Ok(())
# }
```

If two visitors arrive at the same instant, only one of them is let through.

### Activation and deactivation times

A short URL works from the moment it is made until you delete it. For a campaign, give it a start, an end, or both. Outside those times it answers `404`:

```rust,no_run
use laravel::time::ToSpan;
use laravel_short_url::shorten;

# async fn example() -> laravel::Result<()> {
let campaign = shorten("https://destination.com/black-friday")
    .url_key("friday")
    .activate_at(laravel::now() + 1.days())
    .deactivate_at(laravel::now() + 4.days())
    .make()
    .await?;
# Ok(())
# }
```

Neither time may be in the past, and the end can't come before the start. `campaign.is_active()` tells you whether a short URL works right now.

### Forwarding query parameters

With forwarding on, the query string of a visit is added to the destination:

```rust,no_run
# use laravel_short_url::shorten;
# async fn example() -> laravel::Result<()> {
let short_url = shorten("https://destination.com/pricing?plan=pro")
    .url_key("pricing")
    .forward_query_params(true)
    .make()
    .await?;
# Ok(())
# }
```

A visit to `/short/pricing?utm_source=newsletter` is then sent to `https://destination.com/pricing?plan=pro&utm_source=newsletter`. Set `SHORT_URL_FORWARD_QUERY_PARAMS=true` to make this the default.

### Redirect status

Visitors are redirected with a `301`. Use `302` or `307` for a destination that may change, since browsers remember a `301` and stop asking your application, which also stops the visits from being counted:

```rust,no_run
# use laravel_short_url::shorten;
# async fn example() -> laravel::Result<()> {
let short_url = shorten("https://destination.com")
    .redirect_status_code(302)
    .make()
    .await?;
# Ok(())
# }
```

`301`, `302`, `303`, `307` and `308` are accepted.

### HTTPS

A destination that starts with `http://` is stored as `https://`, so that people who make short URLs can't send your visitors over an unencrypted connection. To keep a destination as it is, say so for that short URL, or set `SHORT_URL_ENFORCE_HTTPS=false`:

```rust,no_run
# use laravel_short_url::shorten;
# async fn example() -> laravel::Result<()> {
let short_url = shorten("http://intranet.example/wiki")
    .secure(false)
    .make()
    .await?;
# Ok(())
# }
```

## Tracking visitors

### Choosing what is recorded

Each short URL carries its own tracking options. They start from [your configuration](#tracking), and the builder changes them for one short URL:

```rust,no_run
# use laravel_short_url::shorten;
# async fn example() -> laravel::Result<()> {
let short_url = shorten("https://destination.com")
    .track_visits(true)
    .track_ip_address(false)
    .track_referer_url(false)
    .make()
    .await?;

assert!(short_url.tracking_enabled());
assert_eq!(
    short_url.tracking_fields(),
    ["operating_system", "operating_system_version", "browser", "browser_version", "device_type"]
);
# Ok(())
# }
```

| Builder method | Records | Example |
| --- | --- | --- |
| `track_visits(bool)` | Anything at all about the visitor | |
| `track_ip_address(bool)` | `ip_address` | `203.0.113.7` |
| `track_operating_system(bool)` | `operating_system` | `Windows 10`, `Mac OSX`, `iPhone`, `Android` |
| `track_operating_system_version(bool)` | `operating_system_version` | `17.6` |
| `track_browser(bool)` | `browser` | `Chrome`, `Safari`, `Firefox`, `Edge` |
| `track_browser_version(bool)` | `browser_version` | `131.0.0.0` |
| `track_referer_url(bool)` | `referer_url` | `https://news.example.org/story` |
| `track_device_type(bool)` | `device_type` | `desktop`, `mobile`, `tablet` or `robot` |

With `track_visits(false)` the other options record nothing. That makes it the switch for turning tracking on and off without touching each option.

The browser, the operating system and the device come from the visitor's `User-Agent` header. A field is empty when the header doesn't say. The IP address is the one Laravel sees, so behind a load balancer set up your [trusted proxies](https://laravel.com/rust/docs/middleware).

### Reading visits

`visits` is a [relationship](https://laravel.com/rust/docs/model-relationships) from a short URL to its `ShortUrlVisit` rows:

```rust,no_run
use laravel::prelude::*;
use laravel_short_url::{ShortUrl, ShortUrlVisit};

pub async fn report(key: String) -> laravel::Result<String> {
    let short_url = ShortUrl::find_by_key(&key).await?.or_abort(404)?;

    let total = short_url.visits().count().await?;
    let from_phones = short_url
        .visits()
        .filter(ShortUrlVisit::device_type.eq("mobile"))
        .count()
        .await?;
    let latest = short_url
        .visits()
        .order_by(ShortUrlVisit::visited_at.desc())
        .limit(10)
        .get()
        .await?;

    Ok(format!("{total} visits, {from_phones} from phones, {} shown", latest.len()))
}
```

Deleting a short URL deletes its visits.

### The visited event

`ShortUrlVisited` is dispatched for every visit, after it was stored and before the visitor is redirected. It carries the short URL and the visit:

```rust,ignore
use laravel::event::{Event, listener};
use laravel_short_url::ShortUrlVisited;

#[listener]
pub async fn notify_owner(event: Event<ShortUrlVisited>) -> laravel::Result<()> {
    tracing::info!(
        key = %event.short_url.url_key,
        device = ?event.visit.device_type,
        "short URL visited"
    );

    Ok(())
}
```

A listener that fails is reported and doesn't keep the visitor from being redirected.

## Serving short URLs yourself

The package's route is `GET {prefix}/{key}` in the `web` group. To put middleware on it, or to serve short URLs from a different path, turn it off and register the handler on a route of your own:

```ini
SHORT_URL_DEFAULT_ROUTE=false
SHORT_URL_PREFIX=/go
```

```rust,ignore
routing.web(|route| {
    route.get("/go/{key}", laravel_short_url::redirect);
});
```

Keep `SHORT_URL_PREFIX` in step with your route. It is what `default_short_url` is built from.

When you need to decide something before the redirect, write the handler yourself and hand the request to `visit`. It checks that the short URL may be used, stores the visit, dispatches the event and returns the redirect:

```rust,no_run
use laravel::prelude::*;
use laravel_short_url::ShortUrl;

pub async fn members_only(
    Params(key): Params<String>,
    request: Request,
) -> laravel::Result<Redirect> {
    if request.header("x-member").is_none() {
        return Ok(Redirect::to("/join"));
    }

    let short_url = ShortUrl::find_by_key(&key).await?.or_abort(404)?;

    short_url.visit(&request).await
}
```

`record_visit` does the same without the redirect and returns the stored `ShortUrlVisit`.

## Finding short URLs

`ShortUrl` is a [model](https://laravel.com/rust/docs/models), so everything models can do works on it. Two lookups come with it:

```rust,no_run
# use laravel_short_url::ShortUrl;
# async fn example() -> laravel::Result<()> {
let by_key = ShortUrl::find_by_key("summer").await?;

let to_the_same_place = ShortUrl::find_by_destination_url("https://destination.com").await?;
# Ok(())
# }
```

`find_by_key` returns the short URL or `None`, and `find_by_destination_url` returns every short URL that leads there, oldest first. To delete one, call `short_url.delete().await?`.

To attach short URLs to your own models, such as the user who made one, keep the short URL's `id` in a column of your own table.

## Errors

`make` fails with `laravel_short_url::Error`:

| Error | When |
| --- | --- |
| `DisallowedDestination` | The destination doesn't start with an allowed scheme |
| `EmptyDestination` | The destination has a scheme and no host |
| `KeyTaken` | Another short URL has the key |
| `InvalidKey` | The key has characters that can't be in one |
| `InvalidStatusCode` | The status isn't 301, 302, 303, 307 or 308 |
| `ActivationInPast`, `DeactivationInPast` | A time has already passed |
| `DeactivationBeforeActivation` | The end comes before the start |
| `NoFreeKey` | No unused key was found. Raise `SHORT_URL_KEY_LENGTH` |
| `ProviderNotRegistered` | The service provider isn't registered |
| `InvalidSetting` | A setting can't be worked with. This one stops the application at startup |

When people type destinations and keys into a form, show them the error's text. It says what to change.

## Testing your application

Short URLs live in your database, so test them as you test the rest of it, with [`refresh_database`](https://laravel.com/rust/docs/testing) in `src/testing.rs`. The test client doesn't follow a redirect to another site, which lets you assert on it:

```rust,ignore
use laravel::event;
use laravel::testing::prelude::*;
use laravel_short_url::{ShortUrlVisited, shorten};

#[laravel::test]
async fn a_short_url_redirects_and_counts_the_visit(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let short_url = shorten("https://destination.com").url_key("test").make().await?;

    app.get("/short/test")
        .header("user-agent", "Mozilla/5.0 (iPhone; CPU iPhone OS 17_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.6 Mobile/15E148 Safari/604.1")
        .await
        .assert_status(301)
        .assert_redirect_to("https://destination.com");

    let visit = short_url.visits().first().await?.expect("the visit was stored");
    assert_eq!(visit.device_type.as_deref(), Some("mobile"));

    events.assert_dispatched::<ShortUrlVisited>();

    Ok(())
}
```

`app.travel(2.days())` moves the clock, which is how to test activation and deactivation times.

## Coming from the PHP package

| ashallendesign/short-url | laravel-short-url |
| --- | --- |
| `app(Builder::class)->destinationUrl($url)`, `ShortURL::destinationUrl($url)` | `shorten(url)` |
| `->make()` | `.make().await?` |
| `->urlKey('custom-key')` | `.url_key("custom-key")` |
| `->singleUse()` | `.single_use()` |
| `->secure()` | `.secure(true)` |
| `->forwardQueryParams()` | `.forward_query_params(true)` |
| `->redirectStatusCode(302)` | `.redirect_status_code(302)` |
| `->activateAt($date)`, `->deactivateAt($date)` | `.activate_at(moment)`, `.deactivate_at(moment)` |
| `->trackVisits()`, `->trackIPAddress()`, `->trackBrowser()` and the rest | `.track_visits(true)`, `.track_ip_address(true)`, `.track_browser(true)` and the rest |
| `$shortURL->default_short_url`, `->url_key`, `->destination_url` | The same fields |
| `$shortURL->visits` | `short_url.visits()` |
| `ShortURL::findByKey($key)` | `ShortUrl::find_by_key(key)` |
| `ShortURL::findByDestinationURL($url)` | `ShortUrl::find_by_destination_url(url)` |
| `$shortURL->trackingEnabled()`, `->trackingFields()` | `short_url.tracking_enabled()`, `.tracking_fields()` |
| The `ShortURLVisited` event | The `ShortUrlVisited` event |
| `$resolver->handleVisit($request, $shortURL)` | `short_url.visit(&request)`, or `record_visit` |
| `prefix`, `default_url`, `disable_default_route` | `SHORT_URL_PREFIX`, `SHORT_URL_DEFAULT_URL`, `SHORT_URL_DEFAULT_ROUTE=false` |
| `key_length`, `alphabet`, `enforce_https`, `forward_query_params` | `SHORT_URL_KEY_LENGTH`, `SHORT_URL_ALPHABET`, `SHORT_URL_ENFORCE_HTTPS`, `SHORT_URL_FORWARD_QUERY_PARAMS` |
| `tracking.default_enabled`, `tracking.fields.*` | `SHORT_URL_TRACK_VISITS`, `SHORT_URL_TRACK_IP_ADDRESS` and the rest |
| `allowed_url_schemes` | `allowed_url_schemes` on `ShortUrlConfig` |
| `middleware` | Your own route with the `redirect` handler |
| `php artisan vendor:publish` and `php artisan migrate` | `laravel migrate`. There is nothing to publish |

Some things work differently:

- Keys are random. The PHP package derives them from the last row's ID with Hashids, so `key_salt` and `->generateKeyUsing($seed)` have no counterpart, and neither does a key generator class of your own. Use `.url_key()` when you want to decide the key.
- A custom key is checked for characters that can't be in a path.
- Only 301, 302, 303, 307 and 308 are accepted as the redirect status.
- A single-use short URL lets one visitor through even when several arrive together.
- With forwarding on, the query string goes before the destination's `#fragment`, where the PHP package puts it after.
- The names a visit records for browsers and operating systems come from a different parser, so they aren't always spelled the way the PHP package's are.
- `->beforeCreate()`, for filling columns of your own on the package's table, has no counterpart. Keep the short URL's `id` in your own table.
- The `connection` setting, the model factories, `->when()` and `->unless()`, and the user agent driver setting have no counterpart.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run inside a booted Laravel Rust application with an SQLite database:

```shell
cargo test -p laravel-short-url
cargo clippy -p laravel-short-url --all-targets -- -D warnings
```

Laravel's database layer needs a driver to compile, and a package leaves that choice to the application. To build the crate on its own, without its tests, enable the `docsrs` feature, which brings in SQLite.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
