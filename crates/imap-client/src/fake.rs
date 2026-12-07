//! A mail server kept in memory, which the fake swaps in for every account.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use laravel::time::Timestamp;
use mail_parser::{HeaderForm, MessageParser};
use tokio::sync::watch;

use crate::client::{Quota, QuotaResource};
use crate::connection::{Content, Fetched, Idled, Ids, Items, Listed, Store, imap_flag};
use crate::error::Error;
use crate::folder::FolderStatus;
use crate::search::{self, Criterion};

/// The hierarchy delimiter of the fake server.
pub(crate) const DELIMITER: &str = "/";

/// A server kept in memory: users, their folders, and the messages in them.
pub(crate) struct FakeServer {
    state: Mutex<State>,
    changes: watch::Sender<u64>,
    /// How many sessions of each user wait in `IDLE`.
    idling: Mutex<BTreeMap<String, usize>>,
}

#[derive(Default)]
struct State {
    users: BTreeMap<String, User>,
    next_validity: u32,
}

struct User {
    folders: BTreeMap<String, Folder>,
    subscribed: BTreeSet<String>,
    refused: Option<String>,
}

struct Folder {
    uid_validity: u32,
    uid_next: u32,
    messages: Vec<Stored>,
}

/// A message as the fake server keeps it.
#[derive(Debug, Clone)]
pub(crate) struct Stored {
    pub(crate) uid: u32,
    /// As IMAP writes them: `\Seen`, `$Forwarded`.
    pub(crate) flags: BTreeSet<String>,
    pub(crate) internal_date: Timestamp,
    pub(crate) raw: Arc<Vec<u8>>,
    recent: bool,
}

impl FakeServer {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                users: BTreeMap::new(),
                next_validity: 1,
            }),
            changes: watch::Sender::new(0),
            idling: Mutex::new(BTreeMap::new()),
        })
    }

    /// How many sessions of the user wait in `IDLE`.
    pub(crate) fn idling(&self, username: &str) -> usize {
        self.idling
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(username)
            .copied()
            .unwrap_or_default()
    }

    fn set_idling(&self, username: &str, change: isize) {
        let mut idling = self.idling.lock().unwrap_or_else(PoisonError::into_inner);
        let count = idling.entry(username.to_owned()).or_default();
        *count = count.saturating_add_signed(change);
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn changed(&self) {
        self.changes.send_modify(|version| *version += 1);
    }

    /// A session for the user, as if they had signed in.
    pub(crate) fn session(
        self: &Arc<Self>,
        account: Arc<str>,
        username: &str,
    ) -> Result<FakeSession, Error> {
        let mut state = self.state();
        let user = state.user(username);
        if let Some(reason) = &user.refused {
            return Err(Error::AuthFailed {
                account: account.to_string(),
                username: username.to_owned(),
                reason: reason.clone(),
            });
        }
        Ok(FakeSession {
            server: Arc::clone(self),
            account,
            user: username.to_owned(),
            selected: None,
            read_only: false,
            recent: BTreeSet::new(),
            seen_uid_next: 0,
        })
    }

    /// Refuse the user's sign-ins with this reason, or let them in again with `None`.
    pub(crate) fn refuse(&self, username: &str, reason: Option<String>) {
        self.state().user(username).refused = reason;
    }

    pub(crate) fn create_folder(&self, username: &str, path: &str) {
        let mut state = self.state();
        state.create(username, path);
    }

    /// Add a message to a folder, which is created when missing.
    pub(crate) fn deliver(
        &self,
        username: &str,
        path: &str,
        raw: Vec<u8>,
        flags: &[String],
        date: Option<Timestamp>,
    ) -> u32 {
        let uid = {
            let mut state = self.state();
            state.create(username, path);
            let folder = state
                .user(username)
                .folders
                .get_mut(path)
                .expect("the folder was just created");
            folder.add(raw, flags, date)
        };
        self.changed();
        uid
    }

    pub(crate) fn folders(&self, username: &str) -> Vec<String> {
        self.state()
            .user(username)
            .folders
            .keys()
            .cloned()
            .collect()
    }

    pub(crate) fn subscribed(&self, username: &str) -> Vec<String> {
        self.state()
            .user(username)
            .subscribed
            .iter()
            .cloned()
            .collect()
    }

    /// The messages of a folder, in order, or `None` when there's no such folder.
    pub(crate) fn messages(&self, username: &str, path: &str) -> Option<Vec<Stored>> {
        self.state()
            .user(username)
            .folders
            .get(path)
            .map(|folder| folder.messages.clone())
    }
}

