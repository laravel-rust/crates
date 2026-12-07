//! Mailboxes kept in memory, for your application's tests, and messages to put in them.

use std::fmt;
use std::fmt::Write as _;
use std::ops::Deref;
use std::sync::Arc;

use base64::Engine as _;
use laravel::context::Context;
use laravel::time::Timestamp;

use crate::fake::FakeServer;
use crate::manager::Imap;
use crate::message::Message;
use crate::utf7;

/// Swap every IMAP account of the application, and every client made with
/// [`Client::make`](crate::Client::make), for mailboxes kept in memory, until the returned
/// [`MailFake`] is dropped.
///
/// Folders, queries, flags, moves, deletes and `IDLE` all work against it, as against a
/// server. Every user starts with an empty `INBOX`, and any password is accepted.
///
/// # Panics
///
/// Panics when the application hasn't registered
/// [`ImapServiceProvider`](crate::ImapServiceProvider).
pub fn fake() -> MailFake {
    let imap = Imap::current().expect(
        "`laravel_imap_client::fake()` needs `ImapServiceProvider` in the application's `with_providers`",
    );
    let server = FakeServer::new();
    imap.set_fake(Some(Arc::clone(&server)));

    let username = imap
        .default_account()
        .map(|client| client.config().username.clone())
        .unwrap_or_default();
    MailFake {
        default: FakeMailbox {
            server: Arc::clone(&server),
            username,
        },
        imap,
        server,
    }
}

/// The mailboxes kept in memory for an application. Made by [`fake`].
///
/// It dereferences to the default account's [`FakeMailbox`]; [`account`](Self::account) and
/// [`user`](Self::user) give the others. Dropping it puts the real servers back.
#[must_use = "the fake stops as soon as it is dropped"]
pub struct MailFake {
    imap: Imap,
    server: Arc<FakeServer>,
    default: FakeMailbox,
}

impl fmt::Debug for MailFake {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MailFake")
            .field("default", &self.default.username)
            .finish_non_exhaustive()
    }
}

impl MailFake {
    /// The mailbox of the configured account with this name.
    ///
    /// # Panics
    ///
    /// Panics when the application has no account with this name.
    #[must_use]
    #[track_caller]
    pub fn account(&self, name: &str) -> FakeMailbox {
        let client = self
            .imap
            .account(name)
            .unwrap_or_else(|_| panic!("the application has no IMAP account named `{name}`"));
        self.user(&client.config().username)
    }

    /// The mailbox of the user with this username, such as one a client made with
    /// [`Client::make`](crate::Client::make) signs in as.
    #[must_use]
    pub fn user(&self, username: &str) -> FakeMailbox {
        FakeMailbox {
            server: Arc::clone(&self.server),
            username: username.to_owned(),
        }
    }
}

impl Deref for MailFake {
    type Target = FakeMailbox;

    fn deref(&self) -> &FakeMailbox {
        &self.default
    }
}

impl Drop for MailFake {
    fn drop(&mut self) {
        self.imap.set_fake(None);
    }
}

/// The mailbox of one user of the fake: put messages in, and check what the application did.
///
/// Folder paths are given in UTF-8, with `/` between levels.
#[derive(Clone)]
pub struct FakeMailbox {
    server: Arc<FakeServer>,
    username: String,
}

impl fmt::Debug for FakeMailbox {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FakeMailbox")
            .field("username", &self.username)
            .field("folders", &self.folders())
            .finish()
    }
}

impl FakeMailbox {
    /// The user the mailbox belongs to.
    #[must_use]
    pub fn username(&self) -> &str {
        &self.username
    }

    /// Create a folder, and its parents, unless it exists.
    pub fn create_folder(&self, path: &str) -> &Self {
        self.server
            .create_folder(&self.username, &utf7::encode(path));
        self
    }

    /// Put a message, given as its raw bytes or a [`Mail`], in a folder, which is created
    /// when missing, and return its UID. It counts as new: recent and unread. A watching
    /// [`Folder::idle`](crate::Folder::idle) sees it.
    pub fn append(&self, folder: &str, message: impl Into<Vec<u8>>) -> u32 {
        self.append_with_flags(folder, message, &[])
    }

