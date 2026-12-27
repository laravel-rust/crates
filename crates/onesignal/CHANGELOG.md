# Changelog

All notable changes to `laravel-onesignal-channel` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-onesignal-channel@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-onesignal-channel@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-onesignal-channel@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-onesignal-channel@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-onesignal-channel@0.1`.

Nothing changes in how the package is used.

## 0.1.1

- README changes only. The code is the same as 0.1.0.

## 0.1.0

- The `OneSignal` notification channel, which posts to OneSignal's current push API with an App API key.
- `OneSignalMessage`, with a title, text, translations, a link, an icon, an image, buttons, data, templates and any other field of the API.
- `Target`, for reaching users by external ID or alias, devices by subscription ID, segments, and tags or other filters.
- `send`, for a push without a notification, and `Receipt`, which tells a request OneSignal accepted from a notification it could deliver.
- `OneSignalServiceProvider`, which reads `ONESIGNAL_APP_ID`, `ONESIGNAL_REST_API_KEY`, `ONESIGNAL_REST_API_URL` and `ONESIGNAL_TIMEOUT`.
