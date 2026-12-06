use std::fmt::Display;
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::Arc;

use laravel::http::{Request, StatusCode, UploadedFile};
use laravel::task;
use laravel::validation::Validate;
use sha2::{Digest, Sha256};

use crate::config::Naming;
use crate::handler::{self, Chunk, ChunkRequest, Handler, Position};
use crate::storage::{Store, Stored};
use crate::{ChunkUploadConfig, Error, ReceivedFile};

/// The name [`Save::handler`] gives a file that arrived in one request.
const WHOLE: &str = "single";

/// Take the chunk a request carries, keep it, and put the file together when it was the last
/// piece.
///
/// Awaiting it finds the uploaded file in the request's `file` field (or `files[]`), works
/// out which browser library sent it and which chunk it is, and returns a [`Save`] that says
/// whether the file is complete:
///
/// ```no_run
/// use laravel::prelude::*;
/// use serde_json::json;
///
/// pub async fn upload(request: Request) -> laravel::Result<Json<serde_json::Value>> {
///     let save = laravel_chunk_upload::receive(&request).await?;
///
///     if let Some(file) = save.file() {
///         let path = file.store("uploads").await?;
///
///         return Ok(Json(json!({ "path": path, "name": file.client_name() })));
///     }
///
///     Ok(Json(json!({ "done": save.percentage() })))
/// }
/// ```
///
/// A request that isn't a chunk at all, such as a small file a library sends in one piece, is
/// a complete file straight away.
///
/// Before awaiting, [`file`](PendingReceive::file) names the uploaded file yourself,
/// [`key`](PendingReceive::key) keeps the chunks under a key of your own such as the signed-in
/// user's ID, and [`handler`](PendingReceive::handler) skips the detection.
///
/// # Errors
///
/// Awaiting fails with an [`Error`] that carries its own HTTP status: `400` when the request
/// has no file or the chunk's numbers don't add up, `413` when the file is too large or cut
/// into too many chunks, `409` when a byte range arrives ahead of its turn, and `500` when the
/// chunk can't be written.
#[must_use = "awaiting receives the chunk"]
pub fn receive(request: &Request) -> PendingReceive<'_> {
    PendingReceive {
        request,
        file: None,
        handler: None,
        key: None,
    }
}

/// A chunk waiting to be received, from [`receive`]. Awaiting it returns the [`Save`].
#[must_use = "awaiting receives the chunk"]
pub struct PendingReceive<'a> {
    request: &'a Request,
    file: Option<UploadedFile>,
    handler: Option<Arc<dyn Handler>>,
    key: Option<String>,
}

impl std::fmt::Debug for PendingReceive<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingReceive")
            .field("file", &self.file)
            .field(
                "handler",
                &self.handler.as_ref().map(|handler| handler.name()),
            )
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl PendingReceive<'_> {
    /// Receive this uploaded file, rather than the one in the request's `file` or `files[]`
    /// field. Use it when your form names the field something else, or when you validate the
    /// upload yourself first:
    ///
    /// ```no_run
    /// use laravel::http::UploadedFile;
    /// use laravel::prelude::*;
    ///
    /// #[laravel::input]
    /// #[validate(authenticated)]
    /// pub struct Upload {
    ///     #[validate(required)]
    ///     video: UploadedFile,
    /// }
    ///
    /// pub async fn upload(request: Request) -> laravel::Result<String> {
    ///     let form: Upload = request.validate().await?;
    ///     let save = laravel_chunk_upload::receive(&request).file(&form.video).await?;
    ///
    ///     Ok(format!("{}%", save.percentage()))
    /// }
    /// ```
    pub fn file(mut self, file: &UploadedFile) -> Self {
        self.file = Some(file.clone());
        self
    }

    /// Keep the chunks under a key of your own, such as the signed-in user's ID. Chunks sent
    /// with one key can never complete, or be completed by, chunks sent with another.
    ///
    /// The key is added to what [`Naming`] already uses, the session by default.
    pub fn key(mut self, key: impl Display) -> Self {
        self.key = Some(key.to_string());
        self
    }

    /// Read the request with this handler, without asking the others. A request the handler
    /// doesn't recognize is taken as a whole file.
    pub fn handler(mut self, handler: impl Handler) -> Self {
        self.handler = Some(Arc::new(handler));
        self
    }
}

