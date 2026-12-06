use laravel::errors::Status;

/// Why a chunk couldn't be received.
///
/// Each variant answers with the HTTP status that makes the browser library do the right
/// thing: a `400` or a `413` stops the upload, and a `409` or a `500` lets the library try the
/// chunk again. Return the error from your handler with `?` and Laravel sends that status.
#[derive(Debug, thiserror::Error, Status)]
#[non_exhaustive]
pub enum Error {
    /// The request carries no uploaded file.
    #[error(
        "The request has no uploaded file. Send the chunk in a multipart field named `file` or `files[]`, or pass the file to `receive(..).file(..)`."
    )]
    #[status(400)]
    MissingFile,

    /// The chunk's numbers don't add up: a chunk number past the last one, a byte range that
    /// ends before it starts, a chunk whose size isn't the size it claims.
    #[error("The chunk can't be accepted: {0}.")]
    #[status(400)]
    InvalidChunk(String),

    /// The whole file is larger than [`ChunkUploadConfig::max_file_size`](crate::ChunkUploadConfig::max_file_size).
    #[error(
        "The file is larger than the {limit} bytes this application accepts (`CHUNK_UPLOAD_MAX_FILE_SIZE`)."
    )]
    #[status(413)]
    TooLarge {
        /// The largest file the application accepts, in bytes.
        limit: u64,
    },

    /// The upload is cut into more chunks than
    /// [`ChunkUploadConfig::max_chunks`](crate::ChunkUploadConfig::max_chunks).
    #[error(
        "The upload has {chunks} chunks, and this application accepts at most {limit} (`CHUNK_UPLOAD_MAX_CHUNKS`). Use a larger chunk size."
    )]
    #[status(413)]
    TooManyChunks {
        /// How many chunks the upload says it has.
        chunks: u64,
        /// The most chunks the application accepts.
        limit: u32,
    },

    /// A byte range arrived before the bytes in front of it. Libraries that send byte ranges
    /// send them in order, so the library retries from `expected`.
    #[error("The chunk starts at byte {start}, but the next byte this upload needs is {expected}.")]
    #[status(409)]
    OutOfOrder {
        /// The first byte the upload hasn't received yet.
        expected: u64,
        /// The first byte of the chunk that arrived.
        start: u64,
    },

    /// Every chunk arrived, but together they aren't the size the library announced. The
    /// chunks are thrown away, so the upload starts over.
    #[error("The assembled file is {actual} bytes, but the upload announced {expected}.")]
    #[status(400)]
    SizeMismatch {
        /// The size the library announced, in bytes.
        expected: u64,
        /// The size of the chunks together, in bytes.
        actual: u64,
    },

    /// [`ChunkUploadConfig::disk`](crate::ChunkUploadConfig::disk) names a disk that chunks
    /// can't be kept on. With the service provider registered, the application doesn't start.
    #[error(
        "Chunks are kept on a local disk, and `{disk}` {problem}. Set `CHUNK_UPLOAD_DISK` to a local disk."
    )]
    Disk {
        /// The disk's name.
        disk: String,
        /// What is wrong with it.
        problem: &'static str,
    },

    /// [`ChunkUploadConfig::directory`](crate::ChunkUploadConfig::directory) isn't a folder on
    /// the disk: it is empty, or climbs out with `..`. With the service provider registered,
    /// the application doesn't start.
    #[error(
        "The chunk folder `{directory}` has to be a plain folder on the disk, such as `chunks`. Set `CHUNK_UPLOAD_DIRECTORY` to one."
    )]
    Directory {
        /// The folder as it is configured.
        directory: String,
    },

    /// The chunk couldn't be written, or the file couldn't be put together.
    #[error("The chunk couldn't be stored: {0}")]
    Storage(#[from] std::io::Error),
}

impl Error {
    pub(crate) fn invalid(reason: impl Into<String>) -> Self {
        Self::InvalidChunk(reason.into())
    }
}
