//! A client for one account: the PHP package's `Client`.

use std::collections::BTreeMap;
use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::{Arc, Weak};

use serde::Serialize;

use crate::config::{AccountConfig, Options, Security};
use crate::connection::{Conn, Listed, Pool};
use crate::error::Error;
use crate::events::{self, FolderDeleted, FolderNew};
use crate::fake::FakeServer;
use crate::folder::{Folder, FolderStatus};
use crate::manager::{Imap, ImapInner};
use crate::utf7;

/// The usage and limit of one quota root, from `GETQUOTAROOT`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Quota {
    /// The quota root's name.
    pub root: String,
    /// What it limits.
    pub resources: Vec<QuotaResource>,
}

/// One limited resource of a [`Quota`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct QuotaResource {
    /// `STORAGE`, in units of 1024 bytes, `MESSAGE`, or another the server names.
    pub name: String,
    /// How much is used.
    pub usage: u64,
    /// How much may be used.
    pub limit: u64,
}

/// A client for one account: its folders, and through them its messages.
///
/// Get the configured ones with [`laravel_imap_client::account`](crate::account()) and
/// [`client`](crate::client()), or make one from values at runtime with
/// [`Client::make`]. It is cheap to clone, and clones share their connections.
///
/// It connects when it is first used, and keeps up to `IMAP_MAX_CONNECTIONS` connections
/// open, so that concurrent requests don't wait for each other.
#[derive(Clone)]
pub struct Client(Arc<ClientInner>);

struct ClientInner {
    name: Arc<str>,
    config: AccountConfig,
    options: Options,
    security: Security,
    pool: Arc<Pool>,
    imap: Weak<ImapInner>,
}

impl fmt::Debug for Client {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Client")
            .field("account", &self.0.name)
            .field("config", &self.0.config)
            .finish_non_exhaustive()
    }
}

impl Client {
    pub(crate) fn new(
        name: &str,
        config: AccountConfig,
        options: Options,
        security: Security,
        imap: Weak<ImapInner>,
    ) -> Self {
        let name: Arc<str> = Arc::from(name);
        let pool = Pool::new(Arc::clone(&name), config.clone());
        Self(Arc::new(ClientInner {
            name,
            config,
            options,
            security,
            pool,
            imap,
        }))
    }

    /// A client for an account given at runtime, such as a user's own mailbox: the PHP
    /// package's `Client::make`. It takes the options of the application, and talks to the
    /// fake when the application's tests use one.
    ///
    /// ```no_run
    /// use laravel_imap_client::{AccountConfig, Client};
    ///
    /// # async fn example() -> Result<(), laravel_imap_client::Error> {
    /// let client = Client::make(AccountConfig::new("imap.example.com", "jane@example.com", "secret"));
    /// let inbox = client.folder("INBOX").await?;
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn make(config: AccountConfig) -> Self {
        let name = if config.username.is_empty() {
            config.host.clone()
        } else {
            config.username.clone()
        };
        match Imap::current() {
            Some(imap) => {
                let (options, security) = (
                    imap.config().options.clone(),
                    imap.config().security.clone(),
                );
                Self::new(&name, config, options, security, imap.downgrade())
            }
            None => Self::new(
                &name,
                config,
                Options::default(),
                Security::default(),
                Weak::new(),
            ),
        }
    }

    /// The account's name, as configured: `default`, `support`. A client made at runtime is
    /// named after its username.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// How the account connects.
    #[must_use]
    pub fn config(&self) -> &AccountConfig {
        &self.0.config
    }

    pub(crate) fn options(&self) -> &Options {
        &self.0.options
    }

    pub(crate) fn security(&self) -> &Security {
        &self.0.security
    }

    fn fake(&self) -> Option<Arc<FakeServer>> {
        self.0.imap.upgrade().and_then(|imap| Imap(imap).fake())
    }

    /// A session for one operation.
    pub(crate) async fn conn(&self) -> Result<Conn, Error> {
        if let Some(fake) = self.fake() {
            return Ok(Conn::Fake(
                fake.session(Arc::clone(&self.0.name), &self.0.config.username)?,
            ));
        }
        Ok(Conn::Real(self.0.pool.checkout().await?))
    }

    /// A session of its own, such as for `IDLE`.
    pub(crate) async fn dedicated(&self) -> Result<Conn, Error> {
        if let Some(fake) = self.fake() {
            return Ok(Conn::Fake(
                fake.session(Arc::clone(&self.0.name), &self.0.config.username)?,
            ));
        }
        Ok(Conn::Real(self.0.pool.dedicated().await?))
    }

    /// Connect and sign in now, instead of on first use, to find out whether the account
    /// works.
    ///
    /// # Errors
    ///
    /// Fails when the server can't be reached or refuses the credentials.
    pub async fn connect(&self) -> Result<(), Error> {
        let mut conn = self.conn().await?;
        conn.noop().await
    }

