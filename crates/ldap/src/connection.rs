//! Connections to directories, and the operations sent over them.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, Weak};
use std::time::{Duration, Instant};

use laravel::context::Context;
use ldap3::asn1::{StructureTag, parse_tag};
use ldap3::controls::{PagedResults, RawControl};
use ldap3::exop::PasswordModify;
use ldap3::{LdapConnAsync, LdapConnSettings, LdapError, Mod, ResultEntry, SearchOptions};
use rustls::ClientConfig;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};

use crate::config::{ConnectionConfig, LdapConfig};
use crate::entry::Entry;
use crate::error::{Error, describe};
use crate::fake::FakeDirectory;
use crate::query::Query;

/// The OID of the Simple Paged Results control (RFC 2696).
const PAGED_RESULTS: &str = "1.2.840.113556.1.4.319";

/// A change to one attribute, for a modify operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Modification {
    /// Add these values.
    Add(String, Vec<Vec<u8>>),
    /// Remove these values, or the whole attribute when there are none.
    Delete(String, Vec<Vec<u8>>),
    /// Replace the values with these, or remove the attribute when there are none.
    Replace(String, Vec<Vec<u8>>),
}

/// How deep a search looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchScope {
    /// Only the base entry.
    Base,
    /// The entries right below the base.
    OneLevel,
    /// The base and everything below it.
    Subtree,
}

/// One search request, or one page of it.
#[derive(Debug, Clone)]
pub(crate) struct Search<'a> {
    pub(crate) base: &'a str,
    pub(crate) scope: SearchScope,
    pub(crate) filter: &'a str,
    pub(crate) attributes: &'a [String],
    pub(crate) size_limit: Option<usize>,
    pub(crate) page_size: Option<u32>,
    pub(crate) cookie: Vec<u8>,
}

/// One page of results.
#[derive(Debug, Default)]
pub(crate) struct Page {
    pub(crate) entries: Vec<RawEntry>,
    /// Where the next page starts, or `None` after the last one.
    pub(crate) cookie: Option<Vec<u8>>,
}

/// An entry as the directory sent it.
#[derive(Debug, Clone)]
pub(crate) struct RawEntry {
    pub(crate) dn: String,
    pub(crate) attributes: Vec<(String, Vec<Vec<u8>>)>,
}

/// Why a bind was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BindFailure {
    pub(crate) code: u32,
    pub(crate) message: String,
}

/// The application of the code that runs outside any application's context, such as on a
/// thread you started yourself: the one registered last.
static LATEST: RwLock<Weak<LdapInner>> = RwLock::new(Weak::new());

/// Where an application keeps its connections, so that code anywhere in it finds them.
#[derive(Debug, Default)]
pub(crate) struct Handle(OnceLock<Ldap>);

impl Handle {
    pub(crate) fn set(&self, ldap: Ldap) {
        let _ = self.0.set(ldap);
    }
}

/// The application's LDAP connections, by name.
///
/// [`LdapServiceProvider`](crate::LdapServiceProvider) makes it from the configuration and
/// binds it in the container, so a handler can take `Inject<Ldap>`. The functions of this
/// crate, such as [`connection`](crate::connection()), find it for you.
#[derive(Clone)]
pub struct Ldap(Arc<LdapInner>);

struct LdapInner {
    config: LdapConfig,
    connections: BTreeMap<String, Connection>,
}

