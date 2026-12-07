//! Messages: their headers, bodies, attachments and flags, and what can be done with them.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fmt;
use std::ops::Index;
use std::path::Path;
use std::sync::Arc;

use bytes::Bytes;
use laravel::storage::Disk;
use laravel::time::Timestamp;
use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Serialize, Serializer};

use crate::address::Address;
use crate::attachment::Attachment;
use crate::client::Client;
use crate::config::{Fetch, MessageKey, Options, Security, Sequence};
use crate::connection::{Content, Fetched, Ids, Items, Store};
use crate::error::Error;
use crate::events::{
    self, FlagDeleted, FlagNew, MessageCopied, MessageDeleted, MessageMoved, MessageRestored,
};
use crate::folder::Folder;
use crate::parse::{self, Parsed};
use crate::query::Query;
use crate::search::Criterion;

/// A message in a folder, with its headers, bodies, attachments and flags: the PHP package's
/// `Message`.
///
/// Queries return them with everything fetched, unless `IMAP_FETCH_BODY` or
/// [`Query::fetch_body`](crate::Query::fetch_body) said to leave the body for later. It
/// serializes to its headers, flags, bodies and attachment details, so a handler can return
/// `Json(message)`.
#[derive(Clone)]
pub struct Message {
    client: Option<Client>,
    folder: String,
    uid: u32,
    msgn: u32,
    msglist: usize,
    sequence: Sequence,
    fetch: Fetch,
    /// As IMAP writes them: `\Seen`, `$Forwarded`.
    flags: Vec<String>,
    size: Option<u32>,
    internal_date: Option<Timestamp>,
    raw: Bytes,
    has_body: bool,
    parsed: Arc<Parsed>,
}

impl fmt::Debug for Message {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Message")
            .field("folder", &self.folder)
            .field("uid", &self.uid)
            .field("msgn", &self.msgn)
            .field("subject", &self.parsed.subject)
            .field("message_id", &self.parsed.message_id)
            .field("flags", &self.flags)
            .field("attachments", &self.parsed.attachments.len())
            .finish_non_exhaustive()
    }
}

/// How a query fetched its messages, which they keep for what follows.
#[derive(Clone)]
pub(crate) struct Fetching {
    pub(crate) client: Client,
    pub(crate) folder: String,
    pub(crate) sequence: Sequence,
    pub(crate) fetch: Fetch,
    pub(crate) has_body: bool,
}

impl Message {
    /// Build a message from what the server sent.
    pub(crate) fn from_fetched(
        fetching: &Fetching,
        fetched: Fetched,
        msglist: usize,
    ) -> Result<Self, Error> {
        let options = fetching.client.options();
        let security = fetching.client.security();
        let raw = Bytes::from(fetched.raw.unwrap_or_default());
        let parsed = parse::parse(&raw, options, security);
        if security.detect_spoofing_exception
            && let Some(senders) = &parsed.spoofed
        {
            return Err(Error::Spoofed {
                message_id: parsed.message_id.clone().unwrap_or_default(),
                senders: senders.join(", "),
            });
        }

        Ok(Self {
            client: Some(fetching.client.clone()),
            folder: fetching.folder.clone(),
            uid: fetched.uid,
            msgn: fetched.msgn,
            msglist,
            sequence: fetching.sequence,
            fetch: fetching.fetch,
            flags: fetched.flags.unwrap_or_default(),
            size: fetched.size,
            internal_date: fetched.internal_date,
            raw,
            has_body: fetching.has_body,
            parsed: Arc::new(parsed),
        })
    }

    /// A message as the fake keeps it, for assertions.
    pub(crate) fn stored(
        folder: &str,
        uid: u32,
        msgn: u32,
        flags: Vec<String>,
        internal_date: Timestamp,
        raw: Vec<u8>,
    ) -> Self {
        let mut message = Self::parse(raw);
        message.folder = folder.to_owned();
        message.uid = uid;
        message.msgn = msgn;
        message.flags = flags;
        message.internal_date = Some(internal_date);
        message
    }

