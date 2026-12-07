//! A session with a real server, over `async-imap`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_imap::imap_proto::rfc4315::UidSetMember;
use async_imap::imap_proto::{MailboxDatum, Response, ResponseCode, Status};
use async_imap::types::{Capability, Fetch, Flag, Mailbox, NameAttribute, QuotaResourceName};
use futures_util::TryStreamExt;
use laravel::time::Timestamp;
use rustls::ClientConfig;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

use super::stream::{self, ImapStream};
use super::{Content, Fetched, Idled, Ids, Items, Listed, Store, imap_flag};
use crate::client::{Quota, QuotaResource};
use crate::config::{AccountConfig, Authentication, Encryption};
use crate::error::Error;
use crate::folder::FolderStatus;
use crate::search::{self, Criterion, Segment};

type Session = async_imap::Session<ImapStream>;

/// What `async-imap` returned, or the timeout.
type Outcome<T> = Result<async_imap::error::Result<T>, tokio::time::error::Elapsed>;

/// A signed-in session with a server.
pub(crate) struct RealSession {
    inner: Option<Session>,
    account: Arc<str>,
    timeout: Duration,
    /// In upper case.
    capabilities: Vec<String>,
    selected: Option<String>,
    read_only: bool,
    /// Set when the connection can't be trusted any more, so it isn't used again.
    pub(crate) broken: bool,
    pub(crate) last_used: Instant,
}

/// The open session, borrowed on its own so that the other fields stay usable.
macro_rules! inner {
    ($session:ident, $command:expr) => {
        open(&mut $session.inner, &$session.account, $command)?
    };
}

fn open<'a>(
    inner: &'a mut Option<Session>,
    account: &str,
    command: &str,
) -> Result<&'a mut Session, Error> {
    inner.as_mut().ok_or_else(|| Error::ConnectionLost {
        account: account.to_owned(),
        command: command.to_owned(),
        reason: "the connection was closed".to_owned(),
    })
}

/// Run an `async-imap` future within the session's timeout, and turn its outcome into ours.
macro_rules! imap {
    ($session:ident, $command:expr, $future:expr) => {{
        let outcome = tokio::time::timeout($session.timeout, $future).await;
        $session.finish($command, outcome)
    }};
}