impl fmt::Debug for Ldap {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Ldap")
            .field("default", &self.0.config.default)
            .field(
                "connections",
                &self.0.connections.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl Ldap {
    /// The connections a configuration describes. Nothing is opened until it is used.
    #[must_use]
    pub fn new(config: LdapConfig) -> Self {
        let connections = config
            .connections
            .iter()
            .map(|(name, connection)| {
                (
                    name.clone(),
                    Connection::new(name.clone(), connection.clone(), config.logging),
                )
            })
            .collect();

        Self(Arc::new(LdapInner {
            config,
            connections,
        }))
    }

    /// Remember these connections for code that runs outside any application.
    pub(crate) fn remember(&self) {
        *LATEST.write().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(&self.0);
    }

    /// The connections of the application this code runs in.
    ///
    /// Outside any application, such as on a thread you started yourself, they are those of
    /// the application that was made last.
    #[must_use]
    pub fn current() -> Option<Self> {
        if Context::current().is_some() {
            return laravel::config()
                .get::<Handle>()
                .and_then(|handle| handle.0.get().cloned());
        }

        LATEST
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .upgrade()
            .map(Self)
    }

    /// The configuration the connections were made from.
    #[must_use]
    pub fn config(&self) -> &LdapConfig {
        &self.0.config
    }

    /// The connection with this name.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::UnknownConnection`] when there is none.
    pub fn connection(&self, name: &str) -> Result<Connection, Error> {
        self.0
            .connections
            .get(name)
            .cloned()
            .ok_or_else(|| Error::UnknownConnection(name.to_owned()))
    }

    /// The default connection: `LDAP_CONNECTION`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::UnknownConnection`] when `LDAP_CONNECTION` names no connection.
    pub fn default_connection(&self) -> Result<Connection, Error> {
        self.connection(&self.0.config.default)
    }

    /// Every connection, in the order of their names.
    #[must_use]
    pub fn connections(&self) -> Vec<Connection> {
        self.0.connections.values().cloned().collect()
    }
}

/// The connection with this name in the current application, or its default connection.
pub(crate) fn resolve(name: Option<&str>) -> Result<Connection, Error> {
    let ldap = Ldap::current().ok_or(Error::NotRegistered)?;

    match name {
        Some(name) => ldap.connection(name),
        None => ldap.default_connection(),
    }
}

/// A connection to one directory.
///
/// It connects and binds as the configured account when it is first used, and keeps that
/// connection for every operation that follows, reconnecting when it was lost. Signing a user
/// in binds on a connection of its own, so the shared one never changes who it is bound as.
#[derive(Clone)]
pub struct Connection(Arc<ConnectionInner>);

struct ConnectionInner {
    name: String,
    config: ConnectionConfig,
    logging: bool,
    bound: tokio::sync::Mutex<Option<ldap3::Ldap>>,
    tls: OnceLock<Result<Arc<ClientConfig>, String>>,
    fake: Mutex<Option<Arc<FakeDirectory>>>,
}

impl fmt::Debug for Connection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Connection")
            .field("name", &self.0.name)
            .field("config", &self.0.config)
            .finish_non_exhaustive()
    }
}

/// What carries out an operation: a real server, or a fake directory in tests.
enum Backend {
    Server(ldap3::Ldap),
    Fake(Arc<FakeDirectory>),
}

impl Connection {
    fn new(name: String, config: ConnectionConfig, logging: bool) -> Self {
        Self(Arc::new(ConnectionInner {
            name,
            config,
            logging,
            bound: tokio::sync::Mutex::new(None),
            tls: OnceLock::new(),
            fake: Mutex::new(None),
        }))
    }

    /// The connection's name, such as `default`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// How the connection reaches its directory.
    #[must_use]
    pub fn config(&self) -> &ConnectionConfig {
        &self.0.config
    }

    /// Where searches start, and what `{base}` stands for.
    #[must_use]
    pub fn base_dn(&self) -> &str {
        &self.0.config.base_dn
    }

    /// A query for entries in this connection's directory.
    pub fn query(&self) -> Query {
        Query::on_connection(self.clone())
    }

