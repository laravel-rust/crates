use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use bytes::{Bytes, BytesMut};
use flate2::write::DeflateEncoder;
use laravel::http::{Download, client};
use laravel::prelude::{IntoResponse, Response};
use laravel::storage;
use laravel::stream::{
    BoxStream, Stream, StreamExt as _, TryStreamExt as _, iter, once, try_stream,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::entry::{Entry, Source, base_name, clean_name, resolve_conflicts};
use crate::format::{Archive, MAX_TEXT_BYTES};
use crate::{Compression, Conflict, Error, ZipstreamConfig};

/// How much of a file is read, and compressed, at a time.
const CHUNK_BYTES: usize = 64 * 1024;

/// How many files a check looks up at once. Looking a file up on a remote disk is a request.
const LOOKUPS: usize = 16;

/// A file's contents as they are read.
type Chunks = BoxStream<'static, laravel::Result<Bytes>>;

/// A zip file that is built while it is sent.
///
/// Return one from a handler and the browser downloads it. Each file is read as the zip is
/// written, so a zip of any size uses a small, fixed amount of memory:
///
/// ```no_run
/// use laravel_zipstream::Zip;
///
/// pub async fn download() -> Zip {
///     Zip::create("package.zip")
///         .add("/path/to/Some File.pdf")
///         .add_as("/path/to/data.xlsx", "Export.xlsx")
///         .add_raw("Hello world", "hello.txt")
///         .add_from_disk("s3", "reports/q3.pdf")
///         .add_url("https://example.com/logo.png")
/// }
/// ```
#[derive(Debug, Clone)]
#[must_use = "a zip does nothing unless it is returned, streamed, or saved"]
pub struct Zip {
    name: String,
    entries: Vec<Entry>,
    invalid: Option<String>,
    compression: Option<Compression>,
    conflicts: Option<Conflict>,
    comment: Option<String>,
    plan: Option<Plan>,
}

impl Zip {
    /// Start a zip that downloads under `name`, such as `package.zip`.
    pub fn create(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            entries: Vec::new(),
            invalid: None,
            compression: None,
            conflicts: None,
            comment: None,
            plan: None,
        }
    }

    /// Add a file from this machine, under its own file name.
    #[expect(
        clippy::should_implement_trait,
        reason = "the name is the PHP package's, and adding a file to a zip isn't arithmetic"
    )]
    pub fn add(self, path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        let name = base_name(&path.to_string_lossy()).to_owned();

        self.push(name, Source::Path(path.to_path_buf()))
    }

    /// Add a file from this machine under another name. A name with slashes puts the file in
    /// folders: `add_as("/tmp/log.txt", "logs/today.txt")`.
    pub fn add_as(self, path: impl AsRef<Path>, name: impl Into<String>) -> Self {
        self.push(name.into(), Source::Path(path.as_ref().to_path_buf()))
    }

    /// Add several files from this machine, each under its own file name.
    pub fn add_all<P: AsRef<Path>>(mut self, paths: impl IntoIterator<Item = P>) -> Self {
        for path in paths {
            self = self.add(path);
        }

        self
    }

    /// Add a file whose contents you already hold, such as a CSV you just generated. The
    /// contents come first and the file's name in the zip second.
    pub fn add_raw(self, contents: impl Into<Bytes>, name: impl Into<String>) -> Self {
        self.push(name.into(), Source::Raw(contents.into()))
    }

    /// Add a file from a [storage disk](https://laravel.com/rust/docs/filesystem), under its
    /// own file name.
    pub fn add_from_disk(self, disk: impl Into<String>, path: impl Into<String>) -> Self {
        let path = path.into();
        let name = base_name(&path).to_owned();

        self.add_from_disk_as(disk, path, name)
    }

    /// Add a file from a storage disk under another name.
    pub fn add_from_disk_as(
        self,
        disk: impl Into<String>,
        path: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        self.push(
            name.into(),
            Source::Disk {
                disk: Some(disk.into()),
                path: path.into(),
            },
        )
    }

    /// Add a file from the default storage disk, under its own file name.
    pub fn add_from_default_disk(self, path: impl Into<String>) -> Self {
        let path = path.into();
        let name = base_name(&path).to_owned();

        self.push(name, Source::Disk { disk: None, path })
    }

    /// Add a file that is downloaded while the zip is written, under the last part of its URL.
    pub fn add_url(self, url: impl Into<String>) -> Self {
        let url = url.into();
        let name = base_name(&url).to_owned();

        self.push(name, Source::Url(url))
    }

    /// Add a file that is downloaded while the zip is written, under another name.
    pub fn add_url_as(self, url: impl Into<String>, name: impl Into<String>) -> Self {
        self.push(name.into(), Source::Url(url.into()))
    }

    /// Store or compress this zip's files, whatever the configuration says.
    pub fn compression(mut self, compression: Compression) -> Self {
        self.compression = Some(compression);
        self.plan = None;
        self
    }

    /// Choose what happens when two files share a name, whatever the configuration says.
    pub fn conflicts(mut self, conflicts: Conflict) -> Self {
        self.conflicts = Some(conflicts);
        self.plan = None;
        self
    }

    /// Attach a comment to the zip, which unzip tools show. A zip holds 65,535 bytes of
    /// comment, and a longer one is cut to fit.
    pub fn comment(mut self, comment: impl Into<String>) -> Self {
        let mut comment = comment.into();
        let mut end = comment.len().min(MAX_TEXT_BYTES);

        while !comment.is_char_boundary(end) {
            end -= 1;
        }

        comment.truncate(end);
        self.comment = Some(comment);
        self.plan = None;
        self
    }

    /// The name the zip downloads under.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How many files have been added, before files that share a name are settled.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no file has been added.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The size of the finished zip in bytes, once [`checked`](Self::checked) has measured it.
    ///
    /// A size can be known ahead of time when the files are stored rather than compressed and
    /// none of them is a URL. Otherwise, and before `checked`, this is `None`.
    #[must_use]
    pub fn predicted_size(&self) -> Option<u64> {
        self.plan.as_ref().and_then(|plan| plan.length)
    }

    /// Check every file before the download starts, and work out how big the zip will be.
    ///
    /// A response has already begun by the time a zip is written, so a missing file can only
    /// cut the download short. Call `checked` in the handler to return an error instead:
    ///
    /// ```no_run
    /// use laravel_zipstream::Zip;
    ///
    /// pub async fn download() -> laravel::Result<Zip> {
    ///     Zip::create("package.zip")
    ///         .add("/path/to/report.pdf")
    ///         .checked()
    ///         .await
    /// }
    /// ```
    ///
    /// A checked zip also knows its [size](Self::predicted_size) when the files are stored
    /// and none is a URL. The download then carries a `Content-Length` header, so the browser
    /// shows how much is left.
    ///
    /// Local files and files on storage disks are checked. A URL isn't requested until the
    /// zip is written.
    ///
    /// # Errors
    ///
    /// Returns an error when a name is unusable, a local file isn't a readable file, or a file
    /// is missing from its disk.
    pub async fn checked(mut self) -> laravel::Result<Self> {
        let mut plan = self.planned()?;
        plan.look_up().await?;
        plan.length = plan.measure();
        self.plan = Some(plan);

        Ok(self)
    }

    /// The zip as a stream of chunks, for a response or a destination of your own.
    ///
    /// The stream ends with an error if a file can't be read to its end.
    pub fn into_stream(self) -> impl Stream<Item = laravel::Result<Bytes>> + Send + 'static {
        self.stream(false)
    }

    /// Write the zip into a folder on this machine, and return the path it was written to.
    ///
    /// The file takes the zip's name: `Zip::create("package.zip").save_to("/exports")` writes
    /// `/exports/package.zip`. The folder is created if it doesn't exist.
    ///
    /// # Errors
    ///
    /// Returns an error when a file can't be read or the zip can't be written.
    pub async fn save_to(self, folder: impl AsRef<Path>) -> laravel::Result<PathBuf> {
        let folder = folder.as_ref();
        let path = folder.join(self.file_name());

        tokio::fs::create_dir_all(folder).await?;

        // A zip of many small files arrives as many small chunks, which are gathered here
        // so that each one isn't a write of its own.
        let file = tokio::fs::File::create(&path).await?;
        let mut file = tokio::io::BufWriter::with_capacity(4 * CHUNK_BYTES, file);
        let mut chunks = std::pin::pin!(self.into_stream());

        while let Some(chunk) = chunks.try_next().await? {
            file.write_all(&chunk).await?;
        }

        file.flush().await?;

        Ok(path)
    }

    /// Write the zip into a folder on a storage disk, and return its path on that disk.
    ///
    /// `Zip::create("package.zip").save_to_disk("s3", "exports")` writes `exports/package.zip`.
    ///
    /// # Errors
    ///
    /// Returns an error when a file can't be read or the disk refuses the zip.
    pub async fn save_to_disk(self, disk: &str, folder: &str) -> laravel::Result<String> {
        let folder = folder.trim_matches('/');
        let path = if folder.is_empty() {
            self.file_name().to_owned()
        } else {
            format!("{folder}/{}", self.file_name())
        };

        storage::disk(disk)?
            .write_stream(&path, self.into_stream())
            .await?;

        Ok(path)
    }

    /// The zip's own file name, without any folders it was given.
    fn file_name(&self) -> &str {
        match base_name(&self.name) {
            "" => "archive.zip",
            name => name,
        }
    }

    fn push(mut self, name: String, source: Source) -> Self {
        match clean_name(&name) {
            Some(name) if name.len() <= MAX_TEXT_BYTES => self.entries.push(Entry { name, source }),
            _ => {
                self.invalid.get_or_insert(name);
            }
        }

        self.plan = None;
        self
    }

    /// Settle the names. No file is touched: a zip that isn't checked meets each file when
    /// the download reaches it, so the download starts at once however many files there are.
    fn planned(&self) -> Result<Plan, Error> {
        if let Some(name) = &self.invalid {
            return Err(Error::InvalidName(name.clone()));
        }

        let defaults = laravel::config()
            .get::<ZipstreamConfig>()
            .copied()
            .unwrap_or_default();

        let entries = resolve_conflicts(
            self.entries.clone(),
            self.conflicts.unwrap_or(defaults.conflicts),
        );

        Ok(Plan {
            files: entries
                .into_iter()
                .map(|Entry { name, source }| PlannedFile {
                    name,
                    source,
                    size: None,
                    modified: None,
                })
                .collect(),
            compression: self.compression.unwrap_or(defaults.compression),
            comment: self.comment.clone().unwrap_or_default(),
            length: None,
        })
    }

    /// The zip as a stream. With `exact`, a file whose length differs from the plan fails
    /// the stream, because the response has promised the zip's length.
    fn stream(
        mut self,
        exact: bool,
    ) -> impl Stream<Item = laravel::Result<Bytes>> + Send + 'static {
        try_stream! {
            let plan = match self.plan.take() {
                Some(plan) => plan,
                None => self.planned()?,
            };

            let started = SystemTime::now();
            let deflate = plan.compression == Compression::Deflate;
            let mut archive = Archive::new();

            for file in plan.files {
                let Opened { size, modified, mut chunks } = open(&file).await?;

                yield archive.begin(
                    &file.name,
                    file.modified.or(modified).unwrap_or(started),
                    file.size.or(size),
                    deflate,
                );

                let mut encoder =
                    deflate.then(|| DeflateEncoder::new(Vec::new(), flate2::Compression::default()));
                let mut checksum = crc32fast::Hasher::new();
                let mut uncompressed: u64 = 0;
                let mut compressed: u64 = 0;

                while let Some(chunk) = chunks.try_next().await? {
                    checksum.update(&chunk);
                    uncompressed += chunk.len() as u64;

                    if exact && file.size.is_some_and(|size| uncompressed > size) {
                        Err(Error::SizeChanged(file.name.clone()))?;
                    }

                    match encoder.as_mut() {
                        None => {
                            if !chunk.is_empty() {
                                compressed += chunk.len() as u64;
                                yield chunk;
                            }
                        }
                        Some(encoder) => {
                            // Compressing is work for the processor, so a large chunk is taken
                            // a piece at a time and other tasks get a turn in between.
                            for piece in chunk.chunks(CHUNK_BYTES) {
                                encoder.write_all(piece)?;

                                let out = std::mem::take(encoder.get_mut());
                                if !out.is_empty() {
                                    compressed += out.len() as u64;
                                    yield Bytes::from(out);
                                }

                                tokio::task::yield_now().await;
                            }
                        }
                    }
                }

                if let Some(encoder) = encoder {
                    let out = encoder.finish()?;
                    if !out.is_empty() {
                        compressed += out.len() as u64;
                        yield Bytes::from(out);
                    }
                }

                if exact && file.size != Some(uncompressed) {
                    Err(Error::SizeChanged(file.name.clone()))?;
                }

                yield archive.finish(checksum.finalize(), compressed, uncompressed);
            }

            yield archive.end(&plan.comment);
        }
    }
}