    /// Put a message in a folder with flags, such as `Seen` or `Flagged`.
    pub fn append_with_flags(
        &self,
        folder: &str,
        message: impl Into<Vec<u8>>,
        flags: &[&str],
    ) -> u32 {
        let flags: Vec<String> = flags.iter().map(|flag| (*flag).to_owned()).collect();
        self.server.deliver(
            &self.username,
            &utf7::encode(folder),
            message.into(),
            &flags,
            Some(now()),
        )
    }

    /// Wait until a client of the user watches a folder with `IDLE`, such as
    /// [`Folder::idle`](crate::Folder::idle) or `imap:idle` started by your test, so that a
    /// message appended next arrives while it watches.
    ///
    /// # Panics
    ///
    /// Panics when nothing watches within 10 seconds.
    pub async fn wait_for_idle(&self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while self.server.idling(&self.username) == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "nothing watched the fake mailbox of `{}` with IDLE within 10 seconds",
                self.username
            );
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    /// Refuse the user's sign-ins, as a server refuses a wrong password.
    pub fn refuse_login(&self) -> &Self {
        self.server.refuse(
            &self.username,
            Some("[AUTHENTICATIONFAILED] Authentication failed.".to_owned()),
        );
        self
    }

    /// Accept the user's sign-ins again.
    pub fn accept_login(&self) -> &Self {
        self.server.refuse(&self.username, None);
        self
    }

    /// The folders, in UTF-8.
    #[must_use]
    pub fn folders(&self) -> Vec<String> {
        self.server
            .folders(&self.username)
            .iter()
            .map(|path| utf7::decode(path))
            .collect()
    }

    /// The folders the user subscribed to, in UTF-8.
    #[must_use]
    pub fn subscribed(&self) -> Vec<String> {
        self.server
            .subscribed(&self.username)
            .iter()
            .map(|path| utf7::decode(path))
            .collect()
    }

    /// The messages of a folder, in order, with their UIDs and flags. Empty when there's no
    /// such folder.
    #[must_use]
    pub fn messages(&self, folder: &str) -> Vec<Message> {
        let path = utf7::encode(folder);
        self.server
            .messages(&self.username, &path)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(index, stored)| {
                Message::stored(
                    &path,
                    stored.uid,
                    u32::try_from(index + 1).unwrap_or(u32::MAX),
                    stored.flags.iter().cloned().collect(),
                    stored.internal_date,
                    stored.raw.as_ref().clone(),
                )
            })
            .collect()
    }

    /// Assert that a folder exists.
    ///
    /// # Panics
    ///
    /// Panics when it doesn't.
    #[track_caller]
    pub fn assert_folder_exists(&self, path: &str) -> &Self {
        let folders = self.folders();
        assert!(
            folders.iter().any(|folder| folder == path),
            "expected the folder `{path}` in the fake mailbox of `{}`, which has {folders:?}",
            self.username
        );
        self
    }

    /// Assert that a folder doesn't exist.
    ///
    /// # Panics
    ///
    /// Panics when it does.
    #[track_caller]
    pub fn assert_folder_missing(&self, path: &str) -> &Self {
        assert!(
            !self.folders().iter().any(|folder| folder == path),
            "expected no folder `{path}` in the fake mailbox of `{}`",
            self.username
        );
        self
    }

    /// Assert that a folder holds exactly this many messages.
    ///
    /// # Panics
    ///
    /// Panics when it holds another number.
    #[track_caller]
    pub fn assert_message_count(&self, folder: &str, count: usize) -> &Self {
        let messages = self.messages(folder);
        assert_eq!(
            messages.len(),
            count,
            "expected {count} messages in `{folder}`, found {}: {:?}",
            messages.len(),
            messages.iter().map(Message::subject).collect::<Vec<_>>()
        );
        self
    }

    /// Assert that a message in a folder passes the check.
    ///
    /// # Panics
    ///
    /// Panics when none does.
    #[track_caller]
    pub fn assert_has_message(&self, folder: &str, check: impl Fn(&Message) -> bool) -> &Self {
        let messages = self.messages(folder);
        assert!(
            messages.iter().any(&check),
            "expected a matching message in `{folder}`, which holds {:?}",
            messages.iter().map(Message::subject).collect::<Vec<_>>()
        );
        self
    }

    /// Assert that no message in a folder passes the check.
    ///
    /// # Panics
    ///
    /// Panics when one does.
    #[track_caller]
    pub fn assert_has_no_message(&self, folder: &str, check: impl Fn(&Message) -> bool) -> &Self {
        let messages = self.messages(folder);
        assert!(
            !messages.iter().any(&check),
            "expected no matching message in `{folder}`, which holds {:?}",
            messages.iter().map(Message::subject).collect::<Vec<_>>()
        );
        self
    }

    /// Assert that the message with this UID has a flag, such as `Seen`.
    ///
    /// # Panics
    ///
    /// Panics when it doesn't, or there's no such message.
    #[track_caller]
    pub fn assert_flagged(&self, folder: &str, uid: u32, flag: &str) -> &Self {
        let message = self.message(folder, uid);
        assert!(
            message.has_flag(flag),
            "expected the message {uid} in `{folder}` to have `{flag}`, it has {:?}",
            message.flags()
        );
        self
    }

    /// Assert that the message with this UID doesn't have a flag.
    ///
    /// # Panics
    ///
    /// Panics when it does, or there's no such message.
    #[track_caller]
    pub fn assert_not_flagged(&self, folder: &str, uid: u32, flag: &str) -> &Self {
        let message = self.message(folder, uid);
        assert!(
            !message.has_flag(flag),
            "expected the message {uid} in `{folder}` not to have `{flag}`, it has {:?}",
            message.flags()
        );
        self
    }

    #[track_caller]
    fn message(&self, folder: &str, uid: u32) -> Message {
        self.messages(folder)
            .into_iter()
            .find(|message| message.uid() == uid)
            .unwrap_or_else(|| panic!("there's no message {uid} in `{folder}`"))
    }
}

