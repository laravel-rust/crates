# Changelog

All notable changes to `laravel-dusk` are documented here.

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
