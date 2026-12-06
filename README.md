# Laravel Rust packages

Community packages for [Laravel Rust](https://laravel.com/rust). Each crate lives in [`crates/`](crates) and is published on crates.io on its own, so you install only the ones you need.

> [!NOTE]
> These packages are maintained by the community. They are not affiliated with, or endorsed by, Laravel.

| Crate | What it does | Counterpart in Laravel for PHP |
| --- | --- | --- |
| [`laravel-microsoft-teams`](crates/microsoft-teams) | Microsoft Teams notification channel: Adaptive Cards through Workflows webhooks | [laravel-notification-channels/microsoft-teams](https://github.com/laravel-notification-channels/microsoft-teams) |
| [`laravel-bugsnag`](crates/bugsnag) | Bugsnag error reporting: unhandled errors, panics and failed jobs, with breadcrumbs, request data, sessions and build notifications | [bugsnag/bugsnag-laravel](https://github.com/bugsnag/bugsnag-laravel) |
| [`laravel-charts`](crates/charts) | Charts built in Rust and drawn by Chart.js, ECharts, Highcharts, ApexCharts, Billboard.js, Frappe Charts, FusionCharts or Lightweight Charts | [consoletvs/charts](https://github.com/ConsoleTVs/Charts) |
| [`laravel-chunk-upload`](crates/chunk-upload) | Chunked and resumable uploads from Resumable.js, Dropzone, Flow.js, Plupload, jQuery File Upload and others, assembled without holding the file in memory | [pion/laravel-chunk-upload](https://github.com/pionl/laravel-chunk-upload) |
| [`laravel-cookie-consent`](crates/cookie-consent) | Cookie banner: one include in your layout, the answer stored in an encrypted cookie and available to views and handlers | [spatie/laravel-cookie-consent](https://github.com/spatie/laravel-cookie-consent) |
| [`laravel-html`](crates/html) | Painless HTML: a fluent element builder, and form fields that fill themselves in from old input, a model or a starting value, in Rust and in templates | [spatie/laravel-html](https://github.com/spatie/laravel-html) |
| [`laravel-icons`](crates/icons) | SVG icons in views: icon sets, default classes and attributes, and an `svg()` template function | [blade-ui-kit/blade-icons](https://github.com/blade-ui-kit/blade-icons) |
| [`laravel-heroicons`](crates/heroicons) | Heroicons for views: all 1,288 icons embedded | [blade-ui-kit/blade-heroicons](https://github.com/blade-ui-kit/blade-heroicons) |
| [`laravel-apn`](crates/apn) | Apple Push Notification service channel: push to iPhone, iPad, Mac and Apple Watch over HTTP/2, with VoIP and Live Activities | [laravel-notification-channels/apn](https://github.com/laravel-notification-channels/apn) |
| [`laravel-onesignal-channel`](crates/onesignal) | OneSignal notification channel: push to users, devices, segments and tags | [laravel-notification-channels/onesignal](https://github.com/laravel-notification-channels/onesignal) |
| [`laravel-observe`](crates/observe) | Self-hosted observability: requests, jobs, commands, queries, errors, traces and logs, recorded with no code changes and shown in a dashboard your application serves | None. It covers the ground of [laravel/telescope](https://github.com/laravel/telescope) and [laravel/pulse](https://github.com/laravel/pulse) |
| [`laravel-pail`](crates/pail) | Tail the application's logs in the terminal, live, with filters, whatever channel they are written to | [laravel/pail](https://github.com/laravel/pail) |
| [`laravel-short-url`](crates/short-url) | Short URLs: custom keys, single-use and scheduled links, query forwarding and visit tracking | [ashallendesign/short-url](https://github.com/ash-jc-allen/short-url) |
| [`laravel-zipstream`](crates/zipstream) | Streaming zip downloads built from files, storage disks, URLs and raw data | [stechstudio/laravel-zipstream](https://github.com/stechstudio/laravel-zipstream) |

## Compatibility

| Packages | Laravel Rust | Rust |
| --- | --- | --- |
| 0.1 | 0.2 | 1.99 or later |

Laravel Rust is in beta, and a new minor version may change its API. Each package says which version it was built and tested against.

## Installing a package

Every package is a normal crate with a service provider. Add the crate, then register its provider in `src/app.rs`:

```shell
cargo add laravel-microsoft-teams
```

```rust
use laravel::Application;
use laravel_microsoft_teams::TeamsServiceProvider;

Application::configure()
    .with_providers(|providers| {
        providers.add(TeamsServiceProvider);
    })
```

Each crate's README covers its configuration and usage.

## Development

```shell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

Tests run inside a booted Laravel Rust application, with the HTTP client and the notification system faked, so they need no network and no services.

## License

MIT. See [LICENSE.md](LICENSE.md).
