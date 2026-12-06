//! The browser libraries: how each one says which chunk a request carries.

use std::collections::HashMap;
use std::sync::Arc;

use laravel::http::{Request, UploadedFile};
use serde_json::{Map, Value};

use crate::Error;

/// Reads one browser library's requests: whether a request is one of its chunks, and which
/// chunk it is.
///
/// The built-in handlers cover [`ContentRange`], [`Plupload`], [`FlowJs`], [`ResumableJs`],
/// [`Dropzone`], [`SimpleUploader`] and [`NgFileUpload`]. Write your own for a library that
/// isn't here, and add it with
/// [`ChunkUploadConfig::handler`](crate::ChunkUploadConfig::handler) or pass it to
/// [`PendingReceive::handler`](crate::PendingReceive::handler).
///
/// ```
/// use laravel_chunk_upload::{Chunk, ChunkRequest, Error, Handler};
///
/// /// A library that sends `part`, `parts` and `upload_id` with every chunk.
/// #[derive(Debug)]
/// struct MyUploader;
///
/// impl Handler for MyUploader {
///     fn name(&self) -> &'static str {
///         "my-uploader"
///     }
///
///     fn detect(&self, request: &ChunkRequest<'_>) -> Result<Option<Chunk>, Error> {
///         let (Some(part), Some(parts), Some(id)) = (
///             request.number("part")?,
///             request.number("parts")?,
///             request.param("upload_id"),
///         ) else {
///             return Ok(None);
///         };
///
///         Ok(Some(Chunk::part(part, parts).identifier(id)))
///     }
/// }
/// ```
pub trait Handler: Send + Sync + 'static {
    /// A short name for the library, such as `dropzone`. It is part of what keeps one upload's
    /// chunks apart from another's, so keep it the same once uploads are running.
    fn name(&self) -> &'static str;

    /// Which chunk the request carries. Return `Ok(None)` when the request isn't from this
    /// library, so the next handler is asked.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidChunk`] when the request is from this library but its numbers
    /// can't be read.
    fn detect(&self, request: &ChunkRequest<'_>) -> Result<Option<Chunk>, Error>;
}

/// What a [`Handler`] may read from a request: its parameters, its headers and the uploaded
/// file.
#[derive(Debug)]
pub struct ChunkRequest<'a> {
    request: &'a Request,
    fields: HashMap<String, String>,
    query: HashMap<String, String>,
    file: Option<&'a UploadedFile>,
}

impl<'a> ChunkRequest<'a> {
    pub(crate) fn new(request: &'a Request, file: Option<&'a UploadedFile>) -> Self {
        let fields = request
            .parse::<Map<String, Value>>()
            .map(|fields| {
                fields
                    .into_iter()
                    .filter_map(|(name, value)| scalar(value).map(|value| (name, value)))
                    .collect()
            })
            .unwrap_or_default();

        let mut query = HashMap::new();
        for (name, value) in
            form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
        {
            query
                .entry(name.into_owned())
                .or_insert_with(|| value.trim().to_owned());
        }
        query.retain(|_, value| !value.is_empty());

        Self {
            request,
            fields,
            query,
            file,
        }
    }

    /// A parameter the library sent: a field of the form, or else a parameter of the query
    /// string. Laravel trims form fields, and a field left empty counts as not sent.
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&str> {
        self.fields
            .get(name)
            .or_else(|| self.query.get(name))
            .map(String::as_str)
    }

    /// Whether the library sent the parameter.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.param(name).is_some()
    }

    /// A parameter that is a whole number, such as a chunk number or a size in bytes.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::InvalidChunk`] when the parameter was sent and isn't a whole number.
    pub fn number(&self, name: &str) -> Result<Option<u64>, Error> {
        match self.param(name) {
            None => Ok(None),
            Some(value) => digits(value)
                .map(Some)
                .ok_or_else(|| Error::invalid(format!("`{name}` isn't a whole number"))),
        }
    }

    /// A request header.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.request.header(name)
    }

    /// The uploaded file. A request that only asks whether a chunk has arrived has none.
    #[must_use]
    pub fn file(&self) -> Option<&UploadedFile> {
        self.file
    }

    /// The request itself, for anything else.
    #[must_use]
    pub fn request(&self) -> &Request {
        self.request
    }
}

