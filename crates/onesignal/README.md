# OneSignal notification channel for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-onesignal-channel.svg)](https://crates.io/crates/laravel-onesignal-channel)
[![Documentation](https://docs.rs/laravel-onesignal-channel/badge.svg)](https://docs.rs/laravel-onesignal-channel)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Send push notifications from [Laravel Rust](https://laravel.com/rust) through [OneSignal](https://onesignal.com), to the web, iOS and Android, using Laravel's notifications:

```rust,ignore
#[notification]
impl AccountApproved {
    #[via(OneSignal)]
    fn onesignal(&self, _user: &User) -> OneSignalMessage {
        OneSignalMessage::new()
            .subject("Your account was approved!")
            .body("Click here to see details.")
            .url("https://example.com/account")
    }
}
```

This is a community package. It isn't affiliated with, or endorsed by, Laravel or OneSignal.

It is the Laravel Rust counterpart of [laravel-notification-channels/onesignal](https://github.com/laravel-notification-channels/onesignal) for PHP, written for OneSignal's current API. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [App ID and API key](#app-id-and-api-key)
    - [Timeout](#timeout)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Writing a notification](#writing-a-notification)
    - [Routing](#routing)
    - [Queueing](#queueing)
    - [Sending without a notification](#sending-without-a-notification)
- [Building messages](#building-messages)
    - [Buttons](#buttons)
    - [Data and silent notifications](#data-and-silent-notifications)
    - [Other languages](#other-languages)
    - [Anything else OneSignal accepts](#anything-else-onesignal-accepts)
- [What OneSignal answers](#what-onesignal-answers)
- [Errors](#errors)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-onesignal-channel@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- A OneSignal app, with the OneSignal SDK set up in your website or mobile app

## Installation

Add the crate to your application:

```shell
cargo add laravel-onesignal-channel
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_onesignal_channel::OneSignalServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(OneSignalServiceProvider);
        })
}
```

The provider reads your OneSignal app's ID and key from the environment.

## Configuration

### App ID and API key

Both are in the OneSignal dashboard under **Settings > Keys & IDs**. Create an App API key there. Its value starts with `os_v2_app_`, and OneSignal shows it only once. Then add both to your `.env` file:

```ini
ONESIGNAL_APP_ID=3beb3078-e0f1-4629-af17-fde833b9f716
ONESIGNAL_REST_API_KEY=os_v2_app_...
```

| Variable | Default | What it sets |
| --- | --- | --- |
| `ONESIGNAL_APP_ID` | *none* | The ID of your OneSignal app |
| `ONESIGNAL_REST_API_KEY` | *none* | The app's API key |
| `ONESIGNAL_REST_API_URL` | `https://api.onesignal.com` | Where OneSignal's API is. Only a proxy or a test server needs another |
| `ONESIGNAL_TIMEOUT` | `10` | How many seconds to wait for OneSignal to answer. `0` waits without limit |

The key is sent the way OneSignal's API asks for it, as `Authorization: Key ...`. The older keys that were sent as `Basic` belong to OneSignal's previous API and don't work here.

Your application starts without the ID and the key, so local work and tests don't need them. Sending a notification without them fails with an error that names the missing variable.

### Timeout

A notification waits up to 10 seconds for OneSignal to answer. To allow more or less, set the number of seconds:

```ini
ONESIGNAL_TIMEOUT=5
```

### Changing the configuration in code

`OneSignalConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use std::time::Duration;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_onesignal_channel::{OneSignalConfig, OneSignalServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(OneSignalServiceProvider);
        })
        .with_config(|config, _| {
            config.section_mut::<OneSignalConfig>().timeout = Duration::from_secs(5).into();
        })
}
```

## Usage

### Writing a notification

In a `#[notification]` impl, mark a method with `#[via(OneSignal)]` and return the message:

```rust,ignore
use laravel::notification;
use laravel_onesignal_channel::{OneSignal, OneSignalMessage, WebButton};

pub struct AccountApproved;

#[notification]
impl AccountApproved {
    #[via(OneSignal)]
    fn onesignal(&self, _user: &User) -> OneSignalMessage {
        OneSignalMessage::new()
            .subject("Your account was approved!")
            .body("Click here to see details.")
            .url("https://example.com/account")
            .web_button(
                WebButton::new("link-1")
                    .text("Click here")
                    .icon("https://example.com/icon.png")
                    .url("https://example.com/account"),
            )
    }
}
```

A method may also return a `String` or a `&str` when the text is all there is:

```rust,ignore
#[via(OneSignal)]
fn onesignal(&self, _user: &User) -> String {
    format!("Order #{} is on its way.", self.order.id)
}
```

Write `use laravel::notification;` on a line of its own. Importing it as `use laravel::notification::{self, ..}` brings in the module but not the `#[notification]` attribute.

### Routing

The notifiable says who its notifications reach by implementing `Receives<OneSignal>`. Return a `Target`:

```rust,ignore
use laravel::notification::Receives;
use laravel_onesignal_channel::{OneSignal, Target};

impl Receives<OneSignal> for User {
    fn route(&self) -> Option<Target> {
        Some(Target::external_id(self.id))
    }
}
```

The external ID is the ID your website or app gave OneSignal when the user signed in, by calling `OneSignal.login` in the SDK. Using your own user ID for it means there is nothing to store: OneSignal knows which devices belong to the user.

| Target | Reaches |
| --- | --- |
| `Target::external_id(id)` | One user, on all their devices, by the external ID you gave them |
| `Target::external_ids(ids)` | Several users |
| `Target::subscription(id)` | One device, by its subscription ID. Older SDKs call it the player ID |
| `Target::subscriptions(ids)` | Several devices |
| `Target::segment("Subscribed Users")` | Everyone in a segment you defined in OneSignal |
| `Target::segments(names)` | Everyone in any of several segments |
| `Target::tag("plan", "pro")` | Everyone whose tag has that value |
| `Target::alias(label, ids)` | Users by another alias, such as `onesignal_id` |
| `Target::filters(filters)` | Everyone who matches filters in OneSignal's own format |

Returning `None` skips OneSignal for that notifiable without an error, which suits a user who turned push notifications off in your application:

```rust,ignore
impl Receives<OneSignal> for User {
    fn route(&self) -> Option<Target> {
        self.wants_push.then(|| Target::external_id(self.id))
    }
}
```

Then send the notification as you would any other:

```rust,ignore
notification::to(&user).send(AccountApproved).await?;
```

### Queueing

Sending is a network call, so most handlers should queue it. Targets and messages are serializable, which lets a worker deliver them later:

```rust,ignore
notification::to(&user).queue(AccountApproved).await?;
```

### Sending without a notification

For a push that has no notifiable, such as an announcement from a scheduled command, call `send` with a target and a message:

```rust,no_run
use laravel_onesignal_channel::{OneSignalMessage, Target, send};

pub async fn announce() -> laravel::Result<()> {
    send(Target::segment("Subscribed Users"), "We're back online.").await?;

    send(
        Target::tag("plan", "pro"),
        OneSignalMessage::new()
            .subject("New for Pro")
            .body("Exports now run in the background."),
    )
    .await?;

    Ok(())
}
```

## Building messages

A message needs a body. Everything else is optional:

| Method | What it sets |
| --- | --- |
| `subject("...")` | The title |
| `body("...")` | The text |
| `subtitle("...")` | A second line under the title, on iOS |
| `url("https://...")` | The page that opens when the notification is tapped |
| `icon("https://...")` | The icon, for web push and Android |
| `image("https://...")` | A large image, on every platform that shows one |
| `button(Button)` | An action button for iOS and Android |
| `web_button(WebButton)` | An action button for web push |
| `data("key", value)` | A value your app receives with the notification |
| `template("id")` | A template from the OneSignal dashboard, instead of a body |
| `name("...")` | A name for the notification in the dashboard |
| `ttl(Duration)` | How long OneSignal keeps trying to reach a device that is offline |
| `priority(Priority::Normal)` | Delivery when it suits the device, instead of at once |
| `collapse_id("...")` | Replaces an earlier notification with the same ID on the device |
| `idempotency_key("...")` | A UUID that makes sending the same notification twice safe |
| `silent()` | Wakes the app in the background without showing anything |
| `parameter("key", value)` | Any other field of OneSignal's API |

### Buttons

```rust
use laravel_onesignal_channel::{Button, OneSignalMessage, WebButton};

let message = OneSignalMessage::new()
    .body("Your table is ready.")
    .button(Button::new("confirm").text("On my way").icon("ic_check"))
    .button(Button::new("cancel").text("Cancel"))
    .web_button(
        WebButton::new("view")
            .text("View booking")
            .url("https://example.com/bookings/7"),
    );
```

A button needs text, and a web button needs a URL as well. OneSignal shows up to three buttons on iOS and Android and up to two on the web. A button's icon appears only on Android.

### Data and silent notifications

`data` attaches values that your app reads when the notification arrives or is opened. With `silent`, nothing is shown at all and the app is woken to act on the data:

```rust
use laravel_onesignal_channel::OneSignalMessage;

let message = OneSignalMessage::new()
    .silent()
    .data("refresh", "orders")
    .data("order_id", 1042);
```

### Other languages

`subject` and `body` set the English text, which OneSignal requires. Add translations with the language's code, and each user sees the one that matches their device:

```rust
use laravel_onesignal_channel::OneSignalMessage;

let message = OneSignalMessage::new()
    .subject("Order shipped")
    .body("Your order is on its way.")
    .subject_in("es", "Pedido enviado")
    .body_in("es", "Tu pedido va en camino.");
```

### Anything else OneSignal accepts

`parameter` sets any field of [OneSignal's push API](https://documentation.onesignal.com/reference/push-notification) that has no method of its own. A parameter wins over what the other methods set:

```rust
use laravel_onesignal_channel::OneSignalMessage;

let message = OneSignalMessage::new()
    .body("You have a new message.")
    .parameter("ios_sound", "ping.aiff")
    .parameter("ios_badgeType", "Increase")
    .parameter("ios_badgeCount", 1)
    .parameter("android_channel_id", "b3b015d9-c050-4042-8548-dcc34aa44aa4");
```

## What OneSignal answers

OneSignal accepting a request isn't the same as a notification reaching someone. A user who never allowed notifications, or who has no device signed in, can't be reached, and OneSignal says so in its answer instead of refusing the request. That is an everyday outcome, so the channel doesn't treat it as an error: the notification simply goes nowhere.

`send` returns a `Receipt` when you want to know:

```rust,no_run
use laravel_onesignal_channel::{Target, send};

pub async fn remind(user_id: u64) -> laravel::Result<()> {
    let receipt = send(Target::external_id(user_id), "Your trial ends tomorrow.").await?;

    if !receipt.was_sent() {
        // Nobody to notify. Fall back to an email, for example.
    }

    Ok(())
}
```

| Method | What it returns |
| --- | --- |
| `was_sent()` | Whether OneSignal created a notification to deliver |
| `id()` | The notification's ID, when one was created |
| `errors()` | What OneSignal reported: why nothing was sent, or which IDs it didn't know |
| `answer()` | The whole answer, as JSON |

## Errors

Sending fails with `laravel_onesignal_channel::Error`:

| Error | When |
| --- | --- |
| `MissingAppId`, `MissingApiKey` | `ONESIGNAL_APP_ID` or `ONESIGNAL_REST_API_KEY` isn't set |
| `ProviderNotRegistered` | The service provider isn't registered |
| `EmptyMessage` | The message has no body, and isn't a template or silent |
| `MissingEnglish` | The message has text, but none in English |
| `EmptyTarget` | The target names nobody |
| `IncompleteButton` | A button has no text, or a web button has no URL |
| `InvalidUrl` | A link isn't an `http` or `https` URL |
| `Refused` | OneSignal answered with an error status. The error carries the status and what OneSignal said |
| `Unreachable`, `TimedOut` | OneSignal couldn't be reached, or didn't answer in time |
| `UnreadableAnswer` | The answer wasn't the JSON OneSignal documents |
| `InvalidApiUrl` | `ONESIGNAL_REST_API_URL` isn't a URL. This one stops the application at startup |

A message is checked before anything is sent, and before a notification is queued. Your API key travels in a header and appears in no error.

## Testing your application

`notification::fake()` records notifications instead of sending them. Read the built message with `message::<OneSignal>()`:

```rust,ignore
use laravel::notification;
use laravel::testing::prelude::*;
use laravel_onesignal_channel::{OneSignal, Target};

#[laravel::test]
async fn approving_an_account_tells_the_user(app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();

    // Approve the account...

    notifications.assert_sent_where::<AccountApproved>(|sent| {
        sent.message::<OneSignal>().is_some_and(|message| {
            let payload = message.to_payload("app-id", &Target::external_id(1));

            payload["headings"]["en"] == "Your account was approved!"
        })
    });

    Ok(())
}
```

`to_payload` returns the request OneSignal would receive for an app and a target.

To check the request itself, fake the HTTP client and answer the way OneSignal does:

```rust,ignore
use laravel::http::client;
use serde_json::json;

let http = client::fake().with(
    "api.onesignal.com/*",
    client::response().json(json!({ "id": "b6b326a8-40aa-13e5-b91b-bf8bc3fa26f7" })),
);

// Send the notification...

http.assert_sent(|request| {
    request.data()["include_aliases"]["external_id"][0] == "1"
        && request.data()["contents"]["en"] == "Click here to see details."
});
```

## Coming from the PHP package

| PHP | Rust |
| --- | --- |
| `OneSignalMessage::create()` | `OneSignalMessage::new()` |
| `->setSubject($subject)` | `.subject(subject)` |
| `->setBody($body)` | `.body(body)` |
| `->setIcon($url)` | `.icon(url)` |
| `->setUrl($url)` | `.url(url)` |
| `->setImageAttachments($url)` | `.image(url)` |
| `->setData($key, $value)` | `.data(key, value)` |
| `->setParameter($key, $value)` | `.parameter(key, value)` |
| `->button(OneSignalButton::create('id')->text(..)->icon(..))` | `.button(Button::new("id").text(..).icon(..))` |
| `->webButton(OneSignalWebButton::create('id')->text(..)->icon(..)->url(..))` | `.web_button(WebButton::new("id").text(..).icon(..).url(..))` |
| `toOneSignal($notifiable)` | A method marked `#[via(OneSignal)]` |
| `routeNotificationForOneSignal()` | `Receives<OneSignal>::route` |
| Returning a player ID, or an array of them | `Target::subscription(id)`, `Target::subscriptions(ids)` |
| Returning `['include_external_user_ids' => $this->id]` | `Target::external_id(self.id)` |
| Returning `['tags' => ['key' => .., 'relation' => '=', 'value' => ..]]` | `Target::tag(key, value)`, or `Target::filters(..)` for another relation |
| `ONESIGNAL_APP_ID`, `ONESIGNAL_REST_API_KEY`, `ONESIGNAL_REST_API_URL` | The same variables |
| `ONESIGNAL_GUZZLE_CLIENT_TIMEOUT` | `ONESIGNAL_TIMEOUT`, which defaults to 10 seconds instead of no limit |

Some things work differently:

- Requests follow OneSignal's current API. Users are named with `include_aliases` and devices with `include_subscription_ids`, where the PHP package's routes use the older `include_external_user_ids` and player IDs.
- The key is sent as `Authorization: Key ...`, so it has to be one of OneSignal's current App API keys.
- A message without a body is refused before it is sent, instead of by OneSignal.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run the channel inside a booted Laravel Rust application, with OneSignal's API faked:

```shell
cargo test -p laravel-onesignal-channel
cargo clippy -p laravel-onesignal-channel --all-targets -- -D warnings
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