    /// Read a message from its raw bytes, such as a `.eml` file, without a server: the PHP
    /// package's `Message::fromString`. It has no folder, UID or flags, so only reading it
    /// works.
    ///
    /// ```
    /// use laravel_imap_client::Message;
    ///
    /// let message = Message::parse("From: Jane <jane@example.com>\r\nSubject: Hi\r\n\r\nHello!\r\n");
    ///
    /// assert_eq!(message.subject(), "Hi");
    /// assert_eq!(message.from()[0].mail, "jane@example.com");
    /// assert_eq!(message.text_body(), "Hello!");
    /// ```
    pub fn parse(raw: impl Into<Vec<u8>>) -> Self {
        let raw = Bytes::from(raw.into());
        let parsed = parse::parse(&raw, &Options::default(), &Security::default());
        Self {
            client: None,
            folder: String::new(),
            uid: 0,
            msgn: 0,
            msglist: 0,
            sequence: Sequence::Uid,
            fetch: Fetch::Peek,
            flags: Vec::new(),
            size: u32::try_from(raw.len()).ok(),
            internal_date: None,
            raw,
            has_body: true,
            parsed: Arc::new(parsed),
        }
    }

    /// Read a message from a file, such as a `.eml` file: the PHP package's
    /// `Message::fromFile`.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be read.
    pub async fn from_file(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref();
        let raw = tokio::fs::read(path)
            .await
            .map_err(|error| Error::Io(format!("{} can't be read: {error}", path.display())))?;
        Ok(Self::parse(raw))
    }

    fn client(&self, action: &str) -> Result<&Client, Error> {
        self.client.as_ref().ok_or_else(|| {
            Error::Invalid(format!(
                "This message was read from bytes, not from a folder, so it can't {action}."
            ))
        })
    }

    fn ids(&self) -> (u32, bool) {
        match self.sequence {
            Sequence::Uid => (self.uid, true),
            Sequence::Msgn => (self.msgn, false),
        }
    }

    /// The message's UID in its folder.
    #[must_use]
    pub fn uid(&self) -> u32 {
        self.uid
    }

    /// The message's sequence number: its position in the folder, from 1, when it was fetched.
    #[must_use]
    pub fn msgn(&self) -> u32 {
        self.msgn
    }

    /// The message's position in the results of its query, from 0.
    #[must_use]
    pub fn msglist(&self) -> usize {
        self.msglist
    }

    /// The UID or the sequence number, as `IMAP_SEQUENCE` says.
    #[must_use]
    pub fn sequence_id(&self) -> u32 {
        self.ids().0
    }

    /// The path of the folder the message is in.
    #[must_use]
    pub fn folder_path(&self) -> &str {
        &self.folder
    }

    /// The subject, decoded: `Café au lait`. Empty when there is none.
    #[must_use]
    pub fn subject(&self) -> &str {
        &self.parsed.subject
    }

    /// The `From` addresses.
    #[must_use]
    pub fn from(&self) -> &[Address] {
        &self.parsed.from
    }

    /// The `To` addresses.
    #[must_use]
    pub fn to(&self) -> &[Address] {
        &self.parsed.to
    }

    /// The `Cc` addresses.
    #[must_use]
    pub fn cc(&self) -> &[Address] {
        &self.parsed.cc
    }

    /// The `Bcc` addresses, which a server keeps only on messages you sent.
    #[must_use]
    pub fn bcc(&self) -> &[Address] {
        &self.parsed.bcc
    }

    /// The `Reply-To` addresses.
    #[must_use]
    pub fn reply_to(&self) -> &[Address] {
        &self.parsed.reply_to
    }

    /// The `Sender` addresses.
    #[must_use]
    pub fn sender(&self) -> &[Address] {
        &self.parsed.sender
    }

    /// When the message says it was written: its `Date` header.
    #[must_use]
    pub fn date(&self) -> Option<Timestamp> {
        self.parsed.date
    }

    /// When the server received it.
    #[must_use]
    pub fn internal_date(&self) -> Option<Timestamp> {
        self.internal_date
    }

    /// The `Message-ID`, without the angle brackets.
    #[must_use]
    pub fn message_id(&self) -> Option<&str> {
        self.parsed.message_id.as_deref()
    }

    /// The IDs of the messages this one replies to, from `In-Reply-To`.
    #[must_use]
    pub fn in_reply_to(&self) -> &[String] {
        &self.parsed.in_reply_to
    }

    /// The IDs of the messages of the conversation, from `References`.
    #[must_use]
    pub fn references(&self) -> &[String] {
        &self.parsed.references
    }

