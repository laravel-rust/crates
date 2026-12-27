# Google Sheets for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-google-sheets-api.svg)](https://crates.io/crates/laravel-google-sheets-api)
[![Documentation](https://docs.rs/laravel-google-sheets-api/badge.svg)](https://docs.rs/laravel-google-sheets-api)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Read and write [Google Sheets](https://www.google.com/sheets/about/) from a [Laravel Rust](https://laravel.com/rust) application, through the Google Sheets API v4. Read a sheet's rows, keyed by its header row if you like, update and append rows, clear ranges, add, rename and delete sheets, create spreadsheets, and list them through Google Drive. Sign in as a service account, as each of your users with their OAuth token, or with an API key for public spreadsheets:

```rust,no_run
use laravel::prelude::*;
use laravel_google_sheets_api as sheets;
use serde_json::Value;

pub async fn sheet_rows() -> laravel::Result<Json<Vec<Vec<Value>>>> {
    let rows = sheets::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms")
        .sheet("Sheet 1")
        .all()
        .await?;

    Ok(Json(rows))
}
```

This is an unofficial client written by the community. It isn't affiliated with, or endorsed by, Google or Laravel.

It is the Laravel Rust counterpart of [revolution/laravel-google-sheets](https://github.com/invokable/laravel-google-sheets) for PHP, and reads the same `GOOGLE_*` variables. As in the PHP package, the idea is to read a whole sheet and work with its rows in your application, rather than to describe in detail what to read. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what is different.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Choosing how to sign in](#choosing-how-to-sign-in)
    - [A service account](#a-service-account)
    - [Your users' own spreadsheets](#your-users-own-spreadsheets)
    - [An API key for public spreadsheets](#an-api-key-for-public-spreadsheets)
    - [Scopes](#scopes)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Reading a sheet](#reading-a-sheet)
    - [Rows keyed by the header row](#rows-keyed-by-the-header-row)
    - [Ranges in A1 notation](#ranges-in-a1-notation)
    - [How values are read](#how-values-are-read)
    - [Updating a range](#updating-a-range)
    - [Appending rows](#appending-rows)
    - [Clearing a range](#clearing-a-range)
    - [Several ranges at once](#several-ranges-at-once)
    - [Sheets](#sheets)
    - [Spreadsheets](#spreadsheets)
    - [Calling Google as your users](#calling-google-as-your-users)
    - [Other changes and other endpoints](#other-changes-and-other-endpoints)
    - [Errors, retries and timeouts](#errors-retries-and-timeouts)
    - [More than one Google account](#more-than-one-google-account)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-google-sheets-api@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- A Google Cloud project with the **Google Sheets API** enabled, and the **Google Drive API** too to list spreadsheets or find them by title

## Installation

Add the crate to your application, with serde and serde_json, which the examples below use:

```shell
cargo add laravel-google-sheets-api
cargo add serde --features derive
cargo add serde_json
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_google_sheets_api::SheetsServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(SheetsServiceProvider);
        })
}
```

The provider reads the `GOOGLE_*` variables, and then:

- binds the [`Sheets`] client, which the functions of this crate use and a handler can ask for with `Inject<Sheets>`
- checks the configuration when the application starts, and reads the service account's key, so that a wrong path or a broken key stops the application from starting rather than failing each call

Without credentials nothing is sent, and the application still starts, so local work and tests need no setup.

## Configuration

### Choosing how to sign in

| How | Use it when | Set |
| --- | --- | --- |
| A [service account](#a-service-account) | The application reads and writes spreadsheets of its own, or ones shared with it, from routes, queued jobs and commands, with no person signing in | `GOOGLE_SERVICE_ENABLED=true` and `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION` |
| Your [users' OAuth tokens](#your-users-own-spreadsheets) | Each person works with their own spreadsheets, after signing in with Google | `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET`, and the token in each call |
| An [API key](#an-api-key-for-public-spreadsheets) | The application only reads spreadsheets that anyone with the link can view | `GOOGLE_DEVELOPER_KEY` |

A call made with a user's token uses it. Otherwise the service account is used when it is enabled, and else the API key, as in the PHP package. Without any of them, a call fails with `Error::MissingCredentials`, which says what to set.

### A service account

A service account is an account of your Google Cloud project that the application signs in as by itself:

1. In the [Google Cloud console](https://console.cloud.google.com/), create a project or pick one, and enable the **Google Sheets API** and the **Google Drive API** under **APIs & Services** > **Library**.
2. Under **APIs & Services** > **Credentials**, create a **Service account**. It needs no role in the project.
3. Open the service account, and under **Keys**, add a key of type **JSON**. The browser downloads it.
4. Move the file into your application, such as to `storage/app/google-service-account.json`, and add that path to your `.gitignore`.
5. Share each spreadsheet with the service account's address, the `client_email` in the file, such as `sheets@your-project.iam.gserviceaccount.com`: as an **Editor** to write to it, or a **Viewer** to read it.

Then add to your `.env` file:

```ini
GOOGLE_SERVICE_ENABLED=true
GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION=storage/app/google-service-account.json
```

A relative path is taken from your application's directory. The variable can also hold the JSON itself, which suits a deployment that keeps secrets in variables. Put it on one line, in single quotes:

```ini
GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION='{"type": "service_account", "project_id": "your-project", "private_key_id": "...", "private_key": "-----BEGIN PRIVATE KEY-----\n...\n-----END PRIVATE KEY-----\n", "client_email": "sheets@your-project.iam.gserviceaccount.com", "client_id": "...", "token_uri": "https://oauth2.googleapis.com/token"}'
```

The application signs a JSON Web Token with the key, trades it at Google's token endpoint for an access token, and keeps the access token in the cache until shortly before it expires an hour later. Calls that need a token at the same moment wait for one request.

A service account of a Google Workspace domain whose administrator granted it [domain-wide delegation](https://support.google.com/a/answer/162106) can act as a user of the domain, and then reads and writes that user's spreadsheets. Set `GOOGLE_SERVICE_ACCOUNT_SUBJECT` to the user's address for every call, or name the user for some calls:

```rust,no_run
# async fn example() -> laravel::Result<()> {
let files = laravel_google_sheets_api::with_subject("someone@example.com")
    .spreadsheet_list()
    .await?;
# Ok(())
# }
```

On Google Cloud, such as on Cloud Run or Compute Engine, the application can sign in as the service account it runs as, without a key: set `GOOGLE_SERVICE_ENABLED=true` and leave `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION` unset. Google's application default credentials then decide, in this order: the key file that `GOOGLE_APPLICATION_CREDENTIALS` names, the credentials of `gcloud auth application-default login` on your own computer, and the metadata server of the machine.

### Your users' own spreadsheets

To work with each person's own spreadsheets, they sign in with Google, and the application calls Google with their OAuth token. Create an **OAuth client ID** of type **Web application** under **APIs & Services** > **Credentials**, with your callback URL, such as `https://example.com/auth/google/callback`, and add its ID and secret to your `.env` file:

```ini
GOOGLE_CLIENT_ID=123456789012-....apps.googleusercontent.com
GOOGLE_CLIENT_SECRET=GOCSPX-...
```

These are the variables Laravel Rust's [social login](https://laravel.com/rust/docs/social-login) reads too, so the same OAuth client signs people in and refreshes their tokens. [Calling Google as your users](#calling-google-as-your-users) shows how.

### An API key for public spreadsheets

An API key reads spreadsheets that anyone with the link can view, and nothing else: it can't write, and it can't list spreadsheets. Create one under **APIs & Services** > **Credentials**, and add it to your `.env` file:

```ini
GOOGLE_DEVELOPER_KEY=AIza...
```

### Scopes

The scopes say what a service account's token, and a sign-in through [`authorize`](#calling-google-as-your-users), may do. The default is the PHP package's example: `https://www.googleapis.com/auth/spreadsheets`, to read and write spreadsheets, and `https://www.googleapis.com/auth/drive`, to list them. `GOOGLE_SCOPES` changes them, as addresses or as their last part, separated by commas or spaces:

```ini
# Read spreadsheets, and list them, but change nothing.
GOOGLE_SCOPES=spreadsheets.readonly,drive.metadata.readonly
```

For domain-wide delegation, the scopes must be among those the administrator granted the service account.

### All variables

| Variable | Default | What it sets |
| --- | --- | --- |
| `GOOGLE_SERVICE_ENABLED` | `false` | Whether the application signs in as a service account |
| `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION` | *none* | The service account's JSON key: the file's path, or the JSON itself |
| `GOOGLE_SERVICE_ACCOUNT_SUBJECT` | *none* | The user a service account acts as, through domain-wide delegation |
| `GOOGLE_SCOPES` | `spreadsheets`, `drive` | The [scopes](#scopes) to ask for |
| `GOOGLE_CLIENT_ID` | *none* | The OAuth client's ID, which refreshes users' tokens |
| `GOOGLE_CLIENT_SECRET` | *none* | The OAuth client's secret |
| `GOOGLE_DEVELOPER_KEY` | *none* | An API key, for public spreadsheets |
| `GOOGLE_APPLICATION_NAME` | *none* | Your application's name, which starts the `User-Agent` of each request |
| `GOOGLE_APPLICATION_CREDENTIALS` | *none* | Google's application default credentials: a key file, used when the service account is enabled without `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION` |
| `CLOUDSDK_CONFIG` | The Google Cloud CLI's | Where the Google Cloud CLI keeps its credentials |
| `GCE_METADATA_HOST` | `metadata.google.internal` | The metadata server that issues tokens on Google Cloud |
| `GOOGLE_TIMEOUT` | `60` | How many seconds one attempt may take; `0` waits for ever |
| `GOOGLE_RETRIES` | `3` | How many times a request is [sent again](#errors-retries-and-timeouts) when Google asks to try later; `0` never |
| `GOOGLE_CACHE_STORE` | The default store | The cache store that keeps access tokens |
| `GOOGLE_SHEETS_URL` | `https://sheets.googleapis.com` | Where the Sheets API is. For testing against a stand-in |
| `GOOGLE_DRIVE_URL` | `https://www.googleapis.com/drive/v3` | Where the Drive API is. For testing against a stand-in |
| `GOOGLE_TOKEN_URL` | `https://oauth2.googleapis.com/token` | Google's token endpoint. For testing against a stand-in |

A value with spaces goes in quotes.

Tokens are encrypted with your application's `APP_KEY` before the cache keeps them. The default `memory` store belongs to each process, so with it each server and queue worker gets a token of its own; a `database` or `redis` store lets them share one. A `database` store needs one of Laravel Rust's database features, as in `cargo add laravel-rust --features database-sqlite`, and the cache table, which a migration that holds `laravel::cache::tables!();` creates, as the [cache guide](https://laravel.com/rust/docs/cache#the-database-store) shows. Then set `CACHE_STORE=database`, or `GOOGLE_CACHE_STORE=database` for the tokens alone.

### Changing the configuration in code

`SheetsConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment. A few settings exist only there: `access_type` and `prompt`, which [`authorize`](#calling-google-as-your-users) sends, `retry_delay` and `max_backoff`, and `cache_prefix`.

```rust,no_run
use std::time::Duration;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_google_sheets_api::{SPREADSHEETS_SCOPE, SheetsConfig, SheetsServiceProvider};

pub fn configure_sheets() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(SheetsServiceProvider);
        })
        .with_config(|config, _| {
            let sheets = config.section_mut::<SheetsConfig>();

            sheets.scopes = vec![SPREADSHEETS_SCOPE.to_owned()];
            sheets.retries = 5;
            sheets.timeout = Duration::from_secs(120).into();
        })
}
```

## Usage

Take this sheet, titled `Sheet 1`, in the spreadsheet at `https://docs.google.com/spreadsheets/d/1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms/edit`, whose ID is the part after `/d/`:

| id | name | mail |
| --- | --- | --- |
| 1 | name1 | mail1 |
| 2 | name2 | mail2 |

The examples call the crate's functions with the application's credentials. [Calling Google as your users](#calling-google-as-your-users) shows the same calls with a user's token.

### Reading a sheet

`all` reads every row, as lists of cells. Google leaves out empty rows and cells at the end, so rows can be shorter than others. `first` reads the first row:

```rust,no_run
use laravel_google_sheets_api as sheets;

# async fn example() -> laravel::Result<()> {
let sheet = sheets::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms").sheet("Sheet 1");

let rows = sheet.all().await?;
// [["id", "name", "mail"], ["1", "name1", "mail1"], ["2", "name2", "mail2"]]

let header = sheet.first().await?;
// ["id", "name", "mail"]
# Ok(())
# }
```

Each cell is a `serde_json::Value`. Unless you [ask otherwise](#how-values-are-read), Google writes every value as the cell shows it, so every cell is a string.

### Rows keyed by the header row

Most sheets start with a header row. `get` reads the rows after it, each keyed by the header's names, as the PHP package's `get()` and `Sheets::collection()` do together. This is the easiest way to work with a sheet. Read them into [`Row`], which keeps the header's order, or into a type of your own:

```rust,no_run
use laravel::prelude::*;
use laravel_google_sheets_api::Row;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
pub struct Member {
    id: String,
    name: String,
    mail: String,
}

pub async fn members() -> laravel::Result<Json<Vec<Member>>> {
    let sheet = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms").sheet("Sheet 1");

    let rows: Vec<Row> = sheet.get().await?;
    for row in &rows {
        // A cell is a `serde_json::Value`, which prints as JSON, in quotes. `as_str` gives its text.
        let name = row["name"].as_str().unwrap_or_default();
        let mail = row["mail"].as_str().unwrap_or_default();
        println!("{name} <{mail}>");
    }

    let members: Vec<Member> = sheet.get().await?;
    Ok(Json(members))
}
```

A row shorter than the header gets empty strings for its missing cells, and cells to the right of the header are left out. When the header is elsewhere, `collection` keys rows by it, as the PHP package's `Sheets::collection($header, $rows)`:

```rust,no_run
use laravel_google_sheets_api::collection;

# async fn example() -> laravel::Result<()> {
let mut rows = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms")
    .sheet("Sheet 1")
    .all()
    .await?;
let header = rows.remove(0);

let keyed = collection(header, rows);
assert_eq!(keyed[0]["name"], "name1");
# Ok(())
# }
```

`Row` serializes as a JSON object in the header's order, so you can hand rows to a view or return them with `Json`.

### Ranges in A1 notation

`range` limits a read or a write to part of the sheet, in [A1 notation](https://developers.google.com/workspace/sheets/api/guides/concepts#cell): `A1` is a cell, `A1:B2` a rectangle, `A:B` whole columns, and `2:5` whole rows:

```rust,no_run
use laravel_google_sheets_api as sheets;

# async fn example() -> laravel::Result<()> {
let corner = sheets::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms")
    .sheet("Sheet 1")
    .range("A1:B2")
    .all()
    .await?;
// [["id", "name"], ["1", "name1"]]
# Ok(())
# }
```

The sheet's title goes before the range in quotes, `'Sheet 1'!A1:B2`, as Google asks for titles with spaces or other characters. `a1` writes that for you, such as for a [batch](#several-ranges-at-once), and a range that already names a sheet, such as `Totals!A1`, is used as it is:

```rust
use laravel_google_sheets_api::a1;

assert_eq!(a1("Sheet 1", "A1:B2"), "'Sheet 1'!A1:B2");
assert_eq!(a1("Sheet 1", ""), "'Sheet 1'");
```

When a range is hard to describe, read the whole sheet and pick what you need from the rows.

### How values are read

Google's [query parameters](https://developers.google.com/workspace/sheets/api/reference/rest/v4/spreadsheets.values/get#query-parameters) decide how values are read: as rows or as columns, formatted as the cell shows them, unformatted, or as formulas, and dates as serial numbers or as text:

```rust,no_run
use laravel_google_sheets_api::{DateTimeRenderOption, MajorDimension, ValueRenderOption};

# async fn example() -> laravel::Result<()> {
let columns = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms")
    .sheet("Sheet 1")
    .major_dimension(MajorDimension::Columns)
    .value_render_option(ValueRenderOption::UnformattedValue)
    .date_time_render_option(DateTimeRenderOption::FormattedString)
    .all()
    .await?;
// [["id", 1, 2], ["name", "name1", "name2"], ["mail", "mail1", "mail2"]]
# Ok(())
# }
```

With unformatted values, numbers are numbers and booleans are booleans, which suits reading rows into a type of your own with number fields. `value_range` reads the values with the range Google read, such as `'Sheet 1'!A1:Z1000`.

### Updating a range

`update` writes rows of cells from the top left of the range. Without a range, that is the sheet's first cell:

```rust,no_run
use laravel_google_sheets_api::ValueInputOption;

# async fn example() -> laravel::Result<()> {
let sheet = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms").sheet("Sheet 1");

let written = sheet.clone().range("A4").update([["3", "name3", "mail3"]]).await?;
println!("{} cells in {}", written.updated_cells, written.updated_range);

// Read as if someone typed them: 42 is a number, and the formula is calculated.
sheet
    .range("D2")
    .value_input_option(ValueInputOption::UserEntered)
    .update([["42"], ["=D2*2"]])
    .await?;
# Ok(())
# }
```

Values are written as they are (`RAW`) by default, as in the PHP package, so `"42"` stays text. A range with more than one cell bounds the write: Google refuses rows that don't fit in it. A `null` cell is left as it was, and an empty string empties it. `include_values_in_response(true)` makes Google answer with the values after the write.

### Appending rows

`append` adds rows after the table in the range, the rows that hold data. Without a range, that is after the sheet's last row with data:

```rust,no_run
# async fn example() -> laravel::Result<()> {
let sheet = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms").sheet("Sheet 1");

let appended = sheet.append([["3", "name3", "mail3"]]).await?;
println!("Added {}", appended.updates.updated_range); // 'Sheet 1'!A4:C4
# Ok(())
# }
```

Rows keyed by column name are written in the order of the range's first row, so the keys' order doesn't matter, as in the PHP package. Keys can come from `serde_json::json!` or from a type of your own that derives `Serialize`:

```rust,no_run
use laravel_google_sheets_api::InsertDataOption;
use serde::Serialize;
use serde_json::json;

#[derive(Serialize)]
struct NewMember {
    id: u32,
    name: String,
    mail: String,
}

# async fn example() -> laravel::Result<()> {
let sheet = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms").sheet("Sheet 1");

sheet.append([json!({ "name": "name4", "mail": "mail4", "id": 4 })]).await?;

sheet
    .insert_data_option(InsertDataOption::InsertRows)
    .append([NewMember { id: 5, name: "name5".to_owned(), mail: "mail5".to_owned() }])
    .await?;
# Ok(())
# }
```

A key the first row doesn't have fails with `Error::InvalidValues`, before anything is written. A column without a value, or with `null`, is left empty. By default, appended rows go over the rows after the table (`OVERWRITE`); `InsertRows` inserts new rows there, which moves what is below the table down.

### Clearing a range

`clear` empties the range's cells and keeps their formatting:

```rust,no_run
# async fn example() -> laravel::Result<()> {
let sheet = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms").sheet("Sheet 1");

sheet.clone().range("A2:C").clear().await?; // Everything but the header row
sheet.clear().await?; // The whole sheet
# Ok(())
# }
```

### Several ranges at once

Reading, writing or clearing several ranges in one request counts as one request against Google's quota:

```rust,no_run
use laravel_google_sheets_api::{ValueInputOption, a1};

# async fn example() -> laravel::Result<()> {
let spreadsheet = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms");

let ranges = spreadsheet.batch_get([a1("Sheet 1", "A1:C"), a1("Totals", "B2")]).await?;
for range in &ranges {
    println!("{}: {} rows", range.range, range.values.len());
}

spreadsheet
    .batch_update_values()
    .range(a1("Sheet 1", "D1"), [["checked"]])
    .range(a1("Totals", "B2"), [["=COUNTA('Sheet 1'!A2:A)"]])
    .value_input_option(ValueInputOption::UserEntered)
    .await?;

spreadsheet.batch_clear([a1("Drafts", "")]).await?;
# Ok(())
# }
```

`batch_get` takes the same options as a sheet: `major_dimension`, `value_render_option` and `date_time_render_option`.

### Sheets

A spreadsheet's sheets have a title and an ID, which stays when the title changes:

```rust,no_run
# async fn example() -> laravel::Result<()> {
let spreadsheet = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms");

// Each sheet's ID and title, in order: [(0, "Sheet 1"), (1234567, "Totals")]
let list = spreadsheet.sheet_list().await?;

// A sheet by its ID.
let totals = spreadsheet.sheet_by_id(1_234_567).await?;

// Add a sheet, at the end, and get its properties with its new ID.
let added = spreadsheet.add_sheet("2026").await?;
println!("{} has the ID {}", added.title, added.sheet_id);

spreadsheet.rename_sheet("2026", "Archive 2026").await?;
spreadsheet.delete_sheet("Archive 2026").await?;
# Ok(())
# }
```

`sheets` gives each sheet's properties, such as its index and its size, and `properties` one sheet's, or the spreadsheet's, such as its title and locale:

```rust,no_run
# async fn example() -> laravel::Result<()> {
let spreadsheet = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms");

let sheet = spreadsheet.sheet("Sheet 1").properties().await?;
println!("{} rows, {} frozen", sheet.grid_properties.row_count, sheet.grid_properties.frozen_row_count);

let properties = spreadsheet.properties().await?;
println!("{} ({}, {})", properties.title, properties.locale, properties.time_zone);
# Ok(())
# }
```

### Spreadsheets

`create_spreadsheet` creates a spreadsheet and gives it back, with its ID. `spreadsheet_list` lists the spreadsheets the credentials can open, through Google Drive, and `spreadsheet_by_title` finds one by its title:

```rust,no_run
# async fn example() -> laravel::Result<()> {
let created = laravel_google_sheets_api::create_spreadsheet("Monthly report")
    .sheet("Members")
    .sheet("Totals")
    .locale("en_GB")
    .time_zone("Europe/London")
    .await?;
println!("Created {} at {}", created.id(), created.url());

for file in laravel_google_sheets_api::spreadsheet_list().await? {
    println!("{}: {}", file.id, file.name);
}

let report = laravel_google_sheets_api::spreadsheet_by_title("Monthly report").await?;
let rows = report.sheet("Members").all().await?;
# Ok(())
# }
```

A spreadsheet that a service account creates belongs to the service account: share it with people through the Drive API, or create it in a spreadsheet of theirs that is shared with the account. `spreadsheet_list` reads every page of Drive's list, and leaves out spreadsheets in the trash. When several spreadsheets have the title, `spreadsheet_by_title` takes the one changed last; when none has, it fails with `Error::SpreadsheetNotFound`. Both need a Drive scope, such as the default `drive`, or `drive.metadata.readonly`.

### Calling Google as your users

With Laravel Rust's [social login](https://laravel.com/rust/docs/social-login), people sign in with Google, and the token it gets lets the application call Google as them. `authorize` sends them to Google asking for the configured [scopes](#scopes), besides the `openid`, `email` and `profile` scopes that social login asks for, with `access_type=offline` and `prompt=consent select_account`, so that Google issues a refresh token:

```rust,no_run
use laravel::auth::social::{self, Provider};
use laravel::prelude::*;

pub async fn connect_google() -> laravel::Result<Redirect> {
    laravel_google_sheets_api::authorize().redirect()
}

pub async fn google_connected(session: Session) -> laravel::Result<Redirect> {
    let profile = social::user(Provider::GOOGLE).await?;

    // Keep the token where your application keeps such things. Here, encrypted in the session.
    session.put("google_token", laravel::crypt::encrypt(&profile.token)?);

    Ok(Redirect::to("/spreadsheets"))
}
```

Route them, such as `route.get("/connect/google", connect_google)` and `route.get("/auth/google/callback", google_connected)` in the `web` routes, and register that callback URL with the OAuth client. To keep tokens for queued jobs and commands too, store them in an encrypted column of your users table, as the social login guide shows.

Then `with_token` calls Google with a user's token. It takes social login's token, an [`AccessToken`], or the access token on its own:

```rust,no_run
use laravel::auth::social::Token;
use laravel::prelude::*;
use laravel_google_sheets_api::DriveFile;

pub async fn my_spreadsheets(session: Session) -> laravel::Result<Json<Vec<DriveFile>>> {
    let encrypted: String = session.get("google_token").or_abort(StatusCode::UNAUTHORIZED)?;
    let token: Token = laravel::crypt::decrypt(&encrypted)?;

    let files = laravel_google_sheets_api::with_token(&token)
        .on_refresh(move |refreshed| {
            let session = session.clone();
            async move {
                let refreshed: Token = refreshed.into();
                session.put("google_token", laravel::crypt::encrypt(&refreshed)?);
                Ok(())
            }
        })
        .spreadsheet_list()
        .await?;

    Ok(Json(files))
}
```

Google's access tokens last an hour. When the user's token has expired, or Google says it is no longer valid, it is refreshed with its refresh token and `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET`, and the call goes on. The new token keeps the refresh token. It is given to the `on_refresh` callback so that you can store it, and kept in the cache, so that until you have, calls with the old token use it, and give it to their callback, without refreshing again. When the refresh token was revoked, the call fails with `Error::Authentication` and Google's `invalid_grant`, and the person has to connect again. A token without a refresh token is used as it is, and Google decides whether it still works.

Each refresh also dispatches a `TokenRefreshed` event, with the new `token` and the `previous` one, so that a [listener](https://laravel.com/rust/docs/events#defining-listeners) can store or log refreshed tokens wherever the calls are made, without a callback on each client:

```rust,no_run
use laravel::event::{Event, listener};
use laravel_google_sheets_api::TokenRefreshed;

#[listener]
pub async fn google_token_refreshed(event: Event<TokenRefreshed>) {
    println!("Refreshed a Google token, which now expires at {:?}", event.token.expires_at());
}
# fn main() {}
```

`AccessToken` reads and writes the PHP package's token array, `access_token`, `refresh_token`, `expires_in` and `created`, so tokens your PHP application stored keep working. To read the token in use, as the PHP package's `getAccessToken()`, ask the client:

```rust,no_run
use laravel_google_sheets_api::AccessToken;

# async fn example(stored: AccessToken) -> laravel::Result<()> {
let client = laravel_google_sheets_api::with_token(stored);
let rows = client.spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms").sheet("Sheet 1").all().await?;

if let Some(token) = client.access_token().await? {
    println!("The token expires at {:?}", token.expires_at());
}
# Ok(())
# }
```

As the PHP package's `GoogleSheets` trait does for a user model, the trait of the same name gives your type a `sheets()` method that calls Google as that user:

```rust,no_run
use laravel_google_sheets_api::{AccessToken, GoogleSheets};

pub struct Owner {
    google_token: AccessToken,
}

impl GoogleSheets for Owner {
    fn sheets_access_token(&self) -> AccessToken {
        self.google_token.clone()
    }
}

# async fn example(owner: Owner) -> laravel::Result<()> {
let files = owner.sheets().spreadsheet_list().await?;
# Ok(())
# }
```

### Other changes and other endpoints

`batch_update` applies any of the requests of Google's [`spreadsheets.batchUpdate`](https://developers.google.com/workspace/sheets/api/reference/rest/v4/spreadsheets/request), such as formatting, freezing rows, sorting or adding charts, all of them or none:

```rust,no_run
use serde_json::json;

# async fn example() -> laravel::Result<()> {
let spreadsheet = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms");

let response = spreadsheet
    .batch_update(json!([
        {
            "updateSheetProperties": {
                "properties": { "sheetId": 0, "gridProperties": { "frozenRowCount": 1 } },
                "fields": "gridProperties.frozenRowCount",
            }
        },
        {
            "repeatCell": {
                "range": { "sheetId": 0, "startRowIndex": 0, "endRowIndex": 1 },
                "cell": { "userEnteredFormat": { "textFormat": { "bold": true } } },
                "fields": "userEnteredFormat.textFormat.bold",
            }
        }
    ]))
    .await?;
println!("{} replies", response.replies.len());
# Ok(())
# }
```

`request` and `drive_request` call any other endpoint of the Sheets or the Drive API, with the same credentials, retries and errors. A path is taken from the API's address, and a whole URL is used as it is:

```rust,no_run
use laravel::http::Method;
use serde_json::{Value, json};

# async fn example() -> laravel::Result<()> {
let id = "1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms";

let found: Value = laravel_google_sheets_api::request(Method::POST, format!("v4/spreadsheets/{id}/developerMetadata:search"))
    .json(json!({ "dataFilters": [{ "developerMetadataLookup": { "metadataKey": "owner" } }] }))
    .json_response()
    .await?;

// Share a spreadsheet the service account created.
laravel_google_sheets_api::drive_request(Method::POST, format!("files/{id}/permissions"))
    .json(json!({ "type": "user", "role": "writer", "emailAddress": "someone@example.com" }))
    .await?;
# Ok(())
# }
```

### Errors, retries and timeouts

Every call returns `laravel_google_sheets_api::Error`, which `?` turns into a response:

| Error | When | Response |
| --- | --- | --- |
| `Google(..)` | Google answered with an error. It holds Google's HTTP status, status name such as `NOT_FOUND`, reason such as `RATE_LIMIT_EXCEEDED`, and message | `500` |
| `Authentication { error, description, .. }` | Google's token endpoint refused, such as with `invalid_grant` for a deleted key or a revoked refresh token | `502` |
| `SpreadsheetNotFound`, `SheetNotFound` | No spreadsheet or sheet has the title or ID | `404` |
| `InvalidValues` | The values to write aren't rows of cells, or name a column the header row doesn't have | `500` |
| `Unreachable`, `TimedOut`, `UnreadableAnswer` | Google didn't answer, didn't answer within `GOOGLE_TIMEOUT`, or answered with something its API doesn't describe | `502`, `504`, `502` |
| `MissingCredentials`, `InvalidServiceAccount`, `InvalidConfig`, `ProviderNotRegistered` | The configuration is missing something or can't work | `500` |

Ask an error what Google said, or match on it:

```rust,no_run
use laravel::prelude::*;
use serde_json::json;

pub async fn add_member() -> laravel::Result<Response> {
    let appended = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms")
        .sheet("Sheet 1")
        .append([["6", "name6", "mail6"]])
        .await;

    match appended {
        Ok(response) => Ok(Json(json!({ "range": response.updates.updated_range })).into_response()),
        Err(error) if error.is_permission_denied() => Ok((
            StatusCode::FORBIDDEN,
            "Share the spreadsheet with the service account first.",
        )
            .into_response()),
        Err(error) if error.is_rate_limited() => Ok((StatusCode::SERVICE_UNAVAILABLE, "Try again in a minute.").into_response()),
        Err(error) => Err(error.into()),
    }
}
```

`error.status()`, `error.reason()` and `error.google()` give Google's details, and `is_not_found()` tells a missing spreadsheet, sheet or range apart. No error message includes a token, a key or a secret.

Google [limits](https://developers.google.com/workspace/sheets/api/limits) how many requests a project and each user make per minute, and answers `429` beyond that. When Google answers `429`, `408` or a `5xx`, or a `403` that says a rate limit was hit, or can't be reached, the request is sent again, up to `GOOGLE_RETRIES` times, after the wait Google recommends: one second, then two, then four, each with up to a second more at random, and at most 32 seconds. A `Retry-After` that asks for longer is waited for, and one that asks for more than 32 seconds ends the retries. Token requests are retried the same way. A request that ran out of time is sent again only when it is a read, since a write may have gone through.

Retried writes deserve a thought: Google may have applied an `append` that it answered with a `5xx`, so a retry can add the rows twice. Set `GOOGLE_RETRIES=0`, or read before writing, where that matters.

Each attempt may take `GOOGLE_TIMEOUT` seconds, 60 by default. Google stops working on a request after 180 seconds, so raise it for very large batches.

### More than one Google account

The functions of this crate use the application's [`Sheets`] client, which a handler can also ask for with `Inject<Sheets>`. To use other settings, such as a second service account, make a client of its own from a configuration of its own, and keep it in a [service](https://laravel.com/rust/docs/container) with a type of its own, since the provider binds `Sheets` already. Starting from the application's configuration keeps its other settings, such as the cache store and the timeout:

```rust,no_run
use laravel::config::Section;
use laravel::container::{Inject, singleton};
use laravel::prelude::*;
use laravel_google_sheets_api::{Sheets, SheetsConfig};
use serde_json::Value;

pub struct Reports(pub Sheets);

#[singleton]
async fn reports(application: Section<SheetsConfig>) -> laravel::Result<Reports> {
    let mut config = SheetsConfig::clone(&application);
    config.service_enabled = true;
    config.service_account = Some("storage/app/reports-service-account.json".to_owned());
    config.subject = None;

    Ok(Reports(Sheets::new(config)))
}

pub async fn report_rows(reports: Inject<Reports>) -> laravel::Result<Json<Vec<Vec<Value>>>> {
    let rows = reports
        .0
        .spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms")
        .sheet("Sheet 1")
        .all()
        .await?;

    Ok(Json(rows))
}
# fn main() {}
```

## Testing your application

Your tests shouldn't call Google. `laravel_google_sheets_api::fake()` answers your application's requests from spreadsheets in memory for as long as you hold it: values are read, updated, appended and cleared with Google's rules for ranges, sheets are added, renamed and deleted, spreadsheets are created and listed, and the application needs no credentials meanwhile.

Take a handler that adds a member from an API route, routed with `route.post("/members", store_member)` in your application's `api` routes:

```rust,no_run
use laravel::prelude::*;
use serde_json::json;

#[laravel::input]
pub struct NewMemberInput {
    name: String,
    mail: String,
}

pub async fn store_member(request: Request) -> laravel::Result<Response> {
    let member: NewMemberInput = request.parse()?;
    let sheet = laravel_google_sheets_api::spreadsheet("members-spreadsheet").sheet("Members");

    let count = sheet.all().await?.len();
    sheet
        .append([json!({ "id": count, "name": member.name, "mail": member.mail })])
        .await?;

    Ok((StatusCode::CREATED, Json(json!({ "id": count }))).into_response())
}
```

This test passes:

```rust,ignore
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn a_new_member_is_appended_to_the_sheet(app: Application) {
    let google = laravel_google_sheets_api::fake().with_sheet(
        "members-spreadsheet",
        "Members",
        json!([["id", "name", "mail"], ["1", "name1", "mail1"]]),
    );

    app.post("/api/members")
        .json(json!({ "name": "name2", "mail": "mail2" }))
        .await
        .assert_created();

    google.assert_appended(|range, rows| range == "'Members'" && rows == [json!([2, "name2", "mail2"])]);
    assert_eq!(google.values("members-spreadsheet", "Members").len(), 3);
}
```

Give the fake what the test needs, and check what the application did:

| Method | What it does |
| --- | --- |
| `with_sheet(spreadsheet_id, title, rows)` | A sheet with these rows, in a spreadsheet that is made when it doesn't exist |
| `with_spreadsheet(id, title)` | A spreadsheet with this title, which Drive lists and finds by title |
| `fail_next(code, message)`, `fail_always(code, message)` | Answers the next request, or every one, with Google's error for the code, such as `fail_next(429, "Quota exceeded")`. Retries happen as against Google, without waiting |
| `with_response(method, path, status, body)` | Answers a request the fake doesn't know, such as `with_response(Method::GET, "v4/spreadsheets/abc/developerMetadata/7", 200, json!({..}))` |
| `assert_updated(\|range, rows\| ..)`, `assert_appended`, `assert_cleared(\|range\| ..)` | Passes when such a write was made |
| `assert_sheet_added(title)`, `assert_sheet_deleted`, `assert_sheet_renamed(from, to)`, `assert_spreadsheet_created(title)` | Passes when the sheet or spreadsheet changed so |
| `assert_sent(\|request\| ..)`, `assert_not_sent`, `assert_sent_count(n)`, `assert_nothing_sent()` | Checks the requests themselves: method, decoded path, query and body |
| `values(spreadsheet_id, title)`, `sheet_titles(id)`, `spreadsheets()`, `requests()` | What the fake holds, and what was sent |

The fake keeps values as they were written, and reads them as Google formats them: numbers as text unless unformatted values are asked for. It doesn't calculate formulas: a formula reads as itself. A `batch_update` request other than `addSheet`, `deleteSheet`, `updateSheetProperties`, `updateSpreadsheetProperties` and `duplicateSheet` fails, and asks for its answer. The fake stops when it is dropped.

To test the requests Google receives instead, as this crate's own tests do, fake Google's endpoints with the HTTP client's [`client::fake()`](https://laravel.com/rust/docs/http-client#testing). To test against a server of your own that answers like Google, point `GOOGLE_SHEETS_URL`, `GOOGLE_DRIVE_URL` and `GOOGLE_TOKEN_URL` at it.

## Coming from the PHP package

| revolution/laravel-google-sheets | laravel-google-sheets-api |
| --- | --- |
| `SheetsServiceProvider`, `GoogleServiceProvider` | `SheetsServiceProvider` |
| `config/google.php` | `SheetsConfig` |
| `GOOGLE_APPLICATION_NAME`, `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET`, `GOOGLE_DEVELOPER_KEY`, `GOOGLE_SERVICE_ENABLED`, `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION` | The same names |
| `GOOGLE_REDIRECT` | Not needed: social login's callback is `GOOGLE_REDIRECT_URI`, or `/auth/google/callback` |
| `'scopes' => [Sheets::SPREADSHEETS, Drive::DRIVE]` | `GOOGLE_SCOPES`, which defaults to those two |
| `'access_type'`, `'prompt'` | `access_type`, `prompt` in `with_config`, which `authorize()` sends |
| `'service' => ['file' => json_decode(env(..), true)]` | The JSON itself in `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION` |
| `new GoogleApiClient($config, $userEmail)` | `with_subject(email)`, or `GOOGLE_SERVICE_ACCOUNT_SUBJECT` |
| `Sheets::spreadsheet($id)`, `Sheets::spreadsheetByTitle($title)` | `spreadsheet(id)`, `spreadsheet_by_title(title).await` |
| `->sheet('Sheet 1')`, `->sheetById($id)` | `.sheet("Sheet 1")`, `.sheet_by_id(id).await` |
| `->range('A1:B2')`, `->ranges()` | `.range("A1:B2")`, `.a1()` |
| `->majorDimension(..)`, `->valueRenderOption(..)`, `->dateTimeRenderOption(..)` | `.major_dimension(MajorDimension::Columns)` and so on |
| `->all()`, `->first()` | `.all()`, `.first()` |
| `->get()` | `.all()` |
| `->get()` then `Sheets::collection($rows->pull(0), $rows)` | `.get::<Row>()`, or `.get::<YourType>()` |
| `Sheets::collection($header, $rows)` | `collection(header, rows)` |
| `->update($values, 'USER_ENTERED')` | `.value_input_option(ValueInputOption::UserEntered).update(values)` |
| `->append($values, 'RAW', 'INSERT_ROWS')` | `.insert_data_option(InsertDataOption::InsertRows).append(values)` |
| `->clear()` | `.clear()` |
| `->sheetList()`, `->addSheet($title)`, `->deleteSheet($title)` | `.sheet_list()`, `.add_sheet(title)`, `.delete_sheet(title)` |
| `->spreadsheetProperties()`, `->sheetProperties()` | `spreadsheet.properties()`, `sheet.properties()` |
| `Sheets::spreadsheetList()` | `spreadsheet_list()` |
| `Sheets::setAccessToken($token)`, `Sheets::getAccessToken()` | `with_token(token)`, `access_token()` |
| `use GoogleSheets;` with `sheetsAccessToken()` on a user model | `impl GoogleSheets` with `sheets_access_token()` |
| `Sheets::getService()->spreadsheets->batchUpdate(..)` | `spreadsheet.batch_update(..)` |
| `Sheets::getService()->spreadsheets_values->batchGet(..)` and the other values methods | `batch_get(..)`, `batch_update_values()`, `batch_clear(..)` |
| `Sheets::getService()`, `Sheets::getDriveService()` for anything else | `request(..)`, `drive_request(..)` |
| `Sheets::setService(..)`, `Sheets::setDriveService(..)` | `Sheets::new(config)` |
| `Sheets::shouldReceive(..)` in tests | `fake()` |

Some things work differently:

- `get` gives the rows keyed by the header row, which is what the PHP package recommends doing with its `get()`. `all` gives the rows as they are.
- `update` writes with `spreadsheets.values.update`, and answers with its `UpdateValuesResponse`; the PHP package sends a batch of one. `add_sheet` answers with the new sheet's properties.
- Keyed rows to append are matched to the header row by name, and a name the header row doesn't have is refused; the PHP package writes it after the last column. `0` and `false` are written as they are; the PHP package writes them as empty cells.
- `collection` leaves out cells to the right of the header row, where the PHP package throws an error.
- Sheet titles are written in quotes in A1 notation, as Google asks for titles with spaces.
- `spreadsheet_list` reads every page and leaves out spreadsheets in the trash; the PHP package reads the first page, trash included. `spreadsheet_by_title` asks Drive for the title, and fails when no spreadsheet has it.
- `delete_sheet` and `rename_sheet` fail with `Error::SheetNotFound` for a title no sheet has.
- A token given with `with_token` is used even when the service account is enabled; Google's PHP client prefers the service account then.
- Requests are retried as Google recommends, and each attempt has a timeout. Google's PHP client doesn't retry unless configured to.
- Tokens are kept in the cache, and users' refreshed tokens are given to `on_refresh` and the `TokenRefreshed` event.

Not carried over: macros (write a function that takes a `Sheet`, or a trait of your own), the magic properties and methods that reach `Google\Service\Sheets` (`batch_update` and `request` do what they did), `Conditionable`'s `when` (Rust has `if`), the Google client's other `config` options, such as P12 keys, the `google-config` file to publish (the configuration is code), swapping in `pulkitjalan/google-apiclient`, other Google services through `Google::make()` (`request` with a whole URL reaches other Google APIs with the same credentials, when the scopes allow), and application default credentials of the `external_account` and `impersonated_service_account` types.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run the client inside a booted Laravel Rust application, with Google's endpoints faked:

```shell
cargo test -p laravel-google-sheets-api
cargo clippy -p laravel-google-sheets-api --all-targets -- -D warnings
```

The crate has not been run against Google's own service. What it sends was checked against a local stand-in built from Google's discovery documents for the Sheets API v4 and the Drive API v3 and from Google's client libraries: the token endpoint with signed assertions and refresh tokens, the metadata server, the values and spreadsheets endpoints this crate calls, Drive's file list, and Google's errors, rate limits and server errors. If Google answers something differently from what you expect, please open an issue.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

[`Sheets`]: https://docs.rs/laravel-google-sheets-api/latest/laravel_google_sheets_api/struct.Sheets.html
[`Row`]: https://docs.rs/laravel-google-sheets-api/latest/laravel_google_sheets_api/struct.Row.html
[`AccessToken`]: https://docs.rs/laravel-google-sheets-api/latest/laravel_google_sheets_api/struct.AccessToken.html