impl IntoResponse for Zip {
    fn into_response(mut self) -> Response {
        // Settling the names takes no I/O, so a zip that can't be built for that reason is
        // an error page rather than a download that breaks off.
        if self.plan.is_none() {
            match self.planned() {
                Ok(plan) => self.plan = Some(plan),
                Err(error) => return laravel::Error::from(error).into_response(),
            }
        }

        let name = self.file_name().to_owned();
        let length = self.predicted_size();
        let download = Download::try_stream(name, self.stream(length.is_some()))
            .content_type("application/zip");

        match length {
            Some(length) => download
                .with_header("content-length", length.to_string())
                .into_response(),
            None => download.into_response(),
        }
    }
}

/// A zip whose names are settled. A check also fills in what it found out about each file.
#[derive(Debug, Clone)]
struct Plan {
    files: Vec<PlannedFile>,
    compression: Compression,
    comment: String,
    /// The length of the finished zip, where it can be known before the zip is written.
    length: Option<u64>,
}

#[derive(Debug, Clone)]
struct PlannedFile {
    name: String,
    source: Source,
    /// The length of the file's contents, once a check has looked the file up. A URL's
    /// length isn't known until it is downloaded.
    size: Option<u64>,
    /// When the file was last changed, once a check has looked the file up.
    modified: Option<SystemTime>,
}