impl<'a> IntoFuture for PendingReceive<'a> {
    type Output = laravel::Result<Save>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let config = settings();

            let file = match self.file {
                Some(file) => file,
                None => uploaded(self.request).await.ok_or(Error::MissingFile)?,
            };

            let detected = {
                let view = ChunkRequest::new(self.request, Some(&file));

                match &self.handler {
                    Some(handler) => handler.detect(&view)?.map(|chunk| (handler.name(), chunk)),
                    None => handler::detect(config.registered(), &view)?,
                }
            };

            let Some((handler, chunk)) = detected else {
                if let Some(limit) = config.max_file_size
                    && file.size() > limit
                {
                    return Err(Error::TooLarge { limit }.into());
                }

                return Ok(Save {
                    file: Some(ReceivedFile::whole(file)),
                    percentage: 100,
                    handler: WHOLE,
                    chunk: None,
                });
            };

            check(&chunk, Some(file.size()), &config)?;

            let name = chunk
                .file_name
                .clone()
                .unwrap_or_else(|| file.client_name().to_owned());
            let key = key(
                handler,
                &chunk,
                named(&chunk, Some(&file)),
                &scope(self.request, config.naming, self.key.as_deref()),
            );
            let store = Store::from_config(&config)?;
            let token = laravel::str::random(16);

            let stored = {
                let (key, position, source) = (key.clone(), chunk.position, file.clone());
                let (expected, limit) = (chunk.total_size, config.max_file_size);

                task::spawn_blocking(move || match position {
                    Position::Part { number, of } => {
                        store.save_part(&key, &token, (number, of), source.path(), expected, limit)
                    }
                    Position::Range { start, end, total } => {
                        store.save_range(&key, &token, (start, end, total), source.path())
                    }
                })
                .await??
            };

            let save = match stored {
                Stored::Waiting { percentage } => Save {
                    file: None,
                    percentage,
                    handler,
                    chunk: Some(chunk),
                },
                Stored::Complete(assembled) => Save {
                    file: Some(ReceivedFile::assembled(
                        assembled,
                        &name,
                        file.client_content_type(),
                    )),
                    percentage: 100,
                    handler,
                    chunk: Some(chunk),
                },
            };

            if config.logging {
                log(&save, &key);
            }

            Ok(save)
        })
    }
}

/// What became of a chunk: the file so far, or the whole file.
///
/// ```no_run
/// # async fn example(request: laravel::http::Request) -> laravel::Result<()> {
/// let save = laravel_chunk_upload::receive(&request).await?;
///
/// if save.is_finished() {
///     // Every chunk has arrived, and `save.file()` is the whole file.
/// } else {
///     // Tell the browser how far along the upload is.
///     let done = save.percentage();
/// }
/// # Ok(()) }
/// ```
#[derive(Debug, Clone)]
pub struct Save {
    file: Option<ReceivedFile>,
    percentage: u8,
    handler: &'static str,
    chunk: Option<Chunk>,
}

impl Save {
    /// Whether the whole file has arrived.
    #[must_use]
    pub const fn is_finished(&self) -> bool {
        self.file.is_some()
    }

    /// The whole file, once every chunk has arrived.
    #[must_use]
    pub const fn file(&self) -> Option<&ReceivedFile> {
        self.file.as_ref()
    }

    /// The whole file, once every chunk has arrived, to keep.
    #[must_use]
    pub fn into_file(self) -> Option<ReceivedFile> {
        self.file
    }

