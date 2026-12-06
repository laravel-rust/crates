# Changelog

All notable changes to `laravel-chunk-upload` are documented here.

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