/// A field's value as text, trimmed, as a query string parameter's is. Laravel trims form fields
/// already unless the application turned that off, and a chunk has to be described the same
/// way wherever its parameters travel.
fn scalar(value: Value) -> Option<String> {
    let text = match value {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null | Value::Array(_) | Value::Object(_) => return None,
    };

    (!text.is_empty()).then_some(text)
}

/// A whole number written in digits and nothing else: no sign, no spaces, no exponent.
fn digits(value: &str) -> Option<u64> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    value.parse().ok()
}

/// Which piece of a file a request carries.
///
/// A [`Handler`] builds one from the library's parameters:
///
/// ```
/// use laravel_chunk_upload::{Chunk, Position};
///
/// // The third of five chunks of an upload the library calls `9c2f`.
/// let chunk = Chunk::part(3, 5).identifier("9c2f").file_name("holiday.mp4");
/// assert_eq!(chunk.position, Position::Part { number: 3, of: 5 });
/// assert!(!chunk.is_first() && !chunk.is_last());
///
/// // The last 24 bytes of a 1,024-byte file.
/// let chunk = Chunk::range(1000, 1023, 1024);
/// assert!(chunk.is_last());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Chunk {
    /// Where the chunk belongs in the file.
    pub position: Position,

    /// The library's own name for the upload, when it has one. Chunks with the same identifier
    /// belong to the same file.
    pub identifier: Option<String>,

    /// The file's name, when the library sends it apart from the uploaded part. Some libraries
    /// upload every chunk under the name `blob`.
    pub file_name: Option<String>,

    /// The exact size of the whole file in bytes, when the library says. The assembled file is
    /// checked against it.
    pub total_size: Option<u64>,
}

/// Where a chunk belongs in its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Position {
    /// Chunk `number` of `of`, counting from one. Numbered chunks may arrive in any order and
    /// several at a time.
    Part {
        /// The chunk's number, from 1.
        number: u64,
        /// How many chunks the file has.
        of: u64,
    },

    /// The bytes from `start` to `end`, both included, of a file of `total` bytes. Byte ranges
    /// have to arrive in order.
    Range {
        /// The chunk's first byte, from 0.
        start: u64,
        /// The chunk's last byte.
        end: u64,
        /// The size of the whole file.
        total: u64,
    },
}

impl Chunk {
    /// Chunk `number` of `of`, counting from one.
    #[must_use]
    pub const fn part(number: u64, of: u64) -> Self {
        Self {
            position: Position::Part { number, of },
            identifier: None,
            file_name: None,
            total_size: None,
        }
    }

    /// The bytes from `start` to `end`, both included, of a file of `total` bytes.
    #[must_use]
    pub const fn range(start: u64, end: u64, total: u64) -> Self {
        Self {
            position: Position::Range { start, end, total },
            identifier: None,
            file_name: None,
            total_size: Some(total),
        }
    }

    /// Set the library's own name for the upload.
    #[must_use]
    pub fn identifier(mut self, identifier: impl Into<String>) -> Self {
        self.identifier = Some(identifier.into());
        self
    }

    /// Set the file's name.
    #[must_use]
    pub fn file_name(mut self, name: impl Into<String>) -> Self {
        self.file_name = Some(name.into());
        self
    }

    /// Set the exact size of the whole file, in bytes.
    #[must_use]
    pub const fn total_size(mut self, bytes: u64) -> Self {
        self.total_size = Some(bytes);
        self
    }

    /// Whether this is the file's first chunk.
    #[must_use]
    pub const fn is_first(&self) -> bool {
        match self.position {
            Position::Part { number, .. } => number == 1,
            Position::Range { start, .. } => start == 0,
        }
    }

    /// Whether this is the file's last chunk. With numbered chunks the last one may arrive
    /// before the others, so ask [`Save::is_finished`](crate::Save::is_finished) whether the
    /// file is complete.
    #[must_use]
    pub const fn is_last(&self) -> bool {
        match self.position {
            Position::Part { number, of } => number == of,
            Position::Range { end, total, .. } => end.saturating_add(1) >= total,
        }
    }