    /// The priority from `X-Priority`, from 1 (highest) to 5 (lowest).
    #[must_use]
    pub fn priority(&self) -> Option<u8> {
        self.parsed.priority
    }

    /// The first header field with this name, in any letter case, unfolded and decoded.
    ///
    /// ```
    /// # let message = laravel_imap_client::Message::parse("X-Mailer: Thunderbird\r\n\r\n");
    /// assert_eq!(message.header("x-mailer"), Some("Thunderbird"));
    /// ```
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.parsed
            .headers
            .iter()
            .find(|(field, _)| field.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Every header field with this name, in order, such as the `Received` fields.
    #[must_use]
    pub fn header_values(&self, name: &str) -> Vec<&str> {
        self.parsed
            .headers
            .iter()
            .filter(|(field, _)| field.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
            .collect()
    }

    /// Every header field, in order, as its name and its decoded value.
    pub fn headers(&self) -> impl Iterator<Item = (&str, &str)> {
        self.parsed
            .headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
    }

    /// Whether the headers that name a sender (`From`, `Reply-To`, `Sender`, `Return-Path`)
    /// name different addresses, which `IMAP_DETECT_SPOOFING` checks: the PHP package's
    /// `spoofed` attribute. It is a hint, not proof: mailing lists and newsletters do it too.
    #[must_use]
    pub fn is_spoofed(&self) -> bool {
        self.parsed.spoofed.is_some()
    }

    /// The plain text body, decoded and in UTF-8. Empty when there is none.
    #[must_use]
    pub fn text_body(&self) -> &str {
        self.parsed.bodies.get("text").map_or("", String::as_str)
    }

    /// The HTML body, decoded and in UTF-8. Empty when there is none.
    #[must_use]
    pub fn html_body(&self) -> &str {
        self.parsed.bodies.get("html").map_or("", String::as_str)
    }

    /// Whether there is a plain text body.
    #[must_use]
    pub fn has_text_body(&self) -> bool {
        !self.text_body().is_empty()
    }

    /// Whether there is an HTML body.
    #[must_use]
    pub fn has_html_body(&self) -> bool {
        !self.html_body().is_empty()
    }

    /// Every body by its subtype: `text`, `html`, or another, such as `calendar` for an inline
    /// `text/calendar` part.
    #[must_use]
    pub fn bodies(&self) -> &BTreeMap<String, String> {
        &self.parsed.bodies
    }

    /// The HTML body with the images it shows by `cid:` put in as `data:` URLs, to show it
    /// as it was written: the PHP package's mask method `getHTMLBodyWithEmbeddedBase64Images`.
    #[must_use]
    pub fn html_body_with_embedded_images(&self) -> String {
        let mut html = self.html_body().to_owned();
        for attachment in &self.parsed.attachments {
            let reference = format!("cid:{}", attachment.id());
            if html.contains(&reference) {
                html = html.replace(&reference, &attachment.image_src());
            }
        }
        html
    }

    /// Whether the body was fetched. Without it, the bodies and attachments are empty until
    /// [`parse_body`](Self::parse_body).
    #[must_use]
    pub fn has_body(&self) -> bool {
        self.has_body
    }

    /// The attachments, and the images the HTML body shows.
    #[must_use]
    pub fn attachments(&self) -> &[Attachment] {
        &self.parsed.attachments
    }

    /// Whether there are attachments.
    #[must_use]
    pub fn has_attachments(&self) -> bool {
        !self.parsed.attachments.is_empty()
    }

    /// The flags, without the backslash of system flags: `Seen`, `Flagged`, `$Forwarded`.
    /// With `IMAP_FLAGS` set, only those.
    #[must_use]
    pub fn flags(&self) -> Vec<&str> {
        let available = self
            .client
            .as_ref()
            .and_then(|client| client.options().flags.as_ref());
        self.flags
            .iter()
            .map(|flag| flag.trim_start_matches('\\'))
            .filter(|flag| {
                available.is_none_or(|available| {
                    available
                        .iter()
                        .any(|known| known.eq_ignore_ascii_case(flag))
                })
            })
            .collect()
    }

    /// Whether the message has this flag, in any letter case, with or without the backslash.
    #[must_use]
    pub fn has_flag(&self, flag: &str) -> bool {
        let flag = flag.trim().trim_start_matches('\\');
        self.flags()
            .iter()
            .any(|known| known.eq_ignore_ascii_case(flag))
    }

    /// Whether the message was read (`\Seen`).
    #[must_use]
    pub fn is_seen(&self) -> bool {
        self.has_flag("Seen")
    }

    /// The size in bytes, as the server counts it.
    #[must_use]
    pub fn size(&self) -> Option<u32> {
        self.size
    }

    /// The raw message as fetched: the header, and the body when it was fetched.
    #[must_use]
    pub fn raw(&self) -> &[u8] {
        &self.raw
    }

    /// The raw header, with the blank line that ends it.
    #[must_use]
    pub fn raw_header(&self) -> &[u8] {
        &self.raw[..self.parsed.body_offset.min(self.raw.len())]
    }

    /// The raw body: the PHP package's `getRawBody`.
    #[must_use]
    pub fn raw_body(&self) -> &[u8] {
        &self.raw[self.parsed.body_offset.min(self.raw.len())..]
    }

    /// Whether this is the same message as `other`: the same UID, `Message-ID`, subject and
    /// date, as the PHP package's `is` checks.
    #[must_use]
    pub fn is(&self, other: &Message) -> bool {
        self.uid == other.uid
            && self.message_id() == other.message_id()
            && self.subject() == other.subject()
            && self.date() == other.date()
    }

    /// The headers, flags and size, as [`Folder::overview`] gives them.
    #[must_use]
    pub fn overview(&self) -> Overview {
        let first = |addresses: &[Address]| {
            addresses
                .iter()
                .map(|address| address.full.clone())
                .collect::<Vec<_>>()
                .join(", ")
        };
        Overview {
            uid: self.uid,
            msgn: self.msgn,
            subject: self.subject().to_owned(),
            from: first(self.from()),
            to: first(self.to()),
            date: self.date(),
            message_id: self.message_id().map(str::to_owned),
            references: self.references().to_vec(),
            in_reply_to: self.in_reply_to().to_vec(),
            size: self.size,
            recent: self.has_flag("Recent"),
            flagged: self.has_flag("Flagged"),
            answered: self.has_flag("Answered"),
            deleted: self.has_flag("Deleted"),
            seen: self.has_flag("Seen"),
            draft: self.has_flag("Draft"),
        }
    }

    /// The folder the message is in.
    ///
    /// # Errors
    ///
    /// Fails when the folder is gone, or the message was read from bytes.
    pub async fn folder(&self) -> Result<Folder, Error> {
        let client = self.client("have a folder")?;
        client
            .folder_by_path(&crate::utf7::decode(&self.folder))
            .await
    }

    /// Fetch the body, when the query left it out: the PHP package's `parseBody`. It marks the
    /// message as read unless the query left messages unread.
    ///
    /// # Errors
    ///
    /// Fails when the message is gone.
    pub async fn parse_body(&mut self) -> Result<(), Error> {
        let client = self.client("fetch its body")?.clone();
        let (id, uid) = self.ids();
        let mut conn = client.conn().await?;
        conn.open(&self.folder).await?;
        let fetched = conn
            .fetch(
                Ids {
                    numbers: &[id],
                    uid,
                },
                Items {
                    content: Content::Full,
                    mark_as_read: self.fetch == Fetch::MarkAsRead,
                    flags: true,
                },
            )
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| self.missing())?;
        drop(conn);

        let fetching = Fetching {
            client,
            folder: self.folder.clone(),
            sequence: self.sequence,
            fetch: self.fetch,
            has_body: true,
        };
        *self = Self::from_fetched(&fetching, fetched, self.msglist)?;
        Ok(())
    }

    fn missing(&self) -> Error {
        Error::MessageNotFound {
            folder: crate::utf7::decode(&self.folder),
            id: self.sequence_id(),
        }
    }

    /// Fetch the flags again.
    async fn reload_flags(&mut self, client: &Client) -> Result<(), Error> {
        let (id, uid) = self.ids();
        let mut conn = client.conn().await?;
        conn.open(&self.folder).await?;
        let fetched = conn
            .fetch(
                Ids {
                    numbers: &[id],
                    uid,
                },
                Items {
                    content: Content::Nothing,
                    mark_as_read: false,
                    flags: true,
                },
            )
            .await?;
        self.flags = fetched
            .into_iter()
            .next()
            .ok_or_else(|| self.missing())?
            .flags
            .unwrap_or_default();
        Ok(())
    }

    async fn store(&mut self, store: Store, flags: Vec<String>) -> Result<(), Error> {
        let client = self.client("change its flags")?.clone();
        let (id, uid) = self.ids();
        {
            let mut conn = client.conn().await?;
            conn.open(&self.folder).await?;
            conn.store(
                Ids {
                    numbers: &[id],
                    uid,
                },
                store,
                &flags,
            )
            .await?;
        }
        self.reload_flags(&client).await
    }

    /// Set a flag, such as `Seen`, `Flagged`, `Answered` or a keyword of your own: the PHP
    /// package's `setFlag` and `addFlag`. Dispatches [`FlagNew`](crate::events::FlagNew).
    ///
    /// ```no_run
    /// # async fn example(mut message: laravel_imap_client::Message) -> Result<(), laravel_imap_client::Error> {
    /// message.set_flag("Flagged").await?;
    /// assert!(message.has_flag("flagged"));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the server refuses, or the message was read from bytes.
    pub async fn set_flag(&mut self, flag: &str) -> Result<(), Error> {
        self.set_flags([flag]).await
    }

    /// Set several flags at once.
    ///
    /// # Errors
    ///
    /// Fails as [`set_flag`](Self::set_flag) does.
    pub async fn set_flags<'a>(
        &mut self,
        flags: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), Error> {
        let flags: Vec<String> = flags.into_iter().map(str::to_owned).collect();
        self.store(Store::Add, flags.clone()).await?;
        for flag in flags {
            events::dispatch(|| FlagNew {
                message: self.clone(),
                flag,
            })
            .await;
        }
        Ok(())
    }