/// A file that has been opened to be read into the zip.
struct Opened {
    size: Option<u64>,
    modified: Option<SystemTime>,
    chunks: Chunks,
}

impl Plan {
    /// Look every file up: that it is there, how long it is, and when it last changed.
    async fn look_up(&mut self) -> laravel::Result<()> {
        let now = SystemTime::now();

        // Each lookup owns its source. Lookups that borrowed from the plan would make the
        // future of a handler that awaits `checked` one the compiler can't prove is `Send`.
        let sources: Vec<Source> = self.files.iter().map(|file| file.source.clone()).collect();
        let found: Vec<(Option<u64>, SystemTime)> = iter(sources)
            .map(move |source| look_up(source, now))
            .buffered(LOOKUPS)
            .try_collect()
            .await?;

        for (file, (size, modified)) in self.files.iter_mut().zip(found) {
            file.size = size;
            file.modified = Some(modified);
        }

        Ok(())
    }

    /// The length of the finished zip, found by laying the archive out without its data. It
    /// can be known when every file's length is known and nothing is compressed.
    fn measure(&self) -> Option<u64> {
        if self.compression != Compression::Store {
            return None;
        }

        let mut archive = Archive::new();

        for file in &self.files {
            let size = file.size?;

            archive.begin(
                &file.name,
                file.modified.unwrap_or(UNIX_EPOCH),
                Some(size),
                false,
            );
            archive.finish(0, size, size);
        }

        let files = archive.offset();
        let directory = archive.end(&self.comment).len() as u64;

        Some(files + directory)
    }
}

