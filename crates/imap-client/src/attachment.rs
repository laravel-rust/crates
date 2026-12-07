//! Attachments of a message.

use std::fmt;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use bytes::Bytes;
use laravel::storage::Disk;
use serde::Serialize;

use crate::error::Error;
use crate::message::Message;

/// A file attached to a message, or an image shown in its HTML: the PHP package's
/// `Attachment`.
///
/// Its content is decoded, from base64 or quoted-printable, when the message is fetched. It
/// serializes to its details without the content, so a handler can list attachments with
/// `Json(message.attachments())`.
#[derive(Clone, Serialize)]
pub struct Attachment {
    pub(crate) id: String,
    pub(crate) content_id: Option<String>,
    pub(crate) name: String,
    pub(crate) filename: String,
    pub(crate) content_type: String,
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) disposition: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) size: usize,
    pub(crate) part_number: usize,
    pub(crate) hash: String,
    #[serde(skip)]
    pub(crate) content: Bytes,
    #[serde(skip)]
    pub(crate) sanitize: bool,
}

impl fmt::Debug for Attachment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Attachment")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("filename", &self.filename)
            .field("content_type", &self.content_type)
            .field("disposition", &self.disposition)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl Attachment {
    /// The attachment's ID: its `Content-ID` without the angle brackets, which an HTML body
    /// refers to as `cid:<id>`, or else its [`hash`](Self::hash).
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The `Content-ID` header, as written.
    #[must_use]
    pub fn content_id(&self) -> Option<&str> {
        self.content_id.as_deref()
    }

    /// The name the `Content-Type` gives, decoded, else the file name the
    /// `Content-Disposition` gives, else the [`hash`](Self::hash).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The file name the `Content-Disposition` gives, decoded, else the name the
    /// `Content-Type` gives, else the [`hash`](Self::hash). With `IMAP_SANITIZE_FILENAMES` on,
    /// slashes, backslashes, colons and runs of dots are gone.
    #[must_use]
    pub fn filename(&self) -> &str {
        &self.filename
    }

    /// The MIME type the message declares, such as `application/pdf`.
    #[must_use]
    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    /// The kind of content, from the MIME type: `application`, `audio`, `image`, `message`,
    /// `model`, `multipart`, `text`, `video`, or `other`. The PHP package calls it `type`.
    #[must_use]
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// `attachment` or `inline`, when the message says.
    #[must_use]
    pub fn disposition(&self) -> Option<&str> {
        self.disposition.as_deref()
    }

    /// Whether the message shows it inline, such as an image in its HTML.
    #[must_use]
    pub fn is_inline(&self) -> bool {
        self.disposition
            .as_deref()
            .is_some_and(|disposition| disposition.eq_ignore_ascii_case("inline"))
    }

    /// The `Content-Description`, decoded.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// The size of the decoded content, in bytes.
    #[must_use]
    pub fn size(&self) -> usize {
        self.size
    }

    /// The attachment's position among the parts of the message, from 0.
    #[must_use]
    pub fn part_number(&self) -> usize {
        self.part_number
    }

    /// A CRC-32C of the raw part, in hexadecimal, to tell attachments apart. Two attachments
    /// can share one, rarely.
    #[must_use]
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// The decoded content.
    #[must_use]
    pub fn content(&self) -> &[u8] {
        &self.content
    }

    /// The decoded content, as cheap-to-clone bytes.
    #[must_use]
    pub fn bytes(&self) -> Bytes {
        self.content.clone()
    }

    /// The MIME type of the content, from its first bytes, else the declared one: the PHP
    /// package's `getMimeType`.
    #[must_use]
    pub fn mime_type(&self) -> String {
        infer::get(&self.content).map_or_else(
            || self.content_type.clone(),
            |kind| kind.mime_type().to_owned(),
        )
    }

    /// The usual file extension for the content, else the one of the file name.
    #[must_use]
    pub fn extension(&self) -> Option<String> {
        if let Some(kind) = infer::get(&self.content) {
            return Some(kind.extension().to_owned());
        }
        let from_name = |name: &str| {
            Path::new(name)
                .extension()
                .and_then(|extension| extension.to_str())
                .filter(|extension| !extension.is_empty())
                .map(str::to_lowercase)
        };
        from_name(&self.filename)
            .or_else(|| from_name(&self.name))
            .or_else(|| {
                mime_guess::get_mime_extensions_str(&self.content_type)
                    .and_then(|extensions| extensions.first())
                    .map(|extension| (*extension).to_owned())
            })
    }

    /// The content in base64: the PHP package's mask method `getContentBase64Encoded`.
    #[must_use]
    pub fn content_base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(&self.content)
    }

    /// A `data:` URL of the content, to show an image in a page: the PHP package's mask method
    /// `getImageSrc`.
    #[must_use]
    pub fn image_src(&self) -> String {
        format!(
            "data:{};base64,{}",
            self.content_type,
            self.content_base64()
        )
    }

    /// The message itself, for an attached message (`message/rfc822`).
    #[must_use]
    pub fn as_message(&self) -> Option<Message> {
        (self.kind == "message").then(|| Message::parse(self.content.to_vec()))
    }

    /// Write the content to a file named after the attachment in `directory`, and return its
    /// path: the PHP package's `save`.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be written.
    pub async fn save(&self, directory: impl AsRef<Path>) -> Result<PathBuf, Error> {
        self.save_as(directory, &self.filename.clone()).await
    }

    /// Write the content to `directory/filename`, and return its path. The name is sanitized
    /// as the attachment's own is.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be written.
    pub async fn save_as(
        &self,
        directory: impl AsRef<Path>,
        filename: &str,
    ) -> Result<PathBuf, Error> {
        let name = self.file_name(filename);
        let path = directory.as_ref().join(name);
        tokio::fs::write(&path, &self.content)
            .await
            .map_err(|error| Error::Io(format!("{} can't be written: {error}", path.display())))?;
        Ok(path)
    }

    /// Store the content on a disk of Laravel's file storage, in `directory` and under the
    /// attachment's file name, and return its path on the disk.
    ///
    /// ```no_run
    /// # async fn example(attachment: laravel_imap_client::Attachment) -> laravel::Result<()> {
    /// let path = attachment.store(&laravel::storage::disk("local")?, "invoices").await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails as the disk's `put` does.
    pub async fn store(&self, disk: &Disk, directory: &str) -> laravel::Result<String> {
        self.store_as(disk, directory, &self.filename.clone()).await
    }

    /// Store the content on a disk as `directory/filename`, and return its path on the disk.
    ///
    /// # Errors
    ///
    /// Fails as the disk's `put` does.
    pub async fn store_as(
        &self,
        disk: &Disk,
        directory: &str,
        filename: &str,
    ) -> laravel::Result<String> {
        let name = self.file_name(filename);
        let directory = directory.trim_matches('/');
        let path = if directory.is_empty() {
            name
        } else {
            format!("{directory}/{name}")
        };
        disk.put(&path, self.content.clone()).await?;
        Ok(path)
    }

    /// A name safe to use as a file name.
    fn file_name(&self, name: &str) -> String {
        let name = if self.sanitize {
            sanitize(name)
        } else {
            name.to_owned()
        };
        if name.is_empty() || name == "." || name == ".." {
            self.hash.clone()
        } else {
            name
        }
    }
}