    /// The same as [`set_flag`](Self::set_flag), as in the PHP package.
    ///
    /// # Errors
    ///
    /// Fails as [`set_flag`](Self::set_flag) does.
    pub async fn add_flag(&mut self, flag: &str) -> Result<(), Error> {
        self.set_flag(flag).await
    }

    /// Remove a flag: the PHP package's `unsetFlag` and `removeFlag`. Dispatches
    /// [`FlagDeleted`](crate::events::FlagDeleted).
    ///
    /// # Errors
    ///
    /// Fails when the server refuses, or the message was read from bytes.
    pub async fn unset_flag(&mut self, flag: &str) -> Result<(), Error> {
        self.unset_flags([flag]).await
    }

    /// Remove several flags at once.
    ///
    /// # Errors
    ///
    /// Fails as [`unset_flag`](Self::unset_flag) does.
    pub async fn unset_flags<'a>(
        &mut self,
        flags: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), Error> {
        let flags: Vec<String> = flags.into_iter().map(str::to_owned).collect();
        self.store(Store::Remove, flags.clone()).await?;
        for flag in flags {
            events::dispatch(|| FlagDeleted {
                message: self.clone(),
                flag,
            })
            .await;
        }
        Ok(())
    }

    /// The same as [`unset_flag`](Self::unset_flag), as in the PHP package.
    ///
    /// # Errors
    ///
    /// Fails as [`unset_flag`](Self::unset_flag) does.
    pub async fn remove_flag(&mut self, flag: &str) -> Result<(), Error> {
        self.unset_flag(flag).await
    }

    /// Copy the message to another folder, and return the copy. Dispatches
    /// [`MessageCopied`](crate::events::MessageCopied).
    ///
    /// # Errors
    ///
    /// Fails when the folder doesn't exist, the server refuses, or the message was read from
    /// bytes.
    pub async fn copy(&self, folder_path: &str) -> Result<Message, Error> {
        let client = self.client("be copied")?.clone();
        let destination = client.folder_by_path(folder_path).await?;
        let copied = self.transfer(client, &destination, false).await?;
        events::dispatch(|| MessageCopied {
            old_message: self.clone(),
            new_message: copied.clone(),
        })
        .await;
        Ok(copied)
    }

    /// Move the message to another folder, and return it there. This message then names a
    /// message that is gone. Dispatches [`MessageMoved`](crate::events::MessageMoved).
    ///
    /// Servers without `MOVE` get a copy, the deleted flag and an expunge, as the PHP package
    /// does.
    ///
    /// A message that is already in that folder stays where it is: you get it back, and nothing
    /// is dispatched. Servers would give it a new UID there, which an [`idle`](Folder::idle)
    /// watching the folder would see as a new message.
    ///
    /// # Errors
    ///
    /// Fails as [`copy`](Self::copy) does.
    pub async fn move_to(&self, folder_path: &str) -> Result<Message, Error> {
        let client = self.client("be moved")?.clone();
        let destination = client.folder_by_path(folder_path).await?;
        if destination.path() == self.folder {
            return Ok(self.clone());
        }
        let moved = self.transfer(client, &destination, true).await?;
        events::dispatch(|| MessageMoved {
            old_message: self.clone(),
            new_message: moved.clone(),
        })
        .await;
        Ok(moved)
    }

    /// Move the message to the trash folder, `IMAP_TRASH_FOLDER`.
    ///
    /// # Errors
    ///
    /// Fails as [`move_to`](Self::move_to) does, such as when there's no such folder.
    pub async fn move_to_trash(&self) -> Result<Message, Error> {
        let trash = self.client("be moved")?.options().trash_folder.clone();
        self.move_to(&trash).await
    }

    async fn transfer(
        &self,
        client: Client,
        destination: &Folder,
        remove: bool,
    ) -> Result<Message, Error> {
        let (id, uid) = self.ids();

        let mut conn = client.conn().await?;
        // The UID the copy gets, if the server doesn't say.
        let expected = conn.status(destination.path()).await?.uid_next;
        conn.open(&self.folder).await?;
        let ids = Ids {
            numbers: &[id],
            uid,
        };
        let copied = if remove {
            conn.r#move(ids, destination.path()).await?
        } else {
            conn.copy(ids, destination.path()).await?
        };
        let new_uid = copied.get(&self.uid).copied().or(expected).ok_or_else(|| {
            Error::Invalid(format!(
                "The server didn't say which UID the message got in `{}`.",
                destination.full_name()
            ))
        })?;

        conn.open(destination.path()).await?;
        let fetched = conn
            .fetch(
                Ids {
                    numbers: &[new_uid],
                    uid: true,
                },
                Items {
                    content: if self.has_body {
                        Content::Full
                    } else {
                        Content::Header
                    },
                    mark_as_read: false,
                    flags: true,
                },
            )
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| Error::MessageNotFound {
                folder: destination.full_name().to_owned(),
                id: new_uid,
            })?;
        drop(conn);

        let fetching = Fetching {
            client,
            folder: destination.path().to_owned(),
            sequence: self.sequence,
            fetch: self.fetch,
            has_body: self.has_body,
        };
        Message::from_fetched(&fetching, fetched, 0)
    }

    /// Flag the message as deleted and, with `expunge`, remove it from the folder for good,
    /// with every other message flagged as deleted there. Dispatches
    /// [`MessageDeleted`](crate::events::MessageDeleted).
    ///
    /// The PHP package's `delete()` expunges unless told not to: pass `true` for the same.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses, or the message was read from bytes.
    pub async fn delete(&mut self, expunge: bool) -> Result<(), Error> {
        let client = self.client("be deleted")?.clone();
        let (id, uid) = self.ids();
        {
            let mut conn = client.conn().await?;
            conn.open(&self.folder).await?;
            conn.store(
                Ids {
                    numbers: &[id],
                    uid,
                },
                Store::Add,
                &["\\Deleted".to_owned()],
            )
            .await?;
            if expunge {
                conn.expunge().await?;
            }
        }
        if !self.flags.iter().any(|flag| flag == "\\Deleted") {
            self.flags.push("\\Deleted".to_owned());
        }
        events::dispatch(|| MessageDeleted {
            message: self.clone(),
        })
        .await;
        Ok(())
    }

    /// Remove the deleted flag, before the folder is expunged. Dispatches
    /// [`MessageRestored`](crate::events::MessageRestored).
    ///
    /// # Errors
    ///
    /// Fails when the message is gone, or was read from bytes.
    pub async fn restore(&mut self) -> Result<(), Error> {
        self.store(Store::Remove, vec!["\\Deleted".to_owned()])
            .await?;
        events::dispatch(|| MessageRestored {
            message: self.clone(),
        })
        .await;
        Ok(())
    }

    /// The conversation: this message, the messages that reply to it, and the messages it
    /// replies to, found by `Message-ID`, `In-Reply-To` and `References` in its folder and in
    /// the sent folder, `IMAP_SENT_FOLDER`, oldest first.
    ///
    /// # Errors
    ///
    /// Fails when a search fails, or the message was read from bytes.
    pub async fn thread(&self) -> Result<MessageCollection, Error> {
        let client = self.client("be threaded")?.clone();
        let mut folders = vec![self.folder.clone()];
        let sent = client.options().sent_folder.clone();
        if let Ok(sent) = client.folder_by_path(&sent).await
            && sent.path() != self.folder
        {
            folders.push(sent.path().to_owned());
        }

        let key = |message: &Message| {
            message.message_id().map_or_else(
                || format!("{}#{}", message.folder, message.uid),
                str::to_owned,
            )
        };
        let mut known: HashSet<String> = HashSet::from([key(self)]);
        let mut thread = vec![self.clone()];
        let mut queue = VecDeque::from([self.clone()]);

        while let Some(message) = queue.pop_front() {
            let mut lookups = Vec::new();
            if let Some(id) = message.message_id() {
                lookups.push(Criterion::Header("In-Reply-To".to_owned(), id.to_owned()));
                lookups.push(Criterion::Header("References".to_owned(), id.to_owned()));
            }
            for parent in message.in_reply_to().iter().chain(message.references()) {
                lookups.push(Criterion::Header("Message-ID".to_owned(), parent.clone()));
            }
            if lookups.is_empty() {
                continue;
            }
            let criterion = lookups
                .into_iter()
                .reduce(|left, right| Criterion::Or(vec![left], vec![right]))
                .expect("not empty");

            for folder in &folders {
                let found = Query::new(client.clone(), folder.clone())
                    .criterion(criterion.clone())
                    .leave_unread()
                    .fetch_body(self.has_body)
                    .get()
                    .await?;
                for message in found {
                    if known.insert(key(&message)) {
                        thread.push(message.clone());
                        queue.push_back(message);
                    }
                }
            }
        }

        thread.sort_by(|a, b| {
            a.date()
                .cmp(&b.date())
                .then_with(|| a.folder.cmp(&b.folder))
                .then_with(|| a.uid.cmp(&b.uid))
        });
        Ok(MessageCollection::new(thread, MessageKey::List, Vec::new()))
    }

    /// Write the raw message to a file, such as `message.eml`: the PHP package's `save`.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be written.
    pub async fn save(&self, path: impl AsRef<Path>) -> Result<(), Error> {
        let path = path.as_ref();
        tokio::fs::write(path, &self.raw)
            .await
            .map_err(|error| Error::Io(format!("{} can't be written: {error}", path.display())))
    }

    /// Store the raw message on a disk of Laravel's file storage.
    ///
    /// # Errors
    ///
    /// Fails as the disk's `put` does.
    pub async fn store_on(&self, disk: &Disk, path: &str) -> laravel::Result<()> {
        disk.put(path, self.raw.clone()).await
    }
}

