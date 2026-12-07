//! Folders: the mailboxes of an account.

use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;

use laravel::time::Timestamp;
use serde::Serialize;

use crate::client::Client;
use crate::connection::Listed;
use crate::error::Error;
use crate::events::{self, FolderDeleted, FolderMoved};
use crate::idle::Idle;
use crate::message::{Message, Overview};
use crate::query::Query;
use crate::utf7;

/// What the server says about a folder: the PHP package's `status()` and `examine()` arrays.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct FolderStatus {
    /// How many messages it holds.
    pub messages: u32,
    /// How many of them arrived since the folder was last opened.
    pub recent: u32,
    /// How many are unread. `STATUS` always says; `SELECT` and `EXAMINE` give the sequence
    /// number of the first unread message instead, if the server says anything.
    pub unseen: Option<u32>,
    /// The UID the next message will get.
    pub uid_next: Option<u32>,
    /// The folder's UID validity: when it changes, UIDs from before mean nothing.
    pub uid_validity: Option<u32>,
    /// The flags messages in it can have (`SELECT` and `EXAMINE` only).
    pub flags: Vec<String>,
    /// The flags that stay on messages; `\*` means new keywords can be made (`SELECT` and
    /// `EXAMINE` only).
    pub permanent_flags: Vec<String>,
}

/// A folder of an account, with its subfolders when it came from
/// [`Client::folders`](crate::Client::folders).
///
/// It serializes to its path, names, delimiter, attributes, status and children, so a
/// handler can return `Json(folders)`.
#[derive(Clone, Serialize)]
pub struct Folder {
    #[serde(skip)]
    client: Client,
    path: String,
    name: String,
    full_name: String,
    delimiter: String,
    attributes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<FolderStatus>,
    children: Vec<Folder>,
}

impl fmt::Debug for Folder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Folder")
            .field("account", &self.client.name())
            .field("path", &self.path)
            .field("full_name", &self.full_name)
            .field("delimiter", &self.delimiter)
            .field("attributes", &self.attributes)
            .field("children", &self.children)
            .finish_non_exhaustive()
    }
}

impl Folder {
    pub(crate) fn new(client: Client, listed: Listed) -> Self {
        let delimiter = listed
            .delimiter
            .filter(|delimiter| !delimiter.is_empty())
            .unwrap_or_else(|| client.options().delimiter.clone());
        let full_name = listed
            .path
            .split(delimiter.as_str())
            .map(utf7::decode)
            .collect::<Vec<_>>()
            .join(&delimiter);
        let name = full_name
            .rsplit(delimiter.as_str())
            .next()
            .unwrap_or_default()
            .to_owned();

        Self {
            client,
            path: listed.path,
            name,
            full_name,
            delimiter,
            attributes: listed.attributes,
            status: None,
            children: Vec::new(),
        }
    }

    /// The path the server knows the folder by, with non-ASCII names in modified UTF-7:
    /// `INBOX/Entw&APw-rfe`.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The last part of the full name: `Entwürfe`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The path, readable: `INBOX/Entwürfe`.
    #[must_use]
    pub fn full_name(&self) -> &str {
        &self.full_name
    }

    /// What separates the levels of the path, such as `/` or `.`.
    #[must_use]
    pub fn delimiter(&self) -> &str {
        &self.delimiter
    }

    /// The attributes `LIST` gave, such as `\HasChildren`, `\Noselect` or `\Sent`.
    #[must_use]
    pub fn attributes(&self) -> &[String] {
        &self.attributes
    }

    fn has_attribute(&self, name: &str) -> bool {
        self.attributes
            .iter()
            .any(|attribute| attribute.eq_ignore_ascii_case(name))
    }

    /// Whether the folder has subfolders.
    #[must_use]
    pub fn has_children(&self) -> bool {
        !self.children.is_empty() || self.has_attribute("\\HasChildren")
    }

    /// The subfolders, when the folder came from a hierarchical listing.
    #[must_use]
    pub fn children(&self) -> &[Folder] {
        &self.children
    }

    pub(crate) fn set_children(&mut self, children: Vec<Folder>) {
        self.children = children;
    }

    /// Whether the folder can't be opened: it only holds subfolders (`\Noselect`).
    #[must_use]
    pub fn no_select(&self) -> bool {
        self.has_attribute("\\Noselect") || self.has_attribute("\\NonExistent")
    }

