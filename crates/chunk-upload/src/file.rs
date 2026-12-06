use std::future::{Future, IntoFuture};
use std::path::{Path, PathBuf};
use std::pin::Pin;

use laravel::config::filesystems::LocalDisk;
use laravel::http::UploadedFile;
use laravel::{storage, task};

use crate::storage::Assembled;

/// A file that has arrived whole: every chunk put together, or a file small enough that the
/// browser sent it in one request.
///
/// It reads like Laravel's `UploadedFile`. Keep it with [`store`](Self::store) or
/// [`move_to`](Self::move_to):
///
/// ```no_run
/// use laravel::prelude::*;
/// use serde_json::json;
///
/// pub async fn upload(request: Request) -> laravel::Result<Json<serde_json::Value>> {
///     let save = laravel_chunk_upload::receive(&request).await?;
///
///     let Some(file) = save.file() else {
///         return Ok(Json(json!({ "done": save.percentage() })));
///     };
///
///     let path = file.store("videos").disk("s3").await?;
///
///     Ok(Json(json!({ "path": path, "name": file.client_name() })))
/// }
/// ```
///
/// A file put together from chunks stays in the chunk folder until you store, move or delete
/// it. A file you leave there is deleted by `uploads:clear` once it is old enough.
#[derive(Debug, Clone)]
pub struct ReceivedFile {
    source: Source,
    client_name: String,
    client_content_type: Option<String>,
    content_type: Option<String>,
    extension: Option<String>,
    size: u64,
}

#[derive(Debug, Clone)]
enum Source {
    /// The browser sent the file in one request, and Laravel holds it in a temporary file.
    Whole(UploadedFile),
    /// The file was put together in the chunk folder.
    Assembled {
        path: PathBuf,
        relative: String,
        disk_root: PathBuf,
    },
}

impl ReceivedFile {
    pub(crate) fn whole(file: UploadedFile) -> Self {
        Self {
            client_name: file.client_name().to_owned(),
            client_content_type: file.client_content_type().map(str::to_owned),
            content_type: file.content_type().map(str::to_owned),
            extension: file.extension().map(str::to_owned),
            size: file.size(),
            source: Source::Whole(file),
        }
    }

    pub(crate) fn assembled(
        file: Assembled,
        client_name: &str,
        client_content_type: Option<&str>,
    ) -> Self {
        Self {
            client_name: base_name(client_name),
            client_content_type: client_content_type.map(str::to_owned),
            content_type: file.detected.map(|kind| kind.mime_type().to_owned()),
            extension: file.detected.map(|kind| kind.extension().to_owned()),
            size: file.size,
            source: Source::Assembled {
                path: file.path,
                relative: file.relative,
                disk_root: file.disk_root,
            },
        }
    }