/// The time, by the application's clock when there is an application.
fn now() -> Timestamp {
    if Context::current().is_some() {
        laravel::now().timestamp()
    } else {
        Timestamp::now()
    }
}

/// A message to put in a fake mailbox, built in a few lines.
///
/// ```
/// use laravel_imap_client::Mail;
///
/// let raw: Vec<u8> = Mail::new()
///     .from("Jane Doe <jane@example.com>")
///     .to("support@example.com")
///     .subject("Invoice 42")
///     .text("It's attached.")
///     .attach("invoice.pdf", "application/pdf", b"%PDF-1.4".to_vec())
///     .into();
///
/// let message = laravel_imap_client::Message::parse(raw);
/// assert_eq!(message.subject(), "Invoice 42");
/// assert_eq!(message.attachments()[0].name(), "invoice.pdf");
/// ```
#[derive(Debug, Clone, Default)]
#[must_use]
pub struct Mail {
    headers: Vec<(String, String)>,
    from: Vec<String>,
    to: Vec<String>,
    cc: Vec<String>,
    reply_to: Vec<String>,
    subject: Option<String>,
    date: Option<Timestamp>,
    message_id: Option<String>,
    in_reply_to: Option<String>,
    references: Vec<String>,
    text: Option<String>,
    html: Option<String>,
    attachments: Vec<Part>,
}

#[derive(Debug, Clone)]
struct Part {
    name: String,
    content_type: String,
    content: Vec<u8>,
    content_id: Option<String>,
}

impl Mail {
    /// An empty message.
    pub fn new() -> Self {
        Self::default()
    }

    /// The sender, as `jane@example.com` or `Jane Doe <jane@example.com>`.
    pub fn from(mut self, address: &str) -> Self {
        self.from.push(address.to_owned());
        self
    }

    /// A recipient.
    pub fn to(mut self, address: &str) -> Self {
        self.to.push(address.to_owned());
        self
    }

    /// A recipient in copy.
    pub fn cc(mut self, address: &str) -> Self {
        self.cc.push(address.to_owned());
        self
    }

    /// Where replies go.
    pub fn reply_to(mut self, address: &str) -> Self {
        self.reply_to.push(address.to_owned());
        self
    }

    /// The subject.
    pub fn subject(mut self, subject: &str) -> Self {
        self.subject = Some(subject.to_owned());
        self
    }

    /// The `Date` header; now unless given.
    pub fn date(mut self, date: Timestamp) -> Self {
        self.date = Some(date);
        self
    }

    /// The `Message-ID`, without angle brackets; a random one unless given.
    pub fn message_id(mut self, id: &str) -> Self {
        self.message_id = Some(id.trim_matches(['<', '>']).to_owned());
        self
    }