impl RealSession {
    /// Connect, set up TLS as the account says, and sign in.
    pub(crate) async fn connect(
        account: Arc<str>,
        config: &AccountConfig,
        tls_config: impl FnOnce() -> Result<Arc<ClientConfig>, String>,
    ) -> Result<Self, Error> {
        let timeout = config.timeout;
        let failed = |reason: String| Error::ConnectionFailed {
            account: account.to_string(),
            host: config.host.clone(),
            port: config.port,
            reason,
        };
        let late = || failed(format!("no answer within {} seconds", timeout.as_secs()));

        let tcp = tokio::time::timeout(
            timeout,
            TcpStream::connect((config.host.as_str(), config.port)),
        )
        .await
        .map_err(|_| late())?
        .map_err(|error| failed(error.to_string()))?;
        let _ = tcp.set_nodelay(true);

        let tls_config = match config.encryption {
            Encryption::None => None,
            Encryption::Tls | Encryption::StartTls => Some(tls_config().map_err(failed)?),
        };

        let stream = match (&config.encryption, &tls_config) {
            (Encryption::Tls, Some(tls_config)) => {
                let tls =
                    tokio::time::timeout(timeout, stream::tls(config, Arc::clone(tls_config), tcp))
                        .await
                        .map_err(|_| late())?
                        .map_err(failed)?;
                ImapStream::Tls(Box::new(tls))
            }
            _ => ImapStream::Plain(tcp),
        };

        let mut client = async_imap::Client::new(stream);
        let greeting = tokio::time::timeout(timeout, client.read_response())
            .await
            .map_err(|_| late())?
            .map_err(|error| failed(error.to_string()))?
            .ok_or_else(|| {
                failed("the server closed the connection without a greeting".to_owned())
            })?;
        match greeting.parsed() {
            Response::Data {
                status: Status::Ok | Status::PreAuth,
                ..
            } => {}
            Response::Data {
                status: Status::Bye,
                outcome,
            } => {
                return Err(failed(format!(
                    "the server refused the connection: {}",
                    outcome.information.as_deref().unwrap_or_default()
                )));
            }
            _ => {
                return Err(failed(
                    "the server didn't greet as an IMAP server".to_owned(),
                ));
            }
        }

        if config.encryption == Encryption::StartTls {
            tokio::time::timeout(timeout, client.run_command_and_check_ok("STARTTLS", None))
                .await
                .map_err(|_| late())?
                .map_err(|error| failed(format!("STARTTLS failed: {}", reason(&error))))?;
            let ImapStream::Plain(tcp) = client.into_inner() else {
                unreachable!("STARTTLS starts on a plain connection");
            };
            let tls_config = tls_config.expect("STARTTLS has a TLS configuration");
            let tls = tokio::time::timeout(timeout, stream::tls(config, tls_config, tcp))
                .await
                .map_err(|_| late())?
                .map_err(failed)?;
            client = async_imap::Client::new(ImapStream::Tls(Box::new(tls)));
        }

        let refused = |error: async_imap::error::Error| -> Error {
            match error {
                async_imap::error::Error::No(_) | async_imap::error::Error::Bad(_) => {
                    Error::AuthFailed {
                        account: account.to_string(),
                        username: config.username.clone(),
                        reason: reason(&error),
                    }
                }
                other => failed(reason(&other)),
            }
        };
        let signed_in = match config.authentication {
            Authentication::Login => {
                tokio::time::timeout(timeout, client.login(&config.username, &config.password))
                    .await
            }
            Authentication::OAuth => {
                let authenticator = XOAuth2 {
                    response: Some(format!(
                        "user={}\x01auth=Bearer {}\x01\x01",
                        config.username, config.password
                    )),
                };
                tokio::time::timeout(timeout, client.authenticate("XOAUTH2", authenticator)).await
            }
        };
        let mut inner = signed_in
            .map_err(|_| late())?
            .map_err(|(error, _client)| refused(error))?;

        let capabilities = tokio::time::timeout(timeout, inner.capabilities())
            .await
            .map_err(|_| late())?
            .map_err(|error| failed(reason(&error)))?;
        let capabilities = capabilities
            .iter()
            .map(|capability| match capability {
                Capability::Imap4rev1 => "IMAP4REV1".to_owned(),
                Capability::Auth(mechanism) => format!("AUTH={}", mechanism.to_uppercase()),
                Capability::Atom(atom) => atom.to_uppercase(),
            })
            .collect();

        tracing::debug!(account = %account, host = %config.host, port = config.port, "Connected to the IMAP server");

        Ok(Self {
            inner: Some(inner),
            account,
            timeout,
            capabilities,
            selected: None,
            read_only: false,
            broken: false,
            last_used: Instant::now(),
        })
    }

    pub(crate) fn capabilities(&self) -> &[String] {
        &self.capabilities
    }