impl Serialize for Message {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("uid", &self.uid)?;
        map.serialize_entry("msgn", &self.msgn)?;
        map.serialize_entry("folder", &crate::utf7::decode(&self.folder))?;
        map.serialize_entry("message_id", &self.message_id())?;
        map.serialize_entry("subject", self.subject())?;
        map.serialize_entry("from", self.from())?;
        map.serialize_entry("to", self.to())?;
        map.serialize_entry("cc", self.cc())?;
        map.serialize_entry("bcc", self.bcc())?;
        map.serialize_entry("reply_to", self.reply_to())?;
        map.serialize_entry("date", &self.date())?;
        map.serialize_entry("internal_date", &self.internal_date)?;
        map.serialize_entry("in_reply_to", self.in_reply_to())?;
        map.serialize_entry("references", self.references())?;
        map.serialize_entry("flags", &self.flags())?;
        map.serialize_entry("size", &self.size)?;
        map.serialize_entry("text_body", self.text_body())?;
        map.serialize_entry("html_body", self.html_body())?;
        map.serialize_entry("attachments", self.attachments())?;
        map.end()
    }
}

/// A message's headers, flags and size: the PHP package's `overview` entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Overview {
    /// The UID.
    pub uid: u32,
    /// The sequence number.
    pub msgn: u32,
    /// The subject, decoded.
    pub subject: String,
    /// The `From` addresses, joined.
    pub from: String,
    /// The `To` addresses, joined.
    pub to: String,
    /// The `Date` header.
    pub date: Option<Timestamp>,
    /// The `Message-ID`.
    pub message_id: Option<String>,
    /// The `References` IDs.
    pub references: Vec<String>,
    /// The `In-Reply-To` IDs.
    pub in_reply_to: Vec<String>,
    /// The size in bytes.
    pub size: Option<u32>,
    /// Whether the message is recent.
    pub recent: bool,
    /// Whether it is flagged.
    pub flagged: bool,
    /// Whether it was answered.
    pub answered: bool,
    /// Whether it is flagged as deleted.
    pub deleted: bool,
    /// Whether it was read.
    pub seen: bool,
    /// Whether it is a draft.
    pub draft: bool,
}