    /// The `Message-ID` of the message this one replies to, which also goes in `References`.
    pub fn in_reply_to(mut self, id: &str) -> Self {
        let id = id.trim_matches(['<', '>']).to_owned();
        self.references.push(id.clone());
        self.in_reply_to = Some(id);
        self
    }

    /// Another header field.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    /// The plain text body.
    pub fn text(mut self, text: &str) -> Self {
        self.text = Some(text.to_owned());
        self
    }

    /// The HTML body.
    pub fn html(mut self, html: &str) -> Self {
        self.html = Some(html.to_owned());
        self
    }

    /// An attachment.
    pub fn attach(mut self, name: &str, content_type: &str, content: impl Into<Vec<u8>>) -> Self {
        self.attachments.push(Part {
            name: name.to_owned(),
            content_type: content_type.to_owned(),
            content: content.into(),
            content_id: None,
        });
        self
    }

    /// An image the HTML body shows as `cid:<content_id>`.
    pub fn inline(
        mut self,
        name: &str,
        content_type: &str,
        content: impl Into<Vec<u8>>,
        content_id: &str,
    ) -> Self {
        self.attachments.push(Part {
            name: name.to_owned(),
            content_type: content_type.to_owned(),
            content: content.into(),
            content_id: Some(content_id.trim_matches(['<', '>']).to_owned()),
        });
        self
    }

    /// The message, as it travels.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = String::new();
        let addresses = |list: &[String]| {
            list.iter()
                .map(|address| encode_address(address))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if !self.from.is_empty() {
            let _ = write!(out, "From: {}\r\n", addresses(&self.from));
        }
        if !self.to.is_empty() {
            let _ = write!(out, "To: {}\r\n", addresses(&self.to));
        }
        if !self.cc.is_empty() {
            let _ = write!(out, "Cc: {}\r\n", addresses(&self.cc));
        }
        if !self.reply_to.is_empty() {
            let _ = write!(out, "Reply-To: {}\r\n", addresses(&self.reply_to));
        }
        if let Some(subject) = &self.subject {
            let _ = write!(out, "Subject: {}\r\n", encode_word(subject));
        }
        let date = self.date.unwrap_or_else(now);
        let _ = write!(
            out,
            "Date: {}\r\n",
            date.strftime("%a, %d %b %Y %H:%M:%S +0000")
        );
        let message_id = self
            .message_id
            .clone()
            .unwrap_or_else(|| format!("{}@laravel-imap-client.test", laravel::str::random(24)));
        let _ = write!(out, "Message-ID: <{message_id}>\r\n");
        if let Some(parent) = &self.in_reply_to {
            let _ = write!(out, "In-Reply-To: <{parent}>\r\n");
        }
        if !self.references.is_empty() {
            let references: Vec<String> =
                self.references.iter().map(|id| format!("<{id}>")).collect();
            let _ = write!(out, "References: {}\r\n", references.join(" "));
        }
        for (name, value) in &self.headers {
            let _ = write!(out, "{name}: {}\r\n", encode_word(value));
        }
        out.push_str("MIME-Version: 1.0\r\n");

        let body = self.body();
        if self.attachments.is_empty() {
            out.push_str(&body);
            return out.into_bytes();
        }
        let boundary = format!("mixed-{}", laravel::str::random(16));
        let _ = write!(
            out,
            "Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n"
        );
        let _ = write!(out, "--{boundary}\r\n{body}\r\n");
        for part in &self.attachments {
            let _ = write!(out, "--{boundary}\r\n");
            let _ = write!(
                out,
                "Content-Type: {}; name=\"{}\"\r\n",
                part.content_type,
                encode_word(&part.name)
            );
            let disposition = if part.content_id.is_some() {
                "inline"
            } else {
                "attachment"
            };
            if part.name.is_ascii() {
                let _ = write!(
                    out,
                    "Content-Disposition: {disposition}; filename=\"{}\"\r\n",
                    part.name
                );
            } else {
                let _ = write!(
                    out,
                    "Content-Disposition: {disposition}; filename*=UTF-8''{}\r\n",
                    percent(&part.name)
                );
            }
            if let Some(id) = &part.content_id {
                let _ = write!(out, "Content-ID: <{id}>\r\n");
            }
            out.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
            out.push_str(&wrap(
                &base64::engine::general_purpose::STANDARD.encode(&part.content),
            ));
            out.push_str("\r\n");
        }
        let _ = write!(out, "--{boundary}--\r\n");
        out.into_bytes()
    }