    fn has(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|known| known == capability)
    }

    /// Turn an `async-imap` outcome into ours, and remember a broken connection.
    fn finish<T>(&mut self, command: &str, outcome: Outcome<T>) -> Result<T, Error> {
        self.last_used = Instant::now();
        match outcome {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => {
                let error = self.error(command, &error);
                if error.is_connection_error() {
                    self.broken = true;
                }
                Err(error)
            }
            Err(_) => {
                self.broken = true;
                Err(Error::Timeout {
                    account: self.account.to_string(),
                    command: command.to_owned(),
                    seconds: self.timeout.as_secs(),
                })
            }
        }
    }

    fn error(&self, command: &str, error: &async_imap::error::Error) -> Error {
        match error {
            async_imap::error::Error::No(_)
            | async_imap::error::Error::Bad(_)
            | async_imap::error::Error::Append => Error::Server {
                account: self.account.to_string(),
                command: command.to_owned(),
                reason: reason(error),
            },
            async_imap::error::Error::Validate(_) => Error::Invalid(format!(
                "`{command}` can't send that value: {}",
                reason(error)
            )),
            _ => Error::ConnectionLost {
                account: self.account.to_string(),
                command: command.to_owned(),
                reason: reason(error),
            },
        }
    }

    /// A server error about a folder that doesn't exist, as such.
    fn missing_folder(&self, error: Error, path: &str) -> Error {
        match &error {
            Error::Server { reason, .. } if says_missing(reason) => Error::FolderNotFound {
                account: self.account.to_string(),
                folder: crate::utf7::decode(path),
            },
            _ => error,
        }
    }

    pub(crate) async fn list(
        &mut self,
        reference: &str,
        pattern: &str,
    ) -> Result<Vec<Listed>, Error> {
        let session = inner!(self, "LIST");
        // `async-imap` sends the pattern as it is; a name with spaces needs quotes.
        let pattern = quote(pattern);
        imap!(self, "LIST", async {
            let names: Vec<_> = session
                .list(Some(reference), Some(&pattern))
                .await?
                .try_collect()
                .await?;
            Ok(names
                .iter()
                .map(|name| Listed {
                    path: name.name().to_owned(),
                    delimiter: name.delimiter().map(str::to_owned),
                    attributes: name.attributes().iter().map(attribute).collect(),
                })
                .collect())
        })
    }

    pub(crate) async fn open(&mut self, path: &str) -> Result<(), Error> {
        if self.selected.as_deref() == Some(path) && !self.read_only {
            return Ok(());
        }
        self.select(path).await.map(|_| ())
    }

    pub(crate) async fn select(&mut self, path: &str) -> Result<FolderStatus, Error> {
        self.selected = None;
        let session = inner!(self, "SELECT");
        let mailbox = imap!(self, "SELECT", session.select(path))
            .map_err(|error| self.missing_folder(error, path))?;
        self.selected = Some(path.to_owned());
        self.read_only = false;
        Ok(status(&mailbox))
    }

    pub(crate) async fn examine(&mut self, path: &str) -> Result<FolderStatus, Error> {
        self.selected = None;
        let session = inner!(self, "EXAMINE");
        let mailbox = imap!(self, "EXAMINE", session.examine(path))
            .map_err(|error| self.missing_folder(error, path))?;
        self.selected = Some(path.to_owned());
        self.read_only = true;
        Ok(status(&mailbox))
    }

    pub(crate) async fn status(&mut self, path: &str) -> Result<FolderStatus, Error> {
        let session = inner!(self, "STATUS");
        let mailbox = imap!(
            self,
            "STATUS",
            session.status(path, "(MESSAGES RECENT UNSEEN UIDNEXT UIDVALIDITY)")
        )
        .map_err(|error| self.missing_folder(error, path))?;
        Ok(status(&mailbox))
    }

    pub(crate) async fn create(&mut self, path: &str) -> Result<(), Error> {
        let session = inner!(self, "CREATE");
        imap!(self, "CREATE", session.create(path))
    }

    pub(crate) async fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        if self.selected.as_deref() == Some(from) {
            self.selected = None;
        }
        let session = inner!(self, "RENAME");
        imap!(self, "RENAME", session.rename(from, to))
            .map_err(|error| self.missing_folder(error, from))
    }

    pub(crate) async fn delete(&mut self, path: &str) -> Result<(), Error> {
        if self.selected.as_deref() == Some(path) {
            // A server may refuse to delete the selected folder.
            let session = inner!(self, "CLOSE");
            let _ = imap!(self, "CLOSE", session.close());
            self.selected = None;
        }
        let session = inner!(self, "DELETE");
        imap!(self, "DELETE", session.delete(path))
            .map_err(|error| self.missing_folder(error, path))
    }

    pub(crate) async fn subscribe(&mut self, path: &str, subscribe: bool) -> Result<(), Error> {
        let session = inner!(self, "SUBSCRIBE");
        if subscribe {
            imap!(self, "SUBSCRIBE", session.subscribe(path))
        } else {
            imap!(self, "UNSUBSCRIBE", session.unsubscribe(path))
        }
    }

    pub(crate) async fn search(
        &mut self,
        criteria: &[Criterion],
        uid: bool,
    ) -> Result<Vec<u32>, Error> {
        let program = search::render(criteria);
        let command = if uid { "UID SEARCH" } else { "SEARCH" };

        if !program.has_literals() || self.has("LITERAL+") {
            let line = program.inline();
            let session = inner!(self, command);
            let numbers = if uid {
                imap!(self, command, session.uid_search(&line))?
            } else {
                imap!(self, command, session.search(&line))?
            };
            return Ok(numbers.into_iter().collect());
        }

        // Without LITERAL+, every literal waits for the server's go-ahead.
        let mut segments = vec![Segment::Text(if program.utf8 {
            format!("{command} CHARSET UTF-8 ")
        } else {
            format!("{command} ")
        })];
        segments.extend(program.segments.iter().cloned());
        let answer = self.literal_command(command, &segments).await?;
        Ok(answer.search)
    }

    pub(crate) async fn fetch(
        &mut self,
        ids: Ids<'_>,
        items: Items,
    ) -> Result<Vec<Fetched>, Error> {
        let mut query = vec!["UID"];
        if items.flags {
            query.push("FLAGS");
        }
        query.extend(["RFC822.SIZE", "INTERNALDATE"]);
        match (items.content, items.mark_as_read) {
            (Content::Nothing, _) => {}
            (Content::Header, _) => query.push("BODY.PEEK[HEADER]"),
            (Content::Full, false) => query.push("BODY.PEEK[]"),
            (Content::Full, true) => query.push("BODY[]"),
        }
        let query = format!("({})", query.join(" "));
        let set = search::sequence_set(ids.numbers);
        let command = if ids.uid { "UID FETCH" } else { "FETCH" };

        let session = inner!(self, command);
        let fetches: Vec<Fetch> = imap!(self, command, async {
            if ids.uid {
                session.uid_fetch(&set, &query).await?.try_collect().await
            } else {
                session.fetch(&set, &query).await?.try_collect().await
            }
        })?;

        let mut fetched: BTreeMap<u32, Fetched> = BTreeMap::new();
        for fetch in &fetches {
            let Some(uid) = fetch.uid else { continue };
            let raw = match items.content {
                Content::Nothing => None,
                Content::Header => fetch.header().map(<[u8]>::to_vec),
                Content::Full => fetch.body().map(<[u8]>::to_vec),
            };
            // A server may send unasked FETCH responses, for flags that changed elsewhere.
            if items.content != Content::Nothing && raw.is_none() {
                continue;
            }
            let entry = fetched.entry(uid).or_default();
            entry.uid = uid;
            entry.msgn = fetch.message;
            entry.size = fetch.size.or(entry.size);
            entry.internal_date = fetch
                .internal_date()
                .and_then(|date| Timestamp::from_second(date.timestamp()).ok())
                .or(entry.internal_date);
            if items.flags {
                entry.flags = Some(fetch.flags().map(|flag| flag_name(&flag)).collect());
            }
            if raw.is_some() {
                entry.raw = raw;
            }
        }
        Ok(fetched.into_values().collect())
    }

    pub(crate) async fn store(
        &mut self,
        ids: Ids<'_>,
        store: Store,
        flags: &[String],
    ) -> Result<(), Error> {
        let flags: Vec<String> = flags.iter().map(|flag| imap_flag(flag)).collect();
        let change = match store {
            Store::Add => format!("+FLAGS.SILENT ({})", flags.join(" ")),
            Store::Remove => format!("-FLAGS.SILENT ({})", flags.join(" ")),
        };
        let set = search::sequence_set(ids.numbers);
        let command = if ids.uid { "UID STORE" } else { "STORE" };
        let session = inner!(self, command);
        imap!(self, command, async {
            let _: Vec<Fetch> = if ids.uid {
                session
                    .uid_store(&set, &change)
                    .await?
                    .try_collect()
                    .await?
            } else {
                session.store(&set, &change).await?.try_collect().await?
            };
            Ok(())
        })
    }

    pub(crate) async fn copy(
        &mut self,
        ids: Ids<'_>,
        destination: &str,
    ) -> Result<BTreeMap<u32, u32>, Error> {
        let command = if ids.uid { "UID COPY" } else { "COPY" };
        let line = format!(
            "{command} {} {}",
            search::sequence_set(ids.numbers),
            quote(destination)
        );
        let answer = self
            .literal_command(command, &[Segment::Text(line)])
            .await
            .map_err(|error| self.missing_folder(error, destination))?;
        Ok(answer.copied)
    }

    pub(crate) async fn r#move(
        &mut self,
        ids: Ids<'_>,
        destination: &str,
    ) -> Result<BTreeMap<u32, u32>, Error> {
        if !self.has("MOVE") {
            // As RFC 6851 says, and the PHP package does: copy, flag as deleted, expunge. With
            // UIDPLUS, only these messages are expunged.
            let copied = self.copy(ids, destination).await?;
            self.store(ids, Store::Add, &["\\Deleted".to_owned()])
                .await?;
            if ids.uid && self.has("UIDPLUS") {
                let set = search::sequence_set(ids.numbers);
                let session = inner!(self, "UID EXPUNGE");
                imap!(self, "UID EXPUNGE", async {
                    let _: Vec<u32> = session.uid_expunge(&set).await?.try_collect().await?;
                    Ok(())
                })?;
            } else {
                self.expunge().await?;
            }
            return Ok(copied);
        }
        let command = if ids.uid { "UID MOVE" } else { "MOVE" };
        let line = format!(
            "{command} {} {}",
            search::sequence_set(ids.numbers),
            quote(destination)
        );
        let answer = self
            .literal_command(command, &[Segment::Text(line)])
            .await
            .map_err(|error| self.missing_folder(error, destination))?;
        Ok(answer.copied)
    }

    pub(crate) async fn expunge(&mut self) -> Result<(), Error> {
        let session = inner!(self, "EXPUNGE");
        imap!(self, "EXPUNGE", async {
            let _: Vec<u32> = session.expunge().await?.try_collect().await?;
            Ok(())
        })
    }

    pub(crate) async fn append(
        &mut self,
        path: &str,
        flags: &[String],
        date: Option<Timestamp>,
        message: &[u8],
    ) -> Result<Option<u32>, Error> {
        let mut line = format!("APPEND {}", quote(path));
        let flags: Vec<String> = flags
            .iter()
            .map(|flag| imap_flag(flag))
            .filter(|flag| flag != "\\Recent")
            .collect();
        if !flags.is_empty() {
            line.push_str(&format!(" ({})", flags.join(" ")));
        }
        if let Some(date) = date {
            line.push_str(&format!(
                " \"{}\"",
                date.strftime("%d-%b-%Y %H:%M:%S +0000")
            ));
        }
        line.push(' ');
        let answer = self
            .literal_bytes_command("APPEND", &line, message)
            .await
            .map_err(|error| self.missing_folder(error, path))?;
        Ok(answer.appended)
    }

    pub(crate) async fn noop(&mut self) -> Result<(), Error> {
        let session = inner!(self, "NOOP");
        imap!(self, "NOOP", session.noop())
    }

    pub(crate) async fn id(
        &mut self,
        fields: &[(String, String)],
    ) -> Result<BTreeMap<String, String>, Error> {
        if !self.has("ID") {
            return Err(Error::NotSupported {
                account: self.account.to_string(),
                capability: "ID".to_owned(),
            });
        }
        let session = inner!(self, "ID");
        let answer: Option<HashMap<String, String>> = if fields.is_empty() {
            imap!(self, "ID", session.id_nil())?
        } else {
            let fields = fields
                .iter()
                .map(|(key, value)| (key.as_str(), Some(value.as_str())));
            imap!(self, "ID", session.id(fields))?
        };
        Ok(answer.unwrap_or_default().into_iter().collect())
    }

    pub(crate) async fn quota_root(&mut self, path: &str) -> Result<Vec<Quota>, Error> {
        if !self.has("QUOTA") {
            return Err(Error::NotSupported {
                account: self.account.to_string(),
                capability: "QUOTA".to_owned(),
            });
        }
        let session = inner!(self, "GETQUOTAROOT");
        let (_, quotas) = imap!(self, "GETQUOTAROOT", session.get_quota_root(path))
            .map_err(|error| self.missing_folder(error, path))?;
        Ok(quotas
            .into_iter()
            .map(|quota| Quota {
                root: quota.root_name,
                resources: quota
                    .resources
                    .into_iter()
                    .map(|resource| QuotaResource {
                        name: match resource.name {
                            QuotaResourceName::Storage => "STORAGE".to_owned(),
                            QuotaResourceName::Message => "MESSAGE".to_owned(),
                            QuotaResourceName::Atom(atom) => atom.to_uppercase(),
                        },
                        usage: resource.usage,
                        limit: resource.limit,
                    })
                    .collect(),
            })
            .collect())
    }

    /// Wait in `IDLE` for the selected folder to get messages, until the timeout or `stop`.
    pub(crate) async fn idle(
        &mut self,
        timeout: Duration,
        stop: &mut (impl Future<Output = ()> + Unpin + Send),
    ) -> Result<Idled, Error> {
        if !self.has("IDLE") {
            return Err(Error::NotSupported {
                account: self.account.to_string(),
                capability: "IDLE".to_owned(),
            });
        }
        let session = self.inner.take().ok_or_else(|| Error::ConnectionLost {
            account: self.account.to_string(),
            command: "IDLE".to_owned(),
            reason: "the connection was closed".to_owned(),
        })?;
        // Until DONE gives the session back, the connection counts as broken.
        self.broken = true;

        let mut handle = session.idle();
        let started = tokio::time::timeout(self.timeout, handle.init()).await;
        self.finish("IDLE", started)?;

        let deadline = tokio::time::Instant::now() + timeout;
        let mut outcome = Idled::Timeout;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let (wait, _interrupt) = handle.wait_with_timeout(remaining);
            let response = tokio::select! {
                response = wait => response,
                () = &mut *stop => {
                    outcome = Idled::Stopped;
                    break;
                }
            };
            let lost = |reason: &str| Error::ConnectionLost {
                account: self.account.to_string(),
                command: "IDLE".to_owned(),
                reason: reason.to_owned(),
            };
            match response {
                Ok(async_imap::extensions::idle::IdleResponse::NewData(data)) => {
                    match data.parsed() {
                        Response::MailboxData(MailboxDatum::Exists(count)) => {
                            outcome = Idled::Exists(*count);
                            break;
                        }
                        Response::Data {
                            status: Status::Bye,
                            outcome,
                        } => {
                            return Err(lost(&format!(
                                "the server ended the session: {}",
                                outcome.information.as_deref().unwrap_or_default()
                            )));
                        }
                        // Expunges and flag changes don't bring new messages.
                        _ => {}
                    }
                }
                Ok(async_imap::extensions::idle::IdleResponse::Timeout) => break,
                // The interrupt is kept until the wait ends, so this is the stream ending.
                Ok(async_imap::extensions::idle::IdleResponse::ManualInterrupt) => {
                    return Err(lost("the server closed the connection"));
                }
                Err(error) => return Err(self.error("IDLE", &error)),
            }
        }

        let done = tokio::time::timeout(self.timeout, handle.done()).await;
        let session = self.finish("DONE", done)?;
        self.inner = Some(session);
        self.broken = false;
        Ok(outcome)
    }

    /// Whether the server announced new messages during earlier commands. `async-imap` keeps
    /// such unasked answers aside; they are read and dropped here.
    pub(crate) fn take_exists(&mut self) -> bool {
        let Some(session) = self.inner.as_mut() else {
            return false;
        };
        let mut exists = false;
        while let Ok(response) = session.unsolicited_responses.try_recv() {
            if matches!(response, async_imap::types::UnsolicitedResponse::Exists(_)) {
                exists = true;
            }
        }
        exists
    }

    pub(crate) async fn logout(&mut self) {
        if let Some(mut session) = self.inner.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), session.logout()).await;
        }
    }

    /// Run a command whose arguments may hold literals, and read its answer.
    async fn literal_command(
        &mut self,
        command: &str,
        segments: &[Segment],
    ) -> Result<Answer, Error> {
        let literal_plus = self.has("LITERAL+");
        let timeout = self.timeout;
        let session = inner!(self, command);
        let outcome = tokio::time::timeout(timeout, async {
            if segments
                .iter()
                .any(|segment| matches!(segment, Segment::Literal(_)))
            {
                return send_with_literals(session, segments, literal_plus).await;
            }
            let line: String = segments
                .iter()
                .map(|segment| match segment {
                    Segment::Text(text) | Segment::Literal(text) => text.as_str(),
                })
                .collect();
            let tag = session.run_command(&line).await?;
            read_answer(session, &tag).await
        })
        .await;
        self.finish(command, outcome)
    }

    /// Run a command that ends with one literal of bytes, such as `APPEND`.
    async fn literal_bytes_command(
        &mut self,
        command: &str,
        line: &str,
        bytes: &[u8],
    ) -> Result<Answer, Error> {
        let literal_plus = self.has("LITERAL+");
        let timeout = self.timeout;
        let session = inner!(self, command);
        let outcome = tokio::time::timeout(timeout, async {
            let marker = if literal_plus {
                format!("{{{}+}}", bytes.len())
            } else {
                format!("{{{}}}", bytes.len())
            };
            let tag = session.run_command(format!("{line}{marker}")).await?;
            if !literal_plus {
                wait_for_continuation(session, &tag).await?;
            }
            let stream = session.get_mut();
            stream.write_all(bytes).await?;
            stream.write_all(b"\r\n").await?;
            stream.flush().await?;
            read_answer(session, &tag).await
        })
        .await;
        self.finish(command, outcome)
    }
}

