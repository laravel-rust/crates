# Streaming zip downloads for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-zipstream.svg)](https://crates.io/crates/laravel-zipstream)
[![Documentation](https://docs.rs/laravel-zipstream/badge.svg)](https://docs.rs/laravel-zipstream)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Build a zip file in a [Laravel Rust](https://laravel.com/rust) handler and send it while it is being made. Files come from the local file system, your storage disks, URLs, or data you already hold. Nothing is written to a temporary file first, and a zip of any size takes a small, fixed amount of memory.

```rust,no_run
use laravel_zipstream::Zip;

pub async fn download() -> Zip {
    Zip::create("package.zip")
        .add("/path/to/Some File.pdf")
        .add_as("/path/to/data.xlsx", "Export.xlsx")
        .add_from_disk("s3", "reports/q3.pdf")
        .add_url("https://example.com/logo.png")
        .add_raw("Hello world", "hello.txt")
}
```

This is a community package. It isn't affiliated with, or endorsed by, Laravel.

It is the Laravel Rust counterpart of [stechstudio/laravel-zipstream](https://github.com/stechstudio/laravel-zipstream) for PHP, and keeps that package's method names and environment variables where it can. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Compression](#compression)
    - [Files with the same name](#files-with-the-same-name)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Local files](#local-files)
    - [Files on storage disks](#files-on-storage-disks)
    - [Files from URLs](#files-from-urls)
    - [Raw data](#raw-data)
    - [Checking files before the download starts](#checking-files-before-the-download-starts)
    - [Download size and progress](#download-size-and-progress)
    - [Saving a zip instead of sending it](#saving-a-zip-instead-of-sending-it)
    - [Streaming it yourself](#streaming-it-yourself)
- [File names](#file-names)
- [Large zips and compatibility](#large-zips-and-compatibility)
- [Errors](#errors)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-zipstream@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later

## Installation

Add the crate to your application:

```shell
cargo add laravel-zipstream
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_zipstream::ZipstreamServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ZipstreamServiceProvider);
        })
}
```

The provider reads the package's settings from the environment and checks them when your application starts, so a mistyped value stops a deploy instead of surprising you on the first download. Without the provider the package still works, with the defaults below.

## Configuration

### Compression

Files are stored in the zip as they are, without compression. That is the right choice for files that are already compressed, such as images, video, PDFs and Office documents, and it lets a download [announce its size](#download-size-and-progress). To compress files instead, set the method in your `.env` file:

```ini
# store or deflate
ZIPSTREAM_COMPRESSION_METHOD=deflate
```

| Variable | Default | What it sets |
| --- | --- | --- |
| `ZIPSTREAM_COMPRESSION_METHOD` | `store` | `store` keeps files as they are. `deflate` compresses them. |
| `ZIPSTREAM_CONFLICT_STRATEGY` | `skip` | What happens when two files are added under [the same name](#files-with-the-same-name) |

Deflate makes text, CSV and JSON files several times smaller, at the cost of processor time while the zip is sent.

One zip can differ from the default:

```rust,no_run
use laravel_zipstream::{Compression, Zip};

pub async fn logs() -> Zip {
    Zip::create("logs.zip")
        .add("storage/logs/laravel.log")
        .compression(Compression::Deflate)
}
```

### Files with the same name

A zip can't usefully hold two files with one name, so the package settles them before it writes anything. Names are compared without regard to letter case, because the zip may be opened on a file system that ignores it.

```ini
# skip, replace or rename
ZIPSTREAM_CONFLICT_STRATEGY=rename
```

| Value | What happens |
| --- | --- |
| `skip` | The first file is kept and later ones are left out. This is the default. |
| `replace` | The last file added is kept. |
| `rename` | Every file is kept, and later ones are numbered: `report.pdf`, `report_1.pdf`, `report_2.pdf`. |

One zip can choose for itself with `.conflicts(Conflict::Rename)`.

A value the package doesn't know, in either variable, stops the application from starting with a message that names the variable.

### Changing the configuration in code

`ZipstreamConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_zipstream::{Compression, Conflict, ZipstreamConfig, ZipstreamServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ZipstreamServiceProvider);
        })
        .with_config(|config, _| {
            let zips = config.section_mut::<ZipstreamConfig>();

            zips.compression = Compression::Deflate;
            zips.conflicts = Conflict::Rename;
        })
}
```

## Usage

`Zip` is a response. Return one from a handler and the browser downloads it under the name you gave it:

```rust,no_run
use laravel_zipstream::Zip;

pub async fn download() -> Zip {
    Zip::create("package.zip")
        .add("storage/app/manual.pdf")
        .add_raw("Thanks for your order.", "README.txt")
}
```

Files go into the zip in the order you add them. Nothing is read when you add a file. Each one is opened when the download reaches it, so memory use stays flat however many files there are and however large they are.

A zip is often built from a query or a loop:

```rust,no_run
use laravel_zipstream::Zip;

pub async fn invoices() -> Zip {
    let mut zip = Zip::create("invoices.zip");

    for number in 1040..=1042 {
        zip = zip.add_from_disk_as(
            "s3",
            format!("invoices/{number}.pdf"),
            format!("Invoice {number}.pdf"),
        );
    }

    zip
}
```

### Local files

`add` takes a path on the machine your application runs on and names the file after the last part of the path. `add_as` names it yourself, and a name with slashes puts the file in folders. `add_all` adds a list of paths:

```rust,no_run
use laravel_zipstream::Zip;

pub async fn download() -> Zip {
    Zip::create("package.zip")
        // Some File.pdf
        .add("/path/to/Some File.pdf")
        // logs/today.txt
        .add_as("/var/log/app.log", "logs/today.txt")
        .add_all(["/path/to/a.jpg", "/path/to/b.jpg"])
}
```

### Files on storage disks

`add_from_disk` reads from any [storage disk](https://laravel.com/rust/docs/filesystem) your application has configured, S3-compatible buckets included. The file is streamed from the disk into the zip, so it never has to fit in memory or touch the local disk:

```rust,no_run
use laravel_zipstream::Zip;

pub async fn download() -> Zip {
    Zip::create("package.zip")
        // q3.pdf
        .add_from_disk("s3", "reports/2026/q3.pdf")
        // Reports/Third quarter.pdf
        .add_from_disk_as("s3", "reports/2026/q3.pdf", "Reports/Third quarter.pdf")
        // From the default disk
        .add_from_default_disk("avatars/1.png")
}
```

### Files from URLs

`add_url` downloads a file while the zip is written and passes it straight through. The file is named after the last part of the URL's path, or by you with `add_url_as`:

```rust,no_run
use laravel_zipstream::Zip;

pub async fn download() -> Zip {
    Zip::create("package.zip")
        // logo.png
        .add_url("https://example.com/assets/logo.png?v=2")
        .add_url_as("https://example.com/download?id=7", "Manual.pdf")
}
```

Requests go through Laravel's [HTTP client](https://laravel.com/rust/docs/http-client), so your application's client configuration applies and `client::fake()` works in tests. The client's timeout counts per chunk while a body streams, so a large download isn't cut off for taking long.

### Raw data

`add_raw` adds a file from data you already hold: a string, a `Vec<u8>` or `Bytes`. The contents come first and the name second:

```rust,no_run
use laravel_zipstream::Zip;

pub async fn export() -> Zip {
    let csv = String::from("name,email\nTaylor,taylor@example.com\n");

    Zip::create("export.zip").add_raw(csv, "users.csv")
}
```

### Checking files before the download starts

A response has already begun by the time a zip is written. If a file turns out to be missing halfway through, all the package can do is cut the download short, which the browser shows as a failed download.

Call `checked` to find out first. It looks up every local file and every file on a disk, and returns an error before anything is sent:

```rust,no_run
use laravel_zipstream::Zip;

pub async fn download() -> laravel::Result<Zip> {
    Zip::create("package.zip")
        .add("/path/to/report.pdf")
        .add_from_disk("s3", "reports/q3.pdf")
        .checked()
        .await
}
```

Handle the error yourself to show a page of your own, or return it and let Laravel render it. URLs aren't requested until the zip is written, so `checked` can't vouch for them.

### Download size and progress

A zip that has been `checked` knows how big it will be, as long as its files are stored rather than compressed and none of them is a URL. The download then carries a `Content-Length` header, and the browser shows a progress bar and the time left instead of a spinner.

`predicted_size` gives you the number:

```rust,no_run
use laravel_zipstream::Zip;

pub async fn download() -> laravel::Result<Zip> {
    let zip = Zip::create("package.zip")
        .add("/path/to/video.mp4")
        .checked()
        .await?;

    if let Some(bytes) = zip.predicted_size() {
        tracing::info!(bytes, "Sending package.zip");
    }

    Ok(zip)
}
```

If a file changes size between the check and the download, the announced size would be wrong, so the download fails with `Error::SizeChanged` instead of delivering a broken zip.

### Saving a zip instead of sending it

`save_to` writes the zip into a folder on the local file system, and `save_to_disk` into a folder on a storage disk. Both name the file after the zip and return where it went:

```rust,no_run
use laravel_zipstream::Zip;

pub async fn archive() -> laravel::Result<()> {
    // /exports/2026/package.zip
    let path = Zip::create("package.zip")
        .add("/path/to/report.pdf")
        .save_to("/exports/2026")
        .await?;

    // exports/package.zip on the s3 disk
    let key = Zip::create("package.zip")
        .add("/path/to/report.pdf")
        .save_to_disk("s3", "exports")
        .await?;

    tracing::info!("Saved {} and {key}", path.display());

    Ok(())
}
```

This works in a queued job or a console command as well as a handler.

### Streaming it yourself

`into_stream` hands you the zip as a stream of `Bytes` chunks, for a destination this package doesn't know about. The stream ends with an error if a file can't be read to its end:

```rust,no_run
use laravel::stream::TryStreamExt;
use laravel_zipstream::Zip;

pub async fn size_of(zip: Zip) -> laravel::Result<u64> {
    let mut chunks = std::pin::pin!(zip.into_stream());
    let mut bytes = 0;

    while let Some(chunk) = chunks.try_next().await? {
        bytes += chunk.len() as u64;
    }

    Ok(bytes)
}
```

A zip can also carry a comment, which unzip tools show: `.comment("Exported on 5 December")`.

## File names

Names are cleaned as files are added, so that a zip can't write outside the folder it is unpacked in:

- Backslashes become forward slashes, which is what zip paths use.
- Leading slashes, drive letters, `.` and `..` are dropped: `/exports/../Export.xlsx` becomes `exports/Export.xlsx`.
- A name with nothing left, or one longer than the 65,535 bytes a zip allows, fails the zip with `Error::InvalidName`.

Names are stored in UTF-8 and flagged as such, so accents and non-Latin scripts survive. Unlike the PHP package, names aren't converted to ASCII.

## Large zips and compatibility

A zip is written in the classic zip format, which every zip tool understands. The Zip64 extension is used only where the classic format runs out, and only for the parts that need it: a file of 4 GiB or more, files that start beyond the first 4 GiB of the zip, or 65,535 files or more. There is nothing to switch on.

Because a file's checksum isn't known until the file has been read, each file is followed by a data descriptor that holds it. Tools that read a zip from its directory handle that, which is nearly all of them. The test suite reads every zip back with an independent reader, and this release was also checked with Info-ZIP `unzip`, Python's `zipfile` and Java's `ZipFile`, including zips of more than 4 GiB.

The exception is a program that reads a zip front to back as a stream, without the directory. Java's `ZipInputStream` is the common one, and it rejects a stored file that has a data descriptor. If your zips are consumed that way, use `deflate`, which such readers accept.

File times are written in UTC, as Laravel keeps them, along with a Unix timestamp that `unzip` and similar tools use to restore the exact time.

## Errors

Building a zip fails with `laravel_zipstream::Error`:

| Error | When |
| --- | --- |
| `NotAFile` | A local path doesn't exist, can't be read, or is a folder |
| `NotLocal` | A URL was passed to `add`. Use `add_url`, or `add_from_disk` for a disk |
| `InvalidName` | A name is empty once cleaned, or too long |
| `DownloadRefused` | A URL answered with an error status |
| `DownloadFailed` | A URL couldn't be reached, or its download broke off |
| `SizeChanged` | A file changed size after the download announced the size of the zip |

A file missing from a storage disk fails with the disk's own error.

URLs often carry a signature in their query string, so the two download errors name the URL without its query string, and the HTTP client's own error, which includes the full URL, never reaches your logs.

Without `checked`, these errors surface while the response is being sent. Laravel reports the error and ends the response early, and the browser marks the download as failed.

## Testing your application

Laravel's test helpers cover a download route. `assert_download` checks the file name, and a faked disk stands in for the real one:

```rust,ignore
use laravel::storage;
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_package_downloads(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("s3")?;
    disk.put("reports/q3.pdf", "quarterly report").await?;

    app.get("/package")
        .await
        .assert_ok()
        .assert_download("package.zip")
        .assert_header("content-type", "application/zip");

    Ok(())
}
```

To check what is inside a zip, collect it with `into_stream` and open it with a zip reader such as the [zip](https://crates.io/crates/zip) crate. Add it under `[dev-dependencies]`:

```rust,ignore
use std::io::{Cursor, Read};

use laravel::stream::TryStreamExt;
use laravel::testing::prelude::*;
use laravel_zipstream::Zip;

#[laravel::test]
async fn the_export_holds_the_users(_app: Application) -> laravel::Result<()> {
    let zip = Zip::create("export.zip").add_raw("name,email\n", "users.csv");

    let mut chunks = std::pin::pin!(zip.into_stream());
    let mut bytes = Vec::new();
    while let Some(chunk) = chunks.try_next().await? {
        bytes.extend_from_slice(&chunk);
    }

    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut users = String::new();
    archive.by_name("users.csv").unwrap().read_to_string(&mut users).unwrap();

    assert_eq!(users, "name,email\n");

    Ok(())
}
```

For files added by URL, fake the HTTP client: `client::fake().with("example.com/*", "contents")`.

## Coming from the PHP package

| PHP | Rust |
| --- | --- |
| `Zip::create("package.zip", $files)` | `Zip::create("package.zip").add_all(files)` |
| `->add($path)` | `.add(path)` |
| `->add($path, $zipPath)` | `.add_as(path, name)` |
| `->add("https://...")` | `.add_url(url)` or `.add_url_as(url, name)` |
| `->add("s3://bucket/key")` | `.add_from_disk("s3", "key")`, with the bucket set up as a disk |
| `->addRaw($contents, $zipPath)` | `.add_raw(contents, name)` |
| `->addFromDisk($disk, $path, $zipPath)` | `.add_from_disk(disk, path)` or `.add_from_disk_as(disk, path, name)` |
| `->saveTo($folder)` | `.save_to(folder).await?` |
| `->saveToDisk($disk, $folder)` | `.save_to_disk(disk, folder).await?` |
| `ZIPSTREAM_COMPRESSION_METHOD` | The same variable |
| `ZIPSTREAM_CONFLICT_STRATEGY` | The same variable |
| `ZIPSTREAM_PREDICT_SIZE` | Call `.checked().await?` to send a size, or don't |
| `ZIPSTREAM_ASCII_FILENAMES` | Not needed: names are kept as given, in UTF-8 |
| `ZIPSTREAM_CASE_INSENSITIVE_CONFLICTS` | Not needed: names are always compared without case |

Some things work differently:

- A URL passed to `add` is an error that tells you to use `add_url`. One method per kind of source keeps a typo in a path from turning into an HTTP request.
- The size of a download is worked out by `checked`, because looking files up takes an `await`. A zip that holds a URL is sent without a size.
- Zip64 isn't a setting. It is used when a zip needs it and not otherwise.

Not in this version: `cache` and `cacheToDisk` (save the zip with `save_to`, then serve the file), the `ZipStreaming` and `ZipStreamed` events, `setFilesize`, and custom file types through `Zip::extend`.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests build zips inside a booted Laravel Rust application, with disks and the HTTP client faked, and read them back with the `zip` crate:

```shell
cargo test -p laravel-zipstream
cargo clippy -p laravel-zipstream --all-targets -- -D warnings
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
