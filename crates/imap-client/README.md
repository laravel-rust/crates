# IMAP for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-imap-client.svg)](https://crates.io/crates/laravel-imap-client)
[![Documentation](https://docs.rs/laravel-imap-client/badge.svg)](https://docs.rs/laravel-imap-client)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Read and manage the mailboxes of a [Laravel Rust](https://laravel.com/rust) application over IMAP: list folders, search for messages, read their headers, bodies and attachments, set flags, move and delete messages, and wait for new mail with `IDLE`:

```rust,no_run
# async fn example() -> Result<(), laravel_imap_client::Error> {
let inbox = laravel_imap_client::client()?.folder("INBOX").await?;

for message in inbox.query().where_unseen().where_from("orders@example.com").get().await? {
    println!("{}: {} attachments", message.subject(), message.attachments().len());

    message.move_to("INBOX/Processed").await?;
}
# Ok(())
# }
```

It is the Laravel Rust counterpart of [webklex/laravel-imap](https://github.com/Webklex/laravel-imap) for PHP, and of [webklex/php-imap](https://github.com/Webklex/php-imap) under it. It reads the same `IMAP_*` variables, its methods and search criteria keep the PHP package's names in snake case, and its events are named after the PHP event classes. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what is different. The crate is called `laravel-imap-client` because `laravel-imap` was taken on crates.io.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [One account](#one-account)
    - [Several accounts](#several-accounts)
    - [Encryption and certificates](#encryption-and-certificates)
    - [OAuth](#oauth)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Accounts](#accounts)
    - [Folders](#folders)
    - [Searching for messages](#searching-for-messages)
    - [Fetching messages](#fetching-messages)
    - [Reading a message](#reading-a-message)
    - [Attachments](#attachments)
    - [Flags](#flags)
    - [Copying, moving and deleting](#copying-moving-and-deleting)
    - [Threads](#threads)
    - [Adding messages to a folder](#adding-messages-to-a-folder)
    - [Waiting for new messages](#waiting-for-new-messages)
    - [Events](#events)
    - [Quotas and the server's ID](#quotas-and-the-servers-id)
    - [Errors](#errors)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-imap-client@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- An IMAP server (IMAP4rev1), such as Dovecot, Gmail, Microsoft 365 or Fastmail. Waiting for new messages needs a server with `IDLE`, which they all have.

## Installation

Add the crate to your application, with `tracing`, which two of the examples below use:

```shell
cargo add laravel-imap-client tracing
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_imap_client::ImapServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ImapServiceProvider);
        })
}
```

The provider reads the `IMAP_*` variables, and then:

- makes the application's accounts, which connect and sign in the first time they are used, and binds them in the container as [`Imap`], so a handler can ask for `Inject<Imap>`
- adds the [`imap:idle` command](#the-imapidle-command), which waits for new messages and dispatches an event for each

## Configuration

### One account

Add your mailbox to your `.env` file:

```ini
IMAP_HOST=imap.example.com
IMAP_PORT=993
IMAP_ENCRYPTION=ssl
IMAP_VALIDATE_CERT=true
IMAP_USERNAME=support@example.com
IMAP_PASSWORD=secret
```

These are the variables of the PHP package, and its defaults are the same: port `993` with TLS, and the certificate checked. The account is called `default` unless `IMAP_DEFAULT_ACCOUNT` names it otherwise.

### Several accounts

Name the other accounts in `IMAP_ACCOUNTS`, and give each its own variables, as in `IMAP_BILLING_USERNAME` for the account `billing`. What an account doesn't set, it takes from the default account, as in the PHP package:

```ini
IMAP_HOST=imap.example.com
IMAP_USERNAME=support@example.com
IMAP_PASSWORD=secret

IMAP_ACCOUNTS=billing,archive
IMAP_BILLING_USERNAME=billing@example.com
IMAP_BILLING_PASSWORD=another-secret
IMAP_ARCHIVE_HOST=archive.example.com
IMAP_ARCHIVE_ENCRYPTION=starttls
```

Here `billing` signs in to `imap.example.com` as `billing@example.com`, and `archive` signs in to `archive.example.com` as `support@example.com`, with STARTTLS on port `143`. A dash in an account's name is an underscore in its variables: `IMAP_SALES_TEAM_HOST` for `sales-team`.

### Encryption and certificates

`IMAP_ENCRYPTION` takes the PHP package's values:

| Value | Connection | Port unless `IMAP_PORT` says |
| --- | --- | --- |
| `ssl` or `tls` | TLS from the first byte | `993` |
| `starttls` | Plain, switching to TLS with `STARTTLS` before signing in | `143` |
| `none`, `notls` or `false` | Plain, with the password in the clear | `143` |

An empty `IMAP_ENCRYPTION=` counts as unset, which means `ssl`: write `none` to turn encryption off.

The server's certificate is checked against the operating system's certificate authorities. A server whose certificate your own authority signed needs that authority's certificate, in a PEM file:

```ini
IMAP_CA_FILE=/etc/ssl/certs/corp-ca.pem
```

`IMAP_VALIDATE_CERT=false` accepts any certificate, such as a self-signed one on your own machine. Don't use it with a server on the internet: without the check, anyone who can intercept the connection can read the mail and the password.

### OAuth

Gmail and Microsoft 365 want an OAuth access token instead of a password (`XOAUTH2`). As in the PHP package, the token goes in the password:

```ini
IMAP_HOST=outlook.office365.com
IMAP_USERNAME=support@example.com
IMAP_PASSWORD=eyJ0eXAiOiJKV1Qi...
IMAP_AUTHENTICATION=oauth
```

Getting the token, and a new one when it expires, is up to your application. For a token that changes, make the client at runtime with [`AccountConfig::oauth`](#accounts).

### All variables

For a named account, put its name after `IMAP_`, as in `IMAP_BILLING_HOST`. The options below the line apply to every account.

| Variable | Default | What it sets |
| --- | --- | --- |
| `IMAP_DEFAULT_ACCOUNT` | `default` | The name of the default account |
| `IMAP_ACCOUNTS` | *none* | The names of the other accounts, separated by commas |
| `IMAP_HOST` | `localhost` | The server |
| `IMAP_PORT` | `993`, or `143` with `starttls` or `none` | The port |
| `IMAP_ENCRYPTION` | `ssl` | `ssl`, `tls`, `starttls` or `none`. See [above](#encryption-and-certificates) |
| `IMAP_VALIDATE_CERT` | `true` | Whether the server's certificate is checked |
| `IMAP_CA_FILE` | The system's | A PEM file with the certificate authorities to trust |
| `IMAP_USERNAME` | *none* | The user to sign in as |
| `IMAP_PASSWORD` | *none* | The password, or the access token with `oauth` |
| `IMAP_AUTHENTICATION` | `login` | `oauth` to sign in with `XOAUTH2` instead of `LOGIN` |
| `IMAP_TIMEOUT` | `30` | How many seconds connecting, and each command, may take |
| `IMAP_MAX_CONNECTIONS` | `4` | How many connections to the account may be open at once |
| | | |
| `IMAP_FETCH` | `peek` | `peek` leaves fetched messages unread, `read` marks them as read |
| `IMAP_SEQUENCE` | `uid` | Whether messages are numbered by `uid` or by sequence number, `msgn` |
| `IMAP_FETCH_BODY` | `true` | Whether queries fetch bodies, or only headers |
| `IMAP_FETCH_FLAGS` | `true` | Whether queries fetch flags |
| `IMAP_FETCH_ORDER` | `asc` | `asc` for the folder's order, usually oldest first, or `desc` |
| `IMAP_SOFT_FAIL` | `false` | Whether a message that can't be read is left out instead of failing the query |
| `IMAP_MESSAGE_KEY` | `list` | What results are keyed by: `list`, `uid`, `number` or `id` |
| `IMAP_DELIMITER` | `/` | The folder delimiter, when the server doesn't say |
| `IMAP_DISPOSITIONS` | `attachment,inline` | The dispositions that make a text part an attachment |
| `IMAP_FLAGS` | *every flag* | The only flags messages report, such as `seen,flagged` |
| `IMAP_SENT_FOLDER` | `INBOX/Sent` | Where [threads](#threads) look for your replies |
| `IMAP_TRASH_FOLDER` | `INBOX/Trash` | Where `move_to_trash` moves messages |
| `IMAP_IDLE_TIMEOUT` | `300` | How many seconds `IDLE` waits before it starts again |
| `IMAP_DETECT_SPOOFING` | `true` | Whether messages whose sender headers disagree are [marked](#reading-a-message) |
| `IMAP_DETECT_SPOOFING_EXCEPTION` | `false` | Whether such a message fails the query instead |
| `IMAP_SANITIZE_FILENAMES` | `true` | Whether attachment names lose `/`, `\`, `:` and runs of dots |

A value that isn't one of those listed, such as `IMAP_ENCRYPTION=sometimes`, stops the application from starting, with a message that names the variable.

### Changing the configuration in code

[`ImapConfig`] is an ordinary [configuration section](https://laravel.com/rust/docs/configuration). Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use std::time::Duration;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_imap_client::{AccountConfig, Encryption, FetchOrder, ImapConfig, ImapServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ImapServiceProvider);
        })
        .with_config(|config, env| {
            let imap = config.section_mut::<ImapConfig>();

            imap.accounts.insert(
                "archive".to_owned(),
                AccountConfig::new(
                    "archive.example.com",
                    "archive@example.com",
                    env.get::<String>("ARCHIVE_PASSWORD").unwrap_or_default(),
                )
                .encryption(Encryption::StartTls)
                .timeout(Duration::from_secs(10)),
            );

            imap.options.fetch_order = FetchOrder::Desc;
            imap.options.trash_folder = "Trash".to_owned();
        })
}
```

## Usage

### Accounts

`laravel_imap_client::client()` gives the default account, and `account(name)` another one, as the PHP package's `Client::account()` does. A client connects the first time it is used, and keeps its connections open for the next operation, so it is cheap to ask for one wherever you need it:

```rust,no_run
# async fn example() -> Result<(), laravel_imap_client::Error> {
let support = laravel_imap_client::client()?;
let billing = laravel_imap_client::account("billing")?;
# Ok(())
# }
```

A handler can ask for all of them with `Inject<Imap>`:

```rust,no_run
use laravel::container::Inject;
use laravel_imap_client::Imap;

pub async fn unread_count(imap: Inject<Imap>) -> laravel::Result<String> {
    let inbox = imap.account("billing")?.folder("INBOX").await?;

    Ok(inbox.query().where_unseen().count().await?.to_string())
}
```

For a mailbox you only know at runtime, such as one a user connected, make a client from its details, as the PHP package's `Client::make()` does. It takes the options of your application:

```rust,no_run
use laravel_imap_client::{AccountConfig, Client, Encryption};

# async fn example(password: String, token: String) -> Result<(), laravel_imap_client::Error> {
let client = Client::make(
    AccountConfig::new("imap.example.com", "jane@example.com", password).encryption(Encryption::StartTls),
);
let gmail = Client::make(AccountConfig::oauth("imap.gmail.com", "jane@gmail.com", token));

client.connect().await?;
# Ok(())
# }
```

`connect` signs in right away, to find out whether the account works; without it, the first operation signs in. `disconnect` signs out of the open connections, and `reconnect` does both. A client keeps at most `IMAP_MAX_CONNECTIONS` connections, so that concurrent requests don't wait for each other: servers limit how many a user may open, often to 10 or 15. A connection unused for more than a second is checked with `NOOP` before it is used again, and one that broke is replaced.

### Folders

`folders()` lists the folders, as a tree of top-level folders with their subfolders. `flat()` lists every level in one list, `under(path)` only what is under a folder, and `with_status()` loads each folder's message counts:

```rust,no_run
# async fn example(client: laravel_imap_client::Client) -> Result<(), laravel_imap_client::Error> {
for folder in client.folders().await? {
    println!("{} ({} subfolders)", folder.full_name(), folder.children().len());
}

let every_folder = client.folders().flat().with_status().await?;
let projects = client.folders().under("INBOX/Projects").await?;
# Ok(())
# }
```

`folder` finds one by its path, else by its name at any level, so `folder("Archive")` finds `INBOX/Archive`. `folder_by_path` and `folder_by_name` look only one way:

```rust,no_run
# async fn example(client: laravel_imap_client::Client) -> Result<(), laravel_imap_client::Error> {
let inbox = client.folder("INBOX").await?;
let drafts = client.folder_by_path("INBOX/Entwürfe").await?;

assert_eq!(drafts.name(), "Entwürfe");
assert_eq!(drafts.full_name(), "INBOX/Entwürfe");
assert_eq!(drafts.path(), "INBOX/Entw&APw-rfe");
assert_eq!(drafts.delimiter(), "/");
# Ok(())
# }
```

Names are given and returned in UTF-8. The server knows them in modified UTF-7, which `path()` gives. The delimiter is the server's: `/` for most, `.` for some. A folder also tells its attributes from `LIST`: `has_children()`, `no_select()` for a folder that only holds others, `special_use()` for `\Sent`, `\Trash`, `\Junk`, `\Drafts` or `\Archive` when the server says.

Create, rename, subscribe and delete:

```rust,no_run
# async fn example(client: laravel_imap_client::Client) -> Result<(), laravel_imap_client::Error> {
client.create_folder("INBOX/Projects").await?;
let folder = client.create_folder("INBOX/Projects/2026").await?;

let renamed = folder.rename("INBOX/Projects/2025").await?;
renamed.subscribe().await?;
renamed.unsubscribe().await?;

renamed.delete().await?;
client.delete_folder("INBOX/Projects").await?;
# Ok(())
# }
```

Create a folder's parent first when you want to keep it. Creating `INBOX/Projects/2026` alone also makes `INBOX/Projects` on most servers, but some, such as Dovecot, make it only a name that holds others (`no_select()`), and drop it once it's empty.

`status()` gives a folder's counts without opening it, as `STATUS` does, and `examine()` opens it read-only, as `EXAMINE` does. Both return a [`FolderStatus`] with `messages`, `recent`, `unseen`, `uid_next` and `uid_validity`; `examine()` adds the flags the folder knows. `expunge()` removes the messages flagged as deleted.

### Searching for messages

`query()` starts a search of a folder's messages, as the PHP package's `query()`, `messages()` and `search()` do. Each `where_*` method narrows it, and all of them have to match:

```rust,no_run
# async fn example(inbox: laravel_imap_client::Folder) -> Result<(), laravel_imap_client::Error> {
let messages = inbox
    .query()
    .where_unseen()
    .where_from("billing@example.com")
    .where_subject("Invoice")
    .where_since("2026-12-01")
    .get()
    .await?;
# Ok(())
# }
```

These are the PHP package's criteria, named as IMAP names them:

| Method | Matches messages |
| --- | --- |
| `where_all()` | All of them. A query without criteria finds all of them too |
| `where_from(s)`, `where_to(s)`, `where_cc(s)`, `where_bcc(s)` | With `s` in that header |
| `where_subject(s)` | With `s` in the subject |
| `where_body(s)` | With `s` in the body |
| `where_text(s)` | With `s` in the headers or the body |
| `where_seen()`, `where_unseen()` | Read, or not |
| `where_answered()`, `where_unanswered()` | Answered, or not |
| `where_flagged()`, `where_unflagged()` | Flagged, or not |
| `where_deleted()`, `where_undeleted()` | Flagged as deleted, or not |
| `where_keyword(k)`, `where_unkeyword(k)` | With a keyword such as `$Important`, or without |
| `where_recent()`, `where_new()`, `where_old()` | That arrived since the folder was last opened, that also weren't read, or neither |
| `where_since(d)`, `where_before(d)`, `where_on(d)` | That arrived on or after, before, or on a date |
| `where_uid(uid)`, `where_uid_in([..])` | With these UIDs |
| `where_header(name, s)` | With `s` in another header; an empty `s` finds every message with the header |
| `where_message_id(id)`, `where_in_reply_to(id)` | With that `Message-ID`, or replying to it |
| `where_language(code)` | With that `Content-Language` |
| `where_no_x_spam()`, `where_is_x_spam()` | That a spam filter marked with `X-Spam-Flag: NO`, or `YES` |
| `where_raw(keys)` | Matching IMAP search keys as you write them, the PHP package's `CUSTOM`, such as `LARGER 100000` or Gmail's `X-GM-RAW "has:attachment"` |
| `where_criteria(name, value)` | By the IMAP name, as the PHP package's `where('SUBJECT', 'Hello')` |

Strings match anywhere in the field, in any letter case, and may hold any character: a string outside ASCII is sent as a literal, with `CHARSET UTF-8`. Dates are a `Date`, a `Timestamp`, a `ZonedDateTime` such as `laravel::now()`, or a string such as `2026-12-07` or `07-Dec-2026`. IMAP compares the day the server received a message, without the time of day.

`where_not`, `or_where` and `and_where` take a group of criteria:

```rust,no_run
# async fn example(inbox: laravel_imap_client::Folder) -> Result<(), laravel_imap_client::Error> {
// From Alice or from Bob, and not answered yet.
let waiting = inbox
    .query()
    .or_where(|query| query.where_from("alice@example.com").where_from("bob@example.com"))
    .where_not(|query| query.where_answered())
    .get()
    .await?;

// Flagged messages from Alice, or anything about the merger.
let important = inbox
    .query()
    .or_where(|query| {
        query
            .and_where(|query| query.where_flagged().where_from("alice@example.com"))
            .where_subject("merger")
    })
    .get()
    .await?;
# Ok(())
# }
```

`when(condition, ..)` and `unless(condition, ..)` add criteria when a condition holds, or doesn't. `to_imap()` shows the search as IMAP writes it, as the PHP package's `generate_query()` does.

A criterion that isn't valid, such as `where_since("someday")` or `where_criteria("SOMETIMES", None)`, fails the query with [`Error::InvalidCriteria`] when it runs.

### Fetching messages

`get()` returns the messages, in the folder's order unless `fetch_order_desc()` reverses it, and `limit(n, page)` returns one page of them. `count()` counts them, and `ids()` returns their UIDs, without fetching either:

```rust,no_run
# async fn example(inbox: laravel_imap_client::Folder) -> Result<(), laravel_imap_client::Error> {
let newest = inbox.query().fetch_order_desc().limit(10, 1).get().await?;
let unread = inbox.query().where_unseen().count().await?;
let uids = inbox.query().where_flagged().ids().await?;
# Ok(())
# }
```

`paginate(per_page)` returns Laravel's `Paginator`, for the page the request asks for with `?page=`, unless `page(n)` says:

```rust,no_run
use laravel::pagination::Paginator;
use laravel::prelude::*;
use laravel_imap_client::Message;

pub async fn inbox() -> laravel::Result<Json<Paginator<Message>>> {
    let inbox = laravel_imap_client::client()?.folder("INBOX").await?;

    Ok(Json(inbox.query().fetch_order_desc().paginate(25).await?))
}
```

`chunked(size, start, callback)` fetches a large folder a chunk at a time, and hands each chunk to the callback with its number, from `start`:

```rust,no_run
# async fn example(inbox: laravel_imap_client::Folder) -> laravel::Result<()> {
inbox
    .query()
    .where_before("2025-01-01")
    .chunked(100, 1, async |messages, chunk| -> laravel::Result<()> {
        tracing::info!(chunk, count = messages.len(), "archiving");
        for message in messages {
            message.move_to("Archive/2024").await?;
        }
        Ok(())
    })
    .await?;
# Ok(())
# }
```

A query fetches whole messages and leaves them unread, as `IMAP_FETCH=peek` says. `mark_as_read()` marks the ones it fetches as read, and `leave_unread()` doesn't, whatever the option says. `fetch_body(false)` fetches only the headers, for a long list; `parse_body()` then fetches one message's body. `fetch_flags(false)` leaves the flags out.

`get_message_by_uid(uid)` fetches one message by its UID, and `get_message_by_msgn(n)` by its sequence number; `get_message(id)` takes whichever `IMAP_SEQUENCE` says. `get_by_uid_greater(uid)` and its siblings, `get_by_uid_greater_or_equal`, `get_by_uid_lower` and `get_by_uid_lower_or_equal`, fetch the matching messages past a UID, such as the ones that arrived since you last looked. `filter(|uid| ..)` keeps the matches you choose.

The results are a [`MessageCollection`]: a list you can iterate, index and serialize, whose `total()` is how many messages matched, beyond the page. Each message also has a key, as `IMAP_MESSAGE_KEY` says: its position (`list`), its UID, its sequence number (`number`) or its `Message-ID` (`id`), for `get(key)` and `keyed()`.

A message that can't be read fails the query, unless `soft_fail(true)` or `IMAP_SOFT_FAIL=true` says to leave it out; then it is in the collection's `errors()`, with its UID.

### Reading a message

A [`Message`] has its headers decoded, its bodies decoded from quoted-printable or base64 and converted to UTF-8 from whatever charset they were written in, and its attachments:

```rust,no_run
# async fn example(message: laravel_imap_client::Message) {
let subject = message.subject(); // "Café au lait ☕", decoded from =?UTF-8?Q?...?=
let sender = &message.from()[0];
println!("{} <{}>", sender.personal, sender.mail);

let to = message.to();
let cc = message.cc();
let reply_to = message.reply_to();
let sent_at = message.date(); // Option<Timestamp>, from the Date header
let received_at = message.internal_date(); // when the server got it

let text = message.text_body();
let html = message.html_body();
let mailer = message.header("X-Mailer");
# }
```

| Method | Returns |
| --- | --- |
| `subject()` | The subject, decoded |
| `from()`, `to()`, `cc()`, `bcc()`, `reply_to()`, `sender()` | The [`Address`]es of that header, each with `personal`, `mailbox`, `host`, `mail` and `full` |
| `date()`, `internal_date()` | When it says it was written, and when the server received it |
| `message_id()`, `in_reply_to()`, `references()` | Its `Message-ID`, and the IDs it replies to, without angle brackets |
| `header(name)`, `header_values(name)`, `headers()` | Any header field, decoded: the first one, all with that name, or all of them |
| `priority()` | `X-Priority`, from 1 (highest) to 5 |
| `text_body()`, `html_body()`, `bodies()` | The bodies; `has_text_body()` and `has_html_body()` say whether there is one |
| `html_body_with_embedded_images()` | The HTML with the images it shows by `cid:` put in as `data:` URLs, to show it as it was written |
| `attachments()`, `has_attachments()` | The [attachments](#attachments) |
| `flags()`, `has_flag(flag)`, `is_seen()` | Its [flags](#flags) |
| `uid()`, `msgn()`, `size()`, `folder_path()` | Where it is, and its size in bytes |
| `raw()`, `raw_header()`, `raw_body()` | The message as the server sent it |
| `is_spoofed()` | Whether its sender headers disagree |

`is_spoofed()` is the PHP package's spoofing check: it is true when `From`, `Reply-To`, `Sender` and `Return-Path` don't all name the same address. It's a hint, not proof: mailing lists and newsletters do it too. With `IMAP_DETECT_SPOOFING_EXCEPTION=true`, such a message fails the query with [`Error::Spoofed`] instead.

A message serializes to JSON with its headers, flags, bodies and attachment details, so a handler can return `Json(message)` or `Json(messages)`.

`Message::parse` reads a message from its bytes, such as a `.eml` file, without a server, and `Message::from_file` reads one from a file, as the PHP package's `Message::fromString` and `fromFile` do:

```rust
use laravel_imap_client::Message;

let message = Message::parse(
    "From: =?UTF-8?Q?Ren=C3=A9e?= <renee@example.com>\r\nSubject: Hello\r\n\r\nBonjour !\r\n",
);

assert_eq!(message.from()[0].full, "Renée <renee@example.com>");
assert_eq!(message.text_body(), "Bonjour !");
```

`save(path)` writes the raw message to a file, and `store_on(disk, path)` to a disk of Laravel's [file storage](https://laravel.com/rust/docs/filesystem).

### Attachments

An [`Attachment`] has its content decoded, and its name decoded from whichever of the encodings mail programs use:

```rust,no_run
# async fn example(message: laravel_imap_client::Message) -> laravel::Result<()> {
for attachment in message.attachments() {
    println!(
        "{} ({}, {} bytes)",
        attachment.name(),         // "Rechnung März.pdf"
        attachment.content_type(), // "application/pdf"
        attachment.size(),
    );

    let bytes: &[u8] = attachment.content();

    let path = attachment.store(&laravel::storage::disk("local")?, "invoices").await?;
}
# Ok(())
# }
```

| Method | Returns |
| --- | --- |
| `name()`, `filename()` | The name from `Content-Type` and from `Content-Disposition`; each falls back to the other, then to `hash()` |
| `content_type()` | The MIME type the message declares |
| `mime_type()`, `extension()` | The MIME type and extension of the content itself, from its first bytes |
| `kind()` | `image`, `application`, `text`, `message`, ..., the PHP package's `type` |
| `disposition()`, `is_inline()` | `attachment` or `inline` |
| `id()`, `content_id()` | The `Content-ID` an HTML body refers to as `cid:`, else the hash |
| `description()`, `size()`, `part_number()`, `hash()` | The rest of its details |
| `content()`, `bytes()`, `content_base64()` | The decoded content |
| `image_src()` | A `data:` URL of the content, to show an image in a page |
| `as_message()` | The message itself, for an attached message |

`save(directory)` writes an attachment to a file in a directory, under its name, and `save_as(directory, name)` under another. `store(disk, directory)` and `store_as(disk, directory, name)` put it on a disk of Laravel's file storage, and return its path there. With `IMAP_SANITIZE_FILENAMES` on, as it is by default, names lose `/`, `\`, `:` and runs of dots, so that a name such as `../../etc/passwd` can't reach outside the directory.

Images shown in the HTML body are attachments with an inline disposition and a `Content-ID`. A text part is an attachment when it has a name, or a disposition from `IMAP_DISPOSITIONS`; otherwise it is a body, as in the PHP package.

### Flags

```rust,no_run
# async fn example(mut message: laravel_imap_client::Message) -> Result<(), laravel_imap_client::Error> {
message.set_flag("Seen").await?;
message.set_flags(["Flagged", "$Important"]).await?;
message.unset_flag("Flagged").await?;

assert!(message.has_flag("seen"));
assert!(message.flags().contains(&"$Important"));
# Ok(())
# }
```

System flags are named without their backslash, `Seen`, `Answered`, `Flagged`, `Deleted`, `Draft` and `Recent`, in any letter case, and anything else is a keyword such as `$Forwarded`. After a change the message has its flags as the server keeps them. `add_flag` and `remove_flag` are the same as `set_flag` and `unset_flag`, as in the PHP package.

### Copying, moving and deleting

```rust,no_run
# async fn example(mut message: laravel_imap_client::Message) -> Result<(), laravel_imap_client::Error> {
let copy = message.copy("INBOX/Archive").await?;
let moved = copy.move_to("INBOX/Processed").await?;

message.delete(false).await?; // flagged as deleted
message.restore().await?; // not any more
message.delete(true).await?; // flagged and expunged: gone

moved.move_to_trash().await?;
# Ok(())
# }
```

`copy` and `move_to` take a folder's path in UTF-8, and return the message where it now is. A server without `MOVE` gets a copy, the deleted flag and an expunge, as the PHP package does. `delete(true)` expunges the folder, which removes every message flagged as deleted there, as `delete()` does in the PHP package; `delete(false)` only flags the message. `move_to_trash` moves it to `IMAP_TRASH_FOLDER`. A message that is already in the folder you move it to stays where it is, and `move_to` returns it as it is: servers would give it a new UID, which an `idle` watching that folder would take for a new message.

### Threads

`thread()` returns the conversation a message belongs to: the message, those that reply to it, and those it replies to, found by `Message-ID`, `In-Reply-To` and `References` in its folder and in `IMAP_SENT_FOLDER`, oldest first:

```rust,no_run
# async fn example(message: laravel_imap_client::Message) -> Result<(), laravel_imap_client::Error> {
for reply in message.thread().await? {
    println!("{}: {}", reply.from()[0].full, reply.subject());
}
# Ok(())
# }
```

### Adding messages to a folder

`append` adds a message given as its raw bytes, such as one you sent and keep in `Sent`, and returns its UID when the server says, as most do:

```rust,no_run
# async fn example(client: laravel_imap_client::Client, raw: Vec<u8>) -> Result<(), laravel_imap_client::Error> {
let sent = client.folder("Sent").await?;
let uid = sent.append(raw).flags(["Seen"]).await?;
# Ok(())
# }
```

`date(timestamp)` sets the date the server keeps as when it arrived. `overview("1:*")` returns the headers, flags and size of a range of messages, as the PHP package's `overview` does.

### Waiting for new messages

`idle(callback)` waits for new messages in a folder, with IMAP's `IDLE`, and calls the callback with each one as it arrives. It also dispatches [`MessageNew`] for each:

```rust,no_run
use laravel_imap_client::Message;

# async fn example() -> laravel::Result<()> {
let inbox = laravel_imap_client::client()?.folder("INBOX").await?;

inbox
    .idle(async |message: Message| {
        tracing::info!(subject = %message.subject(), "new message");
        Ok(())
    })
    .await?;
# Ok(())
# }
```

It runs until the callback fails, or until `until(future)` completes, such as on a shutdown signal. It starts `IDLE` again every `IMAP_IDLE_TIMEOUT` seconds, or `timeout(duration)`, and connects again, with a growing pause, when the connection is lost: messages that arrived meanwhile are handed over when it is back. `max_messages(n)` stops it after `n` messages. It uses a connection of its own.

#### The `imap:idle` command

The command does the same for a folder of an account, and dispatches [`MessageNew`] for each new message, for your listeners:

```shell
laravel imap:idle
laravel imap:idle INBOX/Orders --account billing
```

| Argument or option | What it does |
| --- | --- |
| `folder` | The folder to watch, by path or name: `INBOX` unless given |
| `--account` | The account, instead of the default one |
| `--timeout` | How many seconds `IDLE` waits before it starts again, instead of `IMAP_IDLE_TIMEOUT` |
| `--max-messages` | Stop after this many new messages |

It prints a line for each message, `New message received: <subject>`, as the PHP command does, and stops cleanly on Ctrl+C or `SIGTERM`. It runs until it is stopped, so run it under a process monitor such as systemd or Supervisor, which starts it again when it stops, as you would `queue:work`.

React to new messages in a listener:

```rust,no_run
use laravel::Application;
use laravel::event::Event;
use laravel_imap_client::events::MessageNew;

Application::configure().with_events(|events, _| {
    events.listen(async |event: Event<MessageNew>| -> laravel::Result<()> {
        let message = &event.message;
        if message.subject().starts_with("Order") {
            message.move_to("INBOX/Orders").await?;
        }
        Ok(())
    });
});
```

### Events

The crate dispatches the PHP package's events, as Laravel events, from inside your application: a handler, a command, a job or a test with an application. A failing listener is reported, and doesn't fail the operation.

| PHP event | Event | Dispatched by | Fields |
| --- | --- | --- | --- |
| `MessageNewEvent` | `MessageNew` | `idle`, `imap:idle` | `message` |
| `MessageMovedEvent` | `MessageMoved` | `move_to`, `move_to_trash` | `old_message`, `new_message` |
| `MessageCopiedEvent` | `MessageCopied` | `copy` | `old_message`, `new_message` |
| `MessageDeletedEvent` | `MessageDeleted` | `delete` | `message` |
| `MessageRestoredEvent` | `MessageRestored` | `restore` | `message` |
| `FlagNewEvent` | `FlagNew` | `set_flag`, `set_flags` | `message`, `flag` |
| `FlagDeletedEvent` | `FlagDeleted` | `unset_flag`, `unset_flags` | `message`, `flag` |
| `FolderNewEvent` | `FolderNew` | `create_folder` | `folder` |
| `FolderMovedEvent` | `FolderMoved` | `rename` | `old_folder`, `new_folder` |
| `FolderDeletedEvent` | `FolderDeleted` | `delete`, `delete_folder` | `folder` |

They are in [`laravel_imap_client::events`].

### Quotas and the server's ID

```rust,no_run
# async fn example(client: laravel_imap_client::Client) -> Result<(), laravel_imap_client::Error> {
for quota in client.quota_root("INBOX").await? {
    for resource in &quota.resources {
        println!("{}: {} of {}", resource.name, resource.usage, resource.limit);
    }
}

let server = client.id([("name", "my-app"), ("version", "1.0")]).await?;
let capabilities = client.capabilities().await?;
# Ok(())
# }
```

`quota_root` and `id` need the server's `QUOTA` and `ID`; without them they fail with [`Error::NotSupported`].

### Errors

Everything returns an [`Error`], which a handler can return with `?`. A missing folder or message answers `404`, and everything else `500`:

| Error | When |
| --- | --- |
| `ConnectionFailed` | The server can't be reached, or its certificate isn't trusted |
| `AuthFailed` | The server refused the username, password or token |
| `Server` | The server answered a command with `NO` or `BAD` |
| `ConnectionLost`, `Timeout` | The connection broke, or a command took longer than `IMAP_TIMEOUT` |
| `FolderNotFound`, `MessageNotFound` | There's no such folder or message (`404`) |
| `NotSupported` | The server lacks `IDLE`, `ID` or `QUOTA` |
| `InvalidCriteria` | A search criterion isn't valid |
| `Spoofed` | A message's senders disagree, with `IMAP_DETECT_SPOOFING_EXCEPTION=true` |
| `UnknownAccount`, `NotRegistered` | No account has that name, or the provider isn't registered |

`is_connection_error()` tells the ones worth trying again from the server's answers. Errors never hold a password or a token.

## Testing your application

Your tests shouldn't need a mail server. `laravel_imap_client::fake()` swaps every account, and every client made with `Client::make`, for mailboxes kept in memory, until it is dropped. Folders, queries, flags, moves, threads and `IDLE` all work against them as against a server, and [`Mail`] builds the messages to put in:

```rust,ignore
use laravel::testing::prelude::*;
use laravel_imap_client::Mail;

#[laravel::test]
async fn unread_messages_are_listed_and_resolved(app: Application) {
    let mail = laravel_imap_client::fake();
    mail.create_folder("Resolved");
    let uid = mail.append(
        "INBOX",
        Mail::new()
            .from("Jane Doe <jane@example.com>")
            .subject("Where is my order?")
            .text("It hasn't arrived yet."),
    );
    mail.append_with_flags("INBOX", Mail::new().subject("Thank you!"), &["Seen"]);

    app.get("/api/support/unread")
        .await
        .assert_ok()
        .assert_json_count(1)
        .assert_json_path("0.subject", "Where is my order?")
        .assert_json_path("0.from.0.mail", "jane@example.com");

    app.post(format!("/api/support/{uid}/resolve")).await.assert_ok();

    mail.assert_message_count("INBOX", 1)
        .assert_has_message("Resolved", |message| message.subject() == "Where is my order?")
        .assert_flagged("Resolved", 1, "Seen");
}
```

The test calls these handlers, registered in the `api` group at `/support/unread` and `/support/{uid}/resolve`:

```rust,no_run
use laravel::prelude::*;
use laravel_imap_client::{Message, MessageCollection};

pub async fn unread() -> laravel::Result<Json<MessageCollection>> {
    let inbox = laravel_imap_client::client()?.folder("INBOX").await?;

    Ok(Json(inbox.query().where_unseen().fetch_order_desc().get().await?))
}

pub async fn resolve(Params(uid): Params<u32>) -> laravel::Result<Json<Message>> {
    let inbox = laravel_imap_client::client()?.folder("INBOX").await?;
    let mut message = inbox.query().get_message_by_uid(uid).await?;
    message.set_flag("Seen").await?;

    Ok(Json(message.move_to("Resolved").await?))
}
```

Every user of the fake starts with an empty `INBOX`, and any password is accepted. The fake dereferences to the default account's [`FakeMailbox`]; `account(name)` gives another account's, and `user(username)` the mailbox of a client made with `Client::make`.

| Method | What it does |
| --- | --- |
| `append(folder, message)` | Put a message, as raw bytes or a [`Mail`], in a folder, created when missing, and return its UID. It counts as new, and a watching `idle` sees it |
| `append_with_flags(folder, message, flags)` | The same, with flags such as `Seen` |
| `create_folder(path)` | Create a folder |
| `wait_for_idle()` | Wait until a client of the user watches a folder with `IDLE`, so that what you append next arrives while it watches |
| `refuse_login()`, `accept_login()` | Refuse the user's sign-ins as a wrong password is, or accept them again |
| `folders()`, `subscribed()`, `messages(folder)` | What the mailbox holds |
| `assert_folder_exists(path)`, `assert_folder_missing(path)` | Whether a folder exists |
| `assert_message_count(folder, n)` | That a folder holds `n` messages |
| `assert_has_message(folder, \|message\| ..)`, `assert_has_no_message(..)` | Whether a message passes your check |
| `assert_flagged(folder, uid, flag)`, `assert_not_flagged(..)` | Whether a message has a flag |

`Mail` has `from`, `to`, `cc`, `reply_to`, `subject`, `date`, `message_id`, `in_reply_to`, `header`, `text`, `html`, `attach(name, type, bytes)` and `inline(name, type, bytes, content_id)`. Searches in the fake look for strings in the decoded headers and bodies, and dates are compared in UTC. `where_raw` works with the search keys the other methods write; another, such as Gmail's `X-GM-RAW`, fails the query.

## Coming from the PHP package

| webklex/laravel-imap and php-imap | laravel-imap-client |
| --- | --- |
| `Webklex\IMAP\Providers\LaravelServiceProvider` | `ImapServiceProvider` |
| `config/imap.php` | [`ImapConfig`], read from the `IMAP_*` variables |
| `'accounts' => ['billing' => [...]]` | `IMAP_ACCOUNTS=billing` and `IMAP_BILLING_*`, or `with_config` |
| `Client::account('billing')`, `Client::account()` | `laravel_imap_client::account("billing")`, `laravel_imap_client::client()` |
| `Client::make([...])` | `Client::make(AccountConfig::new(..))` |
| `'authentication' => 'oauth'` | `IMAP_AUTHENTICATION=oauth`, or `AccountConfig::oauth(..)` |
| `$client->connect()`, `disconnect()`, `isConnected()` | `connect()`, `disconnect()`, `is_connected()` |
| `$client->getFolders()`, `getFolders(false)`, `getFoldersWithStatus()` | `folders()`, `folders().flat()`, `folders().with_status()` |
| `$client->getFolder('INBOX')`, `getFolderByPath(..)`, `getFolderByName(..)` | `folder("INBOX")`, `folder_by_path(..)`, `folder_by_name(..)` |
| `$client->createFolder(..)`, `deleteFolder(..)`, `checkFolder(..)` | `create_folder(..)`, `delete_folder(..)`, `examine(..)` |
| `$client->Id(..)`, `getQuotaRoot(..)` | `id(..)`, `quota_root(..)` |
| `$folder->path`, `name`, `full_name`, `delimiter`, `children` | `path()`, `name()`, `full_name()`, `delimiter()`, `children()` |
| `$folder->move(..)`, `rename(..)`, `delete()`, `subscribe()`, `unsubscribe()` | `move_to(..)`, `rename(..)`, `delete()`, `subscribe()`, `unsubscribe()` |
| `$folder->status()`, `examine()`, `select()`, `overview(..)` | `status()`, `examine()`, `select()`, `overview(..)` |
| `$folder->appendMessage($raw, $flags, $date)` | `append(raw).flags(..).date(..)` |
| `$folder->idle(function ($message) { .. }, 300)` | `idle(callback).timeout(..)` |
| `$folder->query()`, `messages()`, `search()` | `query()`, `messages()`, `search()` |
| `->whereUnseen()`, `->whereFrom(..)`, ... | `where_unseen()`, `where_from(..)`, ... |
| `->where('SUBJECT', 'x')`, `->where('CUSTOM ...')` | `where_criteria("SUBJECT", Some("x"))`, `where_raw("...")` |
| `->whereNot()->whereSeen()`, `->orWhere(fn)`, `->andWhere(fn)` | `where_not(\|q\| q.where_seen())`, `or_where(..)`, `and_where(..)` |
| `->limit(10, 2)`, `->paginate(15)`, `->chunked(fn, 10, 1)` | `limit(10, 2)`, `paginate(15)`, `chunked(10, 1, callback)` |
| `->leaveUnread()`, `->markAsRead()`, `->setFetchBody(false)` | `leave_unread()`, `mark_as_read()`, `fetch_body(false)` |
| `->fetchOrderDesc()`, `->softFail()`, `->setSequence(IMAP::ST_MSGN)` | `fetch_order_desc()`, `soft_fail(true)`, `sequence(Sequence::Msgn)` |
| `->get()`, `->count()`, `->search()` | `get()`, `count()`, `ids()` |
| `->getMessageByUid(..)`, `getMessageByMsgn(..)`, `getByUidGreater(..)` | `get_message_by_uid(..)`, `get_message_by_msgn(..)`, `get_by_uid_greater(..)` |
| `$message->getSubject()`, `getFrom()`, `getDate()`, `getMessageId()` | `subject()`, `from()`, `date()`, `message_id()` |
| `$message->get('x_mailer')`, `getHeader()->get(..)` | `header("X-Mailer")` |
| `$message->getTextBody()`, `getHTMLBody()`, `hasTextBody()` | `text_body()`, `html_body()`, `has_text_body()` |
| `$message->mask()->getHTMLBodyWithEmbeddedBase64Images()` | `html_body_with_embedded_images()` |
| `$message->getAttachments()`, `hasAttachments()` | `attachments()`, `has_attachments()` |
| `$message->setFlag('Seen')`, `unsetFlag(..)`, `getFlags()`, `hasFlag(..)` | `set_flag("Seen")`, `unset_flag(..)`, `flags()`, `has_flag(..)` |
| `$message->copy(..)`, `move(..)`, `delete()`, `restore()` | `copy(..)`, `move_to(..)`, `delete(true)`, `restore()` |
| `$message->delete(true, null, true)` | `move_to_trash()` |
| `$message->thread()`, `getRawBody()`, `save(..)`, `is(..)` | `thread()`, `raw_body()`, `save(..)`, `is(..)` |
| `Message::fromString(..)`, `fromFile(..)` | `Message::parse(..)`, `Message::from_file(..)` |
| `$attachment->save($path, $name)` | `save_as(path, name)`, or `store_as(disk, directory, name)` |
| `$attachment->getMimeType()`, `getExtension()`, `mask()->getImageSrc()` | `mime_type()`, `extension()`, `image_src()` |
| `php artisan imap:idle`, or a command extending `ImapIdleCommand` | `laravel imap:idle [folder] [--account ..]`, and a `MessageNew` listener |
| `Webklex\IMAP\Events\MessageNewEvent` and the others | `laravel_imap_client::events::MessageNew` and the others |

Some things work differently:

- Results are a list in the query's order, with the key of `IMAP_MESSAGE_KEY` beside each message; two messages with the same key are both kept.
- Search strings outside ASCII are sent as literals with `CHARSET UTF-8`, which servers need. `where_no_x_spam`, `where_is_x_spam` and `where_language` search the header with `HEADER`, where the PHP package sends keys servers don't know. `where_flagged` takes no value. `or_where` matches any of its criteria however many there are, and `and_where` groups them in parentheses: IMAP has no `AND`.
- `idle` uses one connection, connects again when it is lost, and hands over the messages that arrived meanwhile. The `imap:idle` command takes the folder and the account as arguments, instead of a subclass of the command.
- Keywords keep their name when they are set: `set_flag("$Important")` sets `$Important`, where the PHP package sends `\$Important`. Messages report every flag unless `IMAP_FLAGS` names some, where the PHP package reports the system flags only.
- Bodies lose the line breaks they end with; the PHP package trims spaces at both ends. An attachment's `size()` is the size of its decoded content, and its `filename()` falls back to the `Content-Type` name before the hash.
- The spoofing check counts each address once, so `From` and `Reply-To` naming the same address isn't spoofing.
- `move_to_trash` moves the message without flagging it as deleted, where `delete($expunge, null, true)` does both.
- Folder lookups try the path, then the name, whatever the delimiter. `rename` moves the folder by its path.
- An empty variable counts as unset: write `IMAP_ENCRYPTION=none`, not `IMAP_ENCRYPTION=`.

Not carried over: the `legacy-imap`, POP3 and NNTP protocols of PHP's `imap` extension (`IMAP_PROTOCOL` isn't read), the `proxy` and `ssl_options` settings (except the CA file, `IMAP_CA_FILE`), `extensions` for Gmail's extra fetch items, the decoders and masks, which are PHP classes to swap (their methods are on `Message` and `Attachment`), `date_format`, `fallback_date`, `boundary`, `rfc822`, `uid_cache`, `debug` and the `open` options, which configure how PHP parses or talks, and the `root`, `junk` and `draft` common folders, which the PHP package doesn't use. `$client->setTimeout()` is `IMAP_TIMEOUT`, and `getQuota()` is `quota_root()`.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run in booted Laravel Rust applications against the fake mailboxes:

```shell
cargo test -p laravel-imap-client
cargo clippy -p laravel-imap-client --all-targets -- -D warnings
```

`tests/dovecot.rs` runs the same kind of tests against a real Dovecot server when it is told where one is. `tests/dovecot/dovecot.conf` sets the server up, with the users of `tests/dovecot/passwd`, and `tests/fixtures` holds the messages the tests put in it: multipart alternatives, attachments with names outside ASCII, an inline image, quoted-printable and base64, ISO-8859-1, Windows-1252, GBK and ISO-2022-JP, encoded subjects, a thread, a forwarded message and a spoofed one:

```shell
LARAVEL_IMAP_DOVECOT=127.0.0.1:1143 \
LARAVEL_IMAP_DOVECOT_TLS=127.0.0.1:1993 \
LARAVEL_IMAP_DOVECOT_SELF_SIGNED=127.0.0.2:1993 \
LARAVEL_IMAP_DOVECOT_MINIMAL=127.0.0.2:1143 \
LARAVEL_IMAP_DOVECOT_CA=/path/to/certs/ca.pem \
LARAVEL_IMAP_DOVECOT_OTHER_CA=/path/to/certs/other-ca.pem \
LARAVEL_IMAP_DOVECOT_TOKEN=$(python3 tests/dovecot/token.py /path/to/oauth2-hmac.key oauth@example.test) \
LARAVEL_IMAP_DOVECOT_CONFIG=/path/to/dovecot.conf \
cargo test -p laravel-imap-client --test dovecot
```

They cover plain IMAP, STARTTLS and TLS with certificate checks, `XOAUTH2` with tokens the server validates, a server without `LITERAL+`, `MOVE`, `UIDPLUS`, `ID` and `QUOTA`, and `IDLE` across a connection the server drops. The crate was run against Dovecot 2.3. It has not been run against Gmail, Microsoft 365 or other servers: if one of them behaves differently, please open an issue.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

[`Address`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/struct.Address.html
[`Attachment`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/struct.Attachment.html
[`Error`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/enum.Error.html
[`Error::InvalidCriteria`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/enum.Error.html#variant.InvalidCriteria
[`Error::NotSupported`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/enum.Error.html#variant.NotSupported
[`Error::Spoofed`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/enum.Error.html#variant.Spoofed
[`FakeMailbox`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/struct.FakeMailbox.html
[`FolderStatus`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/struct.FolderStatus.html
[`Imap`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/struct.Imap.html
[`ImapConfig`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/struct.ImapConfig.html
[`Mail`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/struct.Mail.html
[`Message`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/struct.Message.html
[`MessageCollection`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/struct.MessageCollection.html
[`MessageNew`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/events/struct.MessageNew.html
[`laravel_imap_client::events`]: https://docs.rs/laravel-imap-client/latest/laravel_imap_client/events/index.html