    fn with_identifier(self, identifier: Option<&str>) -> Self {
        match identifier {
            Some(identifier) => self.identifier(identifier),
            None => self,
        }
    }

    fn with_file_name(self, name: Option<&str>) -> Self {
        match name {
            Some(name) => self.file_name(name),
            None => self,
        }
    }

    fn with_total_size(self, bytes: Option<u64>) -> Self {
        match bytes {
            Some(bytes) => self.total_size(bytes),
            None => self,
        }
    }
}

/// [jQuery File Upload](https://github.com/blueimp/jQuery-File-Upload), and any client that
/// sends a `Content-Range: bytes 0-999999/3500000` header with each chunk.
#[derive(Debug, Clone, Copy, Default)]
pub struct ContentRange;

impl Handler for ContentRange {
    fn name(&self) -> &'static str {
        "content-range"
    }

    fn detect(&self, request: &ChunkRequest<'_>) -> Result<Option<Chunk>, Error> {
        let Some(header) = request.header("content-range") else {
            return Ok(None);
        };

        Ok(content_range(header)?.map(|(start, end, total)| Chunk::range(start, end, total)))
    }
}

/// Read `bytes 0-999/3500`. A header in another shape, such as `bytes */3500`, isn't a chunk.
fn content_range(header: &str) -> Result<Option<(u64, u64, u64)>, Error> {
    let header = header.trim();
    let Some(unit) = header.get(..5) else {
        return Ok(None);
    };
    if !unit.eq_ignore_ascii_case("bytes") {
        return Ok(None);
    }

    let Some((range, total)) = header[5..].trim().split_once('/') else {
        return Ok(None);
    };
    let Some((start, end)) = range.split_once('-') else {
        return Ok(None);
    };

    let numbers = [start.trim(), end.trim(), total.trim()];
    if numbers
        .iter()
        .any(|number| number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return Ok(None);
    }

    let mut parsed = [0_u64; 3];
    for (slot, number) in parsed.iter_mut().zip(numbers) {
        *slot = number.parse().map_err(|_| {
            Error::invalid("the `Content-Range` header has a number too large to use")
        })?;
    }

    Ok(Some((parsed[0], parsed[1], parsed[2])))
}

/// [Plupload](https://github.com/moxiecode/plupload), which sends `chunk` (from 0), `chunks`
/// and the file's `name` with each chunk.
#[derive(Debug, Clone, Copy, Default)]
pub struct Plupload;

impl Handler for Plupload {
    fn name(&self) -> &'static str {
        "plupload"
    }

    fn detect(&self, request: &ChunkRequest<'_>) -> Result<Option<Chunk>, Error> {
        if !(request.has("chunk") && request.has("chunks")) {
            return Ok(None);
        }
        let (Some(chunk), Some(chunks)) = (request.number("chunk")?, request.number("chunks")?)
        else {
            return Ok(None);
        };

        // An empty file is announced as chunk 0 of 0, and is one empty chunk.
        Ok(Some(
            Chunk::part(chunk.saturating_add(1), chunks.max(1))
                .with_file_name(request.param("name")),
        ))
    }
}

/// [Flow.js](https://github.com/flowjs/flow.js), which sends `flowChunkNumber`,
/// `flowTotalChunks` and `flowIdentifier` with each chunk.
#[derive(Debug, Clone, Copy, Default)]
pub struct FlowJs;

impl Handler for FlowJs {
    fn name(&self) -> &'static str {
        "flow"
    }

    fn detect(&self, request: &ChunkRequest<'_>) -> Result<Option<Chunk>, Error> {
        identified(
            request,
            [
                "flowChunkNumber",
                "flowTotalChunks",
                "flowIdentifier",
                "flowFilename",
                "flowTotalSize",
            ],
        )
    }
}

/// [Resumable.js](https://github.com/23/resumable.js), which sends `resumableChunkNumber`,
/// `resumableTotalChunks` and `resumableIdentifier` with each chunk.
#[derive(Debug, Clone, Copy, Default)]
pub struct ResumableJs;

impl Handler for ResumableJs {
    fn name(&self) -> &'static str {
        "resumable"
    }

    fn detect(&self, request: &ChunkRequest<'_>) -> Result<Option<Chunk>, Error> {
        identified(
            request,
            [
                "resumableChunkNumber",
                "resumableTotalChunks",
                "resumableIdentifier",
                "resumableFilename",
                "resumableTotalSize",
            ],
        )
    }
}