    /// How much of the file has arrived, from 0 to 100. It is 100 exactly when the file is
    /// [finished](Self::is_finished).
    #[must_use]
    pub const fn percentage(&self) -> u8 {
        self.percentage
    }

    /// The name of the handler that recognized the request, such as `resumable` or `dropzone`.
    /// A file that arrived in one request has `single`.
    #[must_use]
    pub const fn handler(&self) -> &'static str {
        self.handler
    }

    /// Which chunk the request carried. `None` for a file that arrived in one request.
    #[must_use]
    pub const fn chunk(&self) -> Option<&Chunk> {
        self.chunk.as_ref()
    }

    /// Whether the request carried a chunk, rather than a whole file.
    #[must_use]
    pub const fn is_chunked(&self) -> bool {
        self.chunk.is_some()
    }
}

/// Ask whether the chunk a request describes has arrived already, without uploading anything.
///
/// Resumable.js, Flow.js and simple-uploader.js send a `GET` request with a chunk's parameters
/// before they upload it (their `testChunks` option), and skip the chunk when the answer is
/// `200`. That is what lets an upload carry on where it stopped after the page was reloaded or
/// the connection dropped. [`test_chunk`] is that answer as a ready-made route handler.
///
/// Give it the same [`key`](PendingProbe::key) you give [`receive`].
///
/// ```no_run
/// use laravel::prelude::*;
///
/// pub async fn test(request: Request) -> laravel::Result<StatusCode> {
///     let arrived = laravel_chunk_upload::probe(&request).await?;
///
///     Ok(if arrived { StatusCode::OK } else { StatusCode::NO_CONTENT })
/// }
/// ```
///
/// # Errors
///
/// Awaiting fails when the chunk's numbers don't add up, or the chunk folder can't be used.
#[must_use = "awaiting looks for the chunk"]
pub fn probe(request: &Request) -> PendingProbe<'_> {
    PendingProbe {
        request,
        handler: None,
        key: None,
    }
}

/// A question about a chunk, from [`probe`]. Awaiting it returns whether the chunk has arrived.
#[must_use = "awaiting looks for the chunk"]
pub struct PendingProbe<'a> {
    request: &'a Request,
    handler: Option<Arc<dyn Handler>>,
    key: Option<String>,
}

impl std::fmt::Debug for PendingProbe<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingProbe")
            .field(
                "handler",
                &self.handler.as_ref().map(|handler| handler.name()),
            )
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl PendingProbe<'_> {
    /// Look among the chunks kept under this key. See [`PendingReceive::key`].
    pub fn key(mut self, key: impl Display) -> Self {
        self.key = Some(key.to_string());
        self
    }

    /// Read the request with this handler, without asking the others.
    pub fn handler(mut self, handler: impl Handler) -> Self {
        self.handler = Some(Arc::new(handler));
        self
    }
}

impl<'a> IntoFuture for PendingProbe<'a> {
    type Output = laravel::Result<bool>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let config = settings();

            let detected = {
                let view = ChunkRequest::new(self.request, None);

                match &self.handler {
                    Some(handler) => handler.detect(&view)?.map(|chunk| (handler.name(), chunk)),
                    None => handler::detect(config.registered(), &view)?,
                }
            };
            let Some((handler, chunk)) = detected else {
                return Ok(false);
            };

            check(&chunk, None, &config)?;

            let key = key(
                handler,
                &chunk,
                named(&chunk, None),
                &scope(self.request, config.naming, self.key.as_deref()),
            );
            let store = Store::from_config(&config)?;

            Ok(task::spawn_blocking(move || match chunk.position {
                Position::Part { number, .. } => store.has_part(&key, number),
                Position::Range { end, .. } => store.range_received(&key) > end,
            })
            .await?)
        })
    }
}