/// Remove what could make a name reach outside a directory, as the PHP package does: slashes,
/// backslashes, NUL and colons go, and runs of dots become one.
pub(crate) fn sanitize(name: &str) -> String {
    let starts_with_dots = name.starts_with("..");
    let mut sanitized = String::with_capacity(name.len());
    for character in name.chars() {
        match character {
            '\\' | '/' | '\0' | ':' => {}
            '.' if sanitized.ends_with('.') => {}
            other => sanitized.push(other),
        }
    }
    if starts_with_dots {
        sanitized.remove(0);
    }
    sanitized
}

/// CRC-32C (Castagnoli) of some bytes.
pub(crate) fn crc32c(bytes: &[u8]) -> u32 {
    const POLYNOMIAL: u32 = 0x82F6_3B78;
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ POLYNOMIAL
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_sanitized_as_the_php_package_does() {
        assert_eq!(sanitize("../../etc/passwd"), "etcpasswd");
        assert_eq!(sanitize("..\\..\\boot.ini"), "boot.ini");
        assert_eq!(sanitize("C:report...pdf"), "Creport.pdf");
        assert_eq!(sanitize("Prostřeno_2014.xls"), "Prostřeno_2014.xls");
    }

    #[test]
    fn crc32c_matches_the_reference_value() {
        // The check value of CRC-32C.
        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
    }
}