impl State {
    fn user(&mut self, username: &str) -> &mut User {
        let next_validity = &mut self.next_validity;
        self.users.entry(username.to_owned()).or_insert_with(|| {
            let mut folders = BTreeMap::new();
            folders.insert("INBOX".to_owned(), Folder::new(next(next_validity)));
            User {
                folders,
                subscribed: BTreeSet::new(),
                refused: None,
            }
        })
    }

    /// Create a folder and its parents, unless they exist. Whether the folder was new.
    fn create(&mut self, username: &str, path: &str) -> bool {
        let mut created = false;
        let mut prefix = String::new();
        for (index, part) in path.split(DELIMITER).enumerate() {
            if index > 0 {
                prefix.push_str(DELIMITER);
            }
            prefix.push_str(part);
            let validity = self.next_validity;
            let user = self.user(username);
            if !user.folders.contains_key(&prefix) {
                user.folders.insert(prefix.clone(), Folder::new(validity));
                self.next_validity += 1;
                created = prefix == path;
            }
        }
        created
    }
}

/// The time, by the application's clock when there is an application.
fn now() -> Timestamp {
    if laravel::context::Context::current().is_some() {
        laravel::now().timestamp()
    } else {
        Timestamp::now()
    }
}

fn next(counter: &mut u32) -> u32 {
    let value = *counter;
    *counter += 1;
    value
}

impl Folder {
    fn new(uid_validity: u32) -> Self {
        Self {
            uid_validity,
            uid_next: 1,
            messages: Vec::new(),
        }
    }

    fn add(&mut self, raw: Vec<u8>, flags: &[String], date: Option<Timestamp>) -> u32 {
        let uid = self.uid_next;
        self.uid_next += 1;
        self.messages.push(Stored {
            uid,
            flags: flags
                .iter()
                .map(|flag| imap_flag(flag))
                .filter(|flag| flag != "\\Recent")
                .collect(),
            internal_date: date.unwrap_or_else(now),
            raw: Arc::new(raw),
            recent: true,
        });
        uid
    }

    fn status(&self) -> FolderStatus {
        FolderStatus {
            messages: u32::try_from(self.messages.len()).unwrap_or(u32::MAX),
            recent: count(self.messages.iter().filter(|message| message.recent)),
            unseen: Some(count(
                self.messages
                    .iter()
                    .filter(|message| !message.flags.contains("\\Seen")),
            )),
            uid_next: Some(self.uid_next),
            uid_validity: Some(self.uid_validity),
            flags: ["\\Answered", "\\Flagged", "\\Deleted", "\\Seen", "\\Draft"]
                .map(str::to_owned)
                .to_vec(),
            permanent_flags: [
                "\\Answered",
                "\\Flagged",
                "\\Deleted",
                "\\Seen",
                "\\Draft",
                "\\*",
            ]
            .map(str::to_owned)
            .to_vec(),
        }
    }
}

fn count<T>(items: impl Iterator<Item = T>) -> u32 {
    u32::try_from(items.count()).unwrap_or(u32::MAX)
}

/// A signed-in session with the fake server.
pub(crate) struct FakeSession {
    server: Arc<FakeServer>,
    account: Arc<str>,
    user: String,
    selected: Option<String>,
    read_only: bool,
    /// The UIDs that were recent when this session selected the folder: as on a server, the
    /// session that opens a folder first sees them as recent, and no other.
    recent: BTreeSet<u32>,
    /// The folder's next UID when the session last looked, to tell it about new messages as a
    /// server does when `IDLE` starts.
    seen_uid_next: u32,
}

impl FakeSession {
    fn missing(&self, path: &str) -> Error {
        Error::FolderNotFound {
            account: self.account.to_string(),
            folder: crate::utf7::decode(path),
        }
    }