/// What a command's answer said, besides OK.
#[derive(Debug, Default)]
struct Answer {
    search: Vec<u32>,
    /// From `COPYUID`: the new UID of each copied UID.
    copied: BTreeMap<u32, u32>,
    /// From `APPENDUID`.
    appended: Option<u32>,
}

/// Send a command with literals: non-synchronizing with LITERAL+, else each one after the
/// server's go-ahead.
async fn send_with_literals(
    session: &mut Session,
    segments: &[Segment],
    literal_plus: bool,
) -> async_imap::error::Result<Answer> {
    // Split the segments into lines: each line ends where a literal starts.
    let mut lines: Vec<(String, Option<&str>)> = Vec::new();
    let mut current = String::new();
    for segment in segments {
        match segment {
            Segment::Text(text) => current.push_str(text),
            Segment::Literal(value) => {
                lines.push((std::mem::take(&mut current), Some(value.as_str())));
            }
        }
    }
    lines.push((current, None));

    let mut lines = lines.into_iter();
    let (first, mut literal) = lines.next().expect("a command has a first line");
    let marker = |value: &str| {
        if literal_plus {
            format!("{{{}+}}", value.len())
        } else {
            format!("{{{}}}", value.len())
        }
    };
    let first = match literal {
        Some(value) => format!("{first}{}", marker(value)),
        None => first,
    };
    let tag = session.run_command(&first).await?;
    for (text, next) in lines {
        if let Some(value) = literal {
            if !literal_plus {
                wait_for_continuation(session, &tag).await?;
            }
            let stream = session.get_mut();
            stream.write_all(value.as_bytes()).await?;
            stream.write_all(text.as_bytes()).await?;
            if let Some(next) = next {
                stream.write_all(marker(next).as_bytes()).await?;
            }
            stream.write_all(b"\r\n").await?;
            stream.flush().await?;
        }
        literal = next;
    }
    read_answer(session, &tag).await
}

