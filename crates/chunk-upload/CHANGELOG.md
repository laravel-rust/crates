# Changelog

All notable changes to `laravel-chunk-upload` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-chunk-upload@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-chunk-upload@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-chunk-upload@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-chunk-upload@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-chunk-upload@0.1`.

Nothing changes in how the package is used. A route in the `web` group still needs the session's CSRF token; when a request that needs it comes without it, Laravel Rust 0.3 answers with a `403` and the header `X-CSRF-Error: token-mismatch`, where 0.2 answered with a `419`. A client that looked for the `419` to ask for a new token looks for that header now.

## 0.1.1

README changes only. The code is the same as 0.1.0.

- The Resumable.js, Flow.js and simple-uploader.js examples no longer stop with a `SyntaxError` on an upload that carries on where it was cut off. A chunk the server already had has no answer to read, and the examples now expect that.
- The test example works in an application without a page at `/`: the first chunk starts the session, and the second carries its cookie.
- A note that the visitor's session has to exist before the first chunk, which it doesn't on a static page.

## 0.1.0

- `receive`, which takes the chunk a request carries, keeps it, and puts the file together when the last chunk arrives, without holding the file in memory. A request that isn't a chunk is a whole file.
- Handlers for Resumable.js, Flow.js, Dropzone, jQuery File Upload (any `Content-Range` client), Plupload, simple-uploader.js and ng-file-upload, and the `Handler` trait for libraries of your own.
- Numbered chunks in any order and several at a time. Byte ranges in order.
- `probe` and the `test_chunk` route handler, which answer the test requests of Resumable.js, Flow.js and simple-uploader.js, so an upload that was cut off carries on where it stopped.
- `ReceivedFile`, the finished file: `store`, `store_as` and `disk` for any storage disk, `move_to`, `delete`, and its name, size and content type.
- Each visitor's chunks kept apart by session, by IP address and browser, and by a key of your own.
- Limits on the size of a file and the number of its chunks.
- The `uploads:clear` command, scheduled every hour, and `clear_stale_chunks` and `clear_chunks_older_than`.
- `ChunkUploadServiceProvider`, which reads the `CHUNK_UPLOAD_*` variables.