    fn refused(&self, command: &str, reason: &str) -> Error {
        Error::Server {
            account: self.account.to_string(),
            command: command.to_owned(),
            reason: reason.to_owned(),
        }
    }

    /// Run `f` on the selected folder.
    fn with_selected<T>(
        &self,
        command: &str,
        f: impl FnOnce(&mut Folder) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let Some(path) = self.selected.clone() else {
            return Err(self.refused(command, "No mailbox selected."));
        };
        let mut state = self.server.state();
        let folder = state
            .user(&self.user)
            .folders
            .get_mut(&path)
            .ok_or_else(|| self.missing(&path))?;
        f(folder)
    }

    pub(crate) fn capabilities(&self) -> Vec<String> {
        [
            "IMAP4REV1",
            "IDLE",
            "MOVE",
            "UIDPLUS",
            "LITERAL+",
            "ID",
            "QUOTA",
            "NAMESPACE",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    pub(crate) fn list(&self, reference: &str, pattern: &str) -> Result<Vec<Listed>, Error> {
        let pattern = format!("{reference}{pattern}");
        let mut state = self.server.state();
        let user = state.user(&self.user);
        let paths: Vec<String> = user.folders.keys().cloned().collect();
        Ok(paths
            .iter()
            .filter(|path| wildcard(&pattern, path))
            .map(|path| {
                let children = paths
                    .iter()
                    .any(|other| other.starts_with(&format!("{path}{DELIMITER}")));
                Listed {
                    path: path.clone(),
                    delimiter: Some(DELIMITER.to_owned()),
                    attributes: vec![if children {
                        "\\HasChildren".to_owned()
                    } else {
                        "\\HasNoChildren".to_owned()
                    }],
                }
            })
            .collect())
    }

    pub(crate) fn open(&mut self, path: &str) -> Result<(), Error> {
        if self.selected.as_deref() == Some(path) && !self.read_only {
            return Ok(());
        }
        self.select(path, false).map(|_| ())
    }

    pub(crate) fn select(&mut self, path: &str, read_only: bool) -> Result<FolderStatus, Error> {
        self.selected = None;
        let status = {
            let mut state = self.server.state();
            let folder = state
                .user(&self.user)
                .folders
                .get_mut(path)
                .ok_or_else(|| self.missing(path))?;
            let status = folder.status();
            self.seen_uid_next = folder.uid_next;
            self.recent = folder
                .messages
                .iter()
                .filter(|message| message.recent)
                .map(|message| message.uid)
                .collect();
            if !read_only {
                for message in &mut folder.messages {
                    message.recent = false;
                }
            }
            status
        };
        self.selected = Some(path.to_owned());
        self.read_only = read_only;
        Ok(status)
    }

    pub(crate) fn status(&self, path: &str) -> Result<FolderStatus, Error> {
        let mut state = self.server.state();
        let folder = state
            .user(&self.user)
            .folders
            .get(path)
            .ok_or_else(|| self.missing(path))?;
        let mut status = folder.status();
        status.flags.clear();
        status.permanent_flags.clear();
        Ok(status)
    }

    pub(crate) fn create(&self, path: &str) -> Result<(), Error> {
        let created = self.server.state().create(&self.user, path);
        if created {
            Ok(())
        } else {
            Err(self.refused("CREATE", "[ALREADYEXISTS] Mailbox already exists"))
        }
    }

    pub(crate) fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        let mut state = self.server.state();
        let user = state.user(&self.user);
        if !user.folders.contains_key(from) {
            return Err(self.missing(from));
        }
        if user.folders.contains_key(to) {
            return Err(self.refused("RENAME", "[ALREADYEXISTS] Target mailbox already exists"));
        }
        if from == "INBOX" {
            // RFC 3501: renaming INBOX moves its messages, and leaves it empty.
            let inbox = user.folders.get_mut("INBOX").expect("checked above");
            let messages = std::mem::take(&mut inbox.messages);
            let validity = inbox.uid_validity + 1000;
            let mut folder = Folder::new(validity);
            folder.uid_next = inbox.uid_next;
            folder.messages = messages;
            user.folders.insert(to.to_owned(), folder);
            return Ok(());
        }
        let prefix = format!("{from}{DELIMITER}");
        let moving: Vec<String> = user
            .folders
            .keys()
            .filter(|path| *path == from || path.starts_with(&prefix))
            .cloned()
            .collect();
        for path in moving {
            let folder = user.folders.remove(&path).expect("listed above");
            let renamed = format!("{to}{}", &path[from.len()..]);
            user.folders.insert(renamed, folder);
        }
        if self.selected.as_deref() == Some(from) {
            self.selected = None;
        }
        Ok(())
    }

    pub(crate) fn delete(&mut self, path: &str) -> Result<(), Error> {
        if path.eq_ignore_ascii_case("INBOX") {
            return Err(self.refused("DELETE", "INBOX can't be deleted."));
        }
        let removed = self.server.state().user(&self.user).folders.remove(path);
        if removed.is_none() {
            return Err(self.missing(path));
        }
        if self.selected.as_deref() == Some(path) {
            self.selected = None;
        }
        self.server.changed();
        Ok(())
    }

    pub(crate) fn subscribe(&self, path: &str, subscribe: bool) -> Result<(), Error> {
        let mut state = self.server.state();
        let user = state.user(&self.user);
        if !user.folders.contains_key(path) {
            return Err(self.missing(path));
        }
        if subscribe {
            user.subscribed.insert(path.to_owned());
        } else {
            user.subscribed.remove(path);
        }
        Ok(())
    }

    pub(crate) fn search(&self, criteria: &[Criterion], uid: bool) -> Result<Vec<u32>, Error> {
        let recent = self.recent.clone();
        self.with_selected(if uid { "UID SEARCH" } else { "SEARCH" }, |folder| {
            let highest = folder.messages.last().map_or(0, |message| message.uid);
            let mut found = Vec::new();
            for (index, message) in folder.messages.iter().enumerate() {
                let msgn = u32::try_from(index + 1).unwrap_or(u32::MAX);
                let candidate = Candidate::new(
                    message,
                    highest,
                    message.recent || recent.contains(&message.uid),
                );
                if candidate.all(criteria)? {
                    found.push(if uid { message.uid } else { msgn });
                }
            }
            Ok(found)
        })
    }

    pub(crate) fn fetch(&self, ids: Ids<'_>, items: Items) -> Result<Vec<Fetched>, Error> {
        let mark = items.content == Content::Full && items.mark_as_read && !self.read_only;
        let fetched = self.with_selected("FETCH", |folder| {
            let mut fetched = Vec::new();
            for (index, message) in folder.messages.iter_mut().enumerate() {
                let msgn = u32::try_from(index + 1).unwrap_or(u32::MAX);
                let id = if ids.uid { message.uid } else { msgn };
                if !ids.numbers.contains(&id) {
                    continue;
                }
                if mark {
                    message.flags.insert("\\Seen".to_owned());
                }
                let raw = match items.content {
                    Content::Nothing => None,
                    Content::Header => Some(header_of(&message.raw).to_vec()),
                    Content::Full => Some(message.raw.as_ref().clone()),
                };
                let mut flags: Vec<String> = message.flags.iter().cloned().collect();
                if message.recent || self.recent.contains(&message.uid) {
                    flags.push("\\Recent".to_owned());
                }
                fetched.push(Fetched {
                    uid: message.uid,
                    msgn,
                    flags: items.flags.then_some(flags),
                    size: Some(u32::try_from(message.raw.len()).unwrap_or(u32::MAX)),
                    internal_date: Some(message.internal_date),
                    raw,
                });
            }
            Ok(fetched)
        })?;
        Ok(fetched)
    }

    pub(crate) fn store(&self, ids: Ids<'_>, store: Store, flags: &[String]) -> Result<(), Error> {
        if self.read_only {
            return Err(self.refused("STORE", "Mailbox is read-only."));
        }
        let flags: Vec<String> = flags.iter().map(|flag| imap_flag(flag)).collect();
        self.with_selected("STORE", |folder| {
            for (index, message) in folder.messages.iter_mut().enumerate() {
                let msgn = u32::try_from(index + 1).unwrap_or(u32::MAX);
                let id = if ids.uid { message.uid } else { msgn };
                if !ids.numbers.contains(&id) {
                    continue;
                }
                for flag in &flags {
                    match store {
                        Store::Add => {
                            message.flags.insert(flag.clone());
                        }
                        Store::Remove => {
                            message.flags.remove(flag);
                        }
                    }
                }
            }
            Ok(())
        })
    }

    pub(crate) fn copy(
        &self,
        ids: Ids<'_>,
        destination: &str,
        remove: bool,
    ) -> Result<BTreeMap<u32, u32>, Error> {
        let Some(source) = self.selected.clone() else {
            return Err(self.refused("COPY", "No mailbox selected."));
        };
        let mut state = self.server.state();
        let user = state.user(&self.user);
        if !user.folders.contains_key(destination) {
            return Err(self.missing(destination));
        }
        let source_folder = user
            .folders
            .get_mut(&source)
            .ok_or_else(|| self.missing(&source))?;
        let mut picked = Vec::new();
        let mut index = 0;
        let mut msgn = 0;
        while index < source_folder.messages.len() {
            msgn += 1;
            let message = &source_folder.messages[index];
            let id = if ids.uid { message.uid } else { msgn };
            if ids.numbers.contains(&id) {
                if remove {
                    picked.push(source_folder.messages.remove(index));
                    continue;
                }
                picked.push(message.clone());
            }
            index += 1;
        }
        let target = user.folders.get_mut(destination).expect("checked above");
        let mut copied = BTreeMap::new();
        for message in picked {
            let uid = target.uid_next;
            target.uid_next += 1;
            copied.insert(message.uid, uid);
            target.messages.push(Stored {
                uid,
                recent: true,
                ..message
            });
        }
        drop(state);
        self.server.changed();
        Ok(copied)
    }

    pub(crate) fn expunge(&self) -> Result<(), Error> {
        if self.read_only {
            return Err(self.refused("EXPUNGE", "Mailbox is read-only."));
        }
        self.with_selected("EXPUNGE", |folder| {
            folder
                .messages
                .retain(|message| !message.flags.contains("\\Deleted"));
            Ok(())
        })?;
        self.server.changed();
        Ok(())
    }

    pub(crate) fn append(
        &self,
        path: &str,
        flags: &[String],
        date: Option<Timestamp>,
        message: &[u8],
    ) -> Result<Option<u32>, Error> {
        let uid = {
            let mut state = self.server.state();
            let folder = state
                .user(&self.user)
                .folders
                .get_mut(path)
                .ok_or_else(|| self.refused("APPEND", "[TRYCREATE] Mailbox doesn't exist"))?;
            folder.add(message.to_vec(), flags, date)
        };
        self.server.changed();
        Ok(Some(uid))
    }

    pub(crate) fn noop(&self) -> Result<(), Error> {
        Ok(())
    }

    pub(crate) fn id(&self) -> BTreeMap<String, String> {
        BTreeMap::from([("name".to_owned(), "laravel-imap-client fake".to_owned())])
    }

    pub(crate) fn quota_root(&self, path: &str) -> Result<Vec<Quota>, Error> {
        let mut state = self.server.state();
        let user = state.user(&self.user);
        if !user.folders.contains_key(path) {
            return Err(self.missing(path));
        }
        let bytes: usize = user
            .folders
            .values()
            .flat_map(|folder| &folder.messages)
            .map(|message| message.raw.len())
            .sum();
        let messages = user
            .folders
            .values()
            .map(|folder| folder.messages.len())
            .sum::<usize>();
        Ok(vec![Quota {
            root: "User quota".to_owned(),
            resources: vec![
                QuotaResource {
                    name: "STORAGE".to_owned(),
                    usage: (bytes as u64).div_ceil(1024),
                    limit: 0,
                },
                QuotaResource {
                    name: "MESSAGE".to_owned(),
                    usage: messages as u64,
                    limit: 0,
                },
            ],
        }])
    }

    /// Whether the selected folder got messages since the session last looked.
    pub(crate) fn take_exists(&mut self) -> bool {
        let Some(path) = self.selected.clone() else {
            return false;
        };
        let Ok(status) = self.status(&path) else {
            return false;
        };
        let uid_next = status.uid_next.unwrap_or_default();
        let new = uid_next != self.seen_uid_next;
        self.seen_uid_next = uid_next;
        new
    }

    pub(crate) async fn idle(
        &mut self,
        timeout: Duration,
        stop: &mut (impl Future<Output = ()> + Unpin + Send),
    ) -> Result<Idled, Error> {
        let path = self
            .selected
            .clone()
            .ok_or_else(|| self.refused("IDLE", "No mailbox selected."))?;
        let mut changes = self.server.changes.subscribe();
        changes.mark_unchanged();
        // As a server does when IDLE starts, tell about what arrived meanwhile.
        if self.take_exists() {
            return Ok(Idled::Exists(self.status(&path)?.messages));
        }

        let _idling = Idling::new(&self.server, &self.user);
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let changed = tokio::select! {
                changed = tokio::time::timeout_at(deadline, changes.changed()) => changed.is_ok(),
                () = &mut *stop => return Ok(Idled::Stopped),
            };
            if !changed {
                return Ok(Idled::Timeout);
            }
            // A change elsewhere, such as in another folder, isn't news here.
            if self.take_exists() {
                return Ok(Idled::Exists(self.status(&path)?.messages));
            }
        }
    }
}

