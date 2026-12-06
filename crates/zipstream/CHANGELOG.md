# Changelog

All notable changes to `laravel-zipstream` are documented here.

## 0.1.1

- README changes only. The code is the same as 0.1.0.

## 0.1.0

- `Zip`, a response that builds a zip while it is sent, from local files, storage disks, URLs and raw data.
- `checked`, which looks every file up before the download starts and lets the download announce its size with a `Content-Length` header.
- `save_to` and `save_to_disk`, for writing a zip to a folder or a storage disk, and `into_stream` for any other destination.
- Stored or Deflate-compressed files, and three ways to settle files that share a name: skip, replace, or rename.
- Zip64 for files of 4 GiB or more, zips beyond 4 GiB, and 65,535 files or more, used only where a zip needs it.
- `ZipstreamServiceProvider`, which reads `ZIPSTREAM_COMPRESSION_METHOD` and `ZIPSTREAM_CONFLICT_STRATEGY` and checks them when the application starts.