    /// Sign out of the open connections. The next operation connects again.
    ///
    /// # Errors
    ///
    /// Never fails; it returns a `Result` as the PHP package's `disconnect` may.
    pub async fn disconnect(&self) -> Result<(), Error> {
        self.0.pool.close().await;
        Ok(())
    }

    /// Sign out, then connect and sign in again.
    ///
    /// # Errors
    ///
    /// Fails as [`connect`](Self::connect) does.
    pub async fn reconnect(&self) -> Result<(), Error> {
        self.disconnect().await?;
        self.connect().await
    }

    /// Whether a connection is open. With the fake, always.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.fake().is_some() || self.0.pool.is_connected()
    }

    /// What the server can do, such as `IDLE`, `MOVE` or `UIDPLUS`, in upper case.
    ///
    /// # Errors
    ///
    /// Fails when the server can't be reached.
    pub async fn capabilities(&self) -> Result<Vec<String>, Error> {
        self.conn().await?.capabilities().await
    }

    /// The account's folders. Await it for the top-level folders with their subfolders, or
    /// call [`flat`](PendingFolders::flat), [`under`](PendingFolders::under) or
    /// [`with_status`](PendingFolders::with_status) first: the PHP package's `getFolders`.
    ///
    /// ```no_run
    /// # async fn example(client: laravel_imap_client::Client) -> Result<(), laravel_imap_client::Error> {
    /// let tree = client.folders().await?;
    /// let every_folder = client.folders().flat().await?;
    /// let with_counts = client.folders().with_status().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn folders(&self) -> PendingFolders {
        PendingFolders {
            client: self.clone(),
            hierarchical: true,
            parent: None,
            with_status: false,
            soft_fail: false,
        }
    }

    /// The folder with this path, else the first folder with this name: `INBOX`,
    /// `INBOX/Archive`, `Entwürfe`. Names are given in UTF-8.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::FolderNotFound`](crate::Error::FolderNotFound) when there's none.
    pub async fn folder(&self, name: &str) -> Result<Folder, Error> {
        match self.folder_by_path(name).await {
            Err(Error::FolderNotFound { .. }) => self.folder_by_name(name).await,
            found => found,
        }
    }

    /// The folder with this path, in UTF-8: `INBOX/Entwürfe`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::FolderNotFound`](crate::Error::FolderNotFound) when there's none.
    pub async fn folder_by_path(&self, path: &str) -> Result<Folder, Error> {
        let encoded = utf7::encode(path);
        let mut conn = self.conn().await?;
        // A path with wildcards in it can only be found among all of them.
        let pattern = if encoded.contains(['*', '%']) {
            "*".to_owned()
        } else {
            encoded.clone()
        };
        let listed = conn.list("", &pattern).await?;
        listed
            .into_iter()
            .find(|folder| {
                folder.path == encoded
                    || folder.path.eq_ignore_ascii_case("INBOX")
                        && encoded.eq_ignore_ascii_case("INBOX")
            })
            .map(|listed| Folder::new(self.clone(), listed))
            .ok_or_else(|| self.not_found(path))
    }

    /// The first folder with this name, at any level: `Archive` finds `INBOX/Archive`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::FolderNotFound`](crate::Error::FolderNotFound) when there's none.
    pub async fn folder_by_name(&self, name: &str) -> Result<Folder, Error> {
        self.folders()
            .flat()
            .await?
            .into_iter()
            .find(|folder| folder.name() == name || folder.full_name() == name)
            .ok_or_else(|| self.not_found(name))
    }

    fn not_found(&self, folder: &str) -> Error {
        Error::FolderNotFound {
            account: self.name().to_owned(),
            folder: folder.to_owned(),
        }
    }

    /// Create a folder, and its parents if the server needs them, and return it. Dispatches
    /// [`FolderNew`](crate::events::FolderNew).
    ///
    /// # Errors
    ///
    /// Fails when the server refuses, such as when it exists.
    pub async fn create_folder(&self, path: &str) -> Result<Folder, Error> {
        let mut conn = self.conn().await?;
        conn.create(&utf7::encode(path)).await?;
        drop(conn);

        let folder = self.folder_by_path(path).await?;
        events::dispatch(|| FolderNew {
            folder: folder.clone(),
        })
        .await;
        Ok(folder)
    }

    /// Delete the folder with this path. Dispatches
    /// [`FolderDeleted`](crate::events::FolderDeleted).
    ///
    /// # Errors
    ///
    /// Fails when there's no such folder, or the server refuses.
    pub async fn delete_folder(&self, path: &str) -> Result<(), Error> {
        let folder = self.folder_by_path(path).await?;
        let mut conn = self.conn().await?;
        conn.delete(folder.path()).await?;
        drop(conn);

        events::dispatch(|| FolderDeleted { folder }).await;
        Ok(())
    }

    /// Open a folder read-only and return what the server says about it: the PHP package's
    /// `checkFolder`.
    ///
    /// # Errors
    ///
    /// Fails when there's no such folder.
    pub async fn examine(&self, path: &str) -> Result<FolderStatus, Error> {
        self.conn().await?.examine(&utf7::encode(path)).await
    }

    /// Tell the server who is asking, and return who the server says it is (RFC 2971): the
    /// PHP package's `Id`.
    ///
    /// ```no_run
    /// # async fn example(client: laravel_imap_client::Client) -> Result<(), laravel_imap_client::Error> {
    /// let server = client.id([("name", "my-app"), ("version", "1.0")]).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails with [`Error::NotSupported`](crate::Error::NotSupported) when the server lacks `ID`.
    pub async fn id<'a>(
        &self,
        fields: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<BTreeMap<String, String>, Error> {
        let fields: Vec<(String, String)> = fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        self.conn().await?.id(&fields).await
    }

    /// The quotas that apply to a folder, such as `INBOX`: the PHP package's `getQuotaRoot`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::NotSupported`](crate::Error::NotSupported) when the server lacks
    /// `QUOTA`.
    pub async fn quota_root(&self, folder: &str) -> Result<Vec<Quota>, Error> {
        self.conn().await?.quota_root(&utf7::encode(folder)).await
    }
}