/// Counts a session as waiting in `IDLE` while it lives.
struct Idling {
    server: Arc<FakeServer>,
    user: String,
}

impl Idling {
    fn new(server: &Arc<FakeServer>, user: &str) -> Self {
        server.set_idling(user, 1);
        Self {
            server: Arc::clone(server),
            user: user.to_owned(),
        }
    }
}

impl Drop for Idling {
    fn drop(&mut self) {
        self.server.set_idling(&self.user, -1);
    }
}

/// The header of a raw message, with the blank line that ends it.
pub(crate) fn header_of(raw: &[u8]) -> &[u8] {
    if let Some(end) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
        return &raw[..end + 4];
    }
    if let Some(end) = raw.windows(2).position(|window| window == b"\n\n") {
        return &raw[..end + 2];
    }
    raw
}

/// Whether a folder path matches a `LIST` pattern: `*` matches anything, `%` anything but the
/// delimiter.
fn wildcard(pattern: &str, path: &str) -> bool {
    fn matches(pattern: &[char], path: &[char]) -> bool {
        match pattern.split_first() {
            None => path.is_empty(),
            Some(('*', rest)) => (0..=path.len()).any(|skip| matches(rest, &path[skip..])),
            Some(('%', rest)) => (0..=path.len())
                .take_while(|skip| *skip == 0 || path[skip - 1].to_string() != DELIMITER)
                .any(|skip| matches(rest, &path[skip..])),
            Some((character, rest)) => path
                .split_first()
                .is_some_and(|(first, path)| first == character && matches(rest, path)),
        }
    }
    let pattern: Vec<char> = pattern.chars().collect();
    let path: Vec<char> = path.chars().collect();
    matches(&pattern, &path)
}