/// Wait for the server's `+` before a literal.
async fn wait_for_continuation(
    session: &mut Session,
    tag: &async_imap::imap_proto::RequestId,
) -> async_imap::error::Result<()> {
    loop {
        let response = session
            .read_response()
            .await?
            .ok_or(async_imap::error::Error::ConnectionLost)?;
        match response.parsed() {
            Response::Continue(_) => return Ok(()),
            Response::Done {
                tag: done,
                status,
                outcome,
            } if done == tag => {
                let text = format!("code: {:?}, info: {:?}", outcome.code, outcome.information);
                return Err(match status {
                    Status::Bad => async_imap::error::Error::Bad(text),
                    _ => async_imap::error::Error::No(text),
                });
            }
            _ => {}
        }
    }
}

/// Read responses up to the tagged one, keeping what matters.
async fn read_answer(
    session: &mut Session,
    tag: &async_imap::imap_proto::RequestId,
) -> async_imap::error::Result<Answer> {
    let mut answer = Answer::default();
    loop {
        let response = session
            .read_response()
            .await?
            .ok_or(async_imap::error::Error::ConnectionLost)?;
        match response.parsed() {
            Response::MailboxData(MailboxDatum::Search(numbers)) => {
                answer.search.extend(numbers.iter().copied());
            }
            Response::Data { outcome, .. } => {
                note_code(outcome.code.as_ref(), &mut answer);
            }
            Response::Done {
                tag: done,
                status,
                outcome,
            } if done == tag => {
                note_code(outcome.code.as_ref(), &mut answer);
                let text = format!("code: {:?}, info: {:?}", outcome.code, outcome.information);
                return match status {
                    Status::Ok => Ok(answer),
                    Status::Bad => Err(async_imap::error::Error::Bad(text)),
                    _ => Err(async_imap::error::Error::No(text)),
                };
            }
            _ => {}
        }
    }
}