    pub(crate) fn fake(&self) -> Option<Arc<FakeDirectory>> {
        self.0
            .fake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn set_fake(&self, fake: Option<Arc<FakeDirectory>>) {
        *self.0.fake.lock().unwrap_or_else(PoisonError::into_inner) = fake;
    }

    fn log(&self, record: impl FnOnce()) {
        if self.0.logging {
            record();
        }
    }

    /// Connect and bind as the configured account now, instead of at the first operation.
    ///
    /// # Errors
    ///
    /// Fails when no host can be reached, or the configured account can't bind.
    pub async fn connect(&self) -> Result<(), Error> {
        self.backend().await.map(|_| ())
    }

    /// Close the shared connection. The next operation opens a new one.
    pub async fn disconnect(&self) {
        let ldap = self.0.bound.lock().await.take();
        if let Some(mut ldap) = ldap {
            let _ = ldap.unbind().await;
        }
    }

    /// Whether the shared connection is open.
    pub async fn is_connected(&self) -> bool {
        if self.fake().is_some() {
            return true;
        }
        self.0
            .bound
            .lock()
            .await
            .as_mut()
            .is_some_and(|ldap| !ldap.is_closed())
    }

    /// Whether this user DN and password are accepted by the directory. The bind happens on a
    /// connection of its own, which is closed right after.
    ///
    /// An empty DN or password is never sent: many servers accept a DN without a password as
    /// an anonymous bind, which would let anyone in.
    ///
    /// ```no_run
    /// # async fn example() -> Result<(), laravel_ldap::Error> {
    /// let connection = laravel_ldap::connection("default")?;
    ///
    /// if connection.attempt("uid=jdoe,ou=People,dc=example,dc=com", "secret").await? {
    ///     // The password is right.
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the directory can't be reached, or answers with an error other than
    /// *invalid credentials*.
    pub async fn attempt(&self, dn: &str, password: &str) -> Result<bool, Error> {
        Ok(self.bind_as(dn, password).await?.is_ok())
    }

    /// Bind as a user on a separate connection, and say whether the directory accepted it.
    pub(crate) async fn bind_as(
        &self,
        dn: &str,
        password: &str,
    ) -> Result<Result<(), BindFailure>, Error> {
        if dn.trim().is_empty() || password.is_empty() {
            return Ok(Err(BindFailure {
                code: 49,
                message: "the DN or the password is empty".to_owned(),
            }));
        }

        if let Some(fake) = self.fake() {
            return Ok(fake.bind(dn, password));
        }

        let started = Instant::now();
        let (mut ldap, host) = self.open().await?;
        let result = self
            .run(
                "bind",
                dn,
                ldap.with_timeout(self.timeout()).simple_bind(dn, password),
            )
            .await;
        let _ = ldap.unbind().await;

        match result {
            Ok(result) if result.rc == 0 => {
                self.log(|| {
                    tracing::info!(
                        connection = self.name(),
                        host,
                        tls = self.tls_mode(),
                        username = dn,
                        duration_ms = elapsed_ms(started),
                        "LDAP user bound"
                    );
                });
                Ok(Ok(()))
            }
            Ok(result) => {
                self.log(|| {
                    tracing::info!(
                        connection = self.name(),
                        host,
                        username = dn,
                        code = result.rc,
                        diagnostic = result.text.trim_end_matches('\0'),
                        "LDAP user bind failed"
                    );
                });
                match result.rc {
                    // Invalid credentials, and inappropriate authentication for a DN the
                    // server won't let bind with a password.
                    49 | 48 => Ok(Err(BindFailure {
                        code: result.rc,
                        message: result.text.trim_end_matches('\0').to_owned(),
                    })),
                    code => Err(Error::operation("bind as", dn, code, &result.text)),
                }
            }
            Err(error) => Err(error),
        }
    }

    /// The root DSE: what the server says about itself, such as its naming contexts and the
    /// controls and extensions it supports.
    ///
    /// # Errors
    ///
    /// Fails when the directory can't be reached or refuses the read.
    pub async fn root_dse(&self) -> Result<Entry, Error> {
        let attributes = ["*".to_owned(), "+".to_owned()];
        let page = self
            .search(&Search {
                base: "",
                scope: SearchScope::Base,
                filter: "(objectClass=*)",
                attributes: &attributes,
                size_limit: None,
                page_size: None,
                cookie: Vec::new(),
            })
            .await?;

        page.entries
            .into_iter()
            .next()
            .map(|entry| Entry::existing(entry.dn, entry.attributes, Some(self.name().to_owned())))
            .ok_or_else(|| Error::NotFound("the root DSE".to_owned()))
    }

    fn timeout(&self) -> Duration {
        self.0.config.timeout
    }

    /// How the connection is encrypted, for the log.
    fn tls_mode(&self) -> &'static str {
        match (self.0.config.use_tls, self.0.config.use_starttls) {
            (true, _) => "ldaps",
            (false, true) => "starttls",
            (false, false) => "none",
        }
    }

    /// The fake directory, or the shared connection, opened and bound when needed.
    async fn backend(&self) -> Result<Backend, Error> {
        if let Some(fake) = self.fake() {
            return Ok(Backend::Fake(fake));
        }

        let mut bound = self.0.bound.lock().await;
        if let Some(ldap) = bound.as_mut()
            && !ldap.is_closed()
        {
            return Ok(Backend::Server(ldap.clone()));
        }

        let (mut ldap, host) = self.open().await?;
        self.bind_configured(&mut ldap, &host).await?;
        *bound = Some(ldap.clone());

        Ok(Backend::Server(ldap))
    }

