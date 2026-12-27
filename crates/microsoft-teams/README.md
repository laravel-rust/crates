# Microsoft Teams notifications for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-microsoft-teams.svg)](https://crates.io/crates/laravel-microsoft-teams)
[![Documentation](https://docs.rs/laravel-microsoft-teams/badge.svg)](https://docs.rs/laravel-microsoft-teams)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Send [Laravel Rust](https://laravel.com/rust) notifications to Microsoft Teams channels and chats. You build a message with a few chained methods, and the channel delivers it as an Adaptive Card through a Teams Workflows webhook.

```rust,ignore
TeamsMessage::new()
    .tone(Tone::Success)
    .title("Invoice paid")
    .text("Invoice **#1042** was paid in full.")
    .fact("Customer", "Acme Inc.")
    .fact("Total", "$1,200.00")
    .button("View invoice", "https://example.com/invoices/1042")
```

This is a community package. It isn't affiliated with, or endorsed by, Laravel or Microsoft.

It is the Laravel Rust counterpart of [laravel-notification-channels/microsoft-teams](https://github.com/laravel-notification-channels/microsoft-teams) for PHP, but it isn't a line-by-line port: the PHP package builds the legacy MessageCard format for Office 365 connectors, which Microsoft has [retired in Teams](https://devblogs.microsoft.com/microsoft365dev/retirement-of-office-365-connectors-within-microsoft-teams/). This package builds Adaptive Cards for the Workflows webhooks that replaced them. [Coming from the PHP package](#coming-from-the-php-package) maps the old methods to the new ones.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Creating a Teams webhook](#creating-a-teams-webhook)
    - [Webhook URL](#webhook-url)
    - [Request timeout](#request-timeout)
    - [Named webhooks](#named-webhooks)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Writing a notification](#writing-a-notification)
    - [Routing](#routing)
    - [Queueing](#queueing)
    - [Sending without a notification](#sending-without-a-notification)
- [Building messages](#building-messages)
    - [Mentions](#mentions)
    - [Your own Adaptive Card](#your-own-adaptive-card)
- [Errors and retries](#errors-and-retries)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-microsoft-teams@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- A Teams webhook made with the Workflows app

## Installation

Add the crate to your application:

```shell
cargo add laravel-microsoft-teams
```

Then register the service provider in `src/app.rs`:

```rust,ignore
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_microsoft_teams::TeamsServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(TeamsServiceProvider);
        })
}
```

The provider reads the package's settings from the environment and checks them when your application boots, so a malformed webhook URL stops a deploy instead of failing on the first message.

## Configuration

### Creating a Teams webhook

In Teams, open the **Workflows** app and create a workflow from the template that posts to a channel or chat when a webhook request is received. Teams gives you a URL when you save it. Microsoft's guide to [incoming webhooks with Workflows](https://learn.microsoft.com/microsoftteams/platform/webhooks-and-connectors/how-to/add-incoming-webhook) walks through each step.

Treat the URL as a secret: anyone who has it can post to the channel. This package keeps webhook URLs out of its errors and its `Debug` output.

### Webhook URL

Put the URL in your `.env` file:

```ini
# Where messages go when a route doesn't say otherwise
TEAMS_WEBHOOK_URL=https://...
```

| Variable | Default | What it sets |
| --- | --- | --- |
| `TEAMS_WEBHOOK_URL` | None | The default webhook, which `Webhook::Default` posts to |
| `TEAMS_TIMEOUT` | `10` | Seconds to wait for Teams to answer one message |

The default webhook is optional. Your application boots without it, and a message routed to the default webhook then fails with an error that names the missing variable. A value that isn't an `http` or `https` URL stops the application from booting.

### Request timeout

Each message waits up to 10 seconds for Teams to answer. Change that with `TEAMS_TIMEOUT`, in seconds:

```ini
TEAMS_TIMEOUT=5
```

Setting it to `0` removes the limit.

### Named webhooks

Applications that post to several channels can give each webhook a name. Choose a variable for each one:

```ini
TEAMS_SALES_WEBHOOK_URL=https://...
TEAMS_OPS_WEBHOOK_URL=https://...
```

Then add them in `with_config`. The package reads only `TEAMS_WEBHOOK_URL` and `TEAMS_TIMEOUT` itself, so these names are yours to pick:

```rust,ignore
use laravel_microsoft_teams::TeamsConfig;

Application::configure()
    .with_config(|config, env| {
        let teams = config.section_mut::<TeamsConfig>();

        if let Some(url) = env.get::<String>("TEAMS_SALES_WEBHOOK_URL") {
            teams.webhook("sales", url);
        }

        if let Some(url) = env.get::<String>("TEAMS_OPS_WEBHOOK_URL") {
            teams.webhook("ops", url);
        }
    })
```

Route to one with `Webhook::named("sales")`.

### Changing the configuration in code

`TeamsConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set any of it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,ignore
use std::time::Duration;

use laravel_microsoft_teams::TeamsConfig;

Application::configure()
    .with_config(|config, _| {
        config.section_mut::<TeamsConfig>().timeout = Duration::from_secs(5).into();
    })
```

In a test, set the same variables with `with_env("TEAMS_WEBHOOK_URL", "https://...")` on the application builder.

## Usage

### Writing a notification

In a `#[notification]` impl, mark a method with `#[via(Teams)]` and return the message:

```rust,ignore
use laravel::notification;
use laravel_microsoft_teams::{Teams, TeamsMessage, Tone};

pub struct InvoicePaid {
    pub invoice: Invoice,
}

#[notification]
impl InvoicePaid {
    #[via(Teams)]
    fn teams(&self, _team: &Team) -> TeamsMessage {
        TeamsMessage::new()
            .tone(Tone::Success)
            .title("Invoice paid")
            .text(format!("Invoice **#{}** was paid in full.", self.invoice.id))
            .fact("Total", self.invoice.total.to_string())
            .button("View invoice", format!("https://example.com/invoices/{}", self.invoice.id))
    }
}
```

A method may also return a `String` or a `&str` when one line of text is enough:

```rust,ignore
#[via(Teams)]
fn teams(&self, _team: &Team) -> String {
    format!("Invoice #{} is paid.", self.invoice.id)
}
```

Write `use laravel::notification;` on a line of its own. Importing it as `use laravel::notification::{self, ..}` brings in the module but not the `#[notification]` attribute.

### Routing

The notifiable says where its messages go by implementing `Receives<Teams>`. Return a `Webhook`:

```rust,ignore
use laravel::notification::Receives;
use laravel_microsoft_teams::{Teams, Webhook};

impl Receives<Teams> for Team {
    fn route(&self) -> Option<Webhook> {
        Some(Webhook::Default)
    }
}
```

| Route | Posts to |
| --- | --- |
| `Webhook::Default` | The webhook in `TEAMS_WEBHOOK_URL` |
| `Webhook::named("sales")` | The named webhook `sales` from your configuration |
| `Webhook::url(url)` | Any webhook URL, such as one stored in a column |

When each of your customers connects a Teams channel of their own, store the URL with the notifiable and route to it. Returning `None` skips Teams for that notifiable without an error:

```rust,ignore
impl Receives<Teams> for Team {
    fn route(&self) -> Option<Webhook> {
        self.teams_webhook_url.clone().map(Webhook::url)
    }
}
```

Then send the notification as you would any other:

```rust,ignore
notification::to(&team).send(InvoicePaid { invoice }).await?;
```

### Queueing

Posting to Teams is a network call, so most handlers should queue it. Routes and messages are serializable, which lets a worker deliver them later and retry when Teams is unavailable:

```rust,ignore
notification::to(&team).queue(InvoicePaid { invoice }).await?;
```

### Sending without a notification

For an alert that has no notifiable, such as a message from a scheduled command, call `send` with a route and a message:

```rust,ignore
use laravel_microsoft_teams::{TeamsMessage, Webhook, send};

send(Webhook::Default, "The nightly import finished.").await?;

send("ops", TeamsMessage::new().title("Disk almost full").fact("Host", "db-1")).await?;
```

A string route is a webhook URL when it starts with `http://` or `https://`, and the name of a configured webhook otherwise.

## Building messages

Parts appear in the card in the order you add them. Titles, text, and fact values render the Markdown that Teams supports in Adaptive Cards: bold, italic, links, and lists.

| Method | Adds |
| --- | --- |
| `title(text)` | A large, bold heading |
| `text(text)` | A paragraph |
| `subtle(text)` | A quieter paragraph, such as a timestamp |
| `fact(name, value)` | A name and value pair. Facts added one after another form one list |
| `facts(pairs)` | Several facts at once |
| `image(url)` | An image |
| `image_with_alt(url, alt)` | An image with a description for screen readers |
| `button(title, url)` | A button that opens a URL |
| `mention(id, name)` | A [mention](#mentions) that notifies a person |
| `tone(tone)` | The title's color: `Tone::Info`, `Success`, `Warning`, or `Error` |
| `full_width()` | A card as wide as the channel |
| `fallback_text(text)` | Text for clients that can't render the card |
| `version(version)` | Another Adaptive Card schema version. The default is `1.4` |
| `element(json)` | Any Adaptive Card element, such as a `ColumnSet` or a `Table` |
| `action(json)` | Any Adaptive Card action, such as an `Action.ShowCard` |

`element` and `action` take `serde_json` values, so anything the builder doesn't cover is still within reach:

```rust,ignore
use serde_json::json;

TeamsMessage::new()
    .title("Weekly numbers")
    .element(json!({
        "type": "ColumnSet",
        "columns": [
            { "type": "Column", "items": [{ "type": "TextBlock", "text": "Signups" }] },
            { "type": "Column", "items": [{ "type": "TextBlock", "text": "1,204" }] },
        ],
    }))
```

### Mentions

To notify a person, add a mention with their Microsoft Entra object ID or user principal name, and place it in the text with `TeamsMessage::at`:

```rust,ignore
TeamsMessage::new()
    .text(format!("{} the deploy failed.", TeamsMessage::at("Taylor")))
    .mention("taylor@example.com", "Taylor")
```

A mention that no title or text refers to wouldn't be shown, so the message fails its check before anything is sent.

### Your own Adaptive Card

If you designed a card in the [Adaptive Cards Designer](https://adaptivecards.microsoft.com/designer), send it as it is:

```rust,ignore
use serde_json::json;

TeamsMessage::card(json!({
    "type": "AdaptiveCard",
    "version": "1.5",
    "body": [{ "type": "TextBlock", "text": "Hello from the designer" }],
}))
```

## Errors and retries

Each message is checked as the notification builds it, so a mistake fails in the code that sends the notification, and in your tests, instead of later on a queue worker. A message fails its check when it is empty, when a button or image URL isn't `http` or `https`, or when a mention isn't shown.

When Teams can't be reached or answers with an error status, the send returns an error that says what happened, such as `Teams couldn't be reached.` or `Teams refused the message with HTTP 400.` followed by the start of Teams' answer. A queued notification is retried by the worker in both cases.

Laravel's HTTP client names the URL it called in its errors. A webhook URL is a secret, so this package replaces those errors with its own, and the URL never appears in a failure, a log line written from one, or a failed boot check.

## Testing your application

`notification::fake()` records notifications instead of sending them. Read the built message with `message::<Teams>()`:

```rust,ignore
use laravel::notification;
use laravel::testing::prelude::*;
use laravel_microsoft_teams::Teams;

#[laravel::test]
async fn paying_an_invoice_tells_the_team(app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();

    // Pay the invoice...

    notifications.assert_sent_where::<InvoicePaid>(|sent| {
        sent.message::<Teams>()
            .is_some_and(|message| message.to_card()["body"][0]["text"] == "Invoice paid")
    });

    Ok(())
}
```

`to_card` returns the Adaptive Card as JSON, and `to_payload` returns the whole body posted to the webhook.

To check the request itself, fake the HTTP client. Workflows webhooks usually answer `202 Accepted`:

```rust,ignore
use laravel::http::client;

let http = client::fake().with("*", 202);

// Send the notification...

http.assert_sent(|request| {
    request.data()["attachments"][0]["content"]["body"][0]["text"] == "Invoice paid"
});
```

## Coming from the PHP package

| PHP | Laravel Rust |
| --- | --- |
| `via()` returns `MicrosoftTeamsChannel::class` | `#[via(Teams)]` on the method |
| `toMicrosoftTeams($notifiable)` | A `#[via(Teams)]` method that returns a `TeamsMessage` |
| `routeNotificationForMicrosoftTeams()` | `impl Receives<Teams>` with `route` |
| `->to($url)` | `Webhook::url(url)` from `route`, or the first argument of `send` |
| `services.microsoft_teams.webhook_url` | `TEAMS_WEBHOOK_URL` |
| `services.microsoft_teams.sales_url` | `config.section_mut::<TeamsConfig>().webhook("sales", url)` |
| `->title()` | `title()` |
| `->content()` | `text()` |
| `->summary()` | `fallback_text()` |
| `->type('success')` | `tone(Tone::Success)` |
| `->button($text, $url)` | `button(title, url)` |
| `->fact($name, $value)` | `fact(name, value)` |
| `->image()`, `->heroImage()` | `image(url)` or `image_with_alt(url, alt)` |
| `->action()`, `->options()` | `action(json)` and `element(json)` |
| `->activity()`, `->addStartGroupToSection()` | No equivalent. Adaptive Cards have no sections. Lay the card out with `element(json)` |

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run inside a booted Laravel Rust application with the HTTP client faked, so they need no network and no Teams account:

```shell
cargo test -p laravel-microsoft-teams
cargo clippy -p laravel-microsoft-teams --all-targets -- -D warnings
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