/// A listing of folders: choose its shape, then await it.
#[must_use = "nothing is listed until the folders are awaited"]
pub struct PendingFolders {
    client: Client,
    hierarchical: bool,
    parent: Option<String>,
    with_status: bool,
    soft_fail: bool,
}

impl fmt::Debug for PendingFolders {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingFolders")
            .field("account", &self.client.name())
            .field("hierarchical", &self.hierarchical)
            .field("parent", &self.parent)
            .field("with_status", &self.with_status)
            .field("soft_fail", &self.soft_fail)
            .finish()
    }
}

impl PendingFolders {
    /// Every folder at every level in one list, instead of a tree.
    pub fn flat(mut self) -> Self {
        self.hierarchical = false;
        self
    }

    /// Only the folders under this one, by its path in UTF-8.
    pub fn under(mut self, parent: &str) -> Self {
        self.parent = Some(parent.to_owned());
        self
    }

    /// Load each folder's message counts with `STATUS`, for
    /// [`Folder::loaded_status`](crate::Folder::loaded_status): the PHP package's
    /// `getFoldersWithStatus`.
    pub fn with_status(mut self) -> Self {
        self.with_status = true;
        self
    }

    /// Return no folders instead of failing when the server lists none.
    pub fn soft_fail(mut self) -> Self {
        self.soft_fail = true;
        self
    }

    async fn run(self) -> Result<Vec<Folder>, Error> {
        let client = self.client;
        let mut conn = client.conn().await?;
        let (reference, pattern) = match &self.parent {
            Some(parent) => {
                // The parent's delimiter, from listing it.
                let encoded = utf7::encode(parent);
                let delimiter = conn
                    .list("", &encoded)
                    .await?
                    .into_iter()
                    .next()
                    .and_then(|listed| listed.delimiter)
                    .ok_or_else(|| client.not_found(parent))?;
                (String::new(), format!("{encoded}{delimiter}*"))
            }
            None => (String::new(), "*".to_owned()),
        };
        let listed: Vec<Listed> = conn.list(&reference, &pattern).await?;
        if listed.is_empty() && !self.soft_fail {
            return Err(Error::Server {
                account: client.name().to_owned(),
                command: "LIST".to_owned(),
                reason: "the server listed no folders".to_owned(),
            });
        }

        let mut folders: Vec<Folder> = listed
            .into_iter()
            .map(|listed| Folder::new(client.clone(), listed))
            .collect();
        if self.with_status {
            for folder in &mut folders {
                if folder.no_select() {
                    continue;
                }
                let status = conn.status(folder.path()).await?;
                folder.set_status(status);
            }
        }
        drop(conn);

        if !self.hierarchical {
            return Ok(folders);
        }
        Ok(tree(folders))
    }
}

/// Nest folders under their parents. Folders whose parent isn't listed stay at the top.
fn tree(folders: Vec<Folder>) -> Vec<Folder> {
    let paths: Vec<String> = folders
        .iter()
        .map(|folder| folder.path().to_owned())
        .collect();
    let parent_of = |folder: &Folder| -> Option<String> {
        let delimiter = folder.delimiter();
        let (parent, _) = folder.path().rsplit_once(delimiter)?;
        paths
            .iter()
            .any(|path| path == parent)
            .then(|| parent.to_owned())
    };

    let mut children: BTreeMap<String, Vec<Folder>> = BTreeMap::new();
    let mut roots = Vec::new();
    for folder in folders {
        match parent_of(&folder) {
            Some(parent) => children.entry(parent).or_default().push(folder),
            None => roots.push(folder),
        }
    }

    fn attach(folder: &mut Folder, children: &mut BTreeMap<String, Vec<Folder>>) {
        if let Some(mut own) = children.remove(folder.path()) {
            for child in &mut own {
                attach(child, children);
            }
            folder.set_children(own);
        }
    }
    for root in &mut roots {
        attach(root, &mut children);
    }
    roots
}

impl IntoFuture for PendingFolders {
    type Output = Result<Vec<Folder>, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}
