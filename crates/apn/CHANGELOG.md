# Changelog

All notable changes to `laravel-apn` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-apn@0.5`.

Nothing changes in how the package is used.

- The crate no longer turns HTTP/2 on in the library under Laravel's HTTP client: Laravel Rust 0.7 speaks HTTP/2 itself, which APNs requires.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-apn@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-apn@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-apn@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-apn@0.1`.

Nothing changes in how the package is used.

## 0.1.1

- README changes only. The code is the same as 0.1.0.

## 0.1.0

- The `Apn` notification channel, which sends to the Apple Push Notification service over HTTP/2 with a key (`.p8`) and one request per device.
- The `ApnVoip` channel, for incoming calls through PushKit.
- `ApnMessage`, with alerts, badges, sounds, localized text, background and Live Activity notifications, delivery options, every push type and any other key of the payload.
- `send`, for a push without a notification, and `Report`, which says what happened on each device.
- The `DeliveryFailed` event, dispatched for each device APNs refused, so tokens that no longer work can be deleted.
- `ApnServiceProvider`, which reads `APN_KEY_ID`, `APN_TEAM_ID`, `APN_BUNDLE_ID`, `APN_PRIVATE_KEY`, `APN_PRODUCTION`, `APN_TIMEOUT` and `APN_URL`, and checks the key when the application starts.