/// Keep the UIDs a `COPYUID` or `APPENDUID` response code gives.
fn note_code(code: Option<&ResponseCode<'_>>, answer: &mut Answer) {
    match code {
        Some(ResponseCode::CopyUid(_, source, destination)) => {
            let source = uids(source);
            let destination = uids(destination);
            answer.copied.extend(source.into_iter().zip(destination));
        }
        Some(ResponseCode::AppendUid(_, uid)) => {
            answer.appended = uids(uid).first().copied();
        }
        _ => {}
    }
}

fn uids(set: &[UidSetMember]) -> Vec<u32> {
    set.iter()
        .flat_map(|member| match member {
            UidSetMember::Uid(uid) => vec![*uid],
            UidSetMember::UidRange(range) => range.clone().collect(),
        })
        .collect()
}

/// XOAUTH2: the credentials first, then an empty answer to an error challenge.
struct XOAuth2 {
    response: Option<String>,
}

impl async_imap::Authenticator for XOAuth2 {
    type Response = String;

    fn process(&mut self, _challenge: &[u8]) -> Self::Response {
        self.response.take().unwrap_or_default()
    }
}

/// A folder name as a quoted string.
fn quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn attribute(attribute: &NameAttribute<'_>) -> String {
    match attribute {
        NameAttribute::NoInferiors => "\\Noinferiors".to_owned(),
        NameAttribute::NoSelect => "\\Noselect".to_owned(),
        NameAttribute::Marked => "\\Marked".to_owned(),
        NameAttribute::Unmarked => "\\Unmarked".to_owned(),
        NameAttribute::All => "\\All".to_owned(),
        NameAttribute::Archive => "\\Archive".to_owned(),
        NameAttribute::Drafts => "\\Drafts".to_owned(),
        NameAttribute::Flagged => "\\Flagged".to_owned(),
        NameAttribute::Junk => "\\Junk".to_owned(),
        NameAttribute::Sent => "\\Sent".to_owned(),
        NameAttribute::Trash => "\\Trash".to_owned(),
        NameAttribute::Extension(name) => name.to_string(),
        _ => String::new(),
    }
}

