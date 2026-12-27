# Changelog

All notable changes to `laravel-zipstream` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-zipstream@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-zipstream@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-zipstream@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-zipstream@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-zipstream@0.1`.

Nothing changes in how the package is used.

## 0.1.1

- README changes only. The code is the same as 0.1.0.

## 0.1.0

- `Zip`, a response that builds a zip while it is sent, from local files, storage disks, URLs and raw data.
- `checked`, which looks every file up before the download starts and lets the download announce its size with a `Content-Length` header.
- `save_to` and `save_to_disk`, for writing a zip to a folder or a storage disk, and `into_stream` for any other destination.
- Stored or Deflate-compressed files, and three ways to settle files that share a name: skip, replace, or rename.
- Zip64 for files of 4 GiB or more, zips beyond 4 GiB, and 65,535 files or more, used only where a zip needs it.
- `ZipstreamServiceProvider`, which reads `ZIPSTREAM_COMPRESSION_METHOD` and `ZIPSTREAM_CONFLICT_STRATEGY` and checks them when the application starts.
