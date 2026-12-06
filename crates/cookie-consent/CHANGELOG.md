# Changelog

All notable changes to `laravel-cookie-consent` are documented here.

## 0.1.1

- README changes only. The code is the same as 0.1.0.

## 0.1.0

- The `cookie-consent::index` view: a cookie banner with its own styles and script, which also works without JavaScript.
- The `POST /cookie-consent` route, which stores the visitor's answer in an encrypted cookie: agreed, declined, or taken back.
- A `cookie_consent` variable in every view of the `web` group, and `consent(&request)` for handlers.
- An optional button to decline, a link to a policy page, and texts from the environment.
- The `ConsentAnswered` event on the server and a `cookie-consent` event in the browser.
- `CookieConsentServiceProvider`, which reads the `COOKIE_CONSENT_*` variables and checks them when the application starts.
