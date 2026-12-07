#![doc = include_str!("../README.md")]

mod address;
mod attachment;
mod client;
mod command;
mod config;
mod connection;
mod error;
pub mod events;
mod fake;
mod folder;
mod idle;
mod manager;
mod message;
mod parse;
mod provider;
mod query;
mod search;
mod testing;
mod utf7;

pub use address::Address;
pub use attachment::Attachment;
pub use client::{Client, PendingFolders, Quota, QuotaResource};
pub use config::{
    AccountConfig, Authentication, Encryption, Fetch, FetchOrder, ImapConfig, MessageKey, Options,
    Security, Sequence,
};
pub use error::Error;
pub use folder::{Folder, FolderStatus, PendingAppend};
pub use idle::Idle;
pub use manager::Imap;
pub use message::{Message, MessageCollection, Overview};
pub use provider::ImapServiceProvider;
pub use query::{PendingPage, Query, SearchDate};
pub use testing::{FakeMailbox, Mail, MailFake, fake};

/// The account with this name: the PHP package's `Client::account('name')`.
///
/// ```no_run
/// # async fn example() -> Result<(), laravel_imap_client::Error> {
/// let support = laravel_imap_client::account("support")?;
/// let inbox = support.folder("INBOX").await?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Fails with [`Error::UnknownAccount`] when there is none, and with [`Error::NotRegistered`]
/// when [`ImapServiceProvider`] isn't registered.
pub fn account(name: &str) -> Result<Client, Error> {
    Imap::current().ok_or(Error::NotRegistered)?.account(name)
}

/// The default account, `IMAP_DEFAULT_ACCOUNT`: the PHP package's `Client::account()`.
///
/// # Errors
///
/// Fails as [`account`](crate::account()) does.
pub fn client() -> Result<Client, Error> {
    Imap::current()
        .ok_or(Error::NotRegistered)?
        .default_account()
}
