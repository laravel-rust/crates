//! Sessions with a server, real or fake, and what they exchange.

pub(crate) mod pool;
pub(crate) mod session;
pub(crate) mod stream;

use std::collections::BTreeMap;
use std::time::Duration;

use laravel::time::Timestamp;

use crate::client::Quota;
use crate::error::Error;
use crate::fake::FakeSession;
use crate::folder::FolderStatus;
use crate::search::Criterion;

pub(crate) use self::pool::{Pool, PooledSession};

/// A folder as `LIST` names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    /// The path, in modified UTF-7.
    pub(crate) path: String,
    pub(crate) delimiter: Option<String>,
    /// Such as `\HasChildren` or `\Sent`.
    pub(crate) attributes: Vec<String>,
}

/// How much of each message to fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Content {
    /// Neither header nor body.
    Nothing,
    /// The header.
    Header,
    /// The whole message.
    Full,
}

/// What to fetch of each message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Items {
    pub(crate) content: Content,
    /// Fetch the body so that the server marks the message as read.
    pub(crate) mark_as_read: bool,
    pub(crate) flags: bool,
}

/// One message as the server sent it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Fetched {
    pub(crate) uid: u32,
    pub(crate) msgn: u32,
    pub(crate) flags: Option<Vec<String>>,
    pub(crate) size: Option<u32>,
    pub(crate) internal_date: Option<Timestamp>,
    /// The header, or the whole message, as asked.
    pub(crate) raw: Option<Vec<u8>>,
}

/// Messages named by UID or by sequence number.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ids<'a> {
    pub(crate) numbers: &'a [u32],
    pub(crate) uid: bool,
}

/// Whether flags are added or removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Store {
    Add,
    Remove,
}

/// What `IDLE` saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Idled {
    /// The folder holds this many messages now.
    Exists(u32),
    /// Nothing happened before the timeout.
    Timeout,
    /// The stop future completed.
    Stopped,
}

/// A session, checked out for one operation.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Conn {
    Real(PooledSession),
    Fake(FakeSession),
}

impl Conn {
    pub(crate) async fn capabilities(&mut self) -> Result<Vec<String>, Error> {
        match self {
            Self::Real(session) => Ok(session.capabilities().to_vec()),
            Self::Fake(session) => Ok(session.capabilities()),
        }
    }

    pub(crate) async fn list(
        &mut self,
        reference: &str,
        pattern: &str,
    ) -> Result<Vec<Listed>, Error> {
        match self {
            Self::Real(session) => session.list(reference, pattern).await,
            Self::Fake(session) => session.list(reference, pattern),
        }
    }

    /// Select a folder unless it is selected already.
    pub(crate) async fn open(&mut self, path: &str) -> Result<(), Error> {
        match self {
            Self::Real(session) => session.open(path).await,
            Self::Fake(session) => session.open(path),
        }
    }

    pub(crate) async fn select(&mut self, path: &str) -> Result<FolderStatus, Error> {
        match self {
            Self::Real(session) => session.select(path).await,
            Self::Fake(session) => session.select(path, false),
        }
    }

    pub(crate) async fn examine(&mut self, path: &str) -> Result<FolderStatus, Error> {
        match self {
            Self::Real(session) => session.examine(path).await,
            Self::Fake(session) => session.select(path, true),
        }
    }

    pub(crate) async fn status(&mut self, path: &str) -> Result<FolderStatus, Error> {
        match self {
            Self::Real(session) => session.status(path).await,
            Self::Fake(session) => session.status(path),
        }
    }

    pub(crate) async fn create(&mut self, path: &str) -> Result<(), Error> {
        match self {
            Self::Real(session) => session.create(path).await,
            Self::Fake(session) => session.create(path),
        }
    }