/// The messages a query found: the PHP package's `MessageCollection`.
///
/// It is a list, in the query's order, and each message has a key, as `IMAP_MESSAGE_KEY` says:
/// its position (`list`, the default), its UID, its sequence number, or its `Message-ID`. It
/// serializes as a list of messages.
#[derive(Debug, Clone, Default)]
pub struct MessageCollection {
    messages: Vec<Message>,
    keys: Vec<String>,
    total: usize,
    errors: Vec<(u32, Error)>,
}

impl MessageCollection {
    pub(crate) fn new(messages: Vec<Message>, key: MessageKey, errors: Vec<(u32, Error)>) -> Self {
        let keys = messages
            .iter()
            .enumerate()
            .map(|(index, message)| match key {
                MessageKey::List => index.to_string(),
                MessageKey::Uid => message.uid.to_string(),
                MessageKey::Number => message.msgn.to_string(),
                MessageKey::Id => message.message_id().unwrap_or_default().to_owned(),
            })
            .collect();
        let total = messages.len();
        Self {
            messages,
            keys,
            total,
            errors,
        }
    }

    pub(crate) fn with_total(mut self, total: usize) -> Self {
        self.total = total;
        self
    }

    /// How many messages there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.messages.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// How many messages the query matched, of which these may be one page.
    #[must_use]
    pub fn total(&self) -> usize {
        self.total
    }