    /// The text and HTML bodies, with their headers.
    fn body(&self) -> String {
        let text_part = |content_type: &str, text: &str| {
            if text.is_ascii() {
                format!(
                    "Content-Type: {content_type}; charset=utf-8\r\nContent-Transfer-Encoding: 7bit\r\n\r\n{text}\r\n"
                )
            } else {
                format!(
                    "Content-Type: {content_type}; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
                    wrap(&base64::engine::general_purpose::STANDARD.encode(text))
                )
            }
        };
        match (&self.text, &self.html) {
            (Some(text), Some(html)) => {
                let boundary = format!("alternative-{}", laravel::str::random(16));
                format!(
                    "Content-Type: multipart/alternative; boundary=\"{boundary}\"\r\n\r\n--{boundary}\r\n{}--{boundary}\r\n{}--{boundary}--\r\n",
                    text_part("text/plain", text),
                    text_part("text/html", html)
                )
            }
            (None, Some(html)) => text_part("text/html", html),
            (Some(text), None) => text_part("text/plain", text),
            (None, None) => text_part("text/plain", ""),
        }
    }
}

impl From<Mail> for Vec<u8> {
    fn from(mail: Mail) -> Self {
        mail.to_bytes()
    }
}

impl From<&Mail> for Vec<u8> {
    fn from(mail: &Mail) -> Self {
        mail.to_bytes()
    }
}

/// A header value, as an RFC 2047 encoded word when it isn't ASCII.
fn encode_word(value: &str) -> String {
    if value.is_ascii() {
        return value.to_owned();
    }
    format!(
        "=?UTF-8?B?{}?=",
        base64::engine::general_purpose::STANDARD.encode(value)
    )
}

/// An address with its display name encoded when it isn't ASCII.
fn encode_address(address: &str) -> String {
    match address.rsplit_once('<') {
        Some((name, mail)) => {
            let name = name.trim().trim_matches('"');
            if name.is_empty() {
                format!("<{}", mail.trim())
            } else if name.is_ascii() {
                format!("\"{name}\" <{}", mail.trim())
            } else {
                format!("{} <{}", encode_word(name), mail.trim())
            }
        }
        None => address.trim().to_owned(),
    }
}

/// A file name for RFC 2231: UTF-8, percent-encoded.
fn percent(name: &str) -> String {
    let mut encoded = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_') {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

/// Base64 in lines of 76 characters.
fn wrap(encoded: &str) -> String {
    encoded
        .as_bytes()
        .chunks(76)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join("\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_built_message_reads_back() {
        let raw = Mail::new()
            .from("Renée Dupont <renee@example.fr>")
            .to("jane@example.com")
            .subject("Grüße")
            .message_id("<1@example.fr>")
            .in_reply_to("0@example.fr")
            .header("X-Spam-Flag", "NO")
            .text("Hallo Jürgen")
            .html("<p>Hallo <img src=\"cid:logo\"></p>")
            .inline("logo.png", "image/png", b"\x89PNG\r\n".to_vec(), "logo")
            .attach("Rechnung März.pdf", "application/pdf", b"%PDF".to_vec())
            .to_bytes();
        let message = Message::parse(raw);

        assert_eq!(message.subject(), "Grüße");
        assert_eq!(message.from()[0].personal, "Renée Dupont");
        assert_eq!(message.message_id(), Some("1@example.fr"));
        assert_eq!(message.in_reply_to(), ["0@example.fr"]);
        assert_eq!(message.header("X-Spam-Flag"), Some("NO"));
        assert_eq!(message.text_body(), "Hallo Jürgen");
        assert!(message.html_body().contains("cid:logo"));
        assert_eq!(message.attachments().len(), 2);
        assert_eq!(message.attachments()[0].id(), "logo");
        assert!(message.attachments()[0].is_inline());
        assert_eq!(message.attachments()[1].name(), "Rechnung März.pdf");
        assert!(
            message
                .html_body_with_embedded_images()
                .contains("data:image/png;base64,")
        );
    }
}
