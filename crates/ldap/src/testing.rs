//! A directory kept in memory, for your application's tests.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

use crate::connection::{Connection, Ldap};
use crate::dn;
use crate::entry::Entry;
use crate::fake::FakeDirectory;

/// Swap every LDAP connection of the application for a directory kept in memory, until the
/// returned [`DirectoryFake`] is dropped.
///
/// Queries, models, writes and sign-ins all work against it, and it answers as a server does:
/// a DN that is taken, a parent that doesn't exist or a wrong password are refused. Each
/// connection starts with an empty directory under its base DN, which exists without being
/// added.
///
/// # Panics
///
/// Panics when the application hasn't registered
/// [`LdapServiceProvider`](crate::LdapServiceProvider).
pub fn fake() -> DirectoryFake {
    let ldap = Ldap::current().expect(
        "`laravel_ldap::fake()` needs `LdapServiceProvider` in the application's `with_providers`",
    );
    let default = ldap.config().default.clone();

    let mut directories = BTreeMap::new();
    let mut connections = Vec::new();
    for connection in ldap.connections() {
        let directory = Arc::new(FakeDirectory::new(connection.base_dn()));
        connection.set_fake(Some(Arc::clone(&directory)));
        directories.insert(
            connection.name().to_owned(),
            FakeConnection {
                name: connection.name().to_owned(),
                directory,
            },
        );
        connections.push(connection);
    }

    DirectoryFake {
        connections,
        directories,
        default,
    }
}

/// The fake directories of an application's connections. Made by [`fake`].
///
/// It dereferences to the default connection's [`FakeConnection`], and
/// [`connection`](Self::connection) gives the others. Dropping it puts the real connections
/// back.
#[must_use = "the fake stops as soon as it is dropped"]
pub struct DirectoryFake {
    connections: Vec<Connection>,
    directories: BTreeMap<String, FakeConnection>,
    default: String,
}

impl fmt::Debug for DirectoryFake {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DirectoryFake")
            .field("connections", &self.directories.keys().collect::<Vec<_>>())
            .field("default", &self.default)
            .finish()
    }
}

impl DirectoryFake {
    /// The fake directory of the connection with this name.
    ///
    /// # Panics
    ///
    /// Panics when the application has no connection with this name.
    #[must_use]
    #[track_caller]
    pub fn connection(&self, name: &str) -> &FakeConnection {
        self.directories
            .get(name)
            .unwrap_or_else(|| panic!("the application has no LDAP connection named `{name}`"))
    }
}

impl Deref for DirectoryFake {
    type Target = FakeConnection;

    fn deref(&self) -> &FakeConnection {
        self.connection(&self.default)
    }
}

impl Drop for DirectoryFake {
    fn drop(&mut self) {
        for connection in &self.connections {
            connection.set_fake(None);
        }
    }
}

/// The fake directory of one connection.
#[derive(Clone)]
pub struct FakeConnection {
    name: String,
    directory: Arc<FakeDirectory>,
}

impl fmt::Debug for FakeConnection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FakeConnection")
            .field("name", &self.name)
            .field("base_dn", &self.directory.base_dn())
            .finish()
    }
}

impl FakeConnection {
    fn resolve(&self, dn: &str) -> String {
        dn::with_base(dn, self.directory.base_dn())
    }

    /// Let this DN bind with any password, as the PHP package's `actingAs` does. `{base}`
    /// stands for the base DN.
    pub fn acting_as(&self, dn: &str) -> &Self {
        self.directory.act_as(&self.resolve(dn));
        self
    }

    /// Refuse every bind of this DN, with Active Directory's *invalid credentials* and this
    /// diagnostic message, such as
    /// `80090308: LdapErr: DSID-0C09044E, comment: AcceptSecurityContext error, data 532, v4563`
    /// for an expired password.
    pub fn refuse_bind(&self, dn: &str, diagnostic: &str) -> &Self {
        self.directory.fail_bind(&self.resolve(dn), 49, diagnostic);
        self
    }

    /// The entry with this DN, with its operational attributes, if it is in the directory.
    #[must_use]
    pub fn entry(&self, dn: &str) -> Option<Entry> {
        self.directory
            .entry(&self.resolve(dn))
            .map(|entry| Entry::existing(entry.dn, entry.attributes, Some(self.name.clone())))
    }

    /// Every entry in the directory.
    #[must_use]
    pub fn entries(&self) -> Vec<Entry> {
        self.directory
            .entries()
            .into_iter()
            .map(|entry| Entry::existing(entry.dn, entry.attributes, Some(self.name.clone())))
            .collect()
    }

    /// The DNs users bound as, in order, with whether the directory accepted the password.
    #[must_use]
    pub fn binds(&self) -> Vec<(String, bool)> {
        self.directory.binds()
    }

    /// Assert that an entry with this DN is in the directory.
    ///
    /// # Panics
    ///
    /// Panics when it isn't.
    #[track_caller]
    pub fn assert_exists(&self, dn: &str) -> &Self {
        let dn = self.resolve(dn);
        assert!(
            self.directory.entry(&dn).is_some(),
            "expected `{dn}` in the fake directory, which holds {:?}",
            self.directory
                .entries()
                .iter()
                .map(|entry| entry.dn.as_str())
                .collect::<Vec<_>>()
        );
        self
    }

    /// Assert that no entry with this DN is in the directory.
    ///
    /// # Panics
    ///
    /// Panics when one is.
    #[track_caller]
    pub fn assert_missing(&self, dn: &str) -> &Self {
        let dn = self.resolve(dn);
        assert!(
            self.directory.entry(&dn).is_none(),
            "expected no `{dn}` in the fake directory"
        );
        self
    }

    /// Assert that a user bound as this DN, and the directory accepted their password.
    ///
    /// # Panics
    ///
    /// Panics when no such bind happened.
    #[track_caller]
    pub fn assert_bound(&self, dn: &str) -> &Self {
        let dn = self.resolve(dn);
        let binds = self.binds();
        assert!(
            binds
                .iter()
                .any(|(bound, accepted)| *accepted && dn::same(bound, &dn)),
            "expected a successful bind as `{dn}`, but the binds were {binds:?}"
        );
        self
    }

    /// Assert that no user bound as this DN successfully.
    ///
    /// # Panics
    ///
    /// Panics when one did.
    #[track_caller]
    pub fn assert_not_bound(&self, dn: &str) -> &Self {
        let dn = self.resolve(dn);
        let binds = self.binds();
        assert!(
            !binds
                .iter()
                .any(|(bound, accepted)| *accepted && dn::same(bound, &dn)),
            "expected no successful bind as `{dn}`, but the binds were {binds:?}"
        );
        self
    }
}