fn open_disk(name: Option<&str>) -> laravel::Result<storage::Disk> {
    match name {
        Some(name) => storage::disk(name),
        None => storage::default_disk(),
    }
}

/// A file's length, where it has one before it is read, and when it last changed.
async fn look_up(source: Source, now: SystemTime) -> laravel::Result<(Option<u64>, SystemTime)> {
    match source {
        Source::Raw(contents) => Ok((Some(contents.len() as u64), now)),
        Source::Path(path) => match tokio::fs::metadata(&path).await {
            Ok(metadata) if metadata.is_file() => {
                Ok((Some(metadata.len()), metadata.modified().unwrap_or(now)))
            }
            _ => Err(not_a_file(&path).into()),
        },
        Source::Disk { disk, path } => {
            let metadata = open_disk(disk.as_deref())?.metadata(&path).await?;

            Ok((Some(metadata.size), metadata.last_modified.unwrap_or(now)))
        }
        Source::Url(_) => Ok((None, now)),
    }
}

/// Start reading a file.
async fn open(file: &PlannedFile) -> laravel::Result<Opened> {
    match &file.source {
        Source::Raw(contents) => {
            let contents = contents.clone();

            Ok(Opened {
                size: Some(contents.len() as u64),
                modified: None,
                chunks: once(async move { Ok(contents) }).boxed(),
            })
        }
        Source::Path(path) => {
            // Opening a folder succeeds on some systems, so the file is asked what it is.
            let opened = match tokio::fs::File::open(path).await {
                Ok(opened) => opened,
                Err(_) => return Err(not_a_file(path).into()),
            };
            let metadata = match opened.metadata().await {
                Ok(metadata) if metadata.is_file() => metadata,
                _ => return Err(not_a_file(path).into()),
            };

            Ok(Opened {
                size: Some(metadata.len()),
                modified: metadata.modified().ok(),
                chunks: read(opened).boxed(),
            })
        }
        Source::Disk { disk, path } => {
            let read = open_disk(disk.as_deref())?.read_stream(path).await?;

            Ok(Opened {
                size: Some(read.metadata.size),
                modified: read.metadata.last_modified,
                chunks: read.stream,
            })
        }
        Source::Url(url) => {
            // A URL may carry a signature in its query string, and the HTTP client's errors
            // name the URL they called. So its errors are replaced with ones that leave the
            // query string out.
            let failed = {
                let name = file.name.clone();
                let url = without_query(url);

                move || Error::DownloadFailed {
                    name: name.clone(),
                    url: url.clone(),
                }
            };

            let response = client::get(url.as_str())
                .stream()
                .await
                .map_err(|_| failed())?;

            if !response.successful() {
                return Err(Error::DownloadRefused {
                    name: file.name.clone(),
                    url: without_query(url),
                    status: response.status().as_u16(),
                }
                .into());
            }

            // Only a hint: it decides the form a very large file is written in.
            let size = response
                .header("content-length")
                .and_then(|length| length.parse().ok());
            let chunks = response
                .chunks()
                .map_err(move |_| laravel::Error::from(failed()));

            Ok(Opened {
                size,
                modified: None,
                chunks: chunks.boxed(),
            })
        }
    }
}

