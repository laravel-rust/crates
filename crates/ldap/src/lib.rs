#![doc = include_str!("../README.md")]

pub mod active_directory;
mod auth;
mod command;
mod config;
mod connection;
mod dn;
mod entry;
mod error;
mod fake;
mod filter;
mod membership;
mod model;
pub mod openldap;
mod provider;
mod query;
mod testing;

pub use auth::{LdapAuthenticatable, LdapUsers, PendingAttempt, attempt, import, validate};
pub use config::{AuthConfig, ConnectionConfig, LdapConfig};
pub use connection::{Connection, Ldap};
pub use dn::escape_dn;
pub use entry::{Binary, Entry, IntoValues};
pub use error::Error;
pub use filter::{Attr, Filter, all, any, attr, escape};
pub use model::Model;
pub use provider::LdapServiceProvider;
pub use query::{PendingPage, Query, query};
pub use testing::{DirectoryFake, FakeConnection, fake};

/// The connection with this name.
///
/// ```no_run
/// # async fn example() -> Result<(), laravel_ldap::Error> {
/// let archive = laravel_ldap::connection("archive")?;
/// let people = archive.query().within("ou=People,{base}").get().await?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Fails with [`Error::UnknownConnection`] when there is none, and with
/// [`Error::NotRegistered`] when [`LdapServiceProvider`] isn't registered.
pub fn connection(name: &str) -> Result<Connection, Error> {
    connection::resolve(Some(name))
}

/// The default connection: `LDAP_CONNECTION`.
///
/// # Errors
///
/// Fails as [`connection`](crate::connection()) does.
pub fn default_connection() -> Result<Connection, Error> {
    connection::resolve(None)
}

/// The connection an entry belongs to, when it sends passwords over TLS.
pub(crate) fn secure_connection(entry: &Entry) -> Result<Connection, Error> {
    let connection = entry.connection()?;
    if connection.config().is_secure() || connection.fake().is_some() {
        Ok(connection)
    } else {
        Err(Error::Invalid(format!(
            "Passwords are only sent over TLS, and the LDAP connection `{}` doesn't use it. Set `LDAP_STARTTLS=true` or `LDAP_TLS=true`.",
            connection.name()
        )))
    }
}

#[doc(hidden)]
pub mod __private {
    pub use serde;
}
