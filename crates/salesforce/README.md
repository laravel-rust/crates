# Salesforce for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-salesforce.svg)](https://crates.io/crates/laravel-salesforce)
[![Documentation](https://docs.rs/laravel-salesforce/badge.svg)](https://docs.rs/laravel-salesforce)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Call [Salesforce](https://www.salesforce.com)'s REST API from a [Laravel Rust](https://laravel.com/rust) application. Sign in with OAuth, the way that suits your application, and then run SOQL queries, SOSL searches, and create, read, update, upsert and delete records. The token is kept in the session or the cache and renewed when Salesforce says it expired:

```rust,no_run
use laravel::prelude::*;
use serde_json::Value;

pub async fn accounts() -> laravel::Result<Json<Vec<Value>>> {
    // Every page of results, however many there are.
    let accounts = laravel_salesforce::query("SELECT Id, Name FROM Account ORDER BY Name")
        .get()
        .await?;

    Ok(Json(accounts))
}
```

This is an unofficial client written by the community. It isn't affiliated with, or endorsed by, Salesforce or Laravel.

It is the Laravel Rust counterpart of [omniphx/forrest](https://github.com/omniphx/forrest) for PHP, and reads the same `SF_*` variables. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what is different.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [The connected app](#the-connected-app)
    - [Choosing how to sign in](#choosing-how-to-sign-in)
    - [Where tokens are kept](#where-tokens-are-kept)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Signing in through the browser](#signing-in-through-the-browser)
    - [Signing in without a browser](#signing-in-without-a-browser)
    - [Expired sessions, refreshing and revoking](#expired-sessions-refreshing-and-revoking)
    - [Queries](#queries)
    - [Searches](#searches)
    - [Records](#records)
    - [Many records at once](#many-records-at-once)
    - [Composite requests](#composite-requests)
    - [Batch requests](#batch-requests)
    - [Limits, versions, resources and identity](#limits-versions-resources-and-identity)
    - [Apex REST and any other request](#apex-rest-and-any-other-request)
    - [Errors](#errors)
    - [More than one org](#more-than-one-org)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-salesforce@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- A Salesforce org, and a connected app in it for the consumer key and secret

## Installation

Add the crate to your application, with serde and serde_json, which the examples below use:

```shell
cargo add laravel-salesforce
cargo add serde --features derive
cargo add serde_json
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_salesforce::SalesforceServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(SalesforceServiceProvider);
        })
}
```

The provider reads the `SF_*` variables, and then:

- binds the [`Salesforce`] client, which the functions of this crate use and a handler can ask for with `Inject<Salesforce>`
- adds a middleware to the `web` group, so that tokens can be kept in the session
- for the web server flow, adds two routes to the `web` group: `GET /salesforce/authenticate`, which sends people to Salesforce to sign in, and the callback route Salesforce sends them back to
- checks the configuration when the application starts

Without credentials nothing is sent, and the application still starts, so local work and tests need no setup.

## Configuration

### The connected app

The application signs in to Salesforce through a connected app:

1. Log in to your Salesforce org and open **Setup**.
2. Search for **App Manager** in the Quick Find box, and create a **New Connected App**.
3. Give it a name, an API name and a contact email.
4. Enable the OAuth settings, give it a callback URL, and choose its scopes. Choose `refresh_token` among them if people sign in through the browser, so that their sessions can be renewed.
5. Save it. Salesforce then shows its consumer key and its consumer secret.

Add them to your `.env` file, with the callback URL you gave the app:

```ini
SF_CONSUMER_KEY=3MVG9...
SF_CONSUMER_SECRET=...
SF_CALLBACK_URI=https://example.com/salesforce/callback

SF_LOGIN_URL=https://login.salesforce.com
# For a sandbox: SF_LOGIN_URL=https://test.salesforce.com

# Optional: the scopes to ask for. A value with spaces goes in quotes.
SF_SCOPE="api refresh_token"
```

### Choosing how to sign in

`SF_AUTH_METHOD` picks one of four OAuth 2.0 flows, by the names Forrest gives them:

| `SF_AUTH_METHOD` | Who signs in | What it needs |
| --- | --- | --- |
| `WebServer` (the default) | Each person, in their browser, with their own Salesforce account | `SF_CONSUMER_KEY`, `SF_CONSUMER_SECRET`, `SF_CALLBACK_URI` |
| `UserPassword` | The application, as one user | the consumer key and secret, `SF_USERNAME`, `SF_PASSWORD`, and `SF_SECURITY_TOKEN` unless the application's IP address is trusted |
| `OAuthJWT` | The application, as one user who approved the app, with a signed token instead of a password | `SF_CONSUMER_KEY`, `SF_USERNAME`, and `SF_PRIVATE_KEY` or `SF_PRIVATE_KEY_PATH` |
| `ClientCredentials` | The application, as the user the connected app runs as | the consumer key and secret, and your org's My Domain as `SF_LOGIN_URL` |

With the web server flow, people sign in [through the browser](#signing-in-through-the-browser). The other three [sign in by themselves](#signing-in-without-a-browser) the first time the API is called.

For the JWT bearer flow, make a key and a certificate, give the certificate to the connected app (check **Use digital signatures**), and let the user's profile or permission set use the app, as pre-authorized users:

```shell
openssl req -newkey rsa:2048 -nodes -keyout server.key -x509 -days 365 -out server.crt
```

```ini
SF_AUTH_METHOD=OAuthJWT
SF_CONSUMER_KEY=3MVG9...
SF_USERNAME=integration@example.com
SF_PRIVATE_KEY_PATH=storage/salesforce/server.key
SF_STORAGE=cache
```

A relative path is taken from your application's directory. `SF_PRIVATE_KEY` holds the key itself, with `\n` in place of line breaks if it has to fit on one line. The key must not have a passphrase. To sign in at your org's My Domain, as Lightning orgs need, set `SF_INSTANCE_URL` to it: the JWT bearer flow signs in there, as in Forrest.

The client credentials flow must be enabled in the connected app, and only works at your org's My Domain, such as `https://example.my.salesforce.com`.

The username-password flow sends a password, and an org's OAuth settings can block it. Salesforce recommends the JWT bearer or client credentials flow for an application that signs in by itself.

### Where tokens are kept

`SF_STORAGE` decides where the token is kept between requests:

| `SF_STORAGE` | Where | Use it when |
| --- | --- | --- |
| `session` (the default) | The session of the person who signed in | People sign in through the browser, each to their own account. Only routes in the `web` group have a session |
| `cache` | The cache store, for the whole application | The application signs in as one account for everyone, and calls Salesforce from any route, queued job or command |
| `memory` | The client itself, until the process ends | A client of its own, for [another org](#more-than-one-org) |

Session storage is the default, as in Forrest. If your application signs in with the username-password, JWT bearer or client credentials flow, as one account for everyone, set `SF_STORAGE=cache`. Then everyone shares one token, and the application signs in once for all of them. With session storage, every new visitor's session signs in again and keeps a token of its own.

The token is encrypted with your application's `APP_KEY` before it is stored. Keys start with `SF_STORAGE_PATH`, `salesforce_` unless you change it. The cache keeps a token for `SF_STORAGE_EXPIRE_IN` seconds, an hour unless you change it, and a flow that signs in by itself signs in again afterwards. Use a `database` or `redis` cache store when a server and queue workers should share one token, since the `memory` store belongs to each process. A `database` store needs one of Laravel Rust's database features, as in `cargo add laravel-rust --features database-sqlite`, and the cache table, which a migration that holds `laravel::cache::tables!();` creates, as the [cache guide](https://laravel.com/rust/docs/cache#the-database-store) shows.

The application calls the newest API version the org offers, which it finds when signing in, unless `SF_API_VERSION` names one, such as `62.0`. It calls the instance Salesforce names when signing in, unless `SF_INSTANCE_URL` names another.

### All variables

Every variable can also be written with the `SALESFORCE_` prefix, as in `SALESFORCE_CONSUMER_KEY`. When both are set, the `SF_` one is used.

| Variable | Default | What it sets |
| --- | --- | --- |
| `SF_AUTH_METHOD` | `WebServer` | How the application [signs in](#choosing-how-to-sign-in): `WebServer`, `UserPassword`, `OAuthJWT` or `ClientCredentials` |
| `SF_CONSUMER_KEY` | *none* | The connected app's consumer key |
| `SF_CONSUMER_SECRET` | *none* | The connected app's consumer secret |
| `SF_CALLBACK_URI` | `/salesforce/callback` | The callback URL registered in the connected app. A path is taken from `APP_URL` |
| `SF_LOGIN_URL` | `https://login.salesforce.com` | Where to sign in: `https://test.salesforce.com` for a sandbox, or your My Domain |
| `SF_USERNAME` | *none* | The user to sign in as, for the username-password and JWT bearer flows |
| `SF_PASSWORD` | *none* | The user's password, for the username-password flow |
| `SF_SECURITY_TOKEN` | *none* | The user's security token, added to the password |
| `SF_PRIVATE_KEY` | *none* | The JWT bearer flow's private key, as PEM text |
| `SF_PRIVATE_KEY_PATH` | *none* | A file that holds the private key |
| `SF_SCOPE` | The connected app's | The scopes the web server flow asks for, in quotes, such as `"api refresh_token"` |
| `SF_PROMPT` | *none* | The web server flow's `prompt`, such as `login`, or `"login consent"` in quotes |
| `SF_DISPLAY` | *none* | The web server flow's `display`: `page`, `popup` or `touch` |
| `SF_IMMEDIATE` | `false` | Whether the web server flow asks Salesforce to show no page |
| `SF_PKCE` | `true` | Whether the web server flow uses a PKCE code challenge |
| `SF_API_VERSION` | The newest | The API version to call, such as `62.0` |
| `SF_INSTANCE_URL` | The one Salesforce names | The instance to call, such as `https://example.my.salesforce.com` |
| `SF_STORAGE` | `session` | Where [tokens are kept](#where-tokens-are-kept): `session`, `cache` or `memory` |
| `SF_STORAGE_PATH` | `salesforce_` | What stored keys start with |
| `SF_CACHE_STORE` | The default store | The cache store that keeps tokens with `SF_STORAGE=cache`, and [refused sign-ins](#when-salesforce-refuses-to-sign-in) of the application's account |
| `SF_STORAGE_EXPIRE_IN` | `3600` | How many seconds the cache keeps a token |
| `SF_STORAGE_STORE_FOREVER` | `false` | Whether the cache keeps tokens for good |
| `SF_TIMEOUT` | `30` | How many seconds to wait for Salesforce to answer |
| `SF_LOGIN_RETRY_SECONDS` | `60` | How many seconds a [refused sign-in](#when-salesforce-refuses-to-sign-in) isn't tried again. `0` tries every time |
| `SF_ROUTES` | `true` | Whether the provider adds the web server flow's routes |
| `SF_AUTHENTICATE_PATH` | `/salesforce/authenticate` | The path of the route that sends people to Salesforce |
| `SF_REDIRECT_TO` | `/` | Where the callback route sends people after they sign in |

### Changing the configuration in code

`SalesforceConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_salesforce::{SalesforceConfig, SalesforceServiceProvider, TokenStorage};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(SalesforceServiceProvider);
        })
        .with_config(|config, _| {
            let salesforce = config.section_mut::<SalesforceConfig>();

            salesforce.api_version = Some("62.0".to_owned());
            salesforce.storage = TokenStorage::Cache;
            salesforce.redirect_to = "/dashboard".to_owned();
        })
}
```

## Usage

### Signing in through the browser

With the web server flow, a link to the provider's route is all a page needs. A `redirect` parameter says where to go once the person is back, and has to be a path in your application:

```html
<a href="/salesforce/authenticate?redirect=/reports">Connect to Salesforce</a>
```

The route sends the person to Salesforce, with a state and a PKCE code challenge it keeps in their session. Salesforce sends them back to the callback route, which checks the state, trades the code for a token, stores the token in their session, and sends them on to `redirect`, or to `SF_REDIRECT_TO`. A callback that doesn't belong to a sign-in the session started answers `403`, as does a sign-in the person cancelled. For an Inertia visit, the route answers `409` with `X-Inertia-Location`, so that the browser leaves with a full page load.

Until someone signs in, calling the API fails with `Error::NotConnected`, which answers `401`. To send people to Salesforce instead, check first:

```rust,no_run
use laravel::prelude::*;

pub async fn reports() -> laravel::Result<Response> {
    if !laravel_salesforce::has_token().await? {
        return Ok(Redirect::to("/salesforce/authenticate?redirect=/reports").into_response());
    }

    let count = laravel_salesforce::query("SELECT COUNT() FROM Opportunity").count().await?;

    Ok(format!("{count} opportunities").into_response())
}
```

To serve the two routes from handlers of your own, at paths of your own, set `SF_ROUTES=false`. `authorize` builds the address to send people to, and `callback` finishes the sign-in, as Forrest's `authenticate` and `callback` do:

```rust,no_run
use laravel::prelude::*;

pub fn routes(route: &mut Router) {
    route.get("/connect/salesforce", connect);
    route.get("/connect/salesforce/done", done);
}

pub async fn connect() -> laravel::Result<Redirect> {
    Ok(laravel_salesforce::authorize()
        .login_url("https://test.salesforce.com")
        .scope("api refresh_token")
        .prompt("login")
        .data(serde_json::json!({ "team": 42 }))
        .redirect()?)
}

pub async fn done(request: Request) -> laravel::Result<Redirect> {
    let signed_in = laravel_salesforce::callback(&request).await?;
    let data = signed_in.data.unwrap_or_default();
    let team = &data["team"];

    Ok(Redirect::to(format!("/teams/{team}")))
}
```

`SF_CALLBACK_URI` has to match the callback's address. What `data` keeps stays in the session, and doesn't travel through Salesforce.

### Signing in without a browser

The username-password, JWT bearer and client credentials flows sign in by themselves the first time the API is called, and again whenever the token is gone or expired. Nothing else is needed. To check the credentials up front, as a deploy script might, sign in yourself:

```rust,no_run
# async fn example() -> laravel::Result<()> {
let token = laravel_salesforce::authenticate().await?;

println!("Signed in to {}, API version {:?}", token.instance_url(), token.api_version());
# Ok(())
# }
```

#### When Salesforce refuses to sign in

When Salesforce refuses to sign in, as it does for a wrong password, a user who hasn't approved the connected app, or a flow the app doesn't allow, the call fails with `Error::Authentication`, which carries Salesforce's error, such as `invalid_grant`, and its description.

Salesforce locks a user out after too many failed logins, so the same credentials aren't tried again for `SF_LOGIN_RETRY_SECONDS`, a minute unless you change it. Meanwhile every call fails at once with the same error, without reaching Salesforce, and the first call after that tries again. Calls that need a token at the same moment wait for one sign-in and share what it got. Each try of a wrong password still counts as a failed login at Salesforce, so fix the settings soon, or raise `SF_LOGIN_RETRY_SECONDS`.

A refusal of the application's own account, the one that `SF_USERNAME` and `SF_PASSWORD`, the JWT bearer key or the client credentials sign in as, is kept in the cache whatever `SF_STORAGE` says, under a fingerprint of those settings. Every session and every process that uses the store sees it, so a busy site tries a wrong password once per cool-down, not once per visitor. The store is `SF_CACHE_STORE`, or your default cache store. The default `memory` store belongs to each process, so use a `database` or `redis` store, set up as [Where tokens are kept](#where-tokens-are-kept) says, when servers and queue workers should wait together. Processes don't wait for each other's sign-in, though, so processes that call at the same moment may each try once. If the store isn't defined, keeps nothing, as `discard` does, or fails, the refusal is kept with the token instead, and the log says so once.

A refusal of a person's own password, from [`authenticate_user`](#signing-in-as-each-person), is kept with their token, in their session.

The cool-down ends early when the settings change, such as after you fix `SF_PASSWORD` and restart, and when a sign-in with them succeeds. `laravel_salesforce::forget()` forgets a refusal kept with the token, but not the application's in the cache, so that signing out can't make the application try a refused password again. A server error, a timeout or a lost connection doesn't start a cool-down, since trying again may work. `SF_LOGIN_RETRY_SECONDS=0` switches it off.

#### Signing in as each person

To sign in as someone else than `SF_USERNAME`, such as each person of your application with their own Salesforce account, use the username-password flow with session storage, as Forrest's `authenticateUser` does:

```rust,no_run
use laravel::prelude::*;

#[laravel::input]
pub struct SignIn {
    username: String,
    password: String,
}

pub async fn sign_in(request: Request) -> laravel::Result<Redirect> {
    let form: SignIn = request.parse()?;
    laravel_salesforce::authenticate_user(&form.username, &form.password).await?;

    Ok(Redirect::to("/"))
}
```

The person's token stays in their session. When Salesforce refuses their password, the refusal stays there too, for `SF_LOGIN_RETRY_SECONDS`.

### Expired sessions, refreshing and revoking

When Salesforce answers that the session expired, the client renews the token and sends the request once more: with the refresh token when there is one, or by signing in again with a flow that signs in by itself. Requests that find the token expired at the same time renew it once. When the token can't be renewed, such as a web server sign-in without a refresh token or with a revoked one, the call fails with `Error::SessionExpired`, which answers `401`, and the token is forgotten, so that the person can sign in again.

You can also do each step yourself:

```rust,no_run
# async fn example() -> laravel::Result<()> {
// Renew the access token now.
let token = laravel_salesforce::refresh().await?;

// Whether a token is stored, without signing in.
let connected = laravel_salesforce::has_token().await?;

// The token and the addresses it calls. A flow that signs in by itself signs in first when none is stored.
let token = laravel_salesforce::token().await?;
let instance = laravel_salesforce::instance_url().await?; // https://example.my.salesforce.com
let base = laravel_salesforce::base_url().await?; // https://example.my.salesforce.com/services/data/v62.0

// Revoke the token at Salesforce, and forget it.
laravel_salesforce::revoke().await?;

// Or forget it without telling Salesforce.
laravel_salesforce::forget().await?;
# Ok(())
# }
```

With a refresh token, `revoke` revokes the refresh token, which revokes the access tokens issued with it too.

### Queries

Awaiting a query gets the first page of results, as Forrest's `query` does. `get` gets the records of every page, following `nextRecordsUrl`, into `serde_json::Value` or a type of your own:

```rust,no_run
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Account {
    id: String,
    name: String,
}

# async fn example() -> laravel::Result<()> {
// One page.
let page = laravel_salesforce::query("SELECT Id, Name FROM Account").await?;
println!("{} accounts, {} on this page", page.total_size, page.records.len());

// Every page, as your own type.
let accounts: Vec<Account> = laravel_salesforce::query("SELECT Id, Name FROM Account").get().await?;

// The first record, the count, and deleted records too.
let newest: Option<Account> = laravel_salesforce::query("SELECT Id, Name FROM Account ORDER BY CreatedDate DESC LIMIT 1")
    .first()
    .await?;
let count = laravel_salesforce::query("SELECT COUNT() FROM Account").count().await?;
let deleted: Vec<serde_json::Value> = laravel_salesforce::query_all("SELECT Id FROM Account WHERE IsDeleted = true")
    .get()
    .await?;
# Ok(())
# }
```

Salesforce sends up to 2,000 records a page. `batch_size` asks for smaller pages, from 200, with the `Sforce-Query-Options` header. To handle one page at a time, stream them with `pages`, or follow `next_records_url` yourself, as with Forrest's `next`:

```rust,no_run
use laravel::stream::StreamExt;

# async fn example() -> laravel::Result<()> {
let mut pages = Box::pin(
    laravel_salesforce::query("SELECT Id, Email FROM Contact")
        .batch_size(500)
        .pages(),
);

while let Some(page) = pages.next().await {
    for contact in page?.records {
        // Each record, without keeping them all in memory...
    }
}

let page = laravel_salesforce::query("SELECT Id FROM Contact").await?;
if let Some(next) = &page.next_records_url {
    let page = laravel_salesforce::next(next).await?;
}
# Ok(())
# }
```

`explain` says how Salesforce would run a query, without running it. Text from people goes into a query through `quote`, which writes it as a SOQL string, or `quote_like` for a `LIKE` pattern:

```rust,no_run
use laravel_salesforce::{quote, quote_like};

# async fn example(search: &str) -> laravel::Result<()> {
let soql = format!("SELECT Id FROM Contact WHERE LastName = {} OR Email LIKE {}", quote(search), quote_like(search, "%", "%"));
let contacts: Vec<serde_json::Value> = laravel_salesforce::query(soql).get().await?;

let plans = laravel_salesforce::query("SELECT Id FROM Account WHERE Name = 'Acme'").explain().await?;
# Ok(())
# }
```

### Searches

`search` runs a SOSL search, and returns the records it found, each with its type in `attributes`:

```rust,no_run
# async fn example() -> laravel::Result<()> {
let found = laravel_salesforce::search("FIND {Acme} IN NAME FIELDS RETURNING Account(Id, Name), Contact(Id, Name)").await?;

for record in found {
    println!("{} {}", record["attributes"]["type"], record["Name"]);
}
# Ok(())
# }
```

### Records

`sobject` gives the records of one sObject type, with the usual operations:

```rust,no_run
use serde_json::json;

# async fn example() -> laravel::Result<()> {
let accounts = laravel_salesforce::sobject("Account");

// Create one, and get its ID.
let id = accounts.create(json!({ "Name": "Dunder Mifflin" })).await?;

// Read it, with every field or only some. A record that isn't there is `None`.
let account = accounts.find(&id).await?;
let account = accounts.find(&id).fields(["Name", "Phone"]).await?;

// Update some of its fields.
accounts.update(&id, json!({ "Phone": "555-555-5555" })).await?;

// Update the record whose external ID holds a value, or create it.
let upserted = accounts.upsert("External_Id__c", "XYZ1234", json!({ "Name": "Dunder Mifflin" })).await?;
println!("{} was {}", upserted.id, if upserted.created { "created" } else { "updated" });
let by_external_id = accounts.find_by("External_Id__c", "XYZ1234").await?;

// Delete it.
accounts.delete(&id).await?;
# Ok(())
# }
```

Values in the address, such as an external ID with a `/`, are encoded for you. An upsert whose external ID matches several records fails with `Error::MultipleMatches`, which lists them.

Headers go with a create through `create_with`, as with Forrest's `headers` option. This creates a lead without running the assignment rules:

```rust,no_run
use serde_json::json;

# async fn example() -> laravel::Result<()> {
let lead = laravel_salesforce::sobject("Lead")
    .create_with(json!({ "Company": "Dunder Mifflin", "LastName": "Scott" }), [("Sforce-Auto-Assign", "false")])
    .await?;
# Ok(())
# }
```

`describe` lists an sObject's fields, relationships and record types, `metadata` its basic information, and `describe_global` every sObject of the org:

```rust,no_run
# async fn example() -> laravel::Result<()> {
let account = laravel_salesforce::describe("Account").await?;
let fields: Vec<&str> = account["fields"]
    .as_array()
    .into_iter()
    .flatten()
    .filter_map(|field| field["name"].as_str())
    .collect();

let objects = laravel_salesforce::describe_global().await?;
# Ok(())
# }
```

### Many records at once

sObject Collections create, update, upsert or delete up to 200 records in one request. With `all_or_none`, nothing is saved unless everything is. Each record has a result of its own. An upsert matches records by an external ID field, such as `External_Id__c`:

```rust,no_run
use serde_json::json;

# async fn example() -> laravel::Result<()> {
let contacts = laravel_salesforce::sobject("Contact");

let results = contacts
    .create_many([json!({ "LastName": "Halpert" }), json!({ "LastName": "Beesly" })], true)
    .await?;
let ids: Vec<String> = results.iter().filter_map(|result| result.id.clone()).collect();

contacts.update_many([json!({ "Id": ids[0], "Title": "Sales" })], false).await?;
contacts.upsert_many("External_Id__c", [json!({ "External_Id__c": "C-1001", "LastName": "Halpert" })], false).await?;
contacts.delete_many(&ids, false).await?;
# Ok(())
# }
```

### Composite requests

A composite request sends up to 25 subrequests in one call. A later subrequest can use an earlier one's result by its reference ID, as in `@{NewAccount.id}`, and with `all_or_none` a failure rolls everything back:

```rust,no_run
use serde_json::json;

# async fn example() -> laravel::Result<()> {
let response = laravel_salesforce::composite()
    .all_or_none(true)
    .post("NewAccount", "sobjects/Account", json!({ "Name": "Dunder Mifflin" }))
    .post("NewContact", "sobjects/Contact", json!({ "LastName": "Scott", "AccountId": "@{NewAccount.id}" }))
    .get("Saved", "sobjects/Contact/@{NewContact.id}?fields=Name,AccountId")
    .await?;

if response.is_successful() {
    let contact = &response.get("Saved").unwrap().body;
}
# Ok(())
# }
```

Paths are taken from the API version, as in `sobjects/Account`, or start with `/services/data/`. Each subrequest's response has its reference ID, its status, its body and its headers. `Subrequest` adds headers to a subrequest.

### Batch requests

A batch request sends up to 25 independent subrequests, which run in order. With `halt_on_error`, the ones after a failure don't run:

```rust,no_run
use serde_json::json;

# async fn example() -> laravel::Result<()> {
let response = laravel_salesforce::batch()
    .halt_on_error(true)
    .patch("sobjects/Account/001D000000K0fXOIAZ", json!({ "Name": "NewName" }))
    .get("sobjects/Account/001D000000K0fXOIAZ?fields=Name,BillingPostalCode")
    .await?;

for result in &response.results {
    println!("{}: {}", result.status, result.result);
}
# Ok(())
# }
```

### Limits, versions, resources and identity

```rust,no_run
# async fn example() -> laravel::Result<()> {
let limits = laravel_salesforce::limits().await?;
let calls = &limits["DailyApiRequests"];
println!("{} of {} API calls used today", calls.used(), calls.max);

let versions = laravel_salesforce::versions().await?; // Every API version the instance offers
let resources = laravel_salesforce::resources().await?; // `sobjects`, `query`, `limits`...
let identity = laravel_salesforce::identity().await?; // Who signed in
let token = laravel_salesforce::token().await?;
println!("{:?} in {:?}", token.user_id(), token.organization_id());

// A resource by its name, as Forrest's `Forrest::theme()` and `Forrest::appMenu()` do.
let theme: serde_json::Value = laravel_salesforce::resource("theme", "").await?.json()?;
# Ok(())
# }
```

### Apex REST and any other request

`custom` calls your org's Apex REST endpoints, under `/services/apexrest`. `get`, `post`, `put`, `patch`, `delete`, `head` and `request` call any resource. A path that starts with `/` is taken from the instance, and any other path from the API version. Each takes query parameters, headers, and a JSON body or bytes, and answers with the status, the headers and the body:

```rust,no_run
use laravel::http::Method;
use serde_json::{Value, json};

# async fn example() -> laravel::Result<()> {
let order: Value = laravel_salesforce::custom("/orders")
    .method(Method::POST)
    .query([("source", "web")])
    .json(json!({ "sku": "X1" }))
    .await?
    .json()?;

let views = laravel_salesforce::get("sobjects/Account/listviews").await?;
println!("{} ({:?} API calls used, of the allowed)", views.status(), views.api_usage());
# Ok(())
# }
```

Bulk API 2.0 works this way too. This upserts contacts from CSV, in the three steps Salesforce asks for:

```rust,no_run
use serde_json::{Value, json};

# async fn example(csv: String) -> laravel::Result<()> {
let job: Value = laravel_salesforce::post("jobs/ingest")
    .json(json!({ "object": "Contact", "externalIdFieldName": "External_Id__c", "contentType": "CSV", "operation": "upsert" }))
    .await?
    .json()?;
let id = job["id"].as_str().unwrap_or_default();

laravel_salesforce::put(format!("jobs/ingest/{id}/batches"))
    .body(csv, "text/csv")
    .await?;
laravel_salesforce::patch(format!("jobs/ingest/{id}"))
    .json(json!({ "state": "UploadComplete" }))
    .await?;
# Ok(())
# }
```

### Errors

Every call returns `laravel_salesforce::Error`, which `?` turns into a response:

| Error | When | Response |
| --- | --- | --- |
| `Api { status, errors, .. }` | Salesforce answered with an error status. `errors` holds its codes, such as `MALFORMED_QUERY` or `REQUIRED_FIELD_MISSING`, with their messages and fields | `500` |
| `NotConnected` | Nobody has signed in through the browser yet | `401` |
| `SessionExpired` | The session expired and couldn't be renewed | `401` |
| `Denied`, `InvalidState` | The person cancelled signing in, or the callback doesn't belong to their session | `403` |
| `Authentication { error, description, .. }` | Salesforce refused to sign in, as with `invalid_grant`, or refused the same credentials less than `SF_LOGIN_RETRY_SECONDS` ago | `502` |
| `MultipleMatches` | An upsert's external ID matches several records | `409` |
| `Unreachable`, `TimedOut`, `UnreadableAnswer` | Salesforce didn't answer, or answered with something that isn't what its API documents | `502`, `504`, `502` |
| `MissingConfig`, `NoSession` and the others | The configuration is missing something, or session storage was used where there is no session | `500` |

Match on an error to handle it, or ask for Salesforce's code:

```rust,no_run
use laravel::prelude::*;
use laravel_salesforce::Error;
use serde_json::json;

pub async fn store() -> laravel::Result<Response> {
    let created = laravel_salesforce::sobject("Lead")
        .create(json!({ "Company": "Dunder Mifflin", "LastName": "Scott" }))
        .await;

    match created {
        Ok(id) => Ok(Json(json!({ "id": id })).into_response()),
        Err(error) if error.has_code("DUPLICATES_DETECTED") => {
            Ok((StatusCode::CONFLICT, "That lead already exists.").into_response())
        }
        Err(Error::NotConnected) => Ok(Redirect::to("/salesforce/authenticate").into_response()),
        Err(error) => Err(error.into()),
    }
}
```

`find` treats `404 Not Found` as `None`, and `error.is_not_found()` tells it apart elsewhere. No error message includes a token, a password or a secret.

### More than one org

The functions of this crate use the application's [`Salesforce`] client, which a handler can also ask for with `Inject<Salesforce>`. To work with another org, make a client of its own. With `TokenStorage::Memory` it keeps its token itself. Keep it in a [service](https://laravel.com/rust/docs/container), so that the whole application shares it and its token. The provider binds `Salesforce` already, so the second client needs a type of its own:

```rust,no_run
use laravel::container::{Inject, singleton};
use laravel::prelude::*;
use laravel_salesforce::{AuthMethod, Salesforce, SalesforceConfig, TokenStorage};
use serde_json::Value;

pub struct Europe(pub Salesforce);

#[singleton]
async fn europe() -> laravel::Result<Europe> {
    let mut config = SalesforceConfig::default();
    config.auth_method = AuthMethod::UserPassword;
    config.consumer_key = Some("3MVG9...".to_owned());
    config.consumer_secret = Some("...".to_owned());
    config.login_url = "https://test.salesforce.com".to_owned();
    config.username = Some("integration@europe.example.com".to_owned());
    config.password = Some("...".to_owned());
    config.storage = TokenStorage::Memory;

    Ok(Europe(Salesforce::new(config)))
}

pub async fn european_accounts(europe: Inject<Europe>) -> laravel::Result<Json<Vec<Value>>> {
    let accounts = europe.0.query("SELECT Id, Name FROM Account").get().await?;

    Ok(Json(accounts))
}
# fn main() {}
```

## Testing your application

Your tests shouldn't call Salesforce. `laravel_salesforce::fake()` answers your application's requests from a fake org in memory for as long as you hold it: records are created, read, updated, upserted and deleted, simple queries run against them, and composite, batch and collection requests run their subrequests. The application counts as signed in, so the test needs no credentials.

Take a handler that stores a lead from an API route, routed with `route.post("/leads", store_lead)` in your application's `api` routes:

```rust,no_run
use laravel::prelude::*;
use serde_json::json;

#[laravel::input]
pub struct NewLead {
    company: String,
    name: String,
}

pub async fn store_lead(request: Request) -> laravel::Result<Response> {
    let lead: NewLead = request.parse()?;
    let id = laravel_salesforce::sobject("Lead")
        .create(json!({ "Company": lead.company, "LastName": lead.name }))
        .await?;

    Ok((StatusCode::CREATED, Json(json!({ "id": id }))).into_response())
}
```

In production, an API route needs `SF_STORAGE=cache`, since it has no session. Under the fake it needs nothing, and this test passes:

```rust,ignore
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn a_new_lead_reaches_salesforce(app: Application) {
    let salesforce = laravel_salesforce::fake();

    app.post("/api/leads")
        .json(json!({ "company": "Dunder Mifflin", "name": "Scott" }))
        .await
        .assert_created();

    salesforce.assert_created("Lead", |lead| {
        lead["Company"] == "Dunder Mifflin" && lead["LastName"] == "Scott"
    });
}
```

Give the fake org what the test needs, and check what the application did:

| Method | What it does |
| --- | --- |
| `with_record(object, json!({..}))`, `with_records(..)` | Adds records. An `Id` is made for each one without |
| `with_query(soql, records)` | Answers a query with these records. Letter case and spaces don't matter, and `*` matches anything |
| `with_search(sosl, records)` | Answers a search with these records |
| `with_response(method, path, status, body)` | Answers any request, such as an Apex REST endpoint or an error, as in `with_response(Method::POST, "sobjects/Lead", 400, json!([{ "errorCode": "DUPLICATES_DETECTED", "message": ".." }]))` |
| `not_connected()` | Starts with nobody signed in. The sign-in route then sends people to a fake address, and the callback signs them in |
| `assert_created(object, \|fields\| ..)`, `assert_updated`, `assert_upserted` | Passes when such a record was written |
| `assert_deleted(object, id)` | Passes when the record was deleted |
| `assert_queried(\|soql\| ..)` | Passes when such a query or search ran |
| `assert_sent(\|request\| ..)`, `assert_not_sent`, `assert_sent_count(n)`, `assert_nothing_sent()` | Checks the requests themselves: their method, path, query, headers and body |
| `assert_redirected()` | Passes when someone was sent to Salesforce to sign in |
| `records(object)`, `requests()`, `is_connected()` | What the fake org holds, and what was sent |

A query the fake isn't given an answer for runs against its records. It understands `SELECT` fields, `COUNT()` or `FIELDS(ALL)` `FROM` an object, `WHERE` conditions joined by `AND` (`=`, `!=`, `<`, `>`, `<=`, `>=`, `LIKE` and `IN`), `ORDER BY` and `LIMIT`. Any other query fails with `MALFORMED_QUERY` and asks for its answer. The fake stops when it is dropped.

To test the requests Salesforce receives instead, as this crate's own tests do, fake Salesforce's OAuth and REST endpoints with the HTTP client's [`client::fake()`](https://laravel.com/rust/docs/http-client#testing).

## Coming from the PHP package

| omniphx/forrest | laravel-salesforce |
| --- | --- |
| `Omniphx\Forrest\Providers\Laravel\ForrestServiceProvider` | `SalesforceServiceProvider` |
| `config/forrest.php` | `SalesforceConfig` |
| `SF_CONSUMER_KEY`, `SF_CONSUMER_SECRET`, `SF_CALLBACK_URI`, `SF_LOGIN_URL`, `SF_USERNAME`, `SF_PASSWORD`, `SF_AUTH_METHOD` | The same names |
| `'authentication' => 'WebServer'`, `'UserPassword'`, `'OAuthJWT'`, `'ClientCredentials'` | `SF_AUTH_METHOD`, with the same names |
| `'storage' => ['type' => 'session' \| 'cache' \| 'object']` | `SF_STORAGE=session`, `cache` or `memory` (`object` is read too) |
| `'storage' => ['path', 'expire_in', 'store_forever']` | `SF_STORAGE_PATH`, `SF_STORAGE_EXPIRE_IN`, `SF_STORAGE_STORE_FOREVER` |
| `'parameters' => ['display', 'immediate', 'scope', 'prompt']` | `SF_DISPLAY`, `SF_IMMEDIATE`, `SF_SCOPE`, `SF_PROMPT` |
| `'version'`, `'instanceURL'`, `'credentials' => ['privateKey']` | `SF_API_VERSION`, `SF_INSTANCE_URL`, `SF_PRIVATE_KEY` or `SF_PRIVATE_KEY_PATH` |
| `Forrest::authenticate()` with `WebServer` | `laravel_salesforce::redirect()`, or the `/salesforce/authenticate` route |
| `Forrest::authenticate($loginURL, $stateOptions)` | `authorize().login_url(..).data(..).redirect()` |
| `Forrest::callback()` | `laravel_salesforce::callback(&request).await`, or the callback route |
| `Forrest::authenticate()` with the other flows | `laravel_salesforce::authenticate().await`, or nothing: they sign in by themselves |
| `Forrest::authenticateUser($url, $username, $password)` | `authenticate_user(username, password)` |
| `Forrest::refresh()`, `Forrest::revoke()` | `refresh()`, `revoke()` |
| `Forrest::getToken()`, `Forrest::hasToken()` | `token()`, `has_token()` |
| `Forrest::getInstanceURL()`, `Forrest::getBaseUrl()` | `instance_url()`, `base_url()` |
| `Forrest::query($soql)`, `Forrest::queryAll($soql)` | `query(soql).await`, `query_all(soql).await` |
| `Forrest::next($nextRecordsUrl)` | `next(url)`, or `query(soql).get()` for every page |
| `Forrest::queryExplain($soql)` | `query(soql).explain()` |
| `Forrest::search($sosl)` | `search(sosl)` |
| `Forrest::sobjects('Account', ['method' => 'post', 'body' => [..]])` | `sobject("Account").create(json!({..}))` |
| `Forrest::sobjects('Account/001..', ['method' => 'patch' \| 'put', ..])` | `sobject("Account").update(id, json!({..}))` |
| `Forrest::sobjects('Account/External_Id__c/XYZ', ['method' => 'patch', ..])` | `sobject("Account").upsert("External_Id__c", "XYZ", json!({..}))` |
| `Forrest::sobjects('Account/001..', ['method' => 'delete'])` | `sobject("Account").delete(id)` |
| `'headers' => ['Sforce-Auto-Assign' => ..]` | `create_with(fields, [("Sforce-Auto-Assign", ..)])`, or `.header(..)` on any request |
| `Forrest::describe()`, `Forrest::describe('Account')` | `describe_global()`, `describe("Account")` |
| `Forrest::composite(..)`, `Forrest::jobs(..)` and other resources | `composite()`, `batch()`, or a request to the resource |
| `Forrest::limits()`, `Forrest::versions()`, `Forrest::resources()`, `Forrest::identity()` | `limits()`, `versions()`, `resources()`, `identity()` |
| `Forrest::theme()`, `Forrest::appMenu()` and the other dynamic methods | `resource("theme", "")` |
| `Forrest::custom('/myEndpoint', [..])` | `custom("/myEndpoint")` |
| `Forrest::get($path)`, `post`, `put`, `patch`, `delete`, `head` | The same names |
| `['format' => 'none']` | The response's `text()` or `bytes()` |
| `app()->make('forrest')` with `object` storage, for another org | `Salesforce::new(config)` with `TokenStorage::Memory` |

Some things work differently:

- The flows that sign in by themselves do so on the first call, and again when the token expires. Forrest needs `Forrest::authenticate()` first.
- A refused sign-in isn't tried again on every call: the same credentials wait out `SF_LOGIN_RETRY_SECONDS`, so that a wrong password doesn't lock the user out. For the application's own account, every session and process that shares the cache waits.
- The web server flow keeps its state and a PKCE code verifier in the session, and checks the state on the callback. Forrest puts the login URL and its `stateOptions` in the `state` parameter itself.
- A query's `get` follows `nextRecordsUrl` through every page.
- After a refresh, the client sends the failed request again once, as Forrest does, and requests that expire together refresh once.
- Errors carry Salesforce's error codes, rather than its JSON as text.

Not carried over: the SOAP login (`UserPasswordSoap`), the XML and CSV formats and compression settings, the `forrest.response` event (the HTTP client logs every request at the `debug` level, on `laravel::http::client`), the client's `verify => false` option (certificates are always checked), custom storage classes, macros, `getAttachmentBody` and `getContentVersionBody` (`get` gives the bytes of any body), and `scopeOrder`, `searchLayouts`, `suggestedArticles` and `suggestedQueries` (requests to their resources do the same).

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run the client inside a booted Laravel Rust application, with Salesforce's OAuth and REST endpoints faked:

```shell
cargo test -p laravel-salesforce
cargo clippy -p laravel-salesforce --all-targets -- -D warnings
```

The crate has not been run against Salesforce's own service. What it sends was checked against a local stand-in built from Salesforce's public API descriptions: the OAuth web server, username-password, JWT bearer, client credentials, refresh and revoke requests, and the REST resources this crate calls, with their errors. If Salesforce answers something differently from what you expect, please open an issue.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

[`Salesforce`]: https://docs.rs/laravel-salesforce/latest/laravel_salesforce/struct.Salesforce.html