    /// Forget the shared connection after it was lost.
    async fn forget(&self) {
        self.0.bound.lock().await.take();
    }

    /// Open a connection to the first host that answers, without binding.
    async fn open(&self) -> Result<(ldap3::Ldap, String), Error> {
        let config = &self.0.config;
        let mut reason = String::from("no host is configured");

        for host in &config.hosts {
            let url = config.url(host);
            let started = Instant::now();
            match self.open_url(&url).await {
                Ok(ldap) => {
                    self.log(|| {
                        tracing::debug!(
                            connection = self.name(),
                            host = url,
                            duration_ms = elapsed_ms(started),
                            "LDAP connected"
                        );
                    });
                    return Ok((ldap, url));
                }
                Err(error) => {
                    self.log(|| {
                        tracing::warn!(
                            connection = self.name(),
                            host = url,
                            error,
                            "LDAP host couldn't be reached"
                        );
                    });
                    reason = if config.hosts.len() > 1 {
                        format!("{url}: {error}")
                    } else {
                        error
                    };
                }
            }
        }

        Err(Error::Unreachable {
            connection: self.name().to_owned(),
            hosts: config
                .hosts
                .iter()
                .map(|host| config.url(host))
                .collect::<Vec<_>>()
                .join(", "),
            reason,
        })
    }

    async fn open_url(&self, url: &str) -> Result<ldap3::Ldap, String> {
        let config = &self.0.config;
        let mut settings = LdapConnSettings::new()
            .set_conn_timeout(self.timeout())
            .set_starttls(config.use_starttls);
        if config.is_secure() {
            settings = settings.set_config(self.tls_config()?);
        }

        // The timeout covers the TLS handshake and StartTLS too, not only the TCP connection.
        let (connection, ldap) =
            tokio::time::timeout(self.timeout(), LdapConnAsync::with_settings(settings, url))
                .await
                .map_err(|_| format!("no answer within {}s", self.timeout().as_secs_f64()))?
                .map_err(|error| error.to_string())?;

        let name = self.name().to_owned();
        tokio::spawn(async move {
            if let Err(error) = connection.drive().await {
                tracing::debug!(connection = name, %error, "LDAP connection closed");
            }
        });

        Ok(ldap)
    }

    fn tls_config(&self) -> Result<Arc<ClientConfig>, String> {
        self.0
            .tls
            .get_or_init(|| tls_config(&self.0.config))
            .clone()
    }

    async fn bind_configured(&self, ldap: &mut ldap3::Ldap, host: &str) -> Result<(), Error> {
        let config = &self.0.config;
        let Some(username) = config.username.as_deref().filter(|name| !name.is_empty()) else {
            // No account: operations run anonymously.
            return Ok(());
        };
        let failed = |code: u32, message: String| Error::BindFailed {
            connection: self.name().to_owned(),
            username: username.to_owned(),
            code,
            message,
        };
        let password = config.password.as_deref().unwrap_or_default();
        if password.is_empty() {
            return Err(failed(
                49,
                "the password is empty. Set it, or leave the username unset to bind anonymously"
                    .to_owned(),
            ));
        }

        let result = self
            .run(
                "bind",
                username,
                ldap.with_timeout(self.timeout())
                    .simple_bind(username, password),
            )
            .await?;
        if result.rc != 0 {
            self.log(|| {
                tracing::warn!(
                    connection = self.name(),
                    host,
                    username,
                    code = result.rc,
                    "LDAP bind failed"
                );
            });
            return Err(failed(result.rc, describe(result.rc, &result.text)));
        }

        self.log(|| {
            tracing::info!(
                connection = self.name(),
                host,
                tls = self.tls_mode(),
                username,
                "LDAP bound"
            );
        });
        Ok(())
    }

    /// Await an ldap3 operation, turning its failures into this crate's errors.
    async fn run<T>(
        &self,
        operation: &'static str,
        dn: &str,
        future: impl Future<Output = ldap3::result::Result<T>>,
    ) -> Result<T, Error> {
        future
            .await
            .map_err(|error| self.failure(operation, dn, error))
    }