    /// The messages, in order.
    pub fn iter(&self) -> std::slice::Iter<'_, Message> {
        self.messages.iter()
    }

    /// The messages with their keys.
    pub fn keyed(&self) -> impl Iterator<Item = (&str, &Message)> {
        self.keys.iter().map(String::as_str).zip(&self.messages)
    }

    /// The keys, in order.
    #[must_use]
    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    /// The message with this key.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Message> {
        self.keys
            .iter()
            .position(|known| known == key)
            .map(|index| &self.messages[index])
    }

    /// The first message.
    #[must_use]
    pub fn first(&self) -> Option<&Message> {
        self.messages.first()
    }

    /// The last message.
    #[must_use]
    pub fn last(&self) -> Option<&Message> {
        self.messages.last()
    }

    /// The messages that couldn't be read, by UID or sequence number, when the query was told
    /// to [`soft_fail`](crate::Query::soft_fail).
    #[must_use]
    pub fn errors(&self) -> &[(u32, Error)] {
        &self.errors
    }

    /// The messages, as a vector.
    #[must_use]
    pub fn into_vec(self) -> Vec<Message> {
        self.messages
    }
}

impl Index<usize> for MessageCollection {
    type Output = Message;

    fn index(&self, index: usize) -> &Message {
        &self.messages[index]
    }
}

impl IntoIterator for MessageCollection {
    type Item = Message;
    type IntoIter = std::vec::IntoIter<Message>;

    fn into_iter(self) -> Self::IntoIter {
        self.messages.into_iter()
    }
}

impl<'a> IntoIterator for &'a MessageCollection {
    type Item = &'a Message;
    type IntoIter = std::slice::Iter<'a, Message>;

    fn into_iter(self) -> Self::IntoIter {
        self.messages.iter()
    }
}

impl Serialize for MessageCollection {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.messages.len()))?;
        for message in &self.messages {
            seq.serialize_element(message)?;
        }
        seq.end()
    }
}
