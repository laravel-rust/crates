# Browser tests for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-dusk.svg)](https://crates.io/crates/laravel-dusk)
[![Documentation](https://docs.rs/laravel-dusk/badge.svg)](https://docs.rs/laravel-dusk)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Test a [Laravel Rust](https://laravel.com/rust) application in a real browser. Dusk serves your application on a port of its own inside the test, opens Chrome on it, and lets you click, type and check what the page shows:

```rust,ignore
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

#[laravel::test]
async fn users_can_sign_in(app: Application) -> laravel::Result<()> {
    create!(User { name: "Taylor", email: "taylor@laravel.com", password: "password" }).await?;

    let browser = app.browser().await;
    browser
        .visit("/login")
        .type_("email", "taylor@laravel.com")
        .type_("password", "password")
        .press("Log in")
        .assert_path_is("/dashboard")
        .assert_see("Welcome back")
        .await;

    Ok(())
}
```

You don't need ChromeDriver or a separate server. Dusk drives Chrome or Chromium through the Chrome DevTools Protocol, and the application it serves is the test's own, so `refresh_database` and its rolled-back transaction work in browser tests too.

This is a community crate. It isn't affiliated with, or endorsed by, Laravel. It is the Laravel Rust counterpart of [laravel/dusk](https://github.com/laravel/dusk) for PHP, and keeps its method names and messages where Rust allows. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what.

- [Requirements](#requirements)
- [Installation](#installation)
    - [Keeping Dusk out of your production build](#keeping-dusk-out-of-your-production-build)
- [Configuration](#configuration)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Writing a browser test](#writing-a-browser-test)
    - [Steps and queries](#steps-and-queries)
    - [Navigation](#navigation)
    - [Finding elements](#finding-elements)
    - [Clicking](#clicking)
    - [Forms](#forms)
    - [The keyboard](#the-keyboard)
    - [The mouse](#the-mouse)
    - [JavaScript](#javascript)
    - [Dialogs](#dialogs)
    - [Scoping](#scoping)
    - [Waiting](#waiting)
    - [Assertions](#assertions)
    - [Reading from the page](#reading-from-the-page)
    - [Cookies](#cookies)
    - [Signing users in](#signing-users-in)
    - [Pages](#pages)
    - [Components](#components)
    - [Several browsers](#several-browsers)
    - [The database](#the-database)
    - [Screenshots, console logs and page sources](#screenshots-console-logs-and-page-sources)
    - [The window](#the-window)
    - [How Dusk serves your application](#how-dusk-serves-your-application)
    - [Commands](#commands)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with one of its database features, such as `database-sqlite`, for `refresh_database`, `truncate_database` and the examples that use models
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-dusk@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- Google Chrome or Chromium, installed where the tests run. Any recent version works, since Dusk doesn't need a ChromeDriver that matches it.

## Installation

Add the crate to your application:

```shell
cargo add laravel-dusk
```

A new application's `src/testing.rs` refreshes the database, and the examples below use models, which both need one of Laravel Rust's database features. If your application has none yet, add the one for your database, such as SQLite's:

```shell
cargo add laravel-rust --features database-sqlite
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_dusk::DuskServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(DuskServiceProvider);
        })
}
```

The provider reads the `DUSK_*` variables, and then:

- lets a test open browsers with `app.browser()`, once you import [`ProvidesBrowser`] or the prelude
- adds the routes under `/_dusk` that log a user in and out for a test, only while the application runs with `APP_ENV=testing`, which tests do. In every other environment they don't exist
- adds the `dusk:chrome-check` and `dusk:purge` [commands](#commands)

Check that Dusk finds Chrome:

```shell
laravel dusk:chrome-check
```

Dusk saves screenshots, console logs and page sources under `tests/browser` when a test fails. Keep them out of Git:

```gitignore
/tests/browser/screenshots
/tests/browser/console
/tests/browser/source
```

### Keeping Dusk out of your production build

`src/testing.rs` is part of your application's library, so it can only use regular dependencies. If you'd rather not build Dusk into your application, add it as a development dependency, and register the provider in the application your browser tests create instead:

```shell
cargo add --dev laravel-dusk
```

```rust,ignore
// tests/browser.rs
use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

fn app() -> Application {
    app::testing::configure()
        .with_providers(|providers| {
            providers.add(DuskServiceProvider);
        })
        .create()
}

#[laravel::test(app = app)]
async fn the_home_page_loads(app: Application) {
    app.browser().await.visit("/").assert_see("Laravel").await;
}
```

The commands aren't part of your application then.

## Configuration

Dusk works without any configuration: Chrome runs without a window, at 1920 by 1080, and the application listens on a free port of `127.0.0.1`. Tests read `.env.testing` when your application has one, and `.env` otherwise, so set the variables there. To watch the browser, for example:

```ini
DUSK_HEADLESS_DISABLED=true
DUSK_WINDOW_SIZE=1280,800
DUSK_WAIT_SECONDS=10
```

A variable set on the command line wins over the file, so you can watch one run without changing it:

```shell
DUSK_HEADLESS_DISABLED=true cargo test --test browser
```

### All variables

| Variable | Default | What it sets |
| --- | --- | --- |
| `DUSK_HEADLESS_DISABLED` | `false` | `true` shows Chrome's window instead of running it headless. It needs a display, such as one that `xvfb-run` gives on a server |
| `DUSK_START_MAXIMIZED` | `false` | `true` starts the window maximized instead of at `DUSK_WINDOW_SIZE` |
| `DUSK_WINDOW_SIZE` | `1920,1080` | The window's width and height, browser toolbar included, as `1920,1080` or `1920x1080` |
| `DUSK_CHROME_BINARY` | *found by Dusk* | Chrome's executable. Left unset, Dusk looks for `google-chrome`, `google-chrome-stable`, `chromium`, `chromium-browser`, `chrome` and `google-chrome-beta` on `PATH`, then where macOS, Windows and Linux install Chrome |
| `DUSK_CHROME_ARGUMENTS` | *none* | More arguments for Chrome, separated by spaces, such as `--accept-lang=fr --force-prefers-reduced-motion` |
| `DUSK_HOST` | `127.0.0.1` | The address the application's server listens on |
| `DUSK_PORT` | `0` | The server's port: `0` for any free port, a port such as `8000`, or a range such as `8000-8099`. With a range, Chrome's DevTools connection takes a port from it too |
| `DUSK_WAIT_SECONDS` | `5` | How many seconds a [wait](#waiting) waits before it fails |
| `DUSK_SCREENSHOTS_PATH` | `tests/browser/screenshots` | Where screenshots are saved. A relative path starts at your application's directory |
| `DUSK_CONSOLE_PATH` | `tests/browser/console` | Where console logs are saved |
| `DUSK_SOURCE_PATH` | `tests/browser/source` | Where page sources are saved |
| `DUSK_SELECTOR_ATTRIBUTE` | `dusk` | The HTML attribute that `@name` selectors look for |
| `DUSK_PATH` | `_dusk` | The path that Dusk's own routes start with |
| `APP_URL` | `http://localhost` | The host the browser opens your application at, on Dusk's port. See [How Dusk serves your application](#how-dusk-serves-your-application) |

Running as root, as in many CI containers, Dusk starts Chrome with `--no-sandbox` by itself.

### Changing the configuration in code

[`DuskConfig`] is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_dusk::{DuskConfig, DuskServiceProvider, WindowSize};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(DuskServiceProvider);
        })
        .with_config(|config, _| {
            let dusk = config.section_mut::<DuskConfig>();

            dusk.window_size = WindowSize::new(1280, 800);
            dusk.chrome_arguments.push("--accept-lang=fr".to_owned());
            dusk.elements.push(("@menu".to_owned(), "nav [data-menu]".to_owned()));
            dusk.ignore_console_messages.push("analytics".to_owned());
        })
}
```

A few settings have no variable, and are set here: shortcuts for every page (`elements`), the console messages to ignore (`ignore_console_messages`), the sizes of [responsive screenshots](#screenshots-console-logs-and-page-sources) (`responsive_sizes`), whether waits pause for a moment before they first look, as Dusk's do (`pause_before_waiting`), and whether a failure's screenshot shows the whole page (`fit_on_failure`, which a browser can also change with `disable_fit_on_failure` and `enable_fit_on_failure`).

## Usage

### Writing a browser test

A browser test is an ordinary Laravel Rust test that asks its application for a browser. `#[laravel::test]` builds that application with `create` in your `src/testing.rs`, as for your other tests. A new application has that file, and Laravel Rust's [testing guide](https://laravel.com/rust/docs/testing) shows it under "Configuring your tests". Put browser tests in a file of their own, such as `tests/browser.rs`, so you can run them apart from the others with `cargo test --test browser`:

```rust,ignore
use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

#[laravel::test]
async fn the_home_page_greets_visitors(app: Application) {
    let browser = app.browser().await;

    browser.visit("/").assert_see("Laravel").await;
}
```

A new application's `/` is an Inertia page, which shows nothing until its scripts are built. Build them once before the test, as you do before you serve the application: `npm install && npm run build`.

The first browser of a test serves the application on a free port, on the test's own runtime, and every browser of the test uses that server. Each browser is a Chrome of its own, with a new profile that is deleted when the test ends, so cookies and storage don't carry over from one test to the next. Tests run in parallel as usual, each with its own server and its own Chrome.

In that profile, Chrome doesn't offer to save the passwords, addresses or cards that forms send, since the bubble that offers it would take the keyboard from the page. Each page also acts as if its window had the focus, so tests that run at the same time with windows don't take the keyboard from each other.

The server runs on the test's thread, so a browser test must never block that thread. Use [`pause`](#waiting) or `tokio::time::sleep` instead of `std::thread::sleep`.

### Steps and queries

Most of a browser's methods are steps: they return [`Steps`], which you chain and then `.await`. The steps run in order, and each one waits for what it started, such as the page a form submits to, before the next begins:

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .visit("/profile")
    .type_("name", "Taylor")
    .press("Save")
    .assert_see("Profile saved")
    .await;
# }
```

When a step fails, the test panics with what went wrong and the line of your test that added the step:

```text
Did not see expected text [Profile saved] within element [body].

at tests/browser.rs:12:10
```

Methods that read something from the page, such as `text` or `script`, return a [`Query`], which gives the value when awaited:

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
let total = browser.text("@cart-total").await;
assert_eq!(total, "$42.00");
# }
```

A step only runs when you await it, and the compiler warns about steps that aren't awaited.

### Navigation

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn show_user() {}
# async fn example(browser: Browser) {
browser
    .visit("/dashboard")              // a path on your application, or a whole URL
    .visit_route(show_user, 1)        // the route of a handler, as laravel::url::route builds it
    .back()
    .forward()
    .refresh()
    .blank()                          // about:blank
    .await;
# }
```

`visit` waits until the page has loaded, as WebDriver does. So do the steps that cause a page to load, such as clicking a link or pressing a form's button. A visit of a part of the same page, as in `visit("/#pricing")`, waits until the page has moved there. A visit of an empty `204` answer or of a file to save loads no new page: it leaves the browser where it was and goes on at once.

### Finding elements

Steps take CSS selectors. A selector that starts with `@` looks for Dusk's attribute, so `@login-button` finds `<button dusk="login-button">`. Attributes like these keep your tests working when the page's classes change:

```html
<button dusk="login-button">Log in</button>
```

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser.click("@login-button").await;
# }
```

A selector like `#email` finds the element with that ID anywhere in the page. Form steps take a field's name too, as Dusk's do: `type_("email", ..)` finds `input[name='email']`, then `textarea[name='email']`, then the selector `email`. Buttons are found by selector, name, value, or text.

### Clicking

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .click(".nav .profile")           // the first matching element that can be clicked
    .click_link("Account settings")   // a visible link whose text contains this
    .press("Save")                    // a button, by selector, name, value or text
    .press_and_wait_for("Save")       // press it, then wait until it is enabled again
    .click_when_visible("@menu")
    .click_when_enabled("@submit")
    .double_click("@row")
    .right_click("@row")
    .control_click("@row")            // Command on a Mac
    .click_at_point(100, 200)
    .click_at_xpath("//button[@type='submit']")
    .await;
# }
```

Clicks are real mouse clicks at the middle of the element, after scrolling it into view. An element that is hidden, or covered by another, can't be clicked, and the step says what covers it.

### Forms

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .type_("email", "taylor@laravel.com")   // clears the field first
    .append("bio", " And plays music.")
    .clear("nickname")
    .type_slowly("search", "dusk", 100)     // a key every 100 milliseconds
    .select("country", "ae")
    .select_many("languages[]", ["rust", "php"])
    .select_random("size")
    .check("terms")
    .uncheck("newsletter")
    .check_value("tags[]", "rust")
    .uncheck_value("tags[]", "php")
    .radio("plan", "pro")
    .attach("avatar", "tests/fixtures/taylor.png")
    .set_value("#token", "abc")             // sets the value without typing or events
    .press("Save")
    .await;
# }
```

`type_` has its underscore because `type` is a Rust keyword. Typing sends a key event for every character, so the page's own listeners see the typing.

`attach` takes a path from your application's directory, or an absolute one.

### The keyboard

`keys` sends keys to an element. Each string types its text, `{enter}` and the other names press their key, and modifier keys at the start of a string are held while the rest of it types:

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .keys("@search", ["taylor", "{enter}"])
    .keys("@editor", ["{shift}otwell"])          // types OTWELL
    .keys("@editor", ["{control}a", "{delete}"])
    .await;
# }
```

The names are Dusk's: `{enter}`, `{tab}`, `{escape}`, `{backspace}`, `{delete}`, `{space}`, `{shift}`, `{control}`, `{alt}`, `{meta}` (also `{command}`), the arrows (`{arrow_left}` or `{left}`), `{home}`, `{end}`, `{page_up}`, `{page_down}`, `{insert}`, `{f1}` to `{f12}`, `{numpad0}` to `{numpad9}` and the other keypad keys.

To press and hold keys on whatever has the focus, use `with_keyboard`:

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .with_keyboard(|keyboard| {
        keyboard.press("{control}").type_("k").release("{control}").pause(100)
    })
    .await;
# }
```

### The mouse

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .mouseover("@help")
    .move_mouse(50, 0)
    .click_and_hold("@handle")
    .release_mouse()
    .drag("@card", "@done-column")
    .drag_offset("@handle", 100, 0)
    .drag_right("@slider", 100)
    .drag_down("@panel", 40)
    .await;
# }
```

Dragging moves a real mouse, in steps, so pages that listen to mouse events see it move. Without a window, as tests run by default, Chrome also runs HTML5 drag and drop (`draggable="true"`) for it. With a window, Chrome runs its own drag loop for HTML5 drag and drop, which seldom finishes, so test such pages without one.

### JavaScript

`script` runs JavaScript as the body of a function, as WebDriver's "execute script" does, and gives back what it returns. A promise is awaited:

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
let title = browser.script("return document.title").await;
let cart = browser.script("return fetch('/api/cart').then((response) => response.json())").await;

browser.run_script("localStorage.clear()").await;
# }
```

`script` gives a `serde_json::Value`. `run_script` is the same as a step.

### Dialogs

Steps that open a JavaScript dialog finish when it opens. Then answer it:

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .click("@delete")
    .assert_dialog_opened("Delete this post?")
    .accept_dialog()                 // OK
    .click("@rename")
    .wait_for_dialog()
    .type_in_dialog("New name")      // the answer to a prompt
    .accept_dialog()
    .click("@leave")
    .dismiss_dialog()                // Cancel
    .await;
# }
```

While a dialog is open, the page can't run scripts, so the other steps fail with a message that says a dialog is open.

### Scoping

`within` runs steps inside an element: their selectors only look in it, and `assert_see` only reads its text:

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .within(".modal", |modal| {
        modal
            .assert_see("Delete account?")
            .press("Delete")
            .elsewhere(".flash", |flash| flash.assert_see("Deleted"))
    })
    .when_available(".toast", |toast| toast.assert_see("Saved"))
    .within_frame("#payment", |frame| frame.type_("card", "4242 4242 4242 4242"))
    .await;
# }
```

`elsewhere` starts again from the page's body. `when_available` waits for the element first. `within_frame` works inside an iframe of the same site.

### Waiting

Pages that change with JavaScript need a step that waits:

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .click("@load-more")
    .wait_for(".results")                    // visible
    .wait_until_present("#data")             // in the page, visible or not
    .wait_until_missing(".spinner")
    .wait_for_text("All loaded")
    .wait_for_text_in(".status", "Done")
    .wait_until_missing_text("Loading")
    .wait_for_link("Next page")
    .wait_for_input("comment")
    .wait_until_enabled("@submit")
    .wait_until_disabled("@submit")
    .wait_until("window.app.ready === true") // a JavaScript expression
    .wait_for_location("/checkout")
    .wait_for_event_on("document", "livewire:navigated")
    .pause(500)
    .await;
# }
```

A wait looks every 100 milliseconds and fails after `DUSK_WAIT_SECONDS`. `max_wait` changes that for the steps after it:

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser.max_wait(30).wait_for_text("Report ready").await;
# }
```

When JavaScript reloads the page, wait for the new page with `wait_for_reload`:

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .wait_for_reload(|page| page.click("@refresh"))
    .click_and_wait_for_reload("@refresh")
    .await;
# }
```

### Assertions

| Assertion | Passes when |
| --- | --- |
| `assert_title(title)`, `assert_title_contains(title)` | The page's title is, or contains, `title` |
| `assert_see(text)`, `assert_dont_see(text)`, `assert_see_ignoring_case(text)` | The page shows `text`, or doesn't |
| `assert_see_in(selector, text)`, `assert_dont_see_in(selector, text)` | The element shows `text`, or doesn't |
| `assert_see_anything_in(selector)`, `assert_see_nothing_in(selector)` | The element shows some text, or none |
| `assert_count(selector, n)` | `n` elements match |
| `assert_script(expression, expected)` | The JavaScript expression gives `expected` |
| `assert_source_has(code)`, `assert_source_missing(code)` | The page's HTML contains `code`, or doesn't |
| `assert_see_link(text)`, `assert_dont_see_link(text)` | A visible link's text contains `text`, or none does |
| `assert_input_value(field, value)`, `assert_input_value_is_not(field, value)` | The field holds `value`, or doesn't |
| `assert_input_present(field)`, `assert_input_missing(field)` | An input, text area or select of that name is there, or isn't visible |
| `assert_checked(field)`, `assert_not_checked(field)`, `assert_indeterminate(field)` | The checkbox is checked, unchecked, or neither |
| `assert_radio_selected(field, value)`, `assert_radio_not_selected(field, value)` | The radio button with that value is chosen, or isn't |
| `assert_selected(field, value)`, `assert_not_selected(field, value)` | The option with that value is chosen, or isn't |
| `assert_select_has_options(field, values)`, `assert_select_missing_options(field, values)` | The select has options with all of these values, or none |
| `assert_select_has_option(field, value)`, `assert_select_missing_option(field, value)` | The select has an option with that value, or doesn't |
| `assert_value(selector, value)`, `assert_value_is_not(selector, value)` | The element's value is `value`, or isn't |
| `assert_attribute(selector, name, value)` | The element's attribute is `value` |
| `assert_attribute_contains(selector, name, value)`, `assert_attribute_doesnt_contain(selector, name, value)` | The attribute contains `value`, or doesn't |
| `assert_attribute_missing(selector, name)` | The element has no such attribute |
| `assert_aria_attribute(selector, name, value)`, `assert_data_attribute(selector, name, value)` | `aria-{name}` or `data-{name}` is `value` |
| `assert_visible(selector)`, `assert_missing(selector)` | The element is visible, or is hidden or gone |
| `assert_present(selector)`, `assert_not_present(selector)` | The element is in the page, visible or not, or isn't |
| `assert_enabled(field)`, `assert_disabled(field)` | The field is enabled, or disabled |
| `assert_button_enabled(button)`, `assert_button_disabled(button)` | The button is enabled, or disabled |
| `assert_focused(field)`, `assert_not_focused(field)` | The field has the focus, or doesn't |
| `assert_dialog_opened(message)` | A JavaScript dialog with this message is open |
| `assert_url_is(url)` | The URL, without its query string, is `url` |
| `assert_scheme_is(scheme)`, `assert_host_is(host)`, `assert_port_is(port)` and their `_not` forms | The URL's scheme, host or port is, or isn't, the one given |
| `assert_path_is(path)`, `assert_path_is_not(path)` | The URL's path is, or isn't, `path` |
| `assert_path_begins_with(path)`, `assert_path_ends_with(path)`, `assert_path_contains(path)` | The path begins with, ends with, or contains `path` |
| `assert_route_is(handler, params)` | The path is the route's |
| `assert_query_string_has(name)`, `assert_query_string_has_value(name, value)`, `assert_query_string_missing(name)` | The query string has the parameter, with that value, or doesn't |
| `assert_fragment_is(fragment)`, `assert_fragment_begins_with(fragment)`, `assert_fragment_is_not(fragment)` | The URL's fragment is, begins with, or isn't `fragment` |
| `assert_has_cookie(name)`, `assert_cookie_missing(name)`, `assert_cookie_value(name, value)` | The browser has the encrypted cookie, doesn't, or has it with this value |
| `assert_has_plain_cookie(name)`, `assert_plain_cookie_missing(name)`, `assert_plain_cookie_value(name, value)` | The same, for a cookie that isn't encrypted |
| `assert_authenticated()`, `assert_guest()`, `assert_authenticated_as(&user)` | The browser's user is [logged in](#signing-users-in), is a guest, or is `user` |
| `assert_no_console_errors()` | The console has no errors: no `console.error`, uncaught exception or failed resource |
| `assert_console_logged(text)` | A console message contains `text` |

In `assert_url_is`, `assert_path_is`, `assert_host_is`, `assert_scheme_is`, `assert_port_is` and `assert_fragment_is`, `*` stands for any text, as in `assert_path_is("/users/*")`.

Attributes are read as WebDriver reads them: a boolean attribute is `"true"` or missing, a link's `href` is the absolute URL, and where the element has a property of that name, its value is the property's. So use `assert_attribute_missing` for attributes like `data-*` and `aria-*`, which have no property.

### Reading from the page

| Query | Gives |
| --- | --- |
| `text(selector)` | The element's visible text |
| `value(selector)` | The element's value |
| `attribute(selector, name)` | The attribute, or `None` |
| `input_value(field)` | What the field holds |
| `selected(field, value)` | Whether the option is chosen |
| `see_link(text)` | Whether a visible link's text contains `text` |
| `count(selector)` | How many elements match |
| `script(script)` | What the script returns |
| `cookie(name)`, `plain_cookie(name)` | The cookie's value, or `None` |
| `url()`, `title()`, `source()` | The page's address, title and HTML |

Two more read what Dusk already knows, without awaiting: `browser.console_log()` gives the console's messages so far, and `browser.dialog_message()` the message of the open dialog.

### Cookies

Your application encrypts its cookies, and Dusk reads and writes them as it does, with the application's key:

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .visit("/")
    .add_cookie("theme", "dark")             // encrypted, as the application expects it
    .add_plain_cookie("consent", "yes")      // as it is
    .delete_cookie("tour")
    .assert_cookie_value("theme", "dark")
    .await;

let theme = browser.cookie("theme").await;   // decrypted
# }
```

A cookie goes to the page the browser is on, or to your application when the browser is on no page of it yet.

### Signing users in

`login_as` logs a user in without the login form:

```rust,no_run
# use laravel_dusk::prelude::*;
# #[derive(Clone)] struct User { id: i64 }
# impl laravel::auth::Authenticatable for User {
#     type Id = i64;
#     fn auth_id(&self) -> i64 { self.id }
#     fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
#     fn remember_token(&self) -> Option<&str> { None }
# }
# async fn example(browser: Browser, user: User) {
browser
    .login_as(&user)
    .visit("/dashboard")
    .assert_authenticated_as(&user)
    .logout()
    .assert_guest()
    .await;
# }
```

It takes the user, of your application's session guard's user type. The browser opens a route that Dusk adds while the application runs its tests, and the route logs the user in as your login handler would. The browser is left on that route's empty page, so visit a page next. `logout` works the same way, whatever the user type.

The route only acts on a one-time token of 40 random characters that the test made in its own process, and answers 404 to anything else. It doesn't exist outside `APP_ENV=testing`.

`assert_authenticated`, `assert_guest` and `assert_authenticated_as` ask the application about the browser's session without opening a page, so the page and its state stay as they are.

### Pages

A page object keeps what a test knows about a page in one place: its URL, how to tell the browser is on it, shortcuts for its selectors, and helpers for what users do on it:

```rust,no_run
use laravel_dusk::{Elements, Page, Steps};

pub struct Login;

impl Page for Login {
    fn url(&self) -> String {
        "/login".to_owned()
    }

    fn assert<'a>(&self, browser: Steps<'a>) -> Steps<'a> {
        browser.assert_path_is(self.url())
    }

    fn elements(&self) -> Elements {
        &[("@email", "input[name=email]"), ("@password", "input[name=password]")]
    }
}

impl Login {
    pub fn sign_in<'a>(browser: Steps<'a>, email: &str, password: &str) -> Steps<'a> {
        browser.type_("@email", email).type_("@password", password).press("Log in")
    }
}
```

`visit_page` opens the page and runs its assertions, and `on` says the browser is on it. The page's shortcuts apply from then on. Its helpers are functions of your own over [`Steps`], which `tap` puts in the chain:

```rust,no_run
# use laravel_dusk::{Elements, Page, Steps};
# pub struct Login;
# impl Page for Login { fn url(&self) -> String { "/login".to_owned() } }
# impl Login { pub fn sign_in<'a>(browser: Steps<'a>, _: &str, _: &str) -> Steps<'a> { browser } }
# async fn example(browser: laravel_dusk::Browser) {
browser
    .visit_page(Login)
    .tap(|page| Login::sign_in(page, "taylor@laravel.com", "password"))
    .assert_path_is("/dashboard")
    .await;

browser.visit("/").click_link("Sign in").on(Login).await;
# }
```

Shortcuts for every page go in [`DuskConfig::elements`](#changing-the-configuration-in-code).

### Components

A component is a part of the page that several pages share, such as a date picker:

```rust,no_run
use laravel_dusk::{Component, Elements, Steps};

pub struct DatePicker;

impl Component for DatePicker {
    fn selector(&self) -> String {
        ".date-picker".to_owned()
    }

    fn assert<'a>(&self, browser: Steps<'a>) -> Steps<'a> {
        browser.assert_visible(self.selector())
    }

    fn elements(&self) -> Elements {
        &[("@date-field", "input.datepicker-input"), ("@month-list", "div > div.datepicker-months")]
    }
}

impl DatePicker {
    pub fn select_month<'a>(picker: Steps<'a>, month: &str) -> Steps<'a> {
        picker.click("@date-field").within("@month-list", |list| list.click_link(month))
    }
}
```

`within_component` runs the component's assertions, then steps inside its element, with its shortcuts:

```rust,no_run
# use laravel_dusk::{Component, Steps};
# pub struct DatePicker;
# impl Component for DatePicker { fn selector(&self) -> String { ".date-picker".to_owned() } }
# impl DatePicker { pub fn select_month<'a>(picker: Steps<'a>, _: &str) -> Steps<'a> { picker } }
# async fn example(browser: laravel_dusk::Browser) {
browser
    .visit("/bookings/new")
    .within_component(DatePicker, |picker| DatePicker::select_month(picker, "May"))
    .assert_input_value("month", "May")
    .await;
# }
```

### Several browsers

Each browser has its own cookies, so two browsers can be two users, as in a chat:

```rust,no_run
# use laravel::Application;
# use laravel_dusk::prelude::*;
# #[derive(Clone)] struct User { id: i64 }
# impl laravel::auth::Authenticatable for User {
#     type Id = i64;
#     fn auth_id(&self) -> i64 { self.id }
#     fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
#     fn remember_token(&self) -> Option<&str> { None }
# }
# async fn example(app: Application, taylor: User, abigail: User) {
let [first, second] = app.browsers().await;

first.login_as(&taylor).visit("/chat").await;
second.login_as(&abigail).visit("/chat").type_("message", "Hey Taylor").press("Send").await;
first.wait_for_text("Hey Taylor").await;
# }
```

`app.browser()` opens one more whenever you need it.

### The database

Dusk serves the test's own application, in the test's process, so the browser's requests use the test's database connection. With [`refresh_database`](https://laravel.com/rust/docs/testing#refreshing-the-database), as in the `src/testing.rs` of a new application, each test runs in a transaction that is never committed, and that includes what the browser does:

```rust,ignore
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

#[laravel::test]
async fn posts_are_published(app: Application) -> laravel::Result<()> {
    let post = create!(Post { title: "Draft", published: false }).await?;

    app.browser().await.visit("/posts").press("Publish").assert_see("Published").await;

    app.assert_database_has("posts", json!({ "id": post.id, "published": true })).await;

    Ok(())
}
```

The test sees the rows the browser wrote, the browser sees the rows the test wrote, and all of them are gone when the test ends. The browser's requests share the test's one database connection, so they run their queries one after another. A query that waits more than 5 seconds for the connection fails, so a request that holds a transaction open while it waits for another request fails too.

For tests that don't refresh the database, such as ones that need their rows committed, Dusk has `truncate_database`, behind the `database` feature. It empties every table but `migrations`, the framework's own `refreshed_database`, and the ones you name, with foreign keys unchecked, as Dusk's `DatabaseTruncation` does:

```shell
cargo add laravel-dusk --features database
```

Such a test needs an application without `refresh_database`, and a database of its own, since truncation empties it. Migrate it and empty its tables at the start of the test:

```rust,ignore
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

/// The application, without `refresh_database`, on a database that tests may empty.
fn committed() -> Application {
    app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DB_CONNECTION", "sqlite"),
            ("DATABASE_URL", "sqlite://database/browser.sqlite?mode=rwc"),
        ])
        .create()
}

#[laravel::test(app = committed)]
async fn drafts_are_published(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    laravel_dusk::truncate_database(&["roles"]).await?;
    create!(Post { title: "Draft", published: false }).await?;

    app.browser().await.visit("/posts").press("Publish").assert_see("Published").await;

    Ok(())
}
```

Tests that share such a database can't run at the same time, so put them in a file of their own and run it one test at a time:

```shell
cargo test --test committed -- --test-threads=1
```

### Screenshots, console logs and page sources

When a test fails, every browser it opened saves what it showed: a screenshot of the whole page, `failure-{test}-{browser}.png` in `DUSK_SCREENSHOTS_PATH`, the page's HTML, `{test}-{browser}.txt` in `DUSK_SOURCE_PATH`, and its console messages, if it has any, `{test}-{browser}.log` in `DUSK_CONSOLE_PATH`. `{browser}` counts the test's browsers from 0. The test's output says where they went. This happens for any panic in the test, a failed `assert_eq!` included, but not for a test that fails by returning an error.

You can save them yourself too:

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .visit("/pricing")
    .screenshot("pricing")                        // pricing.png, the window as it is
    .screenshot("checkout/pricing")               // in a directory
    .screenshot_element("@plans", "plans")
    .responsive_screenshots("pricing")            // pricing-xs.png to pricing-2xl.png
    .store_console_log("pricing")
    .store_source("pricing")
    .disable_fit_on_failure()                     // a failure's screenshot shows the window only
    .await;
# }
```

Responsive screenshots resize the window to 360 by 640 (`xs`), 640 by 360 (`sm`), 768 by 1024 (`md`), 1024 by 768 (`lg`), 1280 by 1024 (`xl`) and 1536 by 864 (`2xl`), and leave it at the last size.

The console log holds the messages as Dusk's do, as JSON with `level`, `message`, `source` and `timestamp`. Messages that contain `favicon.ico` are left out, along with the other entries of `ignore_console_messages`, and a console without messages saves no file.

### The window

```rust,no_run
# use laravel_dusk::prelude::*;
# async fn example(browser: Browser) {
browser
    .resize(1280, 800)        // browser toolbar included
    .maximize()
    .fit_content()            // as large as the page
    .move_to(0, 0)
    .scroll_into_view("@footer")
    .scroll_to("@pricing")
    .await;
# }
```

Without a window, Chrome draws a virtual one with a toolbar, so a 1920 by 1080 window has a smaller page, as with Dusk in PHP. Maximizing it gives the virtual screen's size, 800 by 600.

### How Dusk serves your application

The first browser of a test boots the application, if it hasn't booted, and serves its router on `DUSK_HOST` and a port from `DUSK_PORT`, as `laravel serve` would, on the test's runtime. The browser opens it at `APP_URL`'s host on that port, such as `http://localhost:41237`, and Chrome is told that the host and its subdomains are the server's address. So routes for a domain or subdomain, cookies for a domain, and links your application builds from the request all work as they do when it is served.

When `APP_URL` starts with `https`, your session cookie is `Secure`, which a browser keeps only for a secure site. Dusk's server speaks plain HTTP, so Dusk tells Chrome to trust its address as a secure site. `localhost` is trusted already.

`browser.base_url()` gives the address. A path that a step visits starts there, and a whole URL is visited as it is.

### Commands

| Command | What it does |
| --- | --- |
| `laravel dusk:chrome-check` | Says where Chrome is, starts it as the tests do, and says its version. It fails with the places Dusk looked when Chrome isn't found |
| `laravel dusk:purge` | Deletes the screenshots, console logs and page sources that tests saved. A `.gitignore` in those directories stays |

When Chrome isn't found, opening a browser fails with the same message, which names the places Dusk looked and `DUSK_CHROME_BINARY`.

## Testing your application

Dusk is itself a way to test your application, so there is no fake to set up. Take a newsletter form, which posts with the session's CSRF token, flashes a message and goes back to the form. Your application routes them with `route.get("/newsletter", newsletter)` and `route.post("/newsletter", subscribe)` in its `web` routes:

```rust,no_run
use laravel::http::Redirect;
use laravel::session::Session;
use laravel::view::Html;

/// The newsletter's form, with what the last subscription said.
pub async fn newsletter(session: Session) -> Html {
    let status = session.get::<String>("status").unwrap_or_default();

    Html::raw(format!(
        r#"<!doctype html>
<title>Newsletter</title>
<p dusk="status">{status}</p>
<form method="POST" action="/newsletter">
    <input type="hidden" name="_token" value="{token}">
    <label>Email <input type="email" name="email" required></label>
    <button>Subscribe</button>
</form>"#,
        token = session.token()
    ))
}

/// Subscribes the visitor, and goes back to the form.
pub async fn subscribe(session: Session) -> Redirect {
    session.flash("status", "Thanks for subscribing.");
    Redirect::to("/newsletter")
}
```

This test passes. The first press does nothing, because the browser won't send a form whose required field is empty, which a test of the HTTP requests alone can't check:

```rust,ignore
use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

#[laravel::test]
async fn visitors_subscribe_to_the_newsletter(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/newsletter")
        .press("Subscribe")
        .assert_see_nothing_in("@status")
        .type_("email", "taylor@laravel.com")
        .press("Subscribe")
        .assert_path_is("/newsletter")
        .assert_see_in("@status", "Thanks for subscribing.")
        .assert_no_console_errors()
        .await;
}
```

Put it in `tests/browser.rs`. Browser tests are ordinary tests: run them with Cargo, and pass a test's name to run one:

```shell
cargo test --test browser
cargo test --test browser visitors_subscribe_to_the_newsletter
```

On a CI server, install Chrome or Chromium first. On GitHub's Ubuntu runners Chrome is already installed. In a container that runs as root, Dusk adds `--no-sandbox` by itself; a small `/dev/shm` is handled by the `--disable-dev-shm-usage` that Dusk always passes. Upload the screenshots directory as an artifact, so a failure's screenshot can be seen:

```yaml
- run: cargo test --test browser
- uses: actions/upload-artifact@v4
  if: failure()
  with:
    name: dusk
    path: tests/browser
```

To watch a test run on a server without a display, start it under `xvfb-run` with `DUSK_HEADLESS_DISABLED=true`.

## Coming from the PHP package

| laravel/dusk | laravel-dusk |
| --- | --- |
| `composer require laravel/dusk --dev` and `php artisan dusk:install` | `cargo add laravel-dusk` and `DuskServiceProvider` |
| `php artisan dusk` | `cargo test --test browser` |
| `php artisan dusk --browse` | `DUSK_HEADLESS_DISABLED=true cargo test --test browser` |
| `php artisan dusk:chrome-driver` | Nothing to install: `laravel dusk:chrome-check` checks Chrome |
| `php artisan dusk:purge` | `laravel dusk:purge` |
| `class DuskTestCase`, `driver()` | `DUSK_*` variables and `DuskConfig` |
| `$this->browse(function (Browser $browser) { .. })` | `let browser = app.browser().await;` |
| `$this->browse(function (Browser $first, Browser $second) { .. })` | `let [first, second] = app.browsers().await;` |
| `$browser->visit('/')->assertSee('Laravel');` | `browser.visit("/").assert_see("Laravel").await;` |
| `assertSee` and the other assertions | `assert_see` and the other assertions, with the same messages |
| `$browser->type('email', $email)` | `.type_("email", email)` |
| `$browser->value('#name')`, `value('#name', 'Taylor')` | `browser.value("#name").await`, `.set_value("#name", "Taylor")` |
| `$browser->select('size')`, `select('size', 'L')`, `select('size', ['S', 'L'])` | `.select_random("size")`, `.select("size", "L")`, `.select_many("size", ["S", "L"])` |
| `$browser->check('tags[]', 'rust')` | `.check_value("tags[]", "rust")` |
| `$browser->keys('@search', ['{shift}', 'taylor'], 'swift')` | `.keys("@search", ["{shift}taylor", "swift"])` |
| `$browser->withKeyboard(fn (Keyboard $keyboard) => ..)` | `.with_keyboard(\|keyboard\| ..)` |
| `$browser->script('return 1')` | `browser.script("return 1").await`, or the step `.run_script(..)` |
| `$browser->move($x, $y)` | `.move_to(x, y)` |
| `$browser->waitFor('.x', 10)` | `.max_wait(10).wait_for(".x")` |
| `$browser->with('.x', ..)`, `within`, `elsewhere`, `whenAvailable`, `withinFrame` | `with`, `within`, `elsewhere`, `when_available`, `within_frame` |
| `$browser->loginAs($user)` | `.login_as(&user)` |
| `class Login extends Page`, `elements()`, `assert()` | `impl Page for Login` with `url`, `elements`, `assert` |
| `Page::siteElements()` | `DuskConfig::elements` |
| Page methods called on the browser, as `->signIn(..)` | Functions over `Steps`, as `.tap(\|page\| Login::sign_in(page, ..))` |
| `$browser->within(new DatePicker, ..)` | `.within_component(DatePicker, ..)` |
| `Dusk::selectorHtmlAttribute('data-dusk')` | `DUSK_SELECTOR_ATTRIBUTE=data-dusk` |
| `Browser::$waitSeconds` | `DUSK_WAIT_SECONDS` |
| `Browser::$storeScreenshotsAt` and the console and source paths | `DUSK_SCREENSHOTS_PATH`, `DUSK_CONSOLE_PATH`, `DUSK_SOURCE_PATH` |
| `DatabaseMigrations`, `DatabaseTruncation` | `refresh_database`, or `truncate_database` |
| `.env.dusk.local` | `.env.testing`, which tests read already |

Some things work differently:

- Dusk serves your application itself, inside the test, so there's no `php artisan serve`, no `DUSK_DRIVER_URL` and no ChromeDriver.
- `refresh_database` works in browser tests. In PHP it doesn't, because the browser's requests go to another process.
- `login_as` takes a user, not an ID or an email, and there's no guard to name, since an application has one session guard.
- The authentication assertions don't open a page, so they leave the browser where it was.
- A failure's screenshot shows the whole page instead of resizing the window first, and a failure saves the page's source every time. Console logs are saved for failures and by `store_console_log`, not after every test.
- `select` fails when the select has no enabled option with the value, instead of choosing nothing.
- `assert_count`'s message says how many elements it found.

Not carried over: the `dusk:make`, `dusk:page`, `dusk:component` and `dusk:fails` commands, the Vue assertions, `ensurejQueryIsAvailable`, `tinker`, `dd`, `stop`, and browser macros. Functions over [`Steps`] do what macros do.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests drive Chrome against a small application with forms, a sign-in, sessions, scripts, uploads, redirects, dialogs, cookies and iframes, served the way your tests serve yours. They need Chrome or Chromium:

```shell
cargo test -p laravel-dusk
cargo test -p laravel-dusk --features database --test truncation
cargo clippy -p laravel-dusk --all-targets -- -D warnings
```

To run them with a window on a machine without a display:

```shell
DUSK_HEADLESS_DISABLED=true xvfb-run -a cargo test -p laravel-dusk --test browser
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

[`ProvidesBrowser`]: https://docs.rs/laravel-dusk/latest/laravel_dusk/trait.ProvidesBrowser.html
[`DuskConfig`]: https://docs.rs/laravel-dusk/latest/laravel_dusk/struct.DuskConfig.html
[`Steps`]: https://docs.rs/laravel-dusk/latest/laravel_dusk/struct.Steps.html
[`Query`]: https://docs.rs/laravel-dusk/latest/laravel_dusk/struct.Query.html