    fn failure(&self, operation: &'static str, dn: &str, error: LdapError) -> Error {
        match error {
            LdapError::LdapResult { result } => {
                Error::operation(operation, dn, result.rc, &result.text)
            }
            LdapError::Timeout { .. } => Error::Connection {
                connection: self.name().to_owned(),
                operation,
                reason: format!("no answer within {}s", self.timeout().as_secs_f64()),
            },
            error => Error::Connection {
                connection: self.name().to_owned(),
                operation,
                reason: error.to_string(),
            },
        }
    }

    /// Run a read on the shared connection, and once more on a new connection when the shared
    /// one turns out to be lost.
    async fn read<T, F, Fut>(&self, operation: F) -> Result<T, Error>
    where
        F: Fn(Backend) -> Fut,
        Fut: Future<Output = Result<T, Error>>,
    {
        let result = operation(self.backend().await?).await;
        match result {
            Err(Error::Connection { .. }) if self.fake().is_none() => {
                self.forget().await;
                operation(self.backend().await?).await
            }
            result => result,
        }
    }

    /// Run one page of a search.
    pub(crate) async fn search(&self, search: &Search<'_>) -> Result<Page, Error> {
        let started = Instant::now();
        let page = self
            .read(|backend| async move {
                match backend {
                    Backend::Fake(fake) => fake.search(search),
                    Backend::Server(ldap) => self.search_server(ldap, search).await,
                }
            })
            .await?;

        self.log(|| {
            tracing::debug!(
                connection = self.name(),
                base = search.base,
                filter = search.filter,
                entries = page.entries.len(),
                duration_ms = elapsed_ms(started),
                "LDAP search"
            );
        });
        Ok(page)
    }

    async fn search_server(
        &self,
        mut ldap: ldap3::Ldap,
        search: &Search<'_>,
    ) -> Result<Page, Error> {
        let scope = match search.scope {
            SearchScope::Base => ldap3::Scope::Base,
            SearchScope::OneLevel => ldap3::Scope::OneLevel,
            SearchScope::Subtree => ldap3::Scope::Subtree,
        };
        let attributes: Vec<&str> = search.attributes.iter().map(String::as_str).collect();

        ldap.with_timeout(self.timeout());
        if let Some(limit) = search.size_limit {
            ldap.with_search_options(
                SearchOptions::new().sizelimit(i32::try_from(limit).unwrap_or(i32::MAX)),
            );
        }
        if let Some(size) = search.page_size {
            ldap.with_controls(RawControl::from(PagedResults {
                size: i32::try_from(size).unwrap_or(i32::MAX),
                cookie: search.cookie.clone(),
            }));
        }

        let ldap3::SearchResult(entries, result) = self
            .run(
                "search",
                search.base,
                ldap.search(search.base, scope, search.filter, attributes),
            )
            .await?;

        match result.rc {
            // A size limit the query asked for is not a failure; neither is a referral.
            0 | 10 => {}
            4 if search.size_limit.is_some() => {}
            // A base that doesn't exist has nothing below it.
            32 => return Ok(Page::default()),
            code => return Err(Error::operation("search", search.base, code, &result.text)),
        }

        let cookie = result
            .ctrls
            .iter()
            .find(|control| control.1.ctype == PAGED_RESULTS)
            .and_then(|control| control.1.val.as_deref())
            .and_then(paged_results_cookie)
            .filter(|cookie| !cookie.is_empty());

        Ok(Page {
            entries: entries.into_iter().filter_map(raw_entry).collect(),
            cookie,
        })
    }

    /// Add an entry.
    pub(crate) async fn add(
        &self,
        dn: &str,
        attributes: Vec<(String, Vec<Vec<u8>>)>,
    ) -> Result<(), Error> {
        let started = Instant::now();
        match self.backend().await? {
            Backend::Fake(fake) => fake.add(dn, attributes)?,
            Backend::Server(mut ldap) => {
                let attributes: Vec<(Vec<u8>, HashSet<Vec<u8>>)> = attributes
                    .into_iter()
                    .filter(|(_, values)| !values.is_empty())
                    .map(|(name, values)| (name.into_bytes(), values.into_iter().collect()))
                    .collect();
                let result = self
                    .run(
                        "add",
                        dn,
                        ldap.with_timeout(self.timeout()).add(dn, attributes),
                    )
                    .await?;
                check("add", dn, &result)?;
            }
        }

        self.written("add", dn, started);
        Ok(())
    }