fn flag_name(flag: &Flag<'_>) -> String {
    match flag {
        Flag::Seen => "\\Seen".to_owned(),
        Flag::Answered => "\\Answered".to_owned(),
        Flag::Flagged => "\\Flagged".to_owned(),
        Flag::Deleted => "\\Deleted".to_owned(),
        Flag::Draft => "\\Draft".to_owned(),
        Flag::Recent => "\\Recent".to_owned(),
        Flag::MayCreate => "\\*".to_owned(),
        Flag::Custom(name) => name.to_string(),
    }
}

fn status(mailbox: &Mailbox) -> FolderStatus {
    FolderStatus {
        messages: mailbox.exists,
        recent: mailbox.recent,
        unseen: mailbox.unseen,
        uid_next: mailbox.uid_next,
        uid_validity: mailbox.uid_validity,
        flags: mailbox.flags.iter().map(flag_name).collect(),
        permanent_flags: mailbox.permanent_flags.iter().map(flag_name).collect(),
    }
}

/// The server's words, without `async-imap`'s wrapping.
fn reason(error: &async_imap::error::Error) -> String {
    match error {
        async_imap::error::Error::No(text) | async_imap::error::Error::Bad(text) => {
            information(text).unwrap_or_else(|| text.clone())
        }
        async_imap::error::Error::Append => "the server refused the message".to_owned(),
        other => other.to_string(),
    }
}

