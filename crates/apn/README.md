# Apple Push Notification service channel for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-apn.svg)](https://crates.io/crates/laravel-apn)
[![Documentation](https://docs.rs/laravel-apn/badge.svg)](https://docs.rs/laravel-apn)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Send push notifications from [Laravel Rust](https://laravel.com/rust) to iPhone, iPad, Mac and Apple Watch through the [Apple Push Notification service](https://developer.apple.com/documentation/usernotifications/sending-notification-requests-to-apns) (APNs), using Laravel's notifications:

```rust,ignore
#[notification]
impl AccountApproved {
    #[via(Apn)]
    fn apn(&self, _user: &User) -> ApnMessage {
        ApnMessage::new()
            .badge(1)
            .title("Account approved")
            .body("Your account was approved!")
    }
}
```

This is a community package. It isn't affiliated with, or endorsed by, Laravel or Apple.

It is the Laravel Rust counterpart of [laravel-notification-channels/apn](https://github.com/laravel-notification-channels/apn) for PHP. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Key and IDs](#key-and-ids)
    - [The private key](#the-private-key)
    - [Production and sandbox](#production-and-sandbox)
    - [Timeout](#timeout)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Writing a notification](#writing-a-notification)
    - [Routing](#routing)
    - [Queueing](#queueing)
    - [Sending without a notification](#sending-without-a-notification)
- [Building messages](#building-messages)
    - [Background notifications](#background-notifications)
    - [Localized alerts](#localized-alerts)
    - [Delivery options](#delivery-options)
    - [Live Activities](#live-activities)
    - [VoIP notifications](#voip-notifications)
    - [Other push types and topics](#other-push-types-and-topics)
    - [Anything else APNs accepts](#anything-else-apns-accepts)
- [Devices that fail](#devices-that-fail)
- [Errors](#errors)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.6
- For Laravel Rust 0.5, use version 0.4 of this crate (`cargo add laravel-apn@0.4`); for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- An Apple Developer account, and an APNs key (a `.p8` file) made in it

The crate signs its requests with a key, which Apple calls token-based authentication. Certificates (`.pem` or `.p12` files) aren't supported.

## Installation

Add the crate to your application:

```shell
cargo add laravel-apn
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_apn::ApnServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ApnServiceProvider);
        })
}
```

The provider reads your key and IDs from the environment and checks them when the application starts. It connects to APNs when the first notification is sent, and reuses that connection for the ones after it.

APNs only speaks HTTP/2. Laravel Rust's HTTP client is built without it, so this crate turns HTTP/2 support on in the library underneath. Once it is installed, your application's other outgoing requests can use HTTP/2 too, with servers that offer it.

## Configuration

### Key and IDs

In your [Apple Developer account](https://developer.apple.com/account), open **Certificates, Identifiers & Profiles > Keys** and create a key with **Apple Push Notifications service (APNs)** enabled. Apple lets you download the key file, `AuthKey_ABC123DEFG.p8`, only once.

You need four things:

- The **key ID**, ten characters, shown next to the key and in the file's name
- Your **team ID**, ten characters, under **Membership details**
- Your app's **bundle ID**, such as `com.example.App`
- The key file itself

Add them to your `.env` file:

```ini
APN_KEY_ID=ABC123DEFG
APN_TEAM_ID=DEF123GHIJ
APN_BUNDLE_ID=com.example.App
APN_PRIVATE_KEY=storage/keys/AuthKey_ABC123DEFG.p8
```

| Variable | Default | What it sets |
| --- | --- | --- |
| `APN_KEY_ID` | *none* | The ID of the key |
| `APN_TEAM_ID` | *none* | The ID of your Apple Developer team |
| `APN_BUNDLE_ID` | *none* | Your app's bundle ID, which is the topic notifications are sent to |
| `APN_PRIVATE_KEY` | *none* | The path of the `.p8` file, or its contents |
| `APN_PRODUCTION` | `true` | `false` sends through APNs's sandbox server |
| `APN_TIMEOUT` | `10` | How many seconds to wait for APNs to answer. `0` waits without limit |
| `APN_URL` | *none* | Another server to send to instead of Apple's. Only a test server needs it |

Your application starts with none of these set, so local work and tests don't need them. Sending a notification then fails with an error that names the missing variable.

Once any of the four is set, all of them have to be, and the key has to be one APNs can use. A mistake there stops the application at startup, with an error that says what is wrong, so you find it when you deploy and not when the first notification fails.

### The private key

`APN_PRIVATE_KEY` takes the path of the file Apple gave you. A relative path starts at your application's base path:

```ini
APN_PRIVATE_KEY=storage/keys/AuthKey_ABC123DEFG.p8
```

Keep the file out of version control.

Where a file is awkward, such as a host that only gives you environment variables, put the key itself in the variable, on one line with `\n` where the line breaks were:

```ini
APN_PRIVATE_KEY="-----BEGIN PRIVATE KEY-----\nMIGTAgEAMBMGByqGSM49...\n-----END PRIVATE KEY-----"
```

Use the file as Apple made it. The key isn't printed in errors, logs or debug output.

### Production and sandbox

APNs has two servers, and a device token works on only one of them:

| Your app was installed from | Server | Setting |
| --- | --- | --- |
| The App Store or TestFlight | Production | `APN_PRODUCTION=true`, the default |
| Xcode, as a development build | Sandbox | `APN_PRODUCTION=false` |

```ini
APN_PRODUCTION=false
```

A token sent to the wrong server comes back as `BadDeviceToken`. The same key works on both.

### Timeout

Each request waits up to 10 seconds for APNs to answer. To allow more or less, set the number of seconds:

```ini
APN_TIMEOUT=5
```

### Changing the configuration in code

`ApnConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use std::time::Duration;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_apn::{ApnConfig, ApnServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ApnServiceProvider);
        })
        .with_config(|config, _| {
            let debug = config.app.debug;
            let apn = config.section_mut::<ApnConfig>();

            apn.production = !debug;
            apn.timeout = Duration::from_secs(5).into();
        })
}
```

## Usage

### Writing a notification

In a `#[notification]` impl, mark a method with `#[via(Apn)]` and return the message:

```rust,ignore
use laravel::notification;
use laravel_apn::{Apn, ApnMessage};

use crate::models::User;

pub struct AccountApproved;

#[notification]
impl AccountApproved {
    #[via(Apn)]
    fn apn(&self, user: &User) -> ApnMessage {
        ApnMessage::new()
            .badge(1)
            .title("Account approved")
            .body(format!("Welcome aboard, {}.", user.name))
    }
}
```

A method that returns a `String` sends an alert with that text:

```rust,ignore
#[via(Apn)]
fn apn(&self, _user: &User) -> String {
    format!("Order {} is on its way.", self.order.id)
}
```

### Routing

The notifiable says which devices its notifications go to by implementing `Receives<Apn>`. Return the device tokens your app registered with you:

```rust,ignore
use laravel::notification::Receives;
use laravel_apn::{Apn, Devices};

impl Receives<Apn> for User {
    fn route(&self) -> Option<Devices> {
        Some(self.apn_tokens.clone().into())
    }
}
```

A device token is the hexadecimal text your app gets from `didRegisterForRemoteNotificationsWithDeviceToken` and sends to your server. One token, or a list of them, converts into `Devices`:

```rust,ignore
let one: Devices = user.apn_token.as_str().into();
let several: Devices = vec![iphone, ipad].into();
```

Returning `None`, or an empty list, skips APNs for that notifiable without an error. That suits a user who hasn't installed the app or turned notifications off:

```rust,ignore
impl Receives<Apn> for User {
    fn route(&self) -> Option<Devices> {
        self.apn_token.as_ref().map(Devices::from)
    }
}
```

Then send the notification as you would any other:

```rust,ignore
notification::to(&user).send(AccountApproved).await?;
```

Each device gets its own request, and they go out together over one connection.

### Queueing

Sending is a network call, so most handlers should queue it. Devices and messages are serializable, which lets a worker deliver them later:

```rust,ignore
notification::to(&user).queue(AccountApproved).await?;
```

### Sending without a notification

For a push that has no notifiable, call `send` with the devices and a message. It returns a `Report` of what happened on each device:

```rust,no_run
use laravel_apn::{ApnMessage, send};

pub async fn remind(tokens: Vec<String>) -> laravel::Result<()> {
    let report = send(
        tokens,
        ApnMessage::new()
            .title("Your trial ends tomorrow")
            .body("Pick a plan to keep your projects."),
    )
    .await?;

    for delivery in report.delivered() {
        tracing::info!(token = %delivery.token, id = ?delivery.apns_id, "sent");
    }

    for failure in report.failed() {
        tracing::warn!(token = %failure.token, reason = %failure.reason, "not sent");
    }

    Ok(())
}
```

## Building messages

| Method | What it sets |
| --- | --- |
| `.title(text)`, `.subtitle(text)`, `.body(text)` | The alert's title, second line and text |
| `.badge(number)` | The number on the app's icon. `0` removes it |
| `.sound(name)` | `"default"`, or a sound file in the app |
| `.critical_sound(name, volume)` | A critical alert's sound, which plays even when the device is muted |
| `.category(name)` | The category, which decides the actions the app offers |
| `.thread_id(id)` | An ID that groups notifications together |
| `.interruption_level(level)` | `Passive`, `Active`, `TimeSensitive` or `Critical` |
| `.mutable_content()` | Lets the app's notification service extension change the notification first |
| `.content_available()` | Wakes the app to fetch new content |
| `.custom(key, value)` | A value of your own, next to `aps` in the payload |

```rust
use laravel_apn::{ApnMessage, InterruptionLevel};

let message = ApnMessage::new()
    .title("Front door")
    .subtitle("Home")
    .body("The door has been open for ten minutes.")
    .sound("default")
    .category("DOOR")
    .thread_id("home-alarm")
    .interruption_level(InterruptionLevel::TimeSensitive)
    .mutable_content()
    .custom("door_id", 7)
    .custom("image", "https://example.com/door.jpg");
```

APNs accepts a payload of up to 4096 bytes. A message that is larger, or that has nothing in it, is refused before it is sent or queued.

### Background notifications

A message with `content_available` and nothing to show wakes your app without telling the user:

```rust
use laravel_apn::ApnMessage;

let message = ApnMessage::new()
    .content_available()
    .custom("sync", "orders");
```

It is sent with the `background` push type and at low priority, which APNs requires for these.

### Localized alerts

To show text in the language of the device, name keys from the app's `Localizable.strings` instead of giving the text:

```rust
use laravel_apn::ApnMessage;

let message = ApnMessage::new()
    .title_loc_key("GAME_INVITE_TITLE")
    .loc_key("GAME_INVITE_BODY")
    .loc_args(["Taylor", "Chess"])
    .action_loc_key("PLAY");
```

`title_loc_args` fills the placeholders of the title in the same way.

### Delivery options

```rust,no_run
use laravel::time::ToSpan;
use laravel_apn::{ApnMessage, Priority};

let message = ApnMessage::new()
    .title("Order 1042")
    .body("Out for delivery")
    .priority(Priority::Low)
    .expires_at(laravel::now() + 2.hours())
    .collapse_id("order-1042");
```

| Method | What it does |
| --- | --- |
| `.priority(Priority::High)` | Delivers at once, which is what APNs does when it isn't told |
| `.priority(Priority::Low)` | Delivers when it suits the device's battery |
| `.expires_at(moment)` | Until then, APNs keeps the notification for a device that is offline |
| `.deliver_once()` | Tries once, and doesn't keep the notification for an offline device |
| `.collapse_id(id)` | Replaces an earlier notification with the same ID, instead of adding another. At most 64 bytes |
| `.apns_id(uuid)` | Your own ID for the notification. APNs makes one up otherwise |

### Live Activities

Start a message for a Live Activity with `ApnMessage::live_activity()`. APNs needs to know what the message does and when it was made:

```rust,no_run
use laravel_apn::ApnMessage;
use serde_json::json;

let update = ApnMessage::live_activity()
    .event("update")
    .timestamp(laravel::now())
    .content_state(json!({ "driver": "Anne", "minutes_away": 12 }));
```

Route these to the activity's own push token, which the app gets from the activity and sends to your server. To start an activity from your server, describe it as well:

```rust,no_run
use laravel_apn::ApnMessage;
use serde_json::json;

let start = ApnMessage::live_activity()
    .event("start")
    .timestamp(laravel::now())
    .attributes_type("DeliveryAttributes")
    .attribute("order", 1042)
    .content_state(json!({ "driver": "Anne", "minutes_away": 25 }))
    .title("Order 1042")
    .body("Your order is on its way.");
```

`.stale_date(moment)` says when the activity should be shown as out of date, and `.dismissal_date(moment)` when an activity that ended leaves the Lock Screen.

### VoIP notifications

An incoming call is announced through PushKit, which has its own channel, `ApnVoip`. It takes the same `ApnMessage`:

```rust,ignore
use laravel::notification;
use laravel_apn::{ApnMessage, ApnVoip};

pub struct IncomingCall {
    pub caller: String,
}

#[notification]
impl IncomingCall {
    #[via(ApnVoip)]
    fn voip(&self, _user: &User) -> ApnMessage {
        ApnMessage::new()
            .custom("caller", self.caller.clone())
            .deliver_once()
    }
}
```

A device has a separate token for VoIP, so the notifiable routes this channel separately:

```rust,ignore
use laravel::notification::Receives;
use laravel_apn::{ApnVoip, Devices};

impl Receives<ApnVoip> for User {
    fn route(&self) -> Option<Devices> {
        self.voip_token.as_ref().map(Devices::from)
    }
}
```

The channel sends with the `voip` push type to your bundle ID's `.voip` topic, and allows the larger payload of 5120 bytes that APNs accepts for calls.

### Other push types and topics

APNs has to be told what kind of notification it is given. A message works this out for itself: `Background` when it only wakes the app, and `Alert` otherwise. Set any other kind with `push_type`:

```rust
use laravel_apn::{ApnMessage, PushType};

let message = ApnMessage::new()
    .push_type(PushType::Complication)
    .custom("steps", 8_214);
```

Each kind goes to its own topic, which is your bundle ID with a suffix that the message adds:

| Push type | Topic |
| --- | --- |
| `Alert`, `Background` | `com.example.App` |
| `Voip` | `com.example.App.voip` |
| `Complication` | `com.example.App.complication` |
| `FileProvider` | `com.example.App.pushkit.fileprovider` |
| `LiveActivity` | `com.example.App.push-type.liveactivity` |
| `Location` | `com.example.App.location-query` |
| `PushToTalk` | `com.example.App.voip-ptt` |
| `Widgets` | `com.example.App.push-type.widgets` |
| `Controls` | `com.example.App.push-type.controls` |
| `Mdm` | The topic from your MDM certificate, which you set yourself |

To send to another topic, such as an App Clip's or a second app of the same team, name it:

```rust
use laravel_apn::ApnMessage;

let message = ApnMessage::new()
    .body("Your table is ready.")
    .topic("com.example.App.Clip");
```

### Anything else APNs accepts

`aps` sets any key of the payload's `aps` dictionary, for the ones this crate has no method for. It wins over what the other methods set:

```rust
use laravel_apn::ApnMessage;

let message = ApnMessage::new()
    .title("New episode")
    .body("Season 2, episode 4")
    .aps("relevance-score", 0.8)
    .aps("target-content-id", "episode-24")
    .aps("filter-criteria", "podcasts");
```

`.url_args(["orders", "1042"])` fills the placeholders of a Safari website's URL for a web push notification.

## Devices that fail

APNs answers for each device. When it refuses one because of that device's token, the notification still counts as sent: the user's other devices got it. The channel then dispatches a `DeliveryFailed` event for the device, so you can stop sending to a token that no longer works:

```rust,ignore
use laravel::event::{Event, listener};
use laravel_apn::DeliveryFailed;

#[listener]
pub async fn forget_dead_tokens(event: Event<DeliveryFailed>) -> laravel::Result<()> {
    if event.is_unregistered() {
        // The app was removed from this device. Delete `event.token`.
    }

    Ok(())
}
```

| Field | What it holds |
| --- | --- |
| `token` | The device's token |
| `reason` | APNs's reason, such as `Unregistered` |
| `status` | The HTTP status of APNs's answer |
| `apns_id` | The ID APNs gave the notification |
| `timestamp` | When APNs last found the token to be invalid, in milliseconds since 1970. APNs sends it with `Unregistered` and `ExpiredToken` |
| `voip` | Whether the token is a VoIP token, from the `ApnVoip` channel |

These are the reasons that are about one device:

| Reason | What it means | `is_unregistered()` |
| --- | --- | --- |
| `Unregistered` | The app is no longer on the device | `true` |
| `ExpiredToken` | The token was replaced by a newer one | `true` |
| `BadDeviceToken` | The token isn't valid, or belongs to the other server, sandbox or production | `false` |
| `DeviceTokenNotForTopic` | The token belongs to another app | `false` |
| `TooManyRequests` | Too many notifications were sent to this device in a short time | `false` |

`is_unregistered()` is `true` only where APNs says the token is gone for good. `BadDeviceToken` is left out on purpose: a wrong `APN_PRODUCTION` setting produces it for every token you have, and deleting them all would be the wrong answer to that.

A token that isn't hexadecimal can't be a device token. It fails as `BadDeviceToken` without APNs being asked.

When you call `send` yourself, no event is dispatched. The same information is in the `Report` it returns:

```rust,no_run
use laravel_apn::send;

# async fn example(tokens: Vec<String>) -> laravel::Result<()> {
let report = send(tokens, "We're back online.").await?;

for token in report.unregistered() {
    // Delete the token.
}
# Ok(())
# }
```

## Errors

Anything that isn't about one device fails the notification with `laravel_apn::Error`:

| Error | When |
| --- | --- |
| `MissingCredential` | One of `APN_KEY_ID`, `APN_TEAM_ID`, `APN_BUNDLE_ID` and `APN_PRIVATE_KEY` isn't set. The error names it |
| `ProviderNotRegistered` | The service provider isn't registered |
| `UnreadableKey` | `APN_PRIVATE_KEY` names a file that can't be read |
| `InvalidKey` | The private key isn't a `.p8` key as Apple issues them |
| `InvalidUrl` | `APN_URL` isn't an `http` or `https` URL |
| `EmptyMessage` | The message has nothing in it |
| `PayloadTooLarge` | The payload is over 4096 bytes, or 5120 for VoIP |
| `CollapseIdTooLong` | The collapse ID is over 64 bytes |
| `Refused` | APNs refused the notification for a reason that isn't about one device. The error carries the status and APNs's reason |
| `Unreachable`, `TimedOut` | APNs couldn't be reached, or didn't answer in time |

`Refused` is what a wrong setting looks like. These are the reasons you are most likely to meet:

| Reason | Check |
| --- | --- |
| `InvalidProviderToken` | `APN_KEY_ID`, `APN_TEAM_ID`, and that the key file belongs to that key ID |
| `TopicDisallowed`, `BadTopic` | `APN_BUNDLE_ID`, and that push notifications are enabled for the app |
| `ExpiredProviderToken` | The server's clock |
| `PayloadEmpty`, `InvalidPushType` | That the message's push type fits what is in it |

A message is checked before anything is sent, and before a notification is queued. The key and the token signed with it appear in no error.

A queued notification that fails this way is a failed job, which your queue may retry. Devices that already got the notification then get it again, unless the message has a `collapse_id`, which makes the second one replace the first.

## Testing your application

`notification::fake()` records notifications instead of sending them. Read the built message with `message::<Apn>()`:

```rust,ignore
use laravel::notification;
use laravel::testing::prelude::*;
use laravel_apn::Apn;

#[laravel::test]
async fn approving_an_account_tells_the_user(app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();

    // Approve the account...

    notifications.assert_sent_where::<AccountApproved>(|sent| {
        sent.message::<Apn>().is_some_and(|message| {
            let payload = message.to_payload();

            payload["aps"]["alert"]["title"] == "Account approved" && payload["aps"]["badge"] == 1
        })
    });

    Ok(())
}
```

`to_payload` returns the JSON that APNs would receive.

To check the requests themselves, fake the HTTP client. A test needs a key, and any P-256 key in PKCS#8 form will do:

```shell
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out tests/fixtures/AuthKey_TEST.p8
```

Don't use your real key for this. Set the four variables for the test application, then answer the way APNs does. The patterns match a device token on either of APNs's servers:

```rust,ignore
use laravel::http::client;
use serde_json::json;

let http = client::fake()
    .prevent_stray_requests()
    .with("/3/device/a1b2*", 200)
    .with(
        "/3/device/c3d4*",
        client::response().status(410).json(json!({ "reason": "Unregistered" })),
    );

// Send the notification...

http.assert_sent(|request| {
    request.has_header("apns-topic", "com.example.App")
        && request.has_header("apns-push-type", "alert")
        && request.data()["aps"]["alert"]["title"] == "Account approved"
});
```

`event::fake()` then lets you assert that `DeliveryFailed` was dispatched for the second device.

## Coming from the PHP package

| laravel-notification-channels/apn | laravel-apn |
| --- | --- |
| `ApnMessage::create()` | `ApnMessage::new()` |
| `->title()`, `->subtitle()`, `->body()`, `->badge()`, `->category()` | `.title()`, `.subtitle()`, `.body()`, `.badge()`, `.category()` |
| `->sound('default')` | `.sound("default")` |
| `->sound(Sound::create()->setCritical(1)..)` | `.critical_sound(name, volume)` |
| `->threadId()`, `->collapseId()`, `->apnsId()` | `.thread_id()`, `.collapse_id()`, `.apns_id()` |
| `->contentAvailable()`, `->mutableContent()` | `.content_available()`, `.mutable_content()` |
| `->interruptionLevel(ApnMessageInterruptionLevel::TimeSensitive)` | `.interruption_level(InterruptionLevel::TimeSensitive)` |
| `->pushType(ApnMessagePushType::Background)` | `.push_type(PushType::Background)`, which a message that only wakes the app sets for itself |
| `->priority(ApnMessagePriority::Low)` | `.priority(Priority::Low)` |
| `->expiresAt($date)` | `.expires_at(moment)`, and `.deliver_once()` |
| `->titleLocKey()`, `->titleLocArgs()`, `->locKey()`, `->locArgs()`, `->actionLocKey()` | `.title_loc_key()`, `.title_loc_args()`, `.loc_key()`, `.loc_args()`, `.action_loc_key()` |
| `->custom(['key' => $value])` | `.custom(key, value)`, once for each key |
| `->customAlert($alert)` | `.aps("alert", alert)` |
| `->urlArgs([..])` | `.url_args([..])` |
| `ApnLiveActivityMessage::create()` | `ApnMessage::live_activity()` |
| `->event()`, `->timestamp()`, `->contentState()`, `->attributesType()`, `->attribute()`, `->dismissalDate()` | `.event()`, `.timestamp()`, `.content_state()`, `.attributes_type()`, `.attribute()`, `.dismissal_date()` |
| `ApnVoipChannel` with `ApnVoipMessage` | The `ApnVoip` channel with `ApnMessage` |
| `toApn($notifiable)`, `toApnVoip($notifiable)` | A method marked `#[via(Apn)]` or `#[via(ApnVoip)]` |
| `routeNotificationForApn()`, `routeNotificationForApnVoip()` | `Receives<Apn>::route`, `Receives<ApnVoip>::route` |
| The `NotificationFailed` event, with `$event->data['token']` and `['error']` | The `DeliveryFailed` event, with `event.token` and `event.reason` |
| `APN_KEY_ID`, `APN_TEAM_ID`, `APN_BUNDLE_ID`, `APN_PRIVATE_KEY`, `APN_PRODUCTION` | The same variables |
| `private_key_path` or `private_key_content` in `config/broadcasting.php` | `APN_PRIVATE_KEY` takes either |

Some things work differently:

- Only key authentication is supported. There is no counterpart of `certificate_path` and `certificate_secret`, and none of `private_key_secret`: Apple's `.p8` keys have no passphrase.
- A refusal that isn't about one device, such as a wrong key or topic, fails the notification with an error. The PHP package reports those through `NotificationFailed` as well, which leaves a queued job looking successful.
- `->via($client)`, for a client of your own on one message, has no counterpart. `.topic()` covers sending to another app of the same team.
- An empty or oversized message is refused before it is sent, instead of by APNs.
- There is no configuration file to publish. The settings come from the environment, and `with_config` changes them.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run the channels inside a booted Laravel Rust application, with APNs faked and a key made for the test run:

```shell
cargo test -p laravel-apn
cargo clippy -p laravel-apn --all-targets -- -D warnings
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