/// The libraries that number their chunks from one and name the upload: Flow.js and
/// Resumable.js, which differ only in what they call their parameters.
fn identified(
    request: &ChunkRequest<'_>,
    [number, of, identifier, file_name, total_size]: [&str; 5],
) -> Result<Option<Chunk>, Error> {
    if !(request.has(number) && request.has(of)) {
        return Ok(None);
    }
    let Some(identifier) = request.param(identifier) else {
        return Ok(None);
    };
    let (Some(number), Some(of)) = (request.number(number)?, request.number(of)?) else {
        return Ok(None);
    };

    Ok(Some(
        Chunk::part(number, of)
            .identifier(identifier)
            .with_file_name(request.param(file_name))
            .with_total_size(request.number(total_size)?),
    ))
}

/// [Dropzone](https://github.com/dropzone/dropzone) with `chunking: true`, which sends
/// `dzuuid`, `dzchunkindex` (from 0) and `dztotalchunkcount` with each chunk.
#[derive(Debug, Clone, Copy, Default)]
pub struct Dropzone;

impl Handler for Dropzone {
    fn name(&self) -> &'static str {
        "dropzone"
    }

    fn detect(&self, request: &ChunkRequest<'_>) -> Result<Option<Chunk>, Error> {
        if !(request.has("dzchunkindex") && request.has("dztotalchunkcount")) {
            return Ok(None);
        }
        let Some(uuid) = request.param("dzuuid") else {
            return Ok(None);
        };
        let (Some(index), Some(count)) = (
            request.number("dzchunkindex")?,
            request.number("dztotalchunkcount")?,
        ) else {
            return Ok(None);
        };

        // `dztotalfilesize` is the size of the file the visitor chose. Dropzone can resize an
        // image before it uploads it, so the bytes that arrive may add up to something else,
        // and the size isn't taken as a promise.
        Ok(Some(
            Chunk::part(index.saturating_add(1), count).identifier(uuid),
        ))
    }
}

/// [simple-uploader.js](https://github.com/simple-uploader/Uploader), which sends
/// `chunkNumber`, `totalChunks` and `identifier` with each chunk.
#[derive(Debug, Clone, Copy, Default)]
pub struct SimpleUploader;

impl Handler for SimpleUploader {
    fn name(&self) -> &'static str {
        "simple-uploader"
    }

    fn detect(&self, request: &ChunkRequest<'_>) -> Result<Option<Chunk>, Error> {
        if !(request.has("chunkNumber") && request.has("totalChunks")) {
            return Ok(None);
        }
        let (Some(number), Some(of)) = (
            request.number("chunkNumber")?,
            request.number("totalChunks")?,
        ) else {
            return Ok(None);
        };

        Ok(Some(
            Chunk::part(number, of)
                .with_identifier(request.param("identifier"))
                .with_file_name(request.param("filename"))
                .with_total_size(request.number("totalSize")?),
        ))
    }
}

/// [ng-file-upload](https://github.com/danialfarid/ng-file-upload) with `resumeChunkSize`,
/// which sends `_chunkNumber` (from 0), `_chunkSize`, `_currentChunkSize` and `_totalSize`
/// with each chunk.
#[derive(Debug, Clone, Copy, Default)]
pub struct NgFileUpload;

impl Handler for NgFileUpload {
    fn name(&self) -> &'static str {
        "ng-file-upload"
    }

    fn detect(&self, request: &ChunkRequest<'_>) -> Result<Option<Chunk>, Error> {
        let names = [
            "_chunkNumber",
            "_totalSize",
            "_chunkSize",
            "_currentChunkSize",
        ];
        let mut values = [0_u64; 4];

        for (slot, name) in values.iter_mut().zip(names) {
            // Another library may use one of these names for something that isn't a number.
            let Some(value) = request.param(name).and_then(digits) else {
                return Ok(None);
            };
            *slot = value;
        }
        let [number, total_size, chunk_size, current_size] = values;

        if chunk_size == 0 {
            return Err(Error::invalid("`_chunkSize` is zero"));
        }
        if current_size > chunk_size {
            return Err(Error::invalid(
                "`_currentChunkSize` is larger than `_chunkSize`",
            ));
        }

        Ok(Some(
            Chunk::part(
                number.saturating_add(1),
                total_size.div_ceil(chunk_size).max(1),
            )
            .total_size(total_size),
        ))
    }
}