/// A route handler for the `GET` request Resumable.js, Flow.js and simple-uploader.js send
/// before they upload a chunk: `200` when the chunk has arrived, so the library skips it, and
/// `204` when it hasn't, so the library uploads it.
///
/// ```no_run
/// use laravel::prelude::*;
/// # async fn upload(request: Request) -> laravel::Result<String> { Ok(String::new()) }
///
/// # let _ =
/// Application::configure().with_routing(|routing, _| {
///     routing.web(|route| {
///         route.get("/upload", laravel_chunk_upload::test_chunk);
///         route.post("/upload", upload);
///     });
/// });
/// ```
///
/// It looks among the chunks [`receive`] keeps without a [`key`](PendingReceive::key). When
/// you pass a key there, write the handler with [`probe`] and pass the same key.
///
/// # Errors
///
/// Fails as [`probe`] does.
pub async fn test_chunk(request: Request) -> laravel::Result<StatusCode> {
    Ok(if probe(&request).await? {
        StatusCode::OK
    } else {
        StatusCode::NO_CONTENT
    })
}

/// The application's settings, or the defaults when the service provider isn't registered.
pub(crate) fn settings() -> ChunkUploadConfig {
    laravel::config()
        .get::<ChunkUploadConfig>()
        .cloned()
        .unwrap_or_default()
}

#[derive(serde::Deserialize, Validate)]
#[validate(anyone)]
struct Fields {
    #[serde(default)]
    file: Option<UploadedFile>,
    #[serde(default)]
    files: Vec<UploadedFile>,
}

#[derive(serde::Deserialize, Validate)]
#[validate(anyone)]
struct Single {
    #[serde(default)]
    files: Option<UploadedFile>,
}

/// The uploaded file in the field the libraries use: `file`, or jQuery File Upload's `files[]`.
async fn uploaded(request: &Request) -> Option<UploadedFile> {
    if let Ok(fields) = request.validate::<Fields>().await {
        return fields.file.or_else(|| fields.files.into_iter().next());
    }

    // `files` without the brackets is one file, not a list of them.
    request.validate::<Single>().await.ok()?.files
}

/// Refuse a chunk whose numbers can't be true, before anything is written.
fn check(chunk: &Chunk, uploaded: Option<u64>, config: &ChunkUploadConfig) -> Result<(), Error> {
    match chunk.position {
        Position::Part { number, of } => {
            if of == 0 {
                return Err(Error::invalid("the upload says it has no chunks"));
            }
            if of > u64::from(config.max_chunks) {
                return Err(Error::TooManyChunks {
                    chunks: of,
                    limit: config.max_chunks,
                });
            }
            if number == 0 || number > of {
                return Err(Error::invalid(format!(
                    "chunk {number} isn't one of the upload's {of} chunks"
                )));
            }
        }
        Position::Range { start, end, total } => {
            if end < start {
                return Err(Error::invalid("the byte range ends before it starts"));
            }
            if end >= total {
                return Err(Error::invalid(
                    "the byte range runs past the end of the file",
                ));
            }
            if let Some(uploaded) = uploaded
                && uploaded != end - start + 1
            {
                return Err(Error::invalid(format!(
                    "the request carries {uploaded} bytes for a range of {}",
                    end - start + 1
                )));
            }
        }
    }

    if let (Some(limit), Some(total)) = (config.max_file_size, chunk.total_size)
        && total > limit
    {
        return Err(Error::TooLarge { limit });
    }

    Ok(())
}

/// The file name that is part of an upload's key.
///
/// A request that only asks about a chunk carries no file, so the name has to come from the
/// library's parameters for the question and the upload to mean the same file. The name of the
/// uploaded part counts only when the library sends nothing else to tell uploads apart.
fn named<'a>(chunk: &'a Chunk, file: Option<&'a UploadedFile>) -> &'a str {
    match (&chunk.file_name, &chunk.identifier, file) {
        (Some(name), _, _) => name,
        (None, None, Some(file)) => file.client_name(),
        (None, _, _) => "",
    }
}