    /// Change an entry's attributes.
    pub(crate) async fn modify(&self, dn: &str, changes: Vec<Modification>) -> Result<(), Error> {
        let started = Instant::now();
        match self.backend().await? {
            Backend::Fake(fake) => fake.modify(dn, changes)?,
            Backend::Server(mut ldap) => {
                let changes: Vec<Mod<Vec<u8>>> = changes
                    .into_iter()
                    .map(|change| match change {
                        Modification::Add(name, values) => {
                            Mod::Add(name.into_bytes(), values.into_iter().collect())
                        }
                        Modification::Delete(name, values) => {
                            Mod::Delete(name.into_bytes(), values.into_iter().collect())
                        }
                        Modification::Replace(name, values) => {
                            Mod::Replace(name.into_bytes(), values.into_iter().collect())
                        }
                    })
                    .collect();
                let result = self
                    .run(
                        "modify",
                        dn,
                        ldap.with_timeout(self.timeout()).modify(dn, changes),
                    )
                    .await?;
                check("modify", dn, &result)?;
            }
        }

        self.written("modify", dn, started);
        Ok(())
    }

    /// Delete an entry.
    pub(crate) async fn delete(&self, dn: &str) -> Result<(), Error> {
        let started = Instant::now();
        match self.backend().await? {
            Backend::Fake(fake) => fake.delete(dn)?,
            Backend::Server(mut ldap) => {
                let result = self
                    .run("delete", dn, ldap.with_timeout(self.timeout()).delete(dn))
                    .await?;
                check("delete", dn, &result)?;
            }
        }

        self.written("delete", dn, started);
        Ok(())
    }

    /// Give an entry a new RDN, a new parent, or both.
    pub(crate) async fn modify_dn(
        &self,
        dn: &str,
        rdn: &str,
        parent: Option<&str>,
    ) -> Result<(), Error> {
        let started = Instant::now();
        match self.backend().await? {
            Backend::Fake(fake) => fake.modify_dn(dn, rdn, parent)?,
            Backend::Server(mut ldap) => {
                let result = self
                    .run(
                        "rename",
                        dn,
                        ldap.with_timeout(self.timeout())
                            .modifydn(dn, rdn, true, parent),
                    )
                    .await?;
                check("rename", dn, &result)?;
            }
        }

        self.written("rename", dn, started);
        Ok(())
    }

    /// Set a user's password with the Password Modify extended operation (RFC 3062), which
    /// lets the server hash it. With the old password, the change is the user's own.
    pub(crate) async fn password_modify(
        &self,
        dn: &str,
        old: Option<&str>,
        new: &str,
    ) -> Result<(), Error> {
        let started = Instant::now();
        match self.backend().await? {
            Backend::Fake(fake) => fake.password_modify(dn, old, new)?,
            Backend::Server(mut ldap) => {
                let ldap3::result::ExopResult(_, result) = self
                    .run(
                        "change the password of",
                        dn,
                        ldap.with_timeout(self.timeout()).extended(PasswordModify {
                            user_id: Some(dn),
                            old_pass: old,
                            new_pass: Some(new),
                        }),
                    )
                    .await?;
                check("change the password of", dn, &result)?;
            }
        }

        self.written("password", dn, started);
        Ok(())
    }

    fn written(&self, operation: &'static str, dn: &str, started: Instant) {
        self.log(|| {
            tracing::debug!(
                connection = self.name(),
                operation,
                dn,
                duration_ms = elapsed_ms(started),
                "LDAP write"
            );
        });
    }
}

fn check(operation: &'static str, dn: &str, result: &ldap3::LdapResult) -> Result<(), Error> {
    if result.rc == 0 {
        Ok(())
    } else {
        Err(Error::operation(operation, dn, result.rc, &result.text))
    }
}

fn elapsed_ms(started: Instant) -> f64 {
    (started.elapsed().as_secs_f64() * 1_000_000.0).round() / 1000.0
}

