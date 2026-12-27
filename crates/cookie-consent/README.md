# Cookie consent for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-cookie-consent.svg)](https://crates.io/crates/laravel-cookie-consent)
[![Documentation](https://docs.rs/laravel-cookie-consent/badge.svg)](https://docs.rs/laravel-cookie-consent)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

A cookie banner for your [Laravel Rust](https://laravel.com/rust) application. Include one view in your layout:

```html
{% include "cookie-consent::index" %}
```

A visitor who hasn't answered yet sees a banner at the bottom of the page. Their answer is stored in a cookie, the banner goes away, and your views and handlers can tell whether the visitor agreed:

```html
{% if cookie_consent.agreed %}
    <script src="https://analytics.example.com/script.js" defer></script>
{% endif %}
```

This is a community package. It isn't affiliated with, or endorsed by, Laravel.

It is the Laravel Rust counterpart of [spatie/laravel-cookie-consent](https://github.com/spatie/laravel-cookie-consent) for PHP. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what.

The package shows a banner and remembers the answer. Which cookies need consent, and what the banner has to say, depends on the law that applies to you. This isn't legal advice, so ask someone who can give it.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Texts](#texts)
    - [A button to decline](#a-button-to-decline)
    - [A link to your policy](#a-link-to-your-policy)
    - [The cookie](#the-cookie)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Showing the banner](#showing-the-banner)
    - [Acting on the answer in views](#acting-on-the-answer-in-views)
    - [Acting on the answer in handlers](#acting-on-the-answer-in-handlers)
    - [Letting visitors change their mind](#letting-visitors-change-their-mind)
    - [Reacting in the browser](#reacting-in-the-browser)
    - [Keeping a record](#keeping-a-record)
- [Customizing the banner](#customizing-the-banner)
    - [Styling](#styling)
    - [Your own markup](#your-own-markup)
    - [Several languages](#several-languages)
    - [Content security policy](#content-security-policy)
- [How it works](#how-it-works)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with [views](https://laravel.com/rust/docs/views)
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-cookie-consent@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later

## Installation

Add the crate to your application:

```shell
cargo add laravel-cookie-consent
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_cookie_consent::CookieConsentServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(CookieConsentServiceProvider);
        })
}
```

And include the banner at the end of the `<body>` of your layout, such as `resources/views/layout.html`, or `resources/views/app.html` in an Inertia application, after `{{ inertia }}`:

```html
<body>
    {% block content %}{% endblock %}

    {% include "cookie-consent::index" %}
</body>
```

The provider adds three things to your application:

- The `cookie-consent::index` view
- A `cookie_consent` variable in every view of the `web` group, which says whether the visitor has answered
- The route the banner sends the answer to, `POST /cookie-consent`

There is nothing else to set up. The banner brings its own styles and a small script, and works without JavaScript too.

## Configuration

The package works without any configuration. These variables change it in your `.env` file:

| Variable | Default | What it sets |
| --- | --- | --- |
| `COOKIE_CONSENT_ENABLED` | `true` | `false` hides the banner everywhere |
| `COOKIE_CONSENT_MESSAGE` | *See below* | What the banner says |
| `COOKIE_CONSENT_AGREE` | `Allow cookies` | The text of the button that agrees |
| `COOKIE_CONSENT_REFUSE_BUTTON` | `false` | `true` adds a button to decline |
| `COOKIE_CONSENT_REFUSE` | `Decline` | The text of that button |
| `COOKIE_CONSENT_POLICY_URL` | *none* | A page about your cookies, linked from the banner |
| `COOKIE_CONSENT_POLICY_LABEL` | `Learn more` | The text of that link |
| `COOKIE_CONSENT_COOKIE_NAME` | `laravel_cookie_consent` | The name of the cookie that holds the answer |
| `COOKIE_CONSENT_LIFETIME` | `365` | How many days an answer is kept before the visitor is asked again |
| `COOKIE_CONSENT_PATH` | `/cookie-consent` | The path of the route that stores an answer |

A setting the package can't work with, such as a cookie name with a space in it, stops your application at startup with an error that names the variable.

### Texts

The banner says "This site uses cookies to remember your preferences and to see how it is used." unless you give it your own words:

```ini
COOKIE_CONSENT_MESSAGE="We use cookies to keep you signed in and to count visits."
COOKIE_CONSENT_AGREE="Got it"
```

Texts are shown as text. HTML in them is escaped, so use [a link to your policy](#a-link-to-your-policy) for a link, or [your own markup](#your-own-markup) for anything more.

### A button to decline

Out of the box the banner has one button, as the PHP package's does. To let visitors say no as well:

```ini
COOKIE_CONSENT_REFUSE_BUTTON=true
COOKIE_CONSENT_REFUSE="No, thanks"
```

Declining is remembered like agreeing is: the banner goes away, and `cookie_consent.agreed` stays `false`.

### A link to your policy

```ini
COOKIE_CONSENT_POLICY_URL=/privacy
COOKIE_CONSENT_POLICY_LABEL="Read our cookie policy"
```

The link follows the message. The address has to start with `/`, `https://` or `http://`.

### The cookie

The answer is kept for a year, in a cookie named `laravel_cookie_consent`. To ask again sooner, or to use another name:

```ini
COOKIE_CONSENT_LIFETIME=180
COOKIE_CONSENT_COOKIE_NAME=acme_cookie_consent
```

Browsers keep a cookie for 400 days at most, so a longer lifetime is treated as 400 days.

### Changing the configuration in code

`CookieConsentConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_cookie_consent::{CookieConsentConfig, CookieConsentServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(CookieConsentServiceProvider);
        })
        .with_config(|config, _| {
            let debug = config.app.debug;
            let cookies = config.section_mut::<CookieConsentConfig>();

            // No banner in the way while developing.
            cookies.enabled = !debug;
            cookies.refuse_button = true;
            cookies.policy_url = Some("/privacy".to_owned());
        })
}
```

## Usage

### Showing the banner

Include the view once, in the layout your pages extend:

```html
{% include "cookie-consent::index" %}
```

It renders the banner for a visitor who hasn't answered, and nothing at all for one who has, or when the package is switched off. The pages have to be served by routes in the `web` group, which is where `src/routes/web.rs` puts them.

### Acting on the answer in views

Every view gets a `cookie_consent` variable. Use it to leave out whatever needs consent until the visitor has agreed:

```html
{% if cookie_consent.agreed %}
    <script src="https://analytics.example.com/script.js" defer></script>
{% endif %}
```

| Field | What it holds |
| --- | --- |
| `cookie_consent.agreed` | `true` when the visitor allowed cookies |
| `cookie_consent.refused` | `true` when the visitor declined |
| `cookie_consent.answered` | `true` when the visitor has answered either way |
| `cookie_consent.answer` | `agreed`, `refused` or `unanswered` |
| `cookie_consent.show` | `true` when the banner is to be shown |
| `cookie_consent.enabled` | `false` when the package is switched off |
| `cookie_consent.message`, `.agree`, `.refuse` | The banner's texts |
| `cookie_consent.refuse_button` | Whether there is a button to decline |
| `cookie_consent.policy_url`, `.policy_label` | The link to your policy |
| `cookie_consent.action` | The path the answer is posted to |
| `cookie_consent.cookie_name` | The name of the cookie |

### Acting on the answer in handlers

`consent` reads the answer from a request:

```rust,no_run
use laravel::prelude::*;
use laravel_cookie_consent::consent;

pub async fn show(request: Request) -> Response {
    let response = Response::new("A page");

    // Only remember the visit when the visitor allowed it.
    if consent(&request).is_agreed() {
        return response.with_cookie(("last_visit", laravel::now().to_string()));
    }

    response
}
```

It returns a `Consent`, which is `Agreed`, `Refused` or `Unanswered`, with `is_agreed()`, `is_refused()` and `is_answered()` to ask about it.

### Letting visitors change their mind

Someone who answered should be able to answer again. Post `answer=reset` to the same route, from a footer for example, and the visitor's answer is forgotten and the banner comes back:

```html
<form method="post" action="{{ cookie_consent.action }}">
    {{ csrf_field() }}
    <button type="submit" name="answer" value="reset">Cookie settings</button>
</form>
```

`answer` may also be `agree` or `refuse`, so the same form can have buttons that set the answer directly.

### Reacting in the browser

When the visitor answers, the banner disappears without the page reloading, and a `cookie-consent` event is dispatched on `document`. Listen for it to start what was waiting for consent right away, instead of on the next page:

```html
<script>
    document.addEventListener('cookie-consent', function (event) {
        if (event.detail.answer === 'agree') {
            // Load analytics now.
        }
    });
</script>
```

`event.detail.answer` is `agree` or `refuse`.

### Keeping a record

`ConsentAnswered` is dispatched on the server each time a visitor answers or takes an answer back. Listen for it if you keep a log of consent:

```rust,ignore
use laravel::event::{Event, listener};
use laravel_cookie_consent::ConsentAnswered;

#[listener]
pub async fn log_consent(event: Event<ConsentAnswered>) -> laravel::Result<()> {
    tracing::info!(
        answer = event.consent.as_str(),
        previous = event.previous.as_str(),
        "cookie consent answered"
    );

    Ok(())
}
```

A listener that fails is reported, and the visitor's answer is stored all the same.

## Customizing the banner

### Styling

The banner is a dark bar across the bottom of the page. Its styles come with it, so it looks right without a CSS framework. To change its look, write rules for its classes in your own stylesheet, with a selector that is more specific than the banner's own:

```css
body .cookie-consent {
    background: #fef3c7;
    color: #1f2937;
}

body .cookie-consent__agree {
    background: #f59e0b;
    color: #1f2937;
}
```

| Class | Element |
| --- | --- |
| `cookie-consent` | The banner |
| `cookie-consent__message` | The text |
| `cookie-consent__policy` | The link to your policy |
| `cookie-consent__actions` | The form with the buttons |
| `cookie-consent__agree`, `cookie-consent__refuse` | The buttons |

### Your own markup

For full control, copy the view into your application and edit it. A file at this path replaces the package's:

```text
resources/views/vendor/cookie-consent/index.html
```

All the banner has to contain is a form that posts to `cookie_consent.action`, with `csrf_field()` and a button named `answer`:

```html
{% if cookie_consent.show %}
<aside class="my-banner">
    <p>We use cookies. <a href="/privacy">Why?</a></p>

    <form method="post" action="{{ cookie_consent.action }}">
        {{ csrf_field() }}
        <button type="submit" name="answer" value="refuse">No</button>
        <button type="submit" name="answer" value="agree">Yes</button>
    </form>
</aside>
{% endif %}
```

A banner like this one reloads the page when it is answered. Start from the package's own [view](https://github.com/laravel-rust/crates/blob/main/crates/cookie-consent/resources/views/index.html) to keep the script that avoids that.

### Several languages

The texts in your `.env` file are in one language. For a site in several, use [your own markup](#your-own-markup) and write the texts in the view with `__`, which looks each of them up in Laravel's [translation files](https://laravel.com/rust/docs/localization), such as `lang/fr.json`, in the language of the request:

```html
<p>{{ __("This site uses cookies.") }}</p>
```

```json
{
    "This site uses cookies.": "Ce site utilise des cookies."
}
```

### Content security policy

The banner has an inline `<style>` and an inline `<script>`. If your application sends a strict `Content-Security-Policy` and sets a nonce with `laravel::view::use_csp_nonce`, both carry that nonce and keep working. Nothing needs to be configured.

## How it works

- The banner's form posts the answer to `POST /cookie-consent`. The route is in the `web` group, so Laravel's CSRF protection covers it.
- The route answers with a cookie that holds `1` for agreed or `0` for declined. Like your other cookies it is encrypted, so the answer can't be read from it or changed by hand. A cookie that doesn't decrypt counts as no answer.
- With JavaScript, the form is sent in the background and the banner is hidden when the answer is stored. Without it, the form is sent the ordinary way and the visitor comes back to the page they were on.
- The cookie isn't `HttpOnly`. Scripts can see that it exists, which lets the banner hide itself on a page that was served from a cache after the visitor answered.
- `answer=reset` removes the cookie.

A script of your own can post an answer too. Ask for JSON to get the answer back instead of a redirect, and send the CSRF token as your other requests do:

```js
fetch('/cookie-consent', {
    method: 'POST',
    headers: {
        Accept: 'application/json',
        'X-CSRF-TOKEN': document.querySelector('meta[name="csrf-token"]').content,
    },
    body: new URLSearchParams({ answer: 'refuse' }),
})
    .then((response) => response.json())
    .then((result) => console.log(result.consent)); // "refused"
```

An `answer` that isn't `agree`, `refuse` or `reset` gets a `422`, and a request from another site gets Laravel's `403`, with the header `X-CSRF-Error: token-mismatch`.

## Testing your application

The test client sends and reads cookies as plain values, so a test doesn't deal with encryption:

```rust,ignore
use laravel::testing::prelude::*;

#[laravel::test]
async fn analytics_wait_for_consent(app: Application) {
    // A new visitor is asked, and gets no analytics.
    app.get("/")
        .await
        .assert_see("js-cookie-consent")
        .assert_dont_see("analytics.example.com");

    // Answering stores the cookie.
    app.post("/cookie-consent")
        .from("/")
        .form([("answer", "agree")])
        .await
        .assert_redirect_to("/")
        .assert_cookie("laravel_cookie_consent", "1");

    // A visitor who agreed isn't asked again, and gets analytics.
    app.get("/")
        .cookie("laravel_cookie_consent", "1")
        .await
        .assert_dont_see("js-cookie-consent")
        .assert_see("analytics.example.com");
}
```

`js-cookie-consent` is a class on the banner, which makes it a handy thing to look for.

## Coming from the PHP package

| spatie/laravel-cookie-consent | laravel-cookie-consent |
| --- | --- |
| `@include('cookie-consent::index')` | `{% include "cookie-consent::index" %}` |
| `$alreadyConsentedWithCookies` in the view | `cookie_consent.agreed` in every view, and `consent(&request)` in handlers |
| `$cookieConsentConfig` in the view | `cookie_consent` |
| `COOKIE_CONSENT_ENABLED` | The same variable |
| `cookie_name` in `config/cookie-consent.php` | `COOKIE_CONSENT_COOKIE_NAME` |
| `cookie_lifetime` | `COOKIE_CONSENT_LIFETIME`, in days |
| `texts.message`, `texts.agree` in the language files | `COOKIE_CONSENT_MESSAGE`, `COOKIE_CONSENT_AGREE` |
| `vendor:publish --tag=cookie-consent-views` | Copy the view to `resources/views/vendor/cookie-consent/index.html` |
| The `js-cookie-consent` and `js-cookie-consent-agree` classes | The same classes |
| `window.laravelCookieConsent.consentWithCookies()` | Post the form, or listen for the `cookie-consent` event |

Some things work differently:

- The cookie is set by your application, not by JavaScript. That is why there is a route, why the banner works without JavaScript, and why nothing has to be excluded from cookie encryption.
- A visitor can decline, when you turn the button on, and take an answer back. The PHP package only records agreement.
- The banner's styles come with it. The PHP package's banner needs Tailwind CSS.
- The default lifetime is one year. The PHP package asks for twenty, which browsers shorten to 400 days.
- There is no `CookieConsentMiddleware` that adds the banner to every page by itself. Include the view in your layout.
- There are no language files and no separate `dialogContents` view. The texts come from the environment, and one view holds the whole banner.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests render the banner inside a booted Laravel Rust application:

```shell
cargo test -p laravel-cookie-consent
cargo clippy -p laravel-cookie-consent --all-targets -- -D warnings
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