/// An open file, a chunk at a time.
fn read(mut file: tokio::fs::File) -> impl Stream<Item = laravel::Result<Bytes>> + Send + 'static {
    try_stream! {
        let mut buffer = BytesMut::with_capacity(CHUNK_BYTES);

        while file.read_buf(&mut buffer).await? > 0 {
            yield buffer.split().freeze();
            buffer.reserve(CHUNK_BYTES);
        }
    }
}

/// Why a path can't be read as a file. `add("https://...")` works in the PHP package, so a
/// URL gets an error that says what to call instead.
fn not_a_file(path: &Path) -> Error {
    let path = path.to_string_lossy();

    if path.contains("://") {
        Error::NotLocal(without_query(&path))
    } else {
        Error::NotAFile(path.into_owned())
    }
}

/// A URL as far as its path: no query string, fragment, or user name and password.
fn without_query(url: &str) -> String {
    let url = url.split(['?', '#']).next().unwrap_or(url);

    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };

    let (authority, path) = match rest.split_once('/') {
        Some((authority, path)) => (authority, Some(path)),
        None => (rest, None),
    };
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);

    match path {
        Some(path) => format!("{scheme}://{host}/{path}"),
        None => format!("{scheme}://{host}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_as_files_are_added() {
        let zip = Zip::create("package.zip")
            .add("/path/to/Some File.pdf")
            .add_as("/path/to/data.xlsx", "/exports/../Export.xlsx")
            .add_raw("hello", "notes\\today.txt")
            .add_from_disk("s3", "reports/2026/q3.pdf")
            .add_from_default_disk("avatars/1.png")
            .add_url("https://example.com/files/logo.png?v=2")
            .add_url_as("https://example.com/download?id=7", "manual.pdf");

        let names: Vec<&str> = zip
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();

        assert_eq!(
            names,
            [
                "Some File.pdf",
                "exports/Export.xlsx",
                "notes/today.txt",
                "q3.pdf",
                "1.png",
                "logo.png",
                "manual.pdf",
            ]
        );
        assert_eq!(zip.len(), 7);
        assert!(!zip.is_empty());
        assert_eq!(zip.name(), "package.zip");
    }

    #[test]
    fn an_unusable_name_is_remembered_for_the_check() {
        let zip = Zip::create("package.zip").add_raw("hello", "../..");

        assert!(zip.is_empty());
        assert_eq!(zip.invalid.as_deref(), Some("../.."));

        let long = "a".repeat(MAX_TEXT_BYTES + 1);
        let zip = Zip::create("package.zip").add_raw("hello", long.clone());

        assert_eq!(zip.invalid, Some(long));
    }

    #[test]
    fn the_zip_is_named_by_its_last_path_component() {
        assert_eq!(Zip::create("package.zip").file_name(), "package.zip");
        assert_eq!(
            Zip::create("exports/2026/package.zip").file_name(),
            "package.zip"
        );
        assert_eq!(Zip::create("").file_name(), "archive.zip");
    }

    #[test]
    fn a_long_comment_is_cut_at_a_character() {
        let zip = Zip::create("a.zip").comment("é".repeat(40_000));
        let comment = zip.comment.unwrap();

        assert_eq!(comment.len(), MAX_TEXT_BYTES - 1);
        assert!(comment.chars().all(|character| character == 'é'));
    }

    #[test]
    fn urls_in_errors_lose_their_secrets() {
        assert_eq!(
            without_query("https://bucket.s3.amazonaws.com/a/b.pdf?X-Amz-Signature=abc#top"),
            "https://bucket.s3.amazonaws.com/a/b.pdf"
        );
        assert_eq!(
            without_query("https://user:secret@example.com/file.zip"),
            "https://example.com/file.zip"
        );
        assert_eq!(
            without_query("https://example.com?token=1"),
            "https://example.com"
        );
        assert_eq!(without_query("not a url"), "not a url");
    }
}
