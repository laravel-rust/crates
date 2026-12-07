//! What can go wrong when talking to a mail server.

use laravel::errors::Status;

/// Something the server couldn't do, or that couldn't be asked of it.
///
/// Returned with `?` from a handler, [`Error::FolderNotFound`] and [`Error::MessageNotFound`]
/// answer `404`, and everything else `500`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Status)]
#[non_exhaustive]
pub enum Error {
    /// The service provider isn't registered.
    #[error("IMAP isn't set up. Add `ImapServiceProvider` in `with_providers`.")]
    NotRegistered,

    /// No account has this name.
    #[error(
        "There's no IMAP account named `{0}`. Name it in `IMAP_ACCOUNTS`, or add it in `with_config`."
    )]
    UnknownAccount(String),

    /// The server couldn't be reached, or TLS couldn't be set up with it: the PHP package's
    /// `ConnectionFailedException`.
    #[error("The IMAP account `{account}` couldn't connect to {host}:{port}: {reason}")]
    ConnectionFailed {
        /// The account's name.
        account: String,
        /// The server's host.
        host: String,
        /// The server's port.
        port: u16,
        /// What went wrong.
        reason: String,
    },

    /// The server refused the account's credentials: the PHP package's `AuthFailedException`.
    #[error(
        "The IMAP server refused to sign `{username}` in for the account `{account}`: {reason}"
    )]
    AuthFailed {
        /// The account's name.
        account: String,
        /// The user it signs in as.
        username: String,
        /// The server's answer.
        reason: String,
    },

    /// The server answered a command with `NO` or `BAD`.
    #[error("The IMAP server refused `{command}` for the account `{account}`: {reason}")]
    Server {
        /// The account's name.
        account: String,
        /// The command, without its arguments, such as `UID MOVE` or `CREATE`.
        command: String,
        /// The server's answer.
        reason: String,
    },

    /// The connection was lost while a command ran, or the server's answer couldn't be read.
    #[error("The IMAP account `{account}` lost its connection during `{command}`: {reason}")]
    ConnectionLost {
        /// The account's name.
        account: String,
        /// The command.
        command: String,
        /// What went wrong.
        reason: String,
    },

    /// A command didn't finish within the account's timeout.
    #[error("The IMAP account `{account}` gave up on `{command}` after {seconds} seconds.")]
    Timeout {
        /// The account's name.
        account: String,
        /// The command.
        command: String,
        /// The timeout.
        seconds: u64,
    },

    /// No folder has this name or path: the PHP package's `FolderFetchingException`.
    #[error("The IMAP account `{account}` has no folder `{folder}`.")]
    #[status(404)]
    FolderNotFound {
        /// The account's name.
        account: String,
        /// The folder that was asked for.
        folder: String,
    },

    /// No message has this UID or number: the PHP package's `MessageNotFoundException`.
    #[error("The folder `{folder}` has no message {id}.")]
    #[status(404)]
    MessageNotFound {
        /// The folder's path.
        folder: String,
        /// The UID or sequence number that was asked for.
        id: u32,
    },

    /// The server lacks a capability the operation needs, such as `IDLE`: the PHP package's
    /// `NotSupportedCapabilityException`.
    #[error("The IMAP server of the account `{account}` doesn't support {capability}.")]
    NotSupported {
        /// The account's name.
        account: String,
        /// The capability.
        capability: String,
    },

    /// A search criterion that isn't valid: the PHP package's
    /// `InvalidWhereQueryCriteriaException` and `MessageSearchValidationException`.
    #[error("{0}")]
    InvalidCriteria(String),

    /// A message whose sender headers disagree, with `IMAP_DETECT_SPOOFING_EXCEPTION` on: the PHP
    /// package's `SpoofingAttemptDetectedException`.
    #[error("The message `{message_id}` may be spoofed: its sender headers name {senders}.")]
    Spoofed {
        /// The message's `Message-ID`.
        message_id: String,
        /// The addresses the headers name.
        senders: String,
    },

    /// A file couldn't be written or read.
    #[error("{0}")]
    Io(String),

    /// Something the operation needs is missing or wrong.
    #[error("{0}")]
    Invalid(String),
}

impl Error {
    /// Whether the server couldn't be reached or the connection broke, as opposed to the server
    /// answering with an error.
    #[must_use]
    pub const fn is_connection_error(&self) -> bool {
        matches!(
            self,
            Self::ConnectionFailed { .. } | Self::ConnectionLost { .. } | Self::Timeout { .. }
        )
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}