    /// Whether the folder can't have subfolders (`\Noinferiors`).
    #[must_use]
    pub fn no_inferiors(&self) -> bool {
        self.has_attribute("\\Noinferiors")
    }

    /// Whether the server marked the folder as interesting (`\Marked`).
    #[must_use]
    pub fn marked(&self) -> bool {
        self.has_attribute("\\Marked")
    }

    /// Whether the folder is on another server (`\Referral`).
    #[must_use]
    pub fn referral(&self) -> bool {
        self.has_attribute("\\Referral")
    }

    /// The folder's special use, such as `\Sent`, `\Trash`, `\Junk`, `\Drafts` or `\Archive`,
    /// when the server names one (RFC 6154).
    #[must_use]
    pub fn special_use(&self) -> Option<&str> {
        const USES: [&str; 7] = [
            "\\All",
            "\\Archive",
            "\\Drafts",
            "\\Flagged",
            "\\Junk",
            "\\Sent",
            "\\Trash",
        ];
        self.attributes
            .iter()
            .find(|attribute| {
                USES.iter()
                    .any(|known| known.eq_ignore_ascii_case(attribute))
            })
            .map(String::as_str)
    }

    /// The status loaded with [`PendingFolders::with_status`](crate::PendingFolders::with_status).
    #[must_use]
    pub fn loaded_status(&self) -> Option<&FolderStatus> {
        self.status.as_ref()
    }

    pub(crate) fn set_status(&mut self, status: FolderStatus) {
        self.status = Some(status);
    }