/// What keeps this visitor's chunks apart from everyone else's.
fn scope(request: &Request, naming: Naming, key: Option<&str>) -> Vec<String> {
    let mut scope = Vec::new();
    let mut browser = naming.browser;

    if naming.session {
        match request.session() {
            Ok(session) => scope.push(format!("session:{}", session.id())),
            // A route without a session, such as an `api` route.
            Err(_) => browser = true,
        }
    }
    if browser {
        scope.push(format!(
            "browser:{}:{}",
            request.ip(),
            request.header("user-agent").unwrap_or("no-browser")
        ));
    }
    if let Some(key) = key {
        scope.push(format!("key:{key}"));
    }

    scope
}

/// The name of one upload's place in the chunk folder: a hash of everything that makes it this
/// upload and no other. Nothing the browser sent reaches a path any other way.
fn key(handler: &str, chunk: &Chunk, name: &str, scope: &[String]) -> String {
    let mut hasher = Sha256::new();
    let mut feed = |label: &str, value: &str| {
        hasher.update(label.as_bytes());
        hasher.update((value.len() as u64).to_le_bytes());
        hasher.update(value.as_bytes());
    };

    feed("handler", handler);
    feed("name", name);
    match &chunk.identifier {
        Some(identifier) => feed("identifier", identifier),
        None => feed("unidentified", ""),
    }
    match chunk.position {
        Position::Part { of, .. } => feed("parts", &of.to_string()),
        Position::Range { total, .. } => feed("bytes", &total.to_string()),
    }
    if let Some(size) = chunk.total_size {
        feed("size", &size.to_string());
    }
    for part in scope {
        feed("scope", part);
    }

    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn log(save: &Save, key: &str) {
    let Some(chunk) = &save.chunk else {
        return;
    };
    let (number, of) = match chunk.position {
        Position::Part { number, of } => (number, of),
        Position::Range { end, total, .. } => (end.saturating_add(1), total),
    };

    match &save.file {
        Some(file) => tracing::info!(
            handler = save.handler,
            upload = key,
            name = file.client_name(),
            bytes = file.size(),
            "chunk upload: the file is complete"
        ),
        None => tracing::info!(
            handler = save.handler,
            upload = key,
            chunk = number,
            of,
            done = save.percentage,
            "chunk upload: a chunk was stored"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ChunkUploadConfig {
        let mut config = ChunkUploadConfig::default();
        config.max_file_size = Some(1000);
        config.max_chunks = 10;
        config
    }

    #[test]
    fn chunk_numbers_have_to_make_sense() {
        let config = config();

        assert!(check(&Chunk::part(1, 1), Some(5), &config).is_ok());
        assert!(check(&Chunk::part(10, 10), Some(5), &config).is_ok());

        for (number, of) in [(0, 3), (4, 3), (1, 0), (u64::MAX, 3)] {
            let error = check(&Chunk::part(number, of), Some(5), &config).unwrap_err();
            assert!(
                matches!(error, Error::InvalidChunk(_)),
                "{number} of {of}: {error:?}"
            );
        }
    }

    #[test]
    fn an_upload_in_too_many_chunks_is_refused() {
        let error = check(&Chunk::part(1, 11), Some(5), &config()).unwrap_err();

        assert!(
            matches!(
                error,
                Error::TooManyChunks {
                    chunks: 11,
                    limit: 10
                }
            ),
            "{error:?}"
        );
    }

    #[test]
    fn byte_ranges_have_to_make_sense() {
        let config = config();

        assert!(check(&Chunk::range(0, 4, 10), Some(5), &config).is_ok());
        assert!(check(&Chunk::range(5, 9, 10), Some(5), &config).is_ok());
        assert!(check(&Chunk::range(5, 9, 10), None, &config).is_ok());

        for (start, end, total, uploaded) in [
            (5, 4, 10, 5),
            (0, 10, 10, 11),
            (0, 4, 10, 4),
            (0, 4, 10, 6),
            (0, 0, 0, 1),
        ] {
            let error =
                check(&Chunk::range(start, end, total), Some(uploaded), &config).unwrap_err();
            assert!(
                matches!(error, Error::InvalidChunk(_)),
                "{start}-{end}/{total}: {error:?}"
            );
        }
    }

    #[test]
    fn a_file_announced_over_the_limit_is_refused_at_its_first_chunk() {
        let mut config = config();

        let error = check(&Chunk::part(1, 5).total_size(1001), Some(5), &config).unwrap_err();
        assert!(
            matches!(error, Error::TooLarge { limit: 1000 }),
            "{error:?}"
        );

        let error = check(&Chunk::range(0, 4, 1001), Some(5), &config).unwrap_err();
        assert!(
            matches!(error, Error::TooLarge { limit: 1000 }),
            "{error:?}"
        );

        assert!(check(&Chunk::part(1, 5).total_size(1000), Some(5), &config).is_ok());

        config.max_file_size = None;
        assert!(check(&Chunk::range(0, 4, u64::MAX), Some(5), &config).is_ok());
    }

    #[test]
    fn a_key_is_a_hash_and_nothing_else() {
        let chunk = Chunk::part(1, 3).identifier("../../../etc/passwd");
        let key = key(
            "resumable",
            &chunk,
            "..\\..\\boot.ini",
            &["session:abc".to_owned()],
        );

        assert_eq!(key.len(), 64);
        assert!(key.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }

    #[test]
    fn every_chunk_of_an_upload_has_the_same_key() {
        let scope = ["session:abc".to_owned()];
        let first = key(
            "resumable",
            &Chunk::part(1, 3).identifier("id").total_size(30),
            "a.bin",
            &scope,
        );
        let last = key(
            "resumable",
            &Chunk::part(3, 3).identifier("id").total_size(30),
            "a.bin",
            &scope,
        );

        assert_eq!(first, last);

        let ranges = [Chunk::range(0, 9, 30), Chunk::range(20, 29, 30)];
        assert_eq!(
            key("content-range", &ranges[0], "a.bin", &scope),
            key("content-range", &ranges[1], "a.bin", &scope)
        );
    }

    #[test]
    fn anything_that_makes_an_upload_another_upload_changes_the_key() {
        let scope = ["session:abc".to_owned()];
        let chunk = Chunk::part(1, 3).identifier("id");
        let base = key("resumable", &chunk, "a.bin", &scope);

        let others = [
            key("flow", &chunk, "a.bin", &scope),
            key("resumable", &chunk, "b.bin", &scope),
            key(
                "resumable",
                &Chunk::part(1, 3).identifier("other"),
                "a.bin",
                &scope,
            ),
            key("resumable", &Chunk::part(1, 3), "a.bin", &scope),
            key(
                "resumable",
                &Chunk::part(1, 4).identifier("id"),
                "a.bin",
                &scope,
            ),
            key("resumable", &chunk.clone().total_size(5), "a.bin", &scope),
            key("resumable", &chunk, "a.bin", &["session:xyz".to_owned()]),
            key("resumable", &chunk, "a.bin", &[]),
            key(
                "resumable",
                &chunk,
                "a.bin",
                &["session:abc".to_owned(), "key:7".to_owned()],
            ),
        ];

        for (index, other) in others.iter().enumerate() {
            assert_ne!(&base, other, "variation {index}");
        }
        let mut unique: Vec<_> = others.to_vec();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), others.len());
    }

    #[test]
    fn values_cannot_be_shuffled_between_the_parts_of_a_key() {
        // The name and the identifier are both the visitor's to choose.
        let one = key("x", &Chunk::part(1, 2).identifier("b"), "a", &[]);
        let other = key("x", &Chunk::part(1, 2).identifier(""), "ab", &[]);

        assert_ne!(one, other);
    }
}
