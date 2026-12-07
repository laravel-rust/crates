//! The application's accounts: the PHP package's `ClientManager`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, OnceLock, PoisonError, RwLock, Weak};

use laravel::context::Context;

use crate::client::Client;
use crate::config::{AccountConfig, ImapConfig};
use crate::error::Error;
use crate::fake::FakeServer;

/// The application of code that runs outside any application's context, such as on a thread
/// you started yourself: the one made last.
static LATEST: RwLock<Weak<ImapInner>> = RwLock::new(Weak::new());

/// Where an application keeps its accounts, so that code anywhere in it finds them.
#[derive(Debug, Default)]
pub(crate) struct Handle(OnceLock<Imap>);

impl Handle {
    pub(crate) fn set(&self, imap: Imap) {
        let _ = self.0.set(imap);
    }
}

/// The application's IMAP accounts, by name: the PHP package's `ClientManager`.
///
/// [`ImapServiceProvider`](crate::ImapServiceProvider) makes it from the configuration and
/// binds it in the container, so a handler can take `Inject<Imap>`. The functions of this
/// crate, such as [`account`](crate::account()), find it for you.
#[derive(Clone)]
pub struct Imap(pub(crate) Arc<ImapInner>);

pub(crate) struct ImapInner {
    config: ImapConfig,
    clients: BTreeMap<String, Client>,
    fake: RwLock<Option<Arc<FakeServer>>>,
}

impl fmt::Debug for Imap {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Imap")
            .field("default", &self.0.config.default)
            .field("accounts", &self.0.clients.keys().collect::<Vec<_>>())
            .field("faked", &self.fake().is_some())
            .finish()
    }
}

impl Imap {
    /// The accounts a configuration describes. Nothing connects until it is used.
    #[must_use]
    pub fn new(config: ImapConfig) -> Self {
        Self(Arc::new_cyclic(|imap: &Weak<ImapInner>| {
            let clients = config
                .accounts
                .iter()
                .map(|(name, account)| {
                    (
                        name.clone(),
                        Client::new(
                            name,
                            account.clone(),
                            config.options.clone(),
                            config.security.clone(),
                            imap.clone(),
                        ),
                    )
                })
                .collect();
            ImapInner {
                config,
                clients,
                fake: RwLock::new(None),
            }
        }))
    }

    /// Remember these accounts for code that runs outside any application.
    pub(crate) fn remember(&self) {
        *LATEST.write().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(&self.0);
    }

    /// The accounts of the application this code runs in.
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

    pub(crate) fn downgrade(&self) -> Weak<ImapInner> {
        Arc::downgrade(&self.0)
    }

    /// The configuration the accounts were made from.
    #[must_use]
    pub fn config(&self) -> &ImapConfig {
        &self.0.config
    }

    /// The account with this name: the PHP package's `Client::account('name')`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::UnknownAccount`] when there is none.
    pub fn account(&self, name: &str) -> Result<Client, Error> {
        self.0
            .clients
            .get(name)
            .cloned()
            .ok_or_else(|| Error::UnknownAccount(name.to_owned()))
    }

    /// The default account: `IMAP_DEFAULT_ACCOUNT`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::UnknownAccount`] when `IMAP_DEFAULT_ACCOUNT` names no account.
    pub fn default_account(&self) -> Result<Client, Error> {
        self.account(&self.0.config.default)
    }

    /// Every account, in the order of their names.
    #[must_use]
    pub fn accounts(&self) -> Vec<Client> {
        self.0.clients.values().cloned().collect()
    }

    /// A client for an account given at runtime, with the application's options: the PHP
    /// package's `Client::make`.
    #[must_use]
    pub fn make(&self, config: AccountConfig) -> Client {
        let name = if config.username.is_empty() {
            config.host.clone()
        } else {
            config.username.clone()
        };
        Client::new(
            &name,
            config,
            self.0.config.options.clone(),
            self.0.config.security.clone(),
            self.downgrade(),
        )
    }

    pub(crate) fn fake(&self) -> Option<Arc<FakeServer>> {
        self.0
            .fake
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn set_fake(&self, fake: Option<Arc<FakeServer>>) {
        *self.0.fake.write().unwrap_or_else(PoisonError::into_inner) = fake;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_are_found_by_name() {
        let imap = Imap::new(ImapConfig::default());

        assert_eq!(imap.default_account().unwrap().name(), "default");
        assert_eq!(
            imap.account("archive").unwrap_err(),
            Error::UnknownAccount("archive".to_owned())
        );
    }

    #[test]
    fn a_made_client_is_named_after_its_user() {
        let imap = Imap::new(ImapConfig::default());
        let client = imap.make(AccountConfig::new(
            "imap.example.com",
            "jane@example.com",
            "secret",
        ));

        assert_eq!(client.name(), "jane@example.com");
        assert_eq!(client.config().host, "imap.example.com");
    }
}