    /// The account the folder belongs to.
    #[must_use]
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// A query for the folder's messages.
    ///
    /// ```no_run
    /// # async fn example(folder: laravel_imap_client::Folder) -> Result<(), laravel_imap_client::Error> {
    /// let unread = folder.query().where_unseen().get().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn query(&self) -> Query {
        Query::new(self.client.clone(), self.path.clone())
    }

    /// The same as [`query`](Self::query), as in the PHP package.
    pub fn messages(&self) -> Query {
        self.query()
    }

    /// The same as [`query`](Self::query), as in the PHP package.
    pub fn search(&self) -> Query {
        self.query()
    }

    /// Give the folder a new path, which may move it under another folder. Its subfolders
    /// move with it. Dispatches [`FolderMoved`](crate::events::FolderMoved).
    ///
    /// # Errors
    ///
    /// Fails when the server refuses, such as when the new path is taken.
    pub async fn rename(&self, new_path: &str) -> Result<Folder, Error> {
        let encoded = utf7::encode(new_path);
        let mut conn = self.client.conn().await?;
        conn.rename(&self.path, &encoded).await?;
        drop(conn);

        let renamed = self.client.folder_by_path(new_path).await?;
        events::dispatch(|| FolderMoved {
            old_folder: self.clone(),
            new_folder: renamed.clone(),
        })
        .await;
        Ok(renamed)
    }

    /// The same as [`rename`](Self::rename), as the PHP package's `move` is.
    ///
    /// # Errors
    ///
    /// Fails as [`rename`](Self::rename) does.
    pub async fn move_to(&self, new_path: &str) -> Result<Folder, Error> {
        self.rename(new_path).await
    }

    /// Delete the folder and the messages in it. Dispatches
    /// [`FolderDeleted`](crate::events::FolderDeleted).
    ///
    /// # Errors
    ///
    /// Fails when the server refuses, such as for `INBOX`.
    pub async fn delete(&self) -> Result<(), Error> {
        let mut conn = self.client.conn().await?;
        conn.delete(&self.path).await?;
        drop(conn);

        events::dispatch(|| FolderDeleted {
            folder: self.clone(),
        })
        .await;
        Ok(())
    }

    /// Subscribe to the folder.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses.
    pub async fn subscribe(&self) -> Result<(), Error> {
        self.client.conn().await?.subscribe(&self.path, true).await
    }

    /// Unsubscribe from the folder.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses.
    pub async fn unsubscribe(&self) -> Result<(), Error> {
        self.client.conn().await?.subscribe(&self.path, false).await
    }

    /// The folder's message counts, from `STATUS`, without opening it.
    ///
    /// # Errors
    ///
    /// Fails when the folder is gone.
    pub async fn status(&self) -> Result<FolderStatus, Error> {
        self.client.conn().await?.status(&self.path).await
    }

    /// Open the folder read-only with `EXAMINE`, and return what the server says about it.
    ///
    /// # Errors
    ///
    /// Fails when the folder is gone.
    pub async fn examine(&self) -> Result<FolderStatus, Error> {
        self.client.conn().await?.examine(&self.path).await
    }

    /// Open the folder with `SELECT`, and return what the server says about it.
    ///
    /// # Errors
    ///
    /// Fails when the folder is gone.
    pub async fn select(&self) -> Result<FolderStatus, Error> {
        self.client.conn().await?.select(&self.path).await
    }

    /// Remove the messages flagged as deleted from the folder.
    ///
    /// # Errors
    ///
    /// Fails when the folder is gone or read-only.
    pub async fn expunge(&self) -> Result<(), Error> {
        let mut conn = self.client.conn().await?;
        conn.open(&self.path).await?;
        conn.expunge().await
    }

    /// Add a message, given as its raw bytes, such as one you sent and keep in `Sent`. Returns
    /// the new message's UID, when the server says (most do, with `UIDPLUS`).
    ///
    /// ```no_run
    /// # async fn example(sent: laravel_imap_client::Folder, raw: Vec<u8>) -> Result<(), laravel_imap_client::Error> {
    /// let uid = sent.append(raw).flags(["Seen"]).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn append(&self, message: impl Into<Vec<u8>>) -> PendingAppend {
        PendingAppend {
            folder: self.clone(),
            message: message.into(),
            flags: Vec::new(),
            date: None,
        }
    }

    /// The headers, flags and size of a range of messages, such as `1:*` for all, without
    /// their bodies: the PHP package's `overview`. The range is of UIDs or sequence numbers, as
    /// `IMAP_SEQUENCE` says.
    ///
    /// # Errors
    ///
    /// Fails when the folder is gone.
    pub async fn overview(&self, range: &str) -> Result<Vec<Overview>, Error> {
        let messages = self
            .query()
            .where_raw(&match self.client.options().sequence {
                crate::config::Sequence::Uid => format!("UID {range}"),
                crate::config::Sequence::Msgn => range.to_owned(),
            })
            .fetch_body(false)
            .get()
            .await?;
        Ok(messages.iter().map(Message::overview).collect())
    }

    /// Wait for new messages, and call `callback` with each one as it arrives. Dispatches
    /// [`MessageNew`](crate::events::MessageNew) for each, too.
    ///
    /// It runs until the callback fails or [`until`](Idle::until) says to stop. It starts
    /// `IDLE` again after [`timeout`](Idle::timeout), `IMAP_IDLE_TIMEOUT` by default, and
    /// connects again when the connection is lost.
    ///
    /// ```no_run
    /// # async fn example(inbox: laravel_imap_client::Folder) -> laravel::Result<()> {
    /// inbox
    ///     .idle(async |message| {
    ///         tracing::info!(subject = %message.subject(), "new message");
    ///         Ok(())
    ///     })
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn idle<F, Fut>(&self, callback: F) -> Idle<F>
    where
        F: FnMut(Message) -> Fut + Send + 'static,
        Fut: Future<Output = laravel::Result<()>> + Send + 'static,
    {
        Idle::new(self.clone(), callback, self.client.options().idle_timeout)
    }
}

/// A message being added to a folder: give it flags or a date, then await it.
#[must_use = "nothing is sent until the append is awaited"]
pub struct PendingAppend {
    folder: Folder,
    message: Vec<u8>,
    flags: Vec<String>,
    date: Option<Timestamp>,
}

impl fmt::Debug for PendingAppend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingAppend")
            .field("folder", &self.folder.path)
            .field("bytes", &self.message.len())
            .field("flags", &self.flags)
            .field("date", &self.date)
            .finish()
    }
}

impl PendingAppend {
    /// Give the message these flags, such as `Seen` or a keyword.
    pub fn flags<I, S>(mut self, flags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.flags.extend(flags.into_iter().map(Into::into));
        self
    }

    /// The date the server keeps as when the message arrived, instead of now.
    pub fn date(mut self, date: Timestamp) -> Self {
        self.date = Some(date);
        self
    }
}

impl IntoFuture for PendingAppend {
    type Output = Result<Option<u32>, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let mut conn = self.folder.client.conn().await?;
            conn.append(&self.folder.path, &self.flags, self.date, &self.message)
                .await
        })
    }
}