/// An entry from the search result, read without the panics of `SearchEntry::construct`.
fn raw_entry(entry: ResultEntry) -> Option<RawEntry> {
    if entry.is_ref() || entry.is_intermediate() {
        return None;
    }
    let mut parts = entry.0.expect_constructed()?.into_iter();
    let dn = String::from_utf8(parts.next()?.expect_primitive()?).ok()?;

    let mut attributes = Vec::new();
    for attribute in parts.next()?.expect_constructed()? {
        let mut attribute = attribute.expect_constructed()?.into_iter();
        let name = String::from_utf8(attribute.next()?.expect_primitive()?).ok()?;
        let values = attribute
            .next()
            .and_then(StructureTag::expect_constructed)
            .unwrap_or_default()
            .into_iter()
            .filter_map(StructureTag::expect_primitive)
            .collect();
        attributes.push((name, values));
    }

    Some(RawEntry { dn, attributes })
}

/// The cookie of a paged results response control.
fn paged_results_cookie(value: &[u8]) -> Option<Vec<u8>> {
    let (_, tag) = parse_tag(value).ok()?;
    let mut parts = tag.expect_constructed()?.into_iter();
    parts.next()?;
    parts.next()?.expect_primitive()
}

/// The TLS configuration of a connection: its own certificate authorities, or the operating
/// system's, with the process's crypto provider.
fn tls_config(config: &ConnectionConfig) -> Result<Arc<ClientConfig>, String> {
    let provider = CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(ring_provider()));
    let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .map_err(|error| error.to_string())?;

    if config.tls_insecure {
        return Ok(Arc::new(
            builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
                .with_no_client_auth(),
        ));
    }

    let mut roots = rustls::RootCertStore::empty();
    match &config.ca_cert {
        Some(path) => {
            let certificates = CertificateDer::pem_file_iter(path).map_err(|error| {
                format!("the CA file {} can't be read: {error}", path.display())
            })?;
            for certificate in certificates {
                let certificate = certificate.map_err(|error| {
                    format!("the CA file {} can't be read: {error}", path.display())
                })?;
                roots.add(certificate).map_err(|error| {
                    format!(
                        "the CA file {} holds a bad certificate: {error}",
                        path.display()
                    )
                })?;
            }
            if roots.is_empty() {
                return Err(format!(
                    "the CA file {} holds no certificate",
                    path.display()
                ));
            }
        }
        None => {
            for certificate in rustls_native_certs::load_native_certs().certs {
                let _ = roots.add(certificate);
            }
        }
    }

    Ok(Arc::new(
        builder.with_root_certificates(roots).with_no_client_auth(),
    ))
}

/// The ring crypto provider, which the framework installs as the process's default too. Outside
/// an application, nothing may have installed one yet.
#[allow(deprecated)]
fn ring_provider() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Accepts whatever certificate the server presents, for `tls_insecure`. The handshake's
/// signatures are still checked.
#[derive(Debug)]
struct AnyCertificate(Arc<CryptoProvider>);

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            certificate,
            signature,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            certificate,
            signature,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_ca_file_is_reported() {
        let mut config = ConnectionConfig::new("localhost", "dc=example,dc=com");
        config.use_starttls = true;
        config.ca_cert = Some("/nonexistent/ca.pem".into());

        let error = tls_config(&config).unwrap_err();
        assert!(error.contains("/nonexistent/ca.pem"), "{error}");
    }

    #[test]
    fn the_system_authorities_or_none_are_used_by_default() {
        let mut config = ConnectionConfig::new("localhost", "dc=example,dc=com");
        config.use_tls = true;

        assert!(tls_config(&config).is_ok());

        config.tls_insecure = true;
        assert!(tls_config(&config).is_ok());
    }

    #[test]
    fn the_paged_results_cookie_is_read() {
        // SEQUENCE { INTEGER 0, OCTET STRING "abc" }
        let value = [0x30, 0x08, 0x02, 0x01, 0x00, 0x04, 0x03, b'a', b'b', b'c'];

        assert_eq!(paged_results_cookie(&value), Some(b"abc".to_vec()));
        assert_eq!(paged_results_cookie(&[0x30]), None);
    }

    #[test]
    fn an_unknown_connection_is_named() {
        let ldap = Ldap::new(LdapConfig::default());

        assert!(ldap.connection("default").is_ok());
        assert_eq!(
            ldap.connection("archive").unwrap_err(),
            Error::UnknownConnection("archive".to_owned())
        );
    }
}
