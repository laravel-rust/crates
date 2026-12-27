# Changelog

All notable changes to `laravel-dusk` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-dusk@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-dusk@0.4`.

Nothing changes in how the package is used.

- The README says to build a new application's scripts, with `npm install && npm run build`, before its first browser test: the home page is an Inertia page, and showed the test nothing without them.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-dusk@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-dusk@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-dusk@0.1`.

Nothing changes in how browser tests are written or run.

## 0.1.2

- `visit` no longer waits, now and then, for its request's timeout of at least 30 seconds and fails with "Chrome failed: Request timed out" on a page that changes its own address with `history.replaceState` or `pushState` right after it loaded, such as a Livewire page whose `wire:init` action updates the query string. It sends `Page.navigate` to Chrome over a DevTools connection of its own and follows the navigation from the page's events, as it already did after the command. Before, chromiumoxide held Chrome's answer back until it had seen the page's `load` for itself, and it forgot that `load` when Chrome reported the page as loading again for the change of address. Of 600 visits of pages that change their address at six moments of their loading, with `replaceState` and with `pushState`, 10 hung before this release and none after it, nor any of 1,200 more visits of the kinds that hung most.
- A visit of a part of the same page, as in `visit("/#pricing")`, goes on once the page has moved there, so the steps after it see the new address. A visit of an empty `204` answer or of a file to save goes on at once and leaves the browser where it was. Before, each one failed after the request's timeout.

## 0.1.1

- `assert_url_is` compares a URL without a host, such as `about:blank`, as it is. Before, it failed for one with a message that showed the same URL on both sides.
- The README's Requirements and Installation say that `refresh_database`, `truncate_database` and the examples that use models need one of Laravel Rust's database features, such as `database-sqlite`. An application set up from the README alone, without one, didn't compile its `src/testing.rs` or the examples.
- The README says where a browser test's application comes from: `create` in `src/testing.rs`, which Laravel Rust's testing guide shows.
- The truncation example is a whole test, on an application without `refresh_database` and with a database of its own, which the test migrates and empties first, and the README says to run such tests one at a time. Before, the example built the application of `src/testing.rs`, which refreshes the database, and left its body out.

## 0.1.0

- `DuskServiceProvider` and `app.browser()`: a browser test serves the test's own application on a real port, on the test's runtime, and drives Google Chrome or Chromium over the Chrome DevTools Protocol, without ChromeDriver. Chrome runs headless by default, with a window when `DUSK_HEADLESS_DISABLED` is set, at `DUSK_WINDOW_SIZE` or maximized.
- `app.browsers()` for several browsers in one test, each with its own cookies.
- A new Chrome profile for every browser, deleted when the test ends, in which Chrome doesn't offer to save passwords, addresses or cards, and pages that act as if their window had the focus, so the keyboard stays with the page.
- Dusk's browser API as steps that are chained and awaited: navigation, clicks by selector, link text, button text or `@` attribute, typing, selects, checkboxes, radio buttons, file uploads, the keyboard and the mouse, dragging, JavaScript, dialogs, cookies (encrypted as the application encrypts them), scoping with `within`, `elsewhere`, `when_available` and iframes, and the window's size and position.
- Waits for selectors, text, links, inputs, locations, reloads, events, enabled and disabled fields and JavaScript expressions, with `DUSK_WAIT_SECONDS` and `max_wait`.
- Dusk's assertions, with its messages, for text, the page's source, the URL and its parts, query strings, fragments, inputs, checkboxes, radio buttons, selects, attributes, visibility, presence, focus, enabled and disabled fields and buttons, dialogs, cookies, the signed-in user, and the console.
- `login_as` and `logout` through routes that only exist while the application runs its tests, and `assert_authenticated`, `assert_guest` and `assert_authenticated_as`, which ask the application without opening a page.
- Pages and components, with their own selector shortcuts and assertions.
- A screenshot of the whole page, the console's messages and the page's source saved for every browser of a test that panics. Screenshots, responsive screenshots, console logs and page sources on demand.
- `refresh_database` works in browser tests, since the browser's requests run in the test's transaction, and `truncate_database`, behind the `database` feature, for tests that commit their rows.
- The `dusk:chrome-check` command, which finds Chrome and starts it as the tests do, and `dusk:purge`. A missing Chrome fails with the places Dusk looked.
- Configuration from `DUSK_*` variables and `APP_URL`, and in code with `with_config`.