    /// Move the file into a directory of the default disk, under a random name. The name gets
    /// an [`extension`](Self::extension) when the file's contents are a recognized format.
    ///
    /// To use another disk, call `.disk("s3")` before awaiting. Awaiting returns the file's path
    /// on the disk, such as `videos/7kQ2…x9.mp4`. A file on the same local disk as the chunk
    /// folder is renamed into place rather than copied, however large it is. Any other disk
    /// receives it as a stream.
    ///
    /// ```no_run
    /// # async fn example(file: laravel_chunk_upload::ReceivedFile) -> laravel::Result<()> {
    /// let path = file.store("videos").await?;
    /// let path = file.store("videos").disk("s3").await?;
    /// # Ok(()) }
    /// ```
    #[must_use = "awaiting stores the file"]
    pub fn store(&self, directory: impl Into<String>) -> PendingStore<'_> {
        PendingStore {
            file: self,
            directory: directory.into(),
            name: None,
            disk: None,
        }
    }

    /// Move the file into a directory of the default disk, under the name you give.
    ///
    /// Never pass [`client_name`](Self::client_name): the visitor chooses that name, and could
    /// choose the name of someone else's file.
    ///
    /// ```no_run
    /// # async fn example(file: laravel_chunk_upload::ReceivedFile, user_id: u64) -> laravel::Result<()> {
    /// let extension = file.extension().unwrap_or("bin");
    /// let path = file.store_as("exports", format!("{user_id}.{extension}")).await?;
    /// # Ok(()) }
    /// ```
    #[must_use = "awaiting stores the file"]
    pub fn store_as(
        &self,
        directory: impl Into<String>,
        name: impl Into<String>,
    ) -> PendingStore<'_> {
        PendingStore {
            name: Some(name.into()),
            ..self.store(directory)
        }
    }

    /// Move the file to a path on this machine, creating the directories on the way. On the
    /// same filesystem as the chunk folder that is a rename.
    ///
    /// # Errors
    ///
    /// Fails when the file is no longer there, or the destination can't be written.
    pub async fn move_to(&self, destination: impl AsRef<Path>) -> laravel::Result<()> {
        let destination = destination.as_ref().to_path_buf();
        let from = self.path().to_path_buf();
        let rename = matches!(self.source, Source::Assembled { .. });

        task::spawn_blocking(move || -> std::io::Result<()> {
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent)?;
            }

            // A rename can't cross filesystems, and Laravel's temporary file isn't ours to
            // take, so those are copied.
            if rename && std::fs::rename(&from, &destination).is_ok() {
                return Ok(());
            }
            std::fs::copy(&from, &destination)?;
            if rename {
                std::fs::remove_file(&from)?;
            }

            Ok(())
        })
        .await??;

        Ok(())
    }

    /// Delete the file from the chunk folder, when you don't want to keep it after all.
    ///
    /// # Errors
    ///
    /// Fails when the file is there and can't be deleted.
    pub async fn delete(&self) -> laravel::Result<()> {
        let Source::Assembled { path, .. } = &self.source else {
            return Ok(());
        };
        let path = path.clone();

        task::spawn_blocking(move || match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        })
        .await??;

        Ok(())
    }

    /// The file's name on the visitor's computer, without any directory. The visitor still
    /// chooses the name, so never use it as a file name without changing it.
    #[must_use]
    pub fn client_name(&self) -> &str {
        &self.client_name
    }

    /// The extension of the file's name on the visitor's computer, if it has one.
    #[must_use]
    pub fn client_extension(&self) -> Option<&str> {
        Path::new(&self.client_name)
            .extension()
            .and_then(|extension| extension.to_str())
    }

    /// The content type the browser sent with the last chunk, which the visitor controls. Many
    /// libraries send every chunk as `application/octet-stream`. For the type detected from the
    /// file's bytes, use [`content_type`](Self::content_type).
    #[must_use]
    pub fn client_content_type(&self) -> Option<&str> {
        self.client_content_type.as_deref()
    }

    /// The file's content type, detected from its bytes, such as `video/mp4`. `None` unless the
    /// bytes are in a recognized format. Plain text isn't one.
    #[must_use]
    pub fn content_type(&self) -> Option<&str> {
        self.content_type.as_deref()
    }

    /// The extension for the file's content, detected from its bytes, such as `mp4`, whatever
    /// name the visitor gave the file.
    #[must_use]
    pub fn extension(&self) -> Option<&str> {
        self.extension.as_deref()
    }

    /// The file's size, in bytes.
    #[must_use]
    pub const fn size(&self) -> u64 {
        self.size
    }

    /// Where the file is right now: in the chunk folder, or in Laravel's temporary file when
    /// the browser sent it in one request.
    #[must_use]
    pub fn path(&self) -> &Path {
        match &self.source {
            Source::Whole(file) => file.path(),
            Source::Assembled { path, .. } => path,
        }
    }

    /// Whether the file was put together from chunks, rather than sent in one request.
    #[must_use]
    pub const fn is_assembled(&self) -> bool {
        matches!(self.source, Source::Assembled { .. })
    }

    /// The file's contents, all in memory. A chunked upload is usually too large for that:
    /// read it from [`path`](Self::path) instead.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be read.
    pub async fn bytes(&self) -> laravel::Result<Vec<u8>> {
        let path = self.path().to_path_buf();

        Ok(task::spawn_blocking(move || std::fs::read(path)).await??)
    }
}

/// A file waiting to be moved to a storage disk, from [`ReceivedFile::store`] or
/// [`ReceivedFile::store_as`]. Awaiting it moves the file and returns its path on the disk.
#[derive(Debug)]
#[must_use = "awaiting stores the file"]
pub struct PendingStore<'a> {
    file: &'a ReceivedFile,
    directory: String,
    name: Option<String>,
    disk: Option<String>,
}

impl PendingStore<'_> {
    /// Store the file on this disk instead of the default disk.
    pub fn disk(mut self, name: impl Into<String>) -> Self {
        self.disk = Some(name.into());
        self
    }
}

impl<'a> IntoFuture for PendingStore<'a> {
    type Output = laravel::Result<String>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let (path, relative, disk_root) = match &self.file.source {
                Source::Whole(upload) => {
                    let pending = match self.name {
                        Some(name) => upload.store_as(self.directory, name),
                        None => upload.store(self.directory),
                    };

                    return match self.disk {
                        Some(disk) => pending.disk(disk).await,
                        None => pending.await,
                    };
                }
                Source::Assembled {
                    path,
                    relative,
                    disk_root,
                } => (path, relative, disk_root),
            };

            let destination = match &self.disk {
                Some(name) => storage::disk(name)?,
                None => storage::default_disk()?,
            };

            let name = self.name.unwrap_or_else(|| {
                let mut name = laravel::str::random(40);
                if let Some(extension) = &self.file.extension {
                    name.push('.');
                    name.push_str(extension);
                }
                name
            });
            let directory = self.directory.trim_matches('/');
            let stored = if directory.is_empty() {
                name
            } else {
                format!("{directory}/{name}")
            };

            if !path.is_file() {
                return Err(laravel::Error::msg(format!(
                    "the uploaded file `{}` is no longer in the chunk folder: it was stored, moved or deleted already",
                    self.file.client_name
                )));
            }

            // The chunk folder's own disk, so that a destination with the same root is a rename.
            let chunks = storage::build(LocalDisk::new(disk_root.clone()))?;
            chunks
                .move_to_disk_as(&destination, relative, &stored)
                .await?;

            Ok(stored)
        })
    }
}

/// The part of a name after the last `/` or `\`, so a name is never a path.
fn base_name(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_never_a_path() {
        assert_eq!(base_name("holiday.mp4"), "holiday.mp4");
        assert_eq!(base_name("../../etc/passwd"), "passwd");
        assert_eq!(base_name("C:\\Users\\taylor\\holiday.mp4"), "holiday.mp4");
        assert_eq!(base_name("folder/"), "");
        assert_eq!(base_name(""), "");
    }
}