/// `async-imap` writes `code: {code:?}, info: {information:?}`; the information is what the
/// server said.
fn information(text: &str) -> Option<String> {
    let (_, info) = text.split_once("info: Some(\"")?;
    let info = info.strip_suffix("\")")?;
    Some(info.replace("\\\"", "\"").replace("\\\\", "\\"))
}

fn says_missing(reason: &str) -> bool {
    let reason = reason.to_ascii_lowercase();
    reason.contains("nonexistent")
        || reason.contains("doesn't exist")
        || reason.contains("does not exist")
        || reason.contains("no such")
        || reason.contains("not found")
        || reason.contains("unknown mailbox")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_servers_words_are_kept() {
        assert_eq!(
            information(r#"code: None, info: Some("[NONEXISTENT] Mailbox doesn't exist: Nope")"#)
                .as_deref(),
            Some("[NONEXISTENT] Mailbox doesn't exist: Nope")
        );
        assert_eq!(
            information(r#"code: None, info: Some("say \"hi\"")"#).as_deref(),
            Some(r#"say "hi""#)
        );
        assert_eq!(information("something else"), None);
        assert!(says_missing("[NONEXISTENT] Mailbox doesn't exist: Nope"));
        assert!(!says_missing("[ALREADYEXISTS] Mailbox already exists"));
    }

    #[test]
    fn uid_sets_are_expanded() {
        assert_eq!(
            uids(&[UidSetMember::Uid(3), UidSetMember::UidRange(5..=7)]),
            [3, 5, 6, 7]
        );
    }

    #[test]
    fn folder_names_are_quoted() {
        assert_eq!(quote(r#"a "b" \c"#), r#""a \"b\" \\c""#);
    }
}