    pub(crate) async fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        match self {
            Self::Real(session) => session.rename(from, to).await,
            Self::Fake(session) => session.rename(from, to),
        }
    }

    pub(crate) async fn delete(&mut self, path: &str) -> Result<(), Error> {
        match self {
            Self::Real(session) => session.delete(path).await,
            Self::Fake(session) => session.delete(path),
        }
    }

    pub(crate) async fn subscribe(&mut self, path: &str, subscribe: bool) -> Result<(), Error> {
        match self {
            Self::Real(session) => session.subscribe(path, subscribe).await,
            Self::Fake(session) => session.subscribe(path, subscribe),
        }
    }

    /// Search the selected folder. The numbers come back in ascending order.
    pub(crate) async fn search(
        &mut self,
        criteria: &[Criterion],
        uid: bool,
    ) -> Result<Vec<u32>, Error> {
        let mut numbers = match self {
            Self::Real(session) => session.search(criteria, uid).await?,
            Self::Fake(session) => session.search(criteria, uid)?,
        };
        numbers.sort_unstable();
        numbers.dedup();
        Ok(numbers)
    }

    /// Fetch messages of the selected folder, in no particular order.
    pub(crate) async fn fetch(
        &mut self,
        ids: Ids<'_>,
        items: Items,
    ) -> Result<Vec<Fetched>, Error> {
        if ids.numbers.is_empty() {
            return Ok(Vec::new());
        }
        match self {
            Self::Real(session) => session.fetch(ids, items).await,
            Self::Fake(session) => session.fetch(ids, items),
        }
    }

    pub(crate) async fn store(
        &mut self,
        ids: Ids<'_>,
        store: Store,
        flags: &[String],
    ) -> Result<(), Error> {
        if ids.numbers.is_empty() || flags.is_empty() {
            return Ok(());
        }
        match self {
            Self::Real(session) => session.store(ids, store, flags).await,
            Self::Fake(session) => session.store(ids, store, flags),
        }
    }

    /// Copy messages of the selected folder, returning the UIDs they got in `destination`, by
    /// their UID in the selected folder, when the server says.
    pub(crate) async fn copy(
        &mut self,
        ids: Ids<'_>,
        destination: &str,
    ) -> Result<BTreeMap<u32, u32>, Error> {
        match self {
            Self::Real(session) => session.copy(ids, destination).await,
            Self::Fake(session) => session.copy(ids, destination, false),
        }
    }

    /// Move messages of the selected folder, as [`copy`](Self::copy) does.
    pub(crate) async fn r#move(
        &mut self,
        ids: Ids<'_>,
        destination: &str,
    ) -> Result<BTreeMap<u32, u32>, Error> {
        match self {
            Self::Real(session) => session.r#move(ids, destination).await,
            Self::Fake(session) => session.copy(ids, destination, true),
        }
    }

    pub(crate) async fn expunge(&mut self) -> Result<(), Error> {
        match self {
            Self::Real(session) => session.expunge().await,
            Self::Fake(session) => session.expunge(),
        }
    }

    /// Add a message to a folder, returning its UID when the server says.
    pub(crate) async fn append(
        &mut self,
        path: &str,
        flags: &[String],
        date: Option<Timestamp>,
        message: &[u8],
    ) -> Result<Option<u32>, Error> {
        match self {
            Self::Real(session) => session.append(path, flags, date, message).await,
            Self::Fake(session) => session.append(path, flags, date, message),
        }
    }

    pub(crate) async fn noop(&mut self) -> Result<(), Error> {
        match self {
            Self::Real(session) => session.noop().await,
            Self::Fake(session) => session.noop(),
        }
    }

    pub(crate) async fn id(
        &mut self,
        fields: &[(String, String)],
    ) -> Result<BTreeMap<String, String>, Error> {
        match self {
            Self::Real(session) => session.id(fields).await,
            Self::Fake(session) => Ok(session.id()),
        }
    }

    pub(crate) async fn quota_root(&mut self, path: &str) -> Result<Vec<Quota>, Error> {
        match self {
            Self::Real(session) => session.quota_root(path).await,
            Self::Fake(session) => session.quota_root(path),
        }
    }

    /// Wait in `IDLE` on the selected folder for a change, the timeout, or `stop`.
    pub(crate) async fn idle(
        &mut self,
        timeout: Duration,
        stop: &mut (impl Future<Output = ()> + Unpin + Send),
    ) -> Result<Idled, Error> {
        match self {
            Self::Real(session) => session.idle(timeout, stop).await,
            Self::Fake(session) => session.idle(timeout, stop).await,
        }
    }

    /// Whether the selected folder got messages that were announced during earlier commands,
    /// which `IDLE` won't announce again.
    pub(crate) fn take_exists(&mut self) -> bool {
        match self {
            Self::Real(session) => session.take_exists(),
            Self::Fake(session) => session.take_exists(),
        }
    }

    pub(crate) async fn logout(self) {
        if let Self::Real(session) = self {
            session.logout().await;
        }
    }
}

/// System flags as IMAP writes them, with a backslash; keywords as they are.
pub(crate) fn imap_flag(flag: &str) -> String {
    let name = flag.trim().trim_start_matches('\\');
    match name.to_ascii_lowercase().as_str() {
        "seen" => "\\Seen".to_owned(),
        "answered" => "\\Answered".to_owned(),
        "flagged" => "\\Flagged".to_owned(),
        "deleted" => "\\Deleted".to_owned(),
        "draft" => "\\Draft".to_owned(),
        "recent" => "\\Recent".to_owned(),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_flags_get_their_backslash_and_keywords_dont() {
        assert_eq!(imap_flag("Seen"), "\\Seen");
        assert_eq!(imap_flag("\\flagged"), "\\Flagged");
        assert_eq!(imap_flag("$Forwarded"), "$Forwarded");
        assert_eq!(imap_flag(" Important "), "Important");
    }
}