/// A stored message being searched.
struct Candidate<'a> {
    message: &'a Stored,
    highest: u32,
    recent: bool,
    parsed: Option<mail_parser::Message<'a>>,
}

impl<'a> Candidate<'a> {
    fn new(message: &'a Stored, highest: u32, recent: bool) -> Self {
        Self {
            message,
            highest,
            recent,
            parsed: MessageParser::new().parse(message.raw.as_slice()),
        }
    }

    fn all(&self, criteria: &[Criterion]) -> Result<bool, Error> {
        for criterion in criteria {
            if !self.one(criterion)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn flag(&self, flag: &str) -> bool {
        self.message
            .flags
            .iter()
            .any(|known| known.eq_ignore_ascii_case(flag))
    }

    /// The decoded text of every header field with this name.
    fn header(&self, name: &str) -> Vec<String> {
        let Some(parsed) = &self.parsed else {
            return Vec::new();
        };
        parsed
            .headers()
            .into_iter()
            .filter(|header| header.raw_name().eq_ignore_ascii_case(name))
            .map(|header| {
                HeaderForm::Text
                    .parse(header.raw_value())
                    .value()
                    .as_text()
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect()
    }

    fn body(&self) -> String {
        let Some(parsed) = &self.parsed else {
            return String::from_utf8_lossy(&self.message.raw).into_owned();
        };
        let mut body: Vec<String> = parsed.text_bodies().map(|text| text.into_owned()).collect();
        body.extend(parsed.html_bodies().map(|html| html.into_owned()));
        body.join("\n")
    }

    fn contains(&self, haystacks: &[String], needle: &str) -> bool {
        let needle = needle.to_lowercase();
        haystacks
            .iter()
            .any(|haystack| haystack.to_lowercase().contains(&needle))
    }

    fn one(&self, criterion: &Criterion) -> Result<bool, Error> {
        let date = self
            .message
            .internal_date
            .to_zoned_datetime(laravel::time::tz::TimeZone::UTC)
            .date();
        Ok(match criterion {
            Criterion::All => true,
            Criterion::Answered => self.flag("\\Answered"),
            Criterion::Deleted => self.flag("\\Deleted"),
            Criterion::Draft => self.flag("\\Draft"),
            Criterion::Flagged => self.flag("\\Flagged"),
            Criterion::New => self.recent && !self.flag("\\Seen"),
            Criterion::Old => !self.recent,
            Criterion::Recent => self.recent,
            Criterion::Seen => self.flag("\\Seen"),
            Criterion::Unanswered => !self.flag("\\Answered"),
            Criterion::Undeleted => !self.flag("\\Deleted"),
            Criterion::Undraft => !self.flag("\\Draft"),
            Criterion::Unflagged => !self.flag("\\Flagged"),
            Criterion::Unseen => !self.flag("\\Seen"),
            Criterion::Bcc(value) => self.contains(&self.header("Bcc"), value),
            Criterion::Cc(value) => self.contains(&self.header("Cc"), value),
            Criterion::From(value) => self.contains(&self.header("From"), value),
            Criterion::To(value) => self.contains(&self.header("To"), value),
            Criterion::Subject(value) => self.contains(&self.header("Subject"), value),
            Criterion::Body(value) => self.contains(&[self.body()], value),
            Criterion::Text(value) => {
                let headers = String::from_utf8_lossy(header_of(&self.message.raw)).into_owned();
                let mut texts = vec![headers, self.body()];
                if let Some(parsed) = &self.parsed {
                    texts.extend(parsed.subject().map(str::to_owned));
                }
                self.contains(&texts, value)
            }
            Criterion::Keyword(flag) => self.flag(flag),
            Criterion::Unkeyword(flag) => !self.flag(flag),
            Criterion::Before(day) => date < *day,
            Criterion::On(day) => date == *day,
            Criterion::Since(day) => date >= *day,
            Criterion::Larger(size) => self.message.raw.len() > *size as usize,
            Criterion::Smaller(size) => self.message.raw.len() < *size as usize,
            Criterion::Uid(set) => search::in_set(set, self.message.uid, self.highest),
            Criterion::Header(name, value) => {
                let values = self.header(name);
                if value.is_empty() {
                    !values.is_empty()
                } else {
                    self.contains(&values, value)
                }
            }
            Criterion::Not(criteria) => !self.all(criteria)?,
            Criterion::Or(left, right) => self.all(left)? || self.all(right)?,
            Criterion::Group(criteria) => self.all(criteria)?,
            Criterion::Raw(raw) => {
                let criteria = search::parse(raw)?;
                self.all(&criteria)?
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_patterns_match_as_imap_says() {
        assert!(wildcard("*", "INBOX/Archive/2026"));
        assert!(wildcard("%", "INBOX"));
        assert!(!wildcard("%", "INBOX/Archive"));
        assert!(wildcard("INBOX/%", "INBOX/Archive"));
        assert!(!wildcard("INBOX/%", "INBOX/Archive/2026"));
        assert!(wildcard("INBOX/*", "INBOX/Archive/2026"));
        assert!(!wildcard("INBOX/*", "INBOX"));
    }

    #[test]
    fn the_header_ends_at_the_blank_line() {
        assert_eq!(header_of(b"Subject: a\r\n\r\nbody"), b"Subject: a\r\n\r\n");
        assert_eq!(header_of(b"Subject: a\n\nbody"), b"Subject: a\n\n");
    }
}
