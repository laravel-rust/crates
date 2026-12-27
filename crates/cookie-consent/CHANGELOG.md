# Changelog

All notable changes to `laravel-cookie-consent` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-cookie-consent@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-cookie-consent@0.4`.

Nothing changes in how the package is used.

- The README names the view the banner goes in for an Inertia application, `resources/views/app.html`.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-cookie-consent@0.3`.

Nothing changes in how the package is used.

- Laravel Rust 0.5 has translation files, and the README's [Several languages](README.md#several-languages) shows a banner translated with them.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-cookie-consent@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-cookie-consent@0.1`.

Nothing changes in how the package is used. The form that answers the banner still carries the session's CSRF token; when a request from another site comes without it, Laravel Rust 0.3 answers with a `403` and the header `X-CSRF-Error: token-mismatch`, where 0.2 answered with a `419`.

## 0.1.1

- README changes only. The code is the same as 0.1.0.

## 0.1.0

- The `cookie-consent::index` view: a cookie banner with its own styles and script, which also works without JavaScript.
- The `POST /cookie-consent` route, which stores the visitor's answer in an encrypted cookie: agreed, declined, or taken back.
- A `cookie_consent` variable in every view of the `web` group, and `consent(&request)` for handlers.
- An optional button to decline, a link to a policy page, and texts from the environment.
- The `ConsentAnswered` event on the server and a `cookie-consent` event in the browser.
- `CookieConsentServiceProvider`, which reads the `COOKIE_CONSENT_*` variables and checks them when the application starts.
