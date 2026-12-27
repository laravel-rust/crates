# Chunked uploads for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-chunk-upload.svg)](https://crates.io/crates/laravel-chunk-upload)
[![Documentation](https://docs.rs/laravel-chunk-upload/badge.svg)](https://docs.rs/laravel-chunk-upload)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

A browser can't be trusted to send a 2 GB video in one request, so upload libraries cut the file into chunks and send them one request at a time. This package is the server's half for a [Laravel Rust](https://laravel.com/rust) application. It takes each chunk, works out which library sent it and where the chunk belongs, and puts the file together when the last chunk arrives, without ever holding the file in memory:

```rust,no_run
use laravel::prelude::*;
use serde_json::json;

pub async fn store(request: Request) -> laravel::Result<Json<serde_json::Value>> {
    let save = laravel_chunk_upload::receive(&request).await?;

    // Every chunk has arrived: keep the file.
    if let Some(file) = save.file() {
        let path = file.store("uploads").await?;

        return Ok(Json(json!({
            "path": path,
            "name": file.client_name(),
            "mime_type": file.content_type(),
        })));
    }

    // More chunks are on their way: say how far along the upload is.
    Ok(Json(json!({ "done": save.percentage() })))
}
```

That one handler serves [Resumable.js](#resumablejs), [Flow.js](#flowjs), [Dropzone](#dropzone), [jQuery File Upload](#jquery-file-upload), [Plupload](#plupload), [simple-uploader.js](#simple-uploaderjs) and [ng-file-upload](#ng-file-upload), and a file small enough to arrive in one request. Chunks may arrive in any order and several at a time, an upload that was cut off can carry on where it stopped, and uploads nobody finished are cleared away.

This is a community package. It isn't affiliated with, or endorsed by, Laravel or any of the upload libraries.

It is the Laravel Rust counterpart of [pion/laravel-chunk-upload](https://github.com/pionl/laravel-chunk-upload) for PHP. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Where chunks are kept](#where-chunks-are-kept)
    - [Telling visitors apart](#telling-visitors-apart)
    - [Limits](#limits)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Receiving chunks](#receiving-chunks)
    - [What the browser hears back](#what-the-browser-hears-back)
    - [Keeping the finished file](#keeping-the-finished-file)
    - [Carrying on an upload that was cut off](#carrying-on-an-upload-that-was-cut-off)
    - [A key of your own](#a-key-of-your-own)
    - [Validating the upload, or another field name](#validating-the-upload-or-another-field-name)
    - [Several files in one request](#several-files-in-one-request)
    - [The CSRF token](#the-csrf-token)
- [Browser libraries](#browser-libraries)
- [Handlers of your own](#handlers-of-your-own)
- [Clearing old chunks](#clearing-old-chunks)
- [Errors](#errors)
- [Security](#security)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-chunk-upload@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- A local [disk](https://laravel.com/rust/docs/filesystem) to keep the chunks on. Every new application has one, called `local`. The finished file can go to any disk, S3 included.

## Installation

Add the crate to your application:

```shell
cargo add laravel-chunk-upload
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_chunk_upload::ChunkUploadServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ChunkUploadServiceProvider);
        })
}
```

The provider reads the `CHUNK_UPLOAD_*` settings, adds the [`uploads:clear`](#clearing-old-chunks) command, and has your [scheduler](https://laravel.com/rust/docs/scheduling) run it every hour. It also checks, when your application starts, that the chunks have a local disk to wait on.

The package adds no routes. The upload route is yours, with your own middleware, so [write the handler](#receiving-chunks) next.

## Configuration

The package works without any configuration. These variables change its defaults in your `.env` file:

```ini
CHUNK_UPLOAD_DISK=local
CHUNK_UPLOAD_DIRECTORY=chunks
CHUNK_UPLOAD_MAX_FILE_SIZE=2048
CHUNK_UPLOAD_MAX_CHUNKS=10000
CHUNK_UPLOAD_USE_SESSION=true
CHUNK_UPLOAD_USE_BROWSER=false
CHUNK_UPLOAD_CLEAR_AFTER=180
CHUNK_UPLOAD_SCHEDULE=true
CHUNK_UPLOAD_SCHEDULE_CRON="25 * * * *"
CHUNK_UPLOAD_LOGGING_ENABLED=false
```

| Variable | Default | What it sets |
| --- | --- | --- |
| `CHUNK_UPLOAD_DISK` | `local` | The disk that keeps the chunks. It has to be a local disk |
| `CHUNK_UPLOAD_DIRECTORY` | `chunks` | The folder on that disk |
| `CHUNK_UPLOAD_MAX_FILE_SIZE` | `2048` | The largest file an upload may add up to, in megabytes. `0` for no limit |
| `CHUNK_UPLOAD_MAX_CHUNKS` | `10000` | The most chunks one file may be cut into |
| `CHUNK_UPLOAD_USE_SESSION` | `true` | Keeps each visitor's chunks apart by their session |
| `CHUNK_UPLOAD_USE_BROWSER` | `false` | Keeps them apart by IP address and browser |
| `CHUNK_UPLOAD_CLEAR_AFTER` | `180` | How many minutes an upload may go without a new chunk before `uploads:clear` deletes it |
| `CHUNK_UPLOAD_SCHEDULE` | `true` | `false` stops the scheduler from running `uploads:clear` |
| `CHUNK_UPLOAD_SCHEDULE_CRON` | `25 * * * *` | When the scheduler runs it, as a cron expression in UTC |
| `CHUNK_UPLOAD_LOGGING_ENABLED` | `false` | Logs each stored chunk and each finished file at the `info` level |

### Where chunks are kept

Chunks wait in the `chunks` folder of your `local` disk, which is `storage/app/private/chunks` in a new application. They are written the moment they arrive and the file is put together on the spot, which is why the disk has to be a local one. The finished file is a different matter: [store it](#keeping-the-finished-file) on any disk you like.

A `CHUNK_UPLOAD_DISK` that isn't a local disk, or a `CHUNK_UPLOAD_DIRECTORY` that isn't a plain folder on it, stops your application at startup with an error that names the variable.

Storing the finished file on the same disk as the chunks renames it into place, however large it is. That is the reason the chunk folder lives on a disk rather than in a temporary directory. On a server with several machines, the chunk disk has to be storage they all share, or the load balancer has to keep a visitor on one machine.

### Telling visitors apart

Two people may upload `video.mp4` at the same moment, and each has to get their own file back. By default a visitor's chunks are kept under their session, so the browser library has to send cookies, which every library does for requests to your own site.

The session has to be there before the first chunk leaves. It is when the page with the uploader comes from one of your `web` routes, because loading the page starts it. A page that doesn't, such as a static file in `public`, starts its session with the upload itself, and a library that sends several chunks at once can then start several, one for each of its first requests. Every chunk is accepted and the file never comes together. Serve the page from a `web` route, or tell visitors apart another way.

A route without a session, such as one in the `api` group, falls back to the visitor's IP address and browser. Two people behind one office address with the same browser version would share chunks, so on those routes pass [a key of your own](#a-key-of-your-own). Set `CHUNK_UPLOAD_USE_SESSION=false` and `CHUNK_UPLOAD_USE_BROWSER=true` to use the address and browser everywhere, for a client that keeps no cookies.

### Limits

`CHUNK_UPLOAD_MAX_FILE_SIZE` caps what an upload may add up to. A library that announces the file's size is turned away at the first chunk, and one that doesn't is turned away as soon as its chunks pass the limit. Either way the answer is a `413`, and the chunks are deleted.

One request is a different limit, and it is Laravel's: a form with uploads may be up to 16 MB. Keep the library's chunk size under that, or give the upload route a larger limit with the [`LimitUploads`](https://laravel.com/rust/docs/middleware#body-size) middleware:

```rust,no_run
use laravel::Application;
use laravel::http::middleware::LimitUploads;
# use laravel::prelude::*;
# async fn store(request: Request) -> laravel::Result<String> { Ok(String::new()) }

# let _ =
Application::configure().with_routing(|routing, _| {
    routing.web(|route| {
        route.post("/upload", store).middleware(LimitUploads::megabytes(64));
    });
});
```

Resumable.js, Flow.js and simple-uploader.js don't send a short last chunk. They add what is left over to the chunk before it, so their last chunk can be almost twice the chunk size. With the default limit, keep their `chunkSize` under 8 MB.

### Changing the configuration in code

`ChunkUploadConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use std::time::Duration;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_chunk_upload::{ChunkUploadConfig, ChunkUploadServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ChunkUploadServiceProvider);
        })
        .with_config(|config, _| {
            let uploads = config.section_mut::<ChunkUploadConfig>();

            uploads.max_file_size = Some(10 * 1024 * 1024 * 1024);
            uploads.clear_after = Duration::from_secs(24 * 60 * 60);
            uploads.naming.session = false;
            uploads.naming.browser = true;
        })
}
```

## Usage

### Receiving chunks

Write one handler, and route the library's `POST` requests to it:

```rust,no_run
// src/handlers/uploads.rs
use laravel::prelude::*;
use serde_json::json;

pub async fn store(request: Request) -> laravel::Result<Json<serde_json::Value>> {
    let save = laravel_chunk_upload::receive(&request).await?;

    if let Some(file) = save.file() {
        let path = file.store("uploads").await?;

        return Ok(Json(json!({ "path": path, "name": file.client_name() })));
    }

    Ok(Json(json!({ "done": save.percentage() })))
}
```

```rust,no_run
// src/app.rs
# use laravel::prelude::*;
# mod uploads { use laravel::prelude::*; pub async fn store(request: Request) -> laravel::Result<String> { Ok(String::new()) } }
# let _ =
Application::configure().with_routing(|routing, _| {
    routing.web(|route| {
        route.get("/upload", laravel_chunk_upload::test_chunk);
        route.post("/upload", uploads::store);
    });
});
```

`receive` finds the uploaded file in the request's `file` field, or in `files[]`, asks each [handler](#browser-libraries) whether the request is one of its library's chunks, and keeps the chunk. What you get back is a `Save`:

| | |
| --- | --- |
| `save.is_finished()` | Whether the whole file has arrived |
| `save.file()` | The whole file, once it has. `save.into_file()` hands it over to keep |
| `save.percentage()` | How much of the file has arrived, from 0 to 100. It is 100 exactly when the file is finished |
| `save.handler()` | Which library sent the request: `resumable`, `flow`, `dropzone`, `content-range`, `plupload`, `simple-uploader`, `ng-file-upload`, or `single` for a file that came in one request |
| `save.chunk()` | Which chunk the request carried: its `position` (chunk 3 of 5, or bytes 0 to 999,999 of 3,500,000), and `is_first()` and `is_last()` |
| `save.is_chunked()` | Whether the request carried a chunk rather than a whole file |

A request that isn't a chunk at all is a complete file straight away. Libraries send small files that way, and so does a plain `<form>`, so the same handler takes both.

Numbered chunks may arrive in any order and several at a time. The file is finished by whichever request brings the last missing chunk, which need not be the chunk with the highest number.

The `GET` route is for libraries that ask which chunks have arrived before they send them. [Carrying on an upload that was cut off](#carrying-on-an-upload-that-was-cut-off) explains it. Leave it out if you don't use one of those.

### What the browser hears back

The answer is yours to write. The libraries only look at the status: `200` means the chunk arrived. The examples here answer `{"done": 40}` while chunks are coming and the stored file's details at the end, and the [library snippets](#browser-libraries) below read exactly that.

When a library uploads several chunks at once, the request that completes the file may not be the last one the browser sent. So read the final answer from whichever response has it, as the snippets do, rather than from the last response.

A chunk that is [skipped because the server already has it](#carrying-on-an-upload-that-was-cut-off) is never uploaded, so the library has no answer for it, only the empty reply to its question. Code that reads every chunk's answer has to expect that, as the snippets do.

### Keeping the finished file

A finished file is a `ReceivedFile`, which reads like Laravel's [`UploadedFile`](https://laravel.com/rust/docs/requests#files):

```rust,no_run
# async fn example(file: laravel_chunk_upload::ReceivedFile, user_id: u64) -> laravel::Result<()> {
// On the default disk, under a random name with an extension to match the contents.
let path = file.store("videos").await?;

// On another disk.
let path = file.store("videos").disk("s3").await?;

// Under a name you choose.
let extension = file.extension().unwrap_or("bin");
let path = file.store_as("videos", format!("{user_id}.{extension}")).await?;
# Ok(()) }
```

`store` and `store_as` return the file's path on the disk, to save in your database. They move the file out of the chunk folder, so call one of them once. A local destination on the chunk disk is a rename. Any other disk receives the file as a stream, which for a large file and a remote disk takes a while, so consider answering the browser first and moving the file in a [queued job](https://laravel.com/rust/docs/queues) that reads it from `file.path()`.

| | |
| --- | --- |
| `file.client_name()` | The file's name on the visitor's computer, without any directory |
| `file.client_extension()` | The extension of that name |
| `file.content_type()`, `file.extension()` | What the file is, read from its first bytes: `video/mp4` and `mp4`. `None` for a format that isn't recognized, plain text included |
| `file.client_content_type()` | What the browser said it is. Many libraries send every chunk as `application/octet-stream` |
| `file.size()` | Its size in bytes |
| `file.path()` | Where it is now: in the chunk folder, or in Laravel's temporary file if it came in one request |
| `file.move_to(path)` | Moves it to any path on the machine, creating the directories on the way |
| `file.bytes()` | Its contents, in memory. Rarely what you want for a chunked upload |
| `file.delete()` | Throws it away |
| `file.is_assembled()` | Whether it was put together from chunks |

> [!WARNING]
> The visitor chooses `client_name` and `client_content_type`. Never use the client name as a path or a file name, and decide what a file is from `content_type()`, which reads the bytes.

A file you neither store, move nor delete stays in the chunk folder, and `uploads:clear` deletes it once it is old enough.

### Carrying on an upload that was cut off

Resumable.js, Flow.js and simple-uploader.js can ask the server which chunks it has before they upload anything. They send a `GET` request for each chunk, and skip the chunk when the answer is `200`. So when a page is reloaded or a connection drops halfway through a large file, choosing the file again sends only what is missing.

`test_chunk` is that answer as a route handler: `200` when the chunk has arrived, `204` when it hasn't. Route the library's `GET` requests to it, next to the `POST` route:

```rust,no_run
# use laravel::prelude::*;
# async fn store(request: Request) -> laravel::Result<String> { Ok(String::new()) }
# let _ =
# Application::configure().with_routing(|routing, _| {
#     routing.web(|route| {
route.get("/upload", laravel_chunk_upload::test_chunk);
route.post("/upload", store);
#     });
# });
```

The chunks wait for [three hours](#clearing-old-chunks) after the last one arrived, so that is how long a visitor has to come back. An upload is found again only by the visitor who started it: the same session, and the same [key](#a-key-of-your-own) if you use one.

For anything `test_chunk` doesn't do, `probe` answers the same question as a `bool`:

```rust,no_run
use laravel::prelude::*;

pub async fn test(request: Request) -> laravel::Result<StatusCode> {
    let arrived = laravel_chunk_upload::probe(&request).await?;

    Ok(if arrived { StatusCode::OK } else { StatusCode::NO_CONTENT })
}
```

### A key of your own

`key` keeps the chunks under a key you choose, on top of the session. Chunks sent with one key can never complete, or be completed by, chunks sent with another:

```rust,no_run
use laravel::prelude::*;
# use serde_json::json;
# #[derive(Clone)] struct User { id: i64 }
# impl User { fn current() -> Self { Self { id: 1 } } }

pub async fn store(request: Request) -> laravel::Result<Json<serde_json::Value>> {
    # let user = User::current();
    let save = laravel_chunk_upload::receive(&request).key(user.id).await?;

    // ...
    # Ok(Json(json!({ "done": save.percentage() })))
}

pub async fn test(request: Request) -> laravel::Result<StatusCode> {
    # let user = User::current();
    let arrived = laravel_chunk_upload::probe(&request).key(user.id).await?;

    Ok(if arrived { StatusCode::OK } else { StatusCode::NO_CONTENT })
}
```

Use it on routes without a session, where the signed-in user or the API token is a better way to tell uploads apart than an IP address. Use it too when one visitor may upload two files with the same name at once to different places, such as two projects: the project's ID makes them two uploads. Pass the same key to `probe` as to `receive`.

### Validating the upload, or another field name

`receive` looks in `file` and `files[]`, the names the libraries use. To receive a file from another field, or to run Laravel's [validation](https://laravel.com/rust/docs/validation) first, read the form yourself and hand over the file:

```rust,no_run
use laravel::http::UploadedFile;
use laravel::prelude::*;

#[laravel::input]
#[validate(authenticated)]
pub struct UploadVideo {
    #[validate(required)]
    video: UploadedFile,
    #[validate(max_length(255))]
    title: Option<String>,
}

pub async fn store(request: Request) -> laravel::Result<String> {
    let form: UploadVideo = request.validate().await?;
    let save = laravel_chunk_upload::receive(&request).file(&form.video).await?;

    Ok(format!("{}%", save.percentage()))
}
```

Rules that look at a file's contents or size, such as `image` or `max_kilobytes`, see one chunk at a time, so check those on the finished file instead: `file.content_type()` and `file.size()`.

### Several files in one request

Receive each file on its own:

```rust,no_run
use laravel::http::UploadedFile;
use laravel::prelude::*;

#[laravel::input]
#[validate(anyone)]
pub struct Gallery {
    #[validate(required)]
    photos: Vec<UploadedFile>,
}

pub async fn store(request: Request) -> laravel::Result<Json<Vec<String>>> {
    let form: Gallery = request.validate().await?;
    let mut paths = Vec::new();

    for photo in &form.photos {
        let save = laravel_chunk_upload::receive(&request).file(photo).await?;

        if let Some(file) = save.file() {
            paths.push(file.store("gallery").await?);
        }
    }

    Ok(Json(paths))
}
```

### The CSRF token

A `POST` route in the `web` group needs the session's [CSRF token](https://laravel.com/rust/docs/csrf). Put it in the page, and have the library send it as a header:

```html
<meta name="csrf-token" content="{{ csrf_token() }}">
```

```js
const token = document.querySelector('meta[name="csrf-token"]').content;
// Every library has a `headers` option: { 'X-CSRF-TOKEN': token }
```

A request that needs the token and comes without it gets a `403`, with the header `X-CSRF-Error: token-mismatch`. Routes in the `api` group have no session and need no token. They have no session to tell visitors apart either, so give them [a key of your own](#a-key-of-your-own).

## Browser libraries

Each snippet uploads to the handler from [Receiving chunks](#receiving-chunks) and reads its answers. `token` is the [CSRF token](#the-csrf-token).

The libraries have to send each chunk as a file in a multipart form, which is what all of them do unless told otherwise. A chunk sent as the raw body of the request (`method: 'octet'` in Resumable.js and Flow.js, `multipart: false` in Plupload) isn't supported.

| Library | Chunks at once | Carries on after a reload | Handler |
| --- | --- | --- | --- |
| [Resumable.js](#resumablejs) | Yes | Yes | `ResumableJs` |
| [Flow.js](#flowjs) | Yes | Yes | `FlowJs` |
| [simple-uploader.js](#simple-uploaderjs) | Yes | Yes | `SimpleUploader` |
| [Dropzone](#dropzone) | Yes | Retries a failed chunk | `Dropzone` |
| [Plupload](#plupload) | One at a time | No | `Plupload` |
| [jQuery File Upload](#jquery-file-upload) | One at a time | No | `ContentRange` |
| [ng-file-upload](#ng-file-upload) | One at a time | No | `NgFileUpload` |

### Resumable.js

```js
const resumable = new Resumable({
    target: '/upload',
    chunkSize: 1 * 1024 * 1024,
    simultaneousUploads: 3,
    testChunks: true,
    headers: { 'X-CSRF-TOKEN': token },
});

resumable.assignBrowse(document.getElementById('picker'));
resumable.on('fileAdded', () => resumable.upload());
resumable.on('fileProgress', (file) => console.log(Math.floor(file.progress() * 100) + '%'));
resumable.on('fileSuccess', (file) => {
    // Any chunk may be the one that completed the file. Find the answer that says so.
    // A chunk the server already had was never uploaded, so it has no answer to read.
    for (const chunk of file.chunks) {
        const answer = JSON.parse(chunk.message() || '{}');
        if (answer.path) console.log('Stored at ' + answer.path);
    }
});
```

`testChunks: true` is what lets an upload [carry on](#carrying-on-an-upload-that-was-cut-off), and needs the `GET` route.

### Flow.js

```js
const flow = new Flow({
    target: '/upload',
    chunkSize: 1 * 1024 * 1024,
    simultaneousUploads: 3,
    testChunks: true,
    headers: { 'X-CSRF-TOKEN': token },
});

flow.assignBrowse(document.getElementById('picker'));
flow.on('fileAdded', () => setTimeout(() => flow.upload(), 0));
flow.on('fileSuccess', (file) => {
    // A chunk the server already had was never uploaded, so it has no answer to read.
    for (const chunk of file.chunks) {
        const answer = JSON.parse(chunk.message() || '{}');
        if (answer.path) console.log('Stored at ' + answer.path);
    }
});
```

Flow.js tests chunks unless you tell it not to, so give it the `GET` route, or set `testChunks: false`.

### Dropzone

```js
const dropzone = new Dropzone('#dropzone', {
    url: '/upload',
    chunking: true,
    forceChunking: true,
    chunkSize: 1 * 1024 * 1024,
    parallelChunkUploads: true,
    retryChunks: true,
    maxFilesize: 2048,
    headers: { 'X-CSRF-TOKEN': token },
});

dropzone.on('success', (file) => {
    for (const chunk of file.upload.chunks) {
        const answer = JSON.parse(chunk.response);
        if (answer.path) console.log('Stored at ' + answer.path);
    }
});
```

Without `forceChunking`, a file smaller than one chunk arrives in a single request, which the same handler takes.

### jQuery File Upload

```js
$('#picker').fileupload({
    url: '/upload',
    dataType: 'json',
    maxChunkSize: 1 * 1024 * 1024,
    headers: { 'X-CSRF-TOKEN': token },
    // `chunkdone` hears the answer to every chunk, the last one included.
    chunkdone: (event, data) => {
        if (data.result.done !== undefined) console.log(data.result.done + '%');
    },
    done: (event, data) => console.log('Stored at ' + data.result.path),
});
```

[jQuery File Upload](https://github.com/blueimp/jQuery-File-Upload) sends each chunk with a `Content-Range` header, and the `ContentRange` handler reads any client that does the same. Byte ranges have to arrive in order. One that arrives ahead of its turn gets a `409`, and the first range of a file starts the upload over.

### Plupload

```js
const uploader = new plupload.Uploader({
    browse_button: 'browse',
    url: '/upload',
    chunk_size: 1 * 1024 * 1024,
    headers: { 'X-CSRF-TOKEN': token },
});

uploader.init();
uploader.bind('FilesAdded', () => uploader.start());
// `ChunkUploaded` hears the answer to every chunk, the last one included.
uploader.bind('ChunkUploaded', (up, file, result) => {
    const answer = JSON.parse(result.response);
    if (answer.done !== undefined) console.log(answer.done + '%');
});
uploader.bind('FileUploaded', (up, file, result) => console.log('Stored at ' + JSON.parse(result.response).path));
```

### simple-uploader.js

```js
const uploader = new Uploader({
    target: '/upload',
    chunkSize: 1 * 1024 * 1024,
    simultaneousUploads: 3,
    testChunks: true,
    headers: { 'X-CSRF-TOKEN': token },
});

uploader.assignBrowse(document.getElementById('picker'));
uploader.on('fileAdded', () => setTimeout(() => uploader.upload(), 0));
uploader.on('fileSuccess', (rootFile, file) => {
    // A chunk the server already had was never uploaded, so it has no answer to read.
    for (const chunk of file.chunks) {
        const answer = JSON.parse(chunk.message() || '{}');
        if (answer.path) console.log('Stored at ' + answer.path);
    }
});
```

### ng-file-upload

```js
Upload.upload({
    url: '/upload',
    data: { file: file },
    resumeChunkSize: 1 * 1024 * 1024,
    headers: { 'X-CSRF-TOKEN': token },
}).then((response) => console.log('Stored at ' + response.data.path));
```

Plupload, jQuery File Upload and ng-file-upload have no name for an upload beyond the file's own name, with its size or its number of chunks. The same visitor uploading the same file twice at the same moment would mix the two, so give those a [key](#a-key-of-your-own) if that can happen in your application.

## Handlers of your own

A handler reads one library's requests: whether a request is one of its chunks, and which chunk. For a library that isn't here, implement `Handler`:

```rust
use laravel_chunk_upload::{Chunk, ChunkRequest, Error, Handler};

/// A library that sends `part`, `parts` and `upload_id` with every chunk.
#[derive(Debug)]
pub struct MyUploader;

impl Handler for MyUploader {
    fn name(&self) -> &'static str {
        "my-uploader"
    }

    fn detect(&self, request: &ChunkRequest<'_>) -> Result<Option<Chunk>, Error> {
        let (Some(part), Some(parts), Some(id)) = (
            request.number("part")?,
            request.number("parts")?,
            request.param("upload_id"),
        ) else {
            // Not one of ours. The next handler is asked.
            return Ok(None);
        };

        Ok(Some(Chunk::part(part, parts).identifier(id)))
    }
}
```

`request.param` reads a form field or a query string parameter, `request.number` reads one as a whole number, and `request.header` and `request.file` are there too. A chunk is either `Chunk::part(3, 5)`, chunk three of five counting from one, or `Chunk::range(0, 999_999, 3_500_000)`, a range of bytes. Add what the library tells you: `.identifier(..)` for its name for the upload, `.file_name(..)` when it sends the file's name on the side, and `.total_size(..)` when it says how large the file is, which the finished file is then checked against.

Add the handler to the ones that are asked, in `with_config`:

```rust,no_run
# use laravel_chunk_upload::{Chunk, ChunkRequest, Error, Handler};
# #[derive(Debug)] struct MyUploader;
# impl Handler for MyUploader {
#     fn name(&self) -> &'static str { "my-uploader" }
#     fn detect(&self, _: &ChunkRequest<'_>) -> Result<Option<Chunk>, Error> { Ok(None) }
# }
use laravel::Application;
use laravel_chunk_upload::{ChunkUploadConfig, Dropzone, ResumableJs};

# let _ =
Application::configure().with_config(|config, _| {
    let uploads = config.section_mut::<ChunkUploadConfig>();

    // After the built-in handlers.
    uploads.handler(MyUploader);

    // Or instead of them: only these are asked, in this order.
    uploads.clear_handlers().handler(Dropzone).handler(ResumableJs);
});
```

Or name the handler for one route, which skips the detection:

```rust,no_run
# use laravel::prelude::*;
use laravel_chunk_upload::Dropzone;

pub async fn store(request: Request) -> laravel::Result<String> {
    let save = laravel_chunk_upload::receive(&request).handler(Dropzone).await?;

    Ok(format!("{}%", save.percentage()))
}
```

A request no handler recognizes is taken as a whole file.

## Clearing old chunks

A visitor who closes the tab halfway leaves chunks behind. `uploads:clear` deletes the chunks of every upload that hasn't received one for three hours (`CHUNK_UPLOAD_CLEAR_AFTER`), and finished files that no handler collected:

```shell
laravel uploads:clear

# List every deleted file.
laravel uploads:clear -v

# Three hours is too long this once.
laravel uploads:clear --older-than=30
```

An upload is as old as its newest chunk, so a slow upload that is still going keeps all its chunks. The command only ever deletes files this package made, and only in the chunk folder.

The provider schedules the command for the 25th minute of every hour, so with your [scheduler running](https://laravel.com/rust/docs/scheduling#running-the-scheduler) there is nothing to set up. `schedule:list` shows it. `CHUNK_UPLOAD_SCHEDULE_CRON` changes when it runs and `CHUNK_UPLOAD_SCHEDULE=false` switches it off.

To clear chunks from your own code, call `clear_stale_chunks().await?`, or `clear_chunks_older_than(duration).await?`.

## Errors

`receive` fails with an error that carries its own status, so returning it with `?` answers the browser the way its library expects: a `400` or a `413` ends the upload, and anything else lets the library try the chunk again.

| Error | Status | When |
| --- | --- | --- |
| `Error::MissingFile` | `400` | The request has no uploaded file |
| `Error::InvalidChunk` | `400` | The chunk's numbers can't be true: chunk 7 of 5, a range that isn't the size it says |
| `Error::SizeMismatch` | `400` | Every chunk arrived, and together they aren't the size the library announced. The chunks are deleted |
| `Error::TooLarge` | `413` | The file is over `CHUNK_UPLOAD_MAX_FILE_SIZE` |
| `Error::TooManyChunks` | `413` | The file is cut into more than `CHUNK_UPLOAD_MAX_CHUNKS` chunks |
| `Error::OutOfOrder` | `409` | A byte range arrived ahead of its turn |
| `Error::Disk`, `Error::Directory` | `500` | The chunk folder can't be used. With the provider registered, the application doesn't start in that state, so you see this at deploy time |
| `Error::Storage` | `500` | The chunk couldn't be written |

A request larger than Laravel allows never reaches your handler. Laravel answers it with a `413`, and [Limits](#limits) says how to allow more.

## Security

An upload endpoint takes whatever it is sent, so the package is careful with it:

- Nothing the browser sends becomes part of a path. An upload's place in the chunk folder is a hash, and a chunk's file is named by its number.
- A visitor's chunks are kept apart from everyone else's by their session, so one visitor can't add a chunk to another's upload, complete it, or learn whether it exists.
- The number of chunks and the size of the file are capped, and a chunk whose numbers can't be true is refused before anything is written.

The rest is yours:

- Put the route behind your [authentication](https://laravel.com/rust/docs/authentication) and a [rate limit](https://laravel.com/rust/docs/rate-limiting) if strangers shouldn't fill your disk. The caps are per upload, not per visitor.
- On routes without a session, pass [a key of your own](#a-key-of-your-own).
- Decide what a finished file is from `file.content_type()`, never from its name, and never store it under `client_name`.

## Testing your application

Send chunks with the test client as a library would. A chunk is a form with a file and the library's fields. Dropzone's are the shortest to write. The chunks are kept under the session, which the first chunk starts, so the chunks after it have to carry its cookie:

```rust,ignore
use laravel::http::client::Attachment;
use laravel::storage;
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_file_arrives_in_chunks(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;

    let first = app
        .post("/upload")
        .attach("file", Attachment::from_data("hello ", "greeting.txt"))
        .form([("dzuuid", "abc"), ("dzchunkindex", "0"), ("dztotalchunkcount", "2")])
        .await;
    first.assert_ok().assert_json_path("done", 50);

    let last = app
        .post("/upload")
        .with_cookies_from(&first)
        .attach("file", Attachment::from_data("world", "greeting.txt"))
        .form([("dzuuid", "abc"), ("dzchunkindex", "1"), ("dztotalchunkcount", "2")])
        .await;
    last.assert_ok();

    let path = last.json()["path"].as_str().expect("the stored path").to_owned();
    disk.assert_contents(&path, "hello world").await;

    Ok(())
}
```

Leave `with_cookies_from` out and each request is a new visitor, whose chunks never meet the first one's.

A file without the chunk fields is a whole file, which is the shortest test of what your handler does with a finished one.

[`storage::fake`](https://laravel.com/rust/docs/filesystem#testing) replaces the disk your handler stores on, as in any other test. The chunks themselves are written to the real chunk folder while the upload lasts, and are gone when it completes. A test that stops before the last chunk leaves its chunks there until `uploads:clear` takes them. To keep tests away from the folder altogether, give them a chunk disk of their own in `src/testing.rs`:

```rust,no_run
use laravel::Application;
use laravel::config::filesystems::LocalDisk;
use laravel_chunk_upload::ChunkUploadConfig;

# let _ =
Application::configure().with_config(|config, _| {
    let folder = std::env::temp_dir().join("my-app-test-chunks");
    config.filesystems.add_disk("test-chunks", LocalDisk::new(folder));

    config.section_mut::<ChunkUploadConfig>().disk = "test-chunks".to_owned();
});
```

## Coming from the PHP package

| pion/laravel-chunk-upload | laravel-chunk-upload |
| --- | --- |
| `new FileReceiver('file', $request, HandlerFactory::classFromRequest($request))`, then `->receive()` | `receive(&request).await?` |
| A `FileReceiver` injected into the controller | The same call |
| `new FileReceiver($uploadedFile, $request, ...)` | `receive(&request).file(&file)` |
| `new FileReceiver('file', $request, DropZoneUploadHandler::class)` | `receive(&request).handler(Dropzone)` |
| `$receiver->isUploaded() === false`, `UploadMissingFileException` | `Error::MissingFile`, which answers `400` |
| `$save->isFinished()` | `save.is_finished()` |
| `$save->getFile()` | `save.file()` |
| `$save->handler()->getPercentageDone()` | `save.percentage()` |
| `$handler->isFirstChunk()`, `isLastChunk()`, `isChunkedUpload()` | `save.chunk()` with `is_first()` and `is_last()`, and `save.is_chunked()` |
| `getBytesStart()`, `getBytesTotal()`, `getCurrentChunk()`, `getTotalChunks()` | `save.chunk()`'s `position` |
| `$file->move($path, $name)` | `file.move_to(path)`, or `file.store(directory)` |
| `Storage::disk('s3')->putFileAs('photos', $file, $name)` | `file.store_as("photos", name).disk("s3")` |
| `unlink($file->getPathname())` | `file.delete()`. `store` and `move_to` leave nothing to delete |
| `HandlerFactory::register(MyHandler::class)`, `handlers.custom` | `uploads.handler(MyHandler)` in `with_config` |
| `handlers.override` | `uploads.clear_handlers().handler(..)` |
| A class that extends `AbstractHandler` | The `Handler` trait: `name` and `detect` |
| `storage.disk`, `storage.chunks` | `CHUNK_UPLOAD_DISK`, `CHUNK_UPLOAD_DIRECTORY` |
| `clear.timestamp`, such as `-3 HOURS` | `CHUNK_UPLOAD_CLEAR_AFTER`, in minutes |
| `clear.schedule.enabled`, `clear.schedule.cron` | `CHUNK_UPLOAD_SCHEDULE`, `CHUNK_UPLOAD_SCHEDULE_CRON` |
| `chunk.name.use.session`, `chunk.name.use.browser` | `CHUNK_UPLOAD_USE_SESSION`, `CHUNK_UPLOAD_USE_BROWSER` |
| `CHUNK_UPLOAD_LOGGING_ENABLED` | The same variable |
| `php artisan uploads:clear` | `laravel uploads:clear` |
| `php artisan vendor:publish` | Nothing to publish |

Some things work differently:

- Chunks may arrive in any order from every library that numbers them. The PHP package needs the last chunk to arrive last, and waits half a second for the others when it doesn't. Here the file is finished by whichever request brings the last missing chunk, and until then the progress stops at 99.
- The `GET` requests Resumable.js, Flow.js and simple-uploader.js send to test for a chunk are answered, so `testChunks` can stay on and an upload can [carry on](#carrying-on-an-upload-that-was-cut-off). The PHP package's examples turn it off.
- There are limits: 2 GB a file and 10,000 chunks unless you change them. The PHP package has none.
- `key` is new, and so is the check of the finished file's size against the size the library announced.
- A byte range that arrives ahead of its turn is refused with a `409` rather than appended where it doesn't belong.
- Chunks are named by a hash of the upload, not by the file's name, the session and the library joined together.
- `uploads:clear` goes by an upload's newest chunk, so it never deletes half of an upload that is still going.
- Plupload's file name is read from its `name` field, so the finished file isn't called `blob`.
- `HandlerFactory::setFallbackHandler` has no counterpart. A request no handler recognizes is a whole file. A handler of your own that recognizes everything, added last, does the same job.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run inside a booted Laravel Rust application and upload in chunks the way each library does:

```shell
cargo test -p laravel-chunk-upload
cargo clippy -p laravel-chunk-upload --all-targets -- -D warnings
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