/// The built-in handlers, in the order they are asked.
pub(crate) fn defaults() -> Vec<Arc<dyn Handler>> {
    vec![
        Arc::new(ContentRange),
        Arc::new(Plupload),
        Arc::new(FlowJs),
        Arc::new(ResumableJs),
        Arc::new(Dropzone),
        Arc::new(SimpleUploader),
        Arc::new(NgFileUpload),
    ]
}

/// Ask each handler in turn. The first that recognizes the request decides.
pub(crate) fn detect(
    handlers: &[Arc<dyn Handler>],
    request: &ChunkRequest<'_>,
) -> Result<Option<(&'static str, Chunk)>, Error> {
    for handler in handlers {
        if let Some(chunk) = handler.detect(request)? {
            return Ok(Some((handler.name(), chunk)));
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_range_headers_are_read() {
        assert_eq!(
            content_range("bytes 0-999/3500").unwrap(),
            Some((0, 999, 3500))
        );
        assert_eq!(
            content_range("  Bytes 1000-3499/3500 ").unwrap(),
            Some((1000, 3499, 3500))
        );
        assert_eq!(content_range("bytes 0 - 9 / 10").unwrap(), Some((0, 9, 10)));
    }

    #[test]
    fn other_content_range_shapes_are_not_chunks() {
        for header in [
            "",
            "bytes",
            "bytes */3500",
            "bytes 0-999/*",
            "items 0-999/3500",
            "bytes 0-999",
            "bytes -5/10",
            "bytes 0-/10",
            "bytes a-b/c",
            "bytes 0-9/10/11",
            "bytes +1-9/10",
        ] {
            assert_eq!(content_range(header).unwrap(), None, "{header:?}");
        }
    }

    #[test]
    fn a_content_range_too_large_to_count_is_refused() {
        let error = content_range("bytes 0-9/99999999999999999999999999").unwrap_err();

        assert!(matches!(error, Error::InvalidChunk(_)));
    }

    #[test]
    fn digits_are_digits_only() {
        assert_eq!(digits("0"), Some(0));
        assert_eq!(digits("0042"), Some(42));
        assert_eq!(digits("18446744073709551615"), Some(u64::MAX));

        for value in [
            "",
            " 1",
            "1 ",
            "-1",
            "+1",
            "1.0",
            "1e3",
            "0x10",
            "١",
            "18446744073709551616",
        ] {
            assert_eq!(digits(value), None, "{value:?}");
        }
    }

    #[test]
    fn a_chunk_knows_whether_it_is_first_or_last() {
        assert!(Chunk::part(1, 3).is_first());
        assert!(!Chunk::part(1, 3).is_last());
        assert!(Chunk::part(3, 3).is_last());
        assert!(Chunk::part(1, 1).is_first() && Chunk::part(1, 1).is_last());

        assert!(Chunk::range(0, 9, 30).is_first());
        assert!(!Chunk::range(10, 19, 30).is_first());
        assert!(!Chunk::range(10, 19, 30).is_last());
        assert!(Chunk::range(20, 29, 30).is_last());
        assert!(Chunk::range(0, u64::MAX, u64::MAX).is_last());
    }

    #[test]
    fn a_range_knows_the_size_of_its_file() {
        assert_eq!(Chunk::range(0, 9, 30).total_size, Some(30));
        assert_eq!(Chunk::part(1, 3).total_size, None);
        assert_eq!(Chunk::part(1, 3).total_size(25).total_size, Some(25));
    }

    #[test]
    fn the_built_in_handlers_are_asked_in_a_fixed_order() {
        let names: Vec<_> = defaults().iter().map(|handler| handler.name()).collect();

        assert_eq!(
            names,
            [
                "content-range",
                "plupload",
                "flow",
                "resumable",
                "dropzone",
                "simple-uploader",
                "ng-file-upload",
            ]
        );
    }
}
