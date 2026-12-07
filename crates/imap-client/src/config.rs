//! The configuration, read from the environment.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use laravel::config::Env;

/// The name of the default account when `IMAP_DEFAULT_ACCOUNT` names none.
pub(crate) const DEFAULT_ACCOUNT: &str = "default";

/// The IMAP accounts of the application, and how messages are fetched from them.
///
/// [`ImapServiceProvider`](crate::ImapServiceProvider) reads it from the environment. Change it
/// in your application's `with_config` callback, which runs after the provider:
///
/// ```
/// use laravel_imap_client::{AccountConfig, Encryption, ImapConfig};
///
/// let mut config = ImapConfig::default();
/// config.accounts.insert(
///     "support".to_owned(),
///     AccountConfig::new("imap.example.com", "support@example.com", "secret")
///         .encryption(Encryption::StartTls),
/// );
/// config.options.fetch_order = laravel_imap_client::FetchOrder::Desc;
/// ```
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ImapConfig {
    /// The account used when none is named: `IMAP_DEFAULT_ACCOUNT`, `default` unless set.
    pub default: String,
    /// The accounts, by name.
    pub accounts: BTreeMap<String, AccountConfig>,
    /// How messages are fetched and read.
    pub options: Options,
    /// The checks made on messages and attachment names.
    pub security: Security,
}

impl Default for ImapConfig {
    fn default() -> Self {
        let mut accounts = BTreeMap::new();
        accounts.insert(DEFAULT_ACCOUNT.to_owned(), AccountConfig::default());

        Self {
            default: DEFAULT_ACCOUNT.to_owned(),
            accounts,
            options: Options::default(),
            security: Security::default(),
        }
    }
}

impl ImapConfig {
    /// Read the configuration from the `IMAP_*` variables.
    ///
    /// The default account reads `IMAP_HOST`, `IMAP_USERNAME` and the rest. Every name listed in
    /// `IMAP_ACCOUNTS` is another account, which reads its own variables, as
    /// `IMAP_SUPPORT_USERNAME` for an account named `support`, and takes whatever it doesn't set
    /// from the default account, as the PHP package does.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let default = env
            .get::<String>("IMAP_DEFAULT_ACCOUNT")
            .unwrap_or_else(|| DEFAULT_ACCOUNT.to_owned());

        let base = AccountConfig::from_env(env, "IMAP_", &AccountConfig::default());
        let mut accounts = BTreeMap::new();
        for name in list(env, "IMAP_ACCOUNTS") {
            if name == default {
                continue;
            }
            let prefix = format!("IMAP_{}_", name.to_uppercase().replace(['-', '.'], "_"));
            accounts.insert(name, AccountConfig::from_env(env, &prefix, &base));
        }
        accounts.insert(default.clone(), base);

        Self {
            default,
            accounts,
            options: Options::from_env(env),
            security: Security::from_env(env),
        }
    }
}

/// How to reach one mailbox, and who to sign in as.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AccountConfig {
    /// The server's host name or IP address: `IMAP_HOST`, `localhost` unless set.
    pub host: String,
    /// The port: `IMAP_PORT`. Unless set, `993` with TLS and `143` with STARTTLS or without
    /// encryption.
    pub port: u16,
    /// How the connection is encrypted: `IMAP_ENCRYPTION`.
    pub encryption: Encryption,
    /// Whether the server's certificate is checked: `IMAP_VALIDATE_CERT`. Turn it off only for a
    /// server of your own with a self-signed certificate: without the check, anyone who can
    /// intercept the connection can read it.
    pub validate_cert: bool,
    /// A PEM file with the certificates of the authorities that signed the server's
    /// certificate: `IMAP_CA_FILE`. Left unset, the operating system's are used.
    pub ca_file: Option<PathBuf>,
    /// The user to sign in as: `IMAP_USERNAME`.
    pub username: String,
    /// The password, or the OAuth access token with [`Authentication::OAuth`]:
    /// `IMAP_PASSWORD`.
    pub password: String,
    /// How to sign in: `IMAP_AUTHENTICATION`.
    pub authentication: Authentication,
    /// How long connecting, and each command, may take: `IMAP_TIMEOUT` in seconds, `30` unless
    /// set.
    pub timeout: Duration,
    /// How many connections to the account may be open at once, so that concurrent requests
    /// don't wait for each other: `IMAP_MAX_CONNECTIONS`, `4` unless set. Servers limit how many
    /// connections a user may open, often to 10 or 15.
    pub max_connections: usize,
}

impl Default for AccountConfig {
    fn default() -> Self {
        Self {
            host: "localhost".to_owned(),
            port: Encryption::Tls.default_port(),
            encryption: Encryption::Tls,
            validate_cert: true,
            ca_file: None,
            username: String::new(),
            password: String::new(),
            authentication: Authentication::Login,
            timeout: Duration::from_secs(30),
            max_connections: 4,
        }
    }
}

impl fmt::Debug for AccountConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AccountConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("encryption", &self.encryption)
            .field("validate_cert", &self.validate_cert)
            .field("ca_file", &self.ca_file)
            .field("username", &self.username)
            .field(
                "password",
                &if self.password.is_empty() {
                    ""
                } else {
                    "[FILTERED]"
                },
            )
            .field("authentication", &self.authentication)
            .field("timeout", &self.timeout)
            .field("max_connections", &self.max_connections)
            .finish()
    }
}

impl AccountConfig {
    /// An account on `host`, over TLS on port 993, signing in with a password.
    #[must_use]
    pub fn new(
        host: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into(),
            username: username.into(),
            password: password.into(),
            ..Self::default()
        }
    }

    /// An account on `host`, over TLS on port 993, signing in with an OAuth access token
    /// (`XOAUTH2`), as Gmail and Microsoft 365 want.
    #[must_use]
    pub fn oauth(
        host: impl Into<String>,
        username: impl Into<String>,
        access_token: impl Into<String>,
    ) -> Self {
        Self {
            authentication: Authentication::OAuth,
            ..Self::new(host, username, access_token)
        }
    }

    /// Use this port.
    #[must_use]
    pub const fn port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    /// Encrypt the connection this way. The port changes to the usual one for it, unless
    /// [`port`](Self::port) is called afterwards.
    #[must_use]
    pub const fn encryption(mut self, encryption: Encryption) -> Self {
        self.encryption = encryption;
        self.port = encryption.default_port();
        self
    }

    /// Check the server's certificate, or don't.
    #[must_use]
    pub const fn validate_cert(mut self, validate: bool) -> Self {
        self.validate_cert = validate;
        self
    }

    /// Trust the authorities in this PEM file instead of the operating system's.
    #[must_use]
    pub fn ca_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.ca_file = Some(path.into());
        self
    }

    /// Give up on connecting, and on each command, after this long.
    #[must_use]
    pub const fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Open at most this many connections at once.
    #[must_use]
    pub const fn max_connections(mut self, max: usize) -> Self {
        self.max_connections = max;
        self
    }

    /// Read one account from the variables that start with `prefix`, taking what isn't set
    /// from `base`.
    fn from_env(env: &Env, prefix: &str, base: &Self) -> Self {
        let var = |name: &str| format!("{prefix}{name}");

        let encryption = env.get(&var("ENCRYPTION")).unwrap_or(base.encryption);
        let port = env.get::<u16>(&var("PORT")).unwrap_or_else(|| {
            // An account that changes the encryption without a port gets the usual port for it.
            if encryption == base.encryption {
                base.port
            } else {
                encryption.default_port()
            }
        });

        Self {
            host: env.get(&var("HOST")).unwrap_or_else(|| base.host.clone()),
            port,
            encryption,
            validate_cert: env.get(&var("VALIDATE_CERT")).unwrap_or(base.validate_cert),
            ca_file: env
                .get::<String>(&var("CA_FILE"))
                .map(PathBuf::from)
                .or_else(|| base.ca_file.clone()),
            username: env
                .get(&var("USERNAME"))
                .unwrap_or_else(|| base.username.clone()),
            password: env
                .get(&var("PASSWORD"))
                .unwrap_or_else(|| base.password.clone()),
            authentication: env
                .get(&var("AUTHENTICATION"))
                .unwrap_or(base.authentication),
            timeout: env
                .get::<u64>(&var("TIMEOUT"))
                .filter(|seconds| *seconds > 0)
                .map_or(base.timeout, Duration::from_secs),
            max_connections: env
                .get::<usize>(&var("MAX_CONNECTIONS"))
                .filter(|max| *max > 0)
                .unwrap_or(base.max_connections),
        }
    }
}

/// How the connection to the server is encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Encryption {
    /// TLS from the first byte, usually on port 993: `ssl` or `tls`.
    Tls,
    /// A plain connection that switches to TLS with `STARTTLS` before signing in, usually on
    /// port 143: `starttls`.
    StartTls,
    /// No encryption, usually on port 143: `none`, `notls` or `false`. Passwords travel in the
    /// clear.
    None,
}

impl Encryption {
    /// The port servers usually listen on for this encryption.
    #[must_use]
    pub const fn default_port(self) -> u16 {
        match self {
            Self::Tls => 993,
            Self::StartTls | Self::None => 143,
        }
    }
}

impl FromStr for Encryption {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "ssl" | "tls" | "imaps" => Ok(Self::Tls),
            "starttls" => Ok(Self::StartTls),
            "none" | "notls" | "false" | "off" | "no" | "0" | "plain" => Ok(Self::None),
            _ => Err("use `ssl`, `tls`, `starttls` or `none`".to_owned()),
        }
    }
}

/// How the account signs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Authentication {
    /// The `LOGIN` command, with the username and the password. The default.
    Login,
    /// `AUTHENTICATE XOAUTH2`, with the username and an OAuth access token in place of the
    /// password: `oauth` or `xoauth2`.
    OAuth,
}

impl FromStr for Authentication {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "login" | "password" => Ok(Self::Login),
            "oauth" | "oauth2" | "xoauth2" => Ok(Self::OAuth),
            _ => Err(
                "use `oauth` for XOAUTH2, or leave it unset to sign in with a password".to_owned(),
            ),
        }
    }
}

/// Whether fetching a message marks it as read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Fetch {
    /// Leave messages unread, as the PHP package's `IMAP::FT_PEEK` does: `peek`. The default.
    #[default]
    Peek,
    /// Mark messages as read when their body is fetched, as `IMAP::FT_UID` does: `read`.
    MarkAsRead,
}

impl FromStr for Fetch {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "peek" | "ft_peek" | "leave_unread" => Ok(Self::Peek),
            "read" | "mark_as_read" | "uid" | "ft_uid" => Ok(Self::MarkAsRead),
            _ => Err(
                "use `peek` to leave messages unread, or `read` to mark them as read".to_owned(),
            ),
        }
    }
}

/// How messages are numbered in commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Sequence {
    /// By UID, which stays the same while the message is in its folder: `uid`. The default.
    #[default]
    Uid,
    /// By message sequence number, its position in the folder, which changes when messages
    /// before it are expunged: `msgn`.
    Msgn,
}

impl FromStr for Sequence {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "uid" | "st_uid" => Ok(Self::Uid),
            "msgn" | "st_msgn" | "number" => Ok(Self::Msgn),
            _ => Err("use `uid` or `msgn`".to_owned()),
        }
    }
}

/// The order of the messages a query returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum FetchOrder {
    /// The order of the folder, which is usually oldest first: `asc`. The default.
    #[default]
    Asc,
    /// The reverse, which is usually newest first: `desc`.
    Desc,
}

impl FromStr for FetchOrder {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "asc" => Ok(Self::Asc),
            "desc" => Ok(Self::Desc),
            _ => Err("use `asc` or `desc`".to_owned()),
        }
    }
}

/// What a [`MessageCollection`](crate::MessageCollection) is keyed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum MessageKey {
    /// The message's position in the results, from 0: `list`. The default.
    #[default]
    List,
    /// The message's UID: `uid`.
    Uid,
    /// The message's sequence number: `number`.
    Number,
    /// The message's `Message-ID`: `id`. Two messages with the same ID share a key.
    Id,
}

impl FromStr for MessageKey {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "list" => Ok(Self::List),
            "uid" => Ok(Self::Uid),
            "number" | "msgn" => Ok(Self::Number),
            "id" | "message_id" => Ok(Self::Id),
            _ => Err("use `list`, `uid`, `number` or `id`".to_owned()),
        }
    }
}

/// How messages are fetched and read: the PHP package's `options`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Options {
    /// The folder delimiter [`Client::folder`](crate::Client::folder) assumes when the server
    /// names none: `IMAP_DELIMITER`, `/` unless set.
    pub delimiter: String,
    /// Whether fetching a message marks it as read: `IMAP_FETCH`, `peek` unless set.
    pub fetch: Fetch,
    /// How messages are numbered: `IMAP_SEQUENCE`, `uid` unless set.
    pub sequence: Sequence,
    /// Whether queries fetch message bodies: `IMAP_FETCH_BODY`, `true` unless set. Without
    /// them, messages have their headers, and [`Message::parse_body`](crate::Message::parse_body)
    /// fetches the rest.
    pub fetch_body: bool,
    /// Whether queries fetch flags: `IMAP_FETCH_FLAGS`, `true` unless set.
    pub fetch_flags: bool,
    /// Whether a message that can't be read is left out of a query's results instead of
    /// failing the query: `IMAP_SOFT_FAIL`, `false` unless set.
    pub soft_fail: bool,
    /// What results are keyed by: `IMAP_MESSAGE_KEY`, `list` unless set.
    pub message_key: MessageKey,
    /// The order of results: `IMAP_FETCH_ORDER`, `asc` unless set.
    pub fetch_order: FetchOrder,
    /// The `Content-Disposition` values that make a text part an attachment:
    /// `IMAP_DISPOSITIONS`, `attachment,inline` unless set.
    pub dispositions: Vec<String>,
    /// The folder [`Message::thread`](crate::Message::thread) looks for replies you sent in:
    /// `IMAP_SENT_FOLDER`, `INBOX/Sent` unless set.
    pub sent_folder: String,
    /// The folder [`Message::move_to_trash`](crate::Message::move_to_trash) moves messages to:
    /// `IMAP_TRASH_FOLDER`, `INBOX/Trash` unless set.
    pub trash_folder: String,
    /// The flags messages report, in lower case and without the backslash, or `None` for every
    /// flag and keyword the server sends: `IMAP_FLAGS`, unset by default.
    pub flags: Option<Vec<String>>,
    /// How long IDLE waits before it starts again, in case the server or a proxy dropped the
    /// connection silently: `IMAP_IDLE_TIMEOUT` in seconds, `300` unless set.
    pub idle_timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            delimiter: "/".to_owned(),
            fetch: Fetch::Peek,
            sequence: Sequence::Uid,
            fetch_body: true,
            fetch_flags: true,
            soft_fail: false,
            message_key: MessageKey::List,
            fetch_order: FetchOrder::Asc,
            dispositions: vec!["attachment".to_owned(), "inline".to_owned()],
            sent_folder: "INBOX/Sent".to_owned(),
            trash_folder: "INBOX/Trash".to_owned(),
            flags: None,
            idle_timeout: Duration::from_secs(300),
        }
    }
}

impl Options {
    fn from_env(env: &Env) -> Self {
        let defaults = Self::default();
        let dispositions = list(env, "IMAP_DISPOSITIONS");
        let flags = list(env, "IMAP_FLAGS");

        Self {
            delimiter: env.get("IMAP_DELIMITER").unwrap_or(defaults.delimiter),
            fetch: env.get("IMAP_FETCH").unwrap_or(defaults.fetch),
            sequence: env.get("IMAP_SEQUENCE").unwrap_or(defaults.sequence),
            fetch_body: env.get("IMAP_FETCH_BODY").unwrap_or(defaults.fetch_body),
            fetch_flags: env.get("IMAP_FETCH_FLAGS").unwrap_or(defaults.fetch_flags),
            soft_fail: env.get("IMAP_SOFT_FAIL").unwrap_or(defaults.soft_fail),
            message_key: env.get("IMAP_MESSAGE_KEY").unwrap_or(defaults.message_key),
            fetch_order: env.get("IMAP_FETCH_ORDER").unwrap_or(defaults.fetch_order),
            dispositions: if dispositions.is_empty() {
                defaults.dispositions
            } else {
                dispositions
                    .into_iter()
                    .map(|disposition| disposition.to_lowercase())
                    .collect()
            },
            sent_folder: env.get("IMAP_SENT_FOLDER").unwrap_or(defaults.sent_folder),
            trash_folder: env
                .get("IMAP_TRASH_FOLDER")
                .unwrap_or(defaults.trash_folder),
            flags: (!flags.is_empty()).then(|| {
                flags
                    .into_iter()
                    .map(|flag| flag.trim_start_matches('\\').to_lowercase())
                    .collect()
            }),
            idle_timeout: env
                .get::<u64>("IMAP_IDLE_TIMEOUT")
                .filter(|seconds| *seconds > 0)
                .map_or(defaults.idle_timeout, Duration::from_secs),
        }
    }
}

/// The checks made on messages and attachment names: the PHP package's `security` options.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Security {
    /// Whether a message whose sender headers name different addresses is marked as possibly
    /// spoofed, which [`Message::is_spoofed`](crate::Message::is_spoofed) tells:
    /// `IMAP_DETECT_SPOOFING`, `true` unless set.
    pub detect_spoofing: bool,
    /// Whether such a message fails the query instead, with [`Error::Spoofed`](crate::Error::Spoofed):
    /// `IMAP_DETECT_SPOOFING_EXCEPTION`, `false` unless set.
    pub detect_spoofing_exception: bool,
    /// Whether attachment names lose slashes, backslashes, colons and runs of dots before
    /// they're used as file names: `IMAP_SANITIZE_FILENAMES`, `true` unless set.
    pub sanitize_filenames: bool,
}

impl Default for Security {
    fn default() -> Self {
        Self {
            detect_spoofing: true,
            detect_spoofing_exception: false,
            sanitize_filenames: true,
        }
    }
}

impl Security {
    fn from_env(env: &Env) -> Self {
        let defaults = Self::default();

        Self {
            detect_spoofing: env
                .get("IMAP_DETECT_SPOOFING")
                .unwrap_or(defaults.detect_spoofing),
            detect_spoofing_exception: env
                .get("IMAP_DETECT_SPOOFING_EXCEPTION")
                .unwrap_or(defaults.detect_spoofing_exception),
            sanitize_filenames: env
                .get("IMAP_SANITIZE_FILENAMES")
                .unwrap_or(defaults.sanitize_filenames),
        }
    }
}

/// A comma separated list, without blanks.
fn list(env: &Env, key: &str) -> Vec<String> {
    env.get::<String>(key)
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> Env {
        let mut env = Env::default();
        env.set(
            vars.iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        );
        env
    }

    #[test]
    fn the_defaults_are_the_php_package_defaults() {
        let config = ImapConfig::from_env(&Env::default());

        assert_eq!(config.default, "default");
        let account = &config.accounts["default"];
        assert_eq!(account.host, "localhost");
        assert_eq!(account.port, 993);
        assert_eq!(account.encryption, Encryption::Tls);
        assert!(account.validate_cert);
        assert_eq!(account.authentication, Authentication::Login);
        assert_eq!(account.timeout, Duration::from_secs(30));
        assert_eq!(config.options, Options::default());
        assert_eq!(config.options.dispositions, ["attachment", "inline"]);
        assert!(config.security.detect_spoofing);
        assert!(!config.security.detect_spoofing_exception);
    }

    #[test]
    fn the_default_account_reads_the_unprefixed_variables() {
        let config = ImapConfig::from_env(&env(&[
            ("IMAP_HOST", "imap.example.com"),
            ("IMAP_ENCRYPTION", "starttls"),
            ("IMAP_VALIDATE_CERT", "false"),
            ("IMAP_USERNAME", "jane@example.com"),
            ("IMAP_PASSWORD", "secret"),
            ("IMAP_AUTHENTICATION", "oauth"),
            ("IMAP_TIMEOUT", "5"),
        ]));

        let account = &config.accounts["default"];
        assert_eq!(account.host, "imap.example.com");
        assert_eq!(account.encryption, Encryption::StartTls);
        assert_eq!(account.port, 143, "STARTTLS without a port uses 143");
        assert!(!account.validate_cert);
        assert_eq!(account.username, "jane@example.com");
        assert_eq!(account.password, "secret");
        assert_eq!(account.authentication, Authentication::OAuth);
        assert_eq!(account.timeout, Duration::from_secs(5));
    }

    #[test]
    fn named_accounts_take_what_they_dont_set_from_the_default_account() {
        let config = ImapConfig::from_env(&env(&[
            ("IMAP_DEFAULT_ACCOUNT", "main"),
            ("IMAP_ACCOUNTS", "main, support,sales-team"),
            ("IMAP_HOST", "imap.example.com"),
            ("IMAP_PORT", "1993"),
            ("IMAP_USERNAME", "jane@example.com"),
            ("IMAP_SUPPORT_USERNAME", "support@example.com"),
            ("IMAP_SUPPORT_PASSWORD", "support-secret"),
            ("IMAP_SALES_TEAM_ENCRYPTION", "none"),
        ]));

        assert_eq!(config.default, "main");
        assert_eq!(
            config.accounts.keys().collect::<Vec<_>>(),
            ["main", "sales-team", "support"]
        );
        let support = &config.accounts["support"];
        assert_eq!(support.host, "imap.example.com");
        assert_eq!(support.port, 1993);
        assert_eq!(support.username, "support@example.com");
        assert_eq!(support.password, "support-secret");

        let sales = &config.accounts["sales-team"];
        assert_eq!(sales.encryption, Encryption::None);
        assert_eq!(
            sales.port, 143,
            "a new encryption without a port uses its port"
        );
        assert_eq!(sales.username, "jane@example.com");
    }

    #[test]
    fn encryption_reads_the_php_values() {
        for (value, expected) in [
            ("ssl", Encryption::Tls),
            ("TLS", Encryption::Tls),
            ("starttls", Encryption::StartTls),
            ("notls", Encryption::None),
            ("false", Encryption::None),
            ("none", Encryption::None),
        ] {
            assert_eq!(value.parse::<Encryption>(), Ok(expected), "{value}");
        }
        assert!("sometimes".parse::<Encryption>().is_err());
    }

    #[test]
    fn an_invalid_value_stops_the_application_from_starting() {
        let env = env(&[
            ("IMAP_ENCRYPTION", "sometimes"),
            ("IMAP_SEQUENCE", "random"),
        ]);
        let _ = ImapConfig::from_env(&env);

        let error = env.validate().unwrap_err().to_string();
        assert!(error.contains("IMAP_ENCRYPTION"), "{error}");
        assert!(error.contains("IMAP_SEQUENCE"), "{error}");
    }

    #[test]
    fn options_are_read() {
        let config = ImapConfig::from_env(&env(&[
            ("IMAP_FETCH", "read"),
            ("IMAP_SEQUENCE", "msgn"),
            ("IMAP_FETCH_BODY", "false"),
            ("IMAP_FETCH_ORDER", "desc"),
            ("IMAP_MESSAGE_KEY", "uid"),
            ("IMAP_SOFT_FAIL", "true"),
            ("IMAP_DISPOSITIONS", "Attachment"),
            ("IMAP_FLAGS", "\\Seen, flagged"),
            ("IMAP_SENT_FOLDER", "Sent"),
            ("IMAP_IDLE_TIMEOUT", "60"),
            ("IMAP_DETECT_SPOOFING_EXCEPTION", "true"),
        ]));

        let options = &config.options;
        assert_eq!(options.fetch, Fetch::MarkAsRead);
        assert_eq!(options.sequence, Sequence::Msgn);
        assert!(!options.fetch_body);
        assert_eq!(options.fetch_order, FetchOrder::Desc);
        assert_eq!(options.message_key, MessageKey::Uid);
        assert!(options.soft_fail);
        assert_eq!(options.dispositions, ["attachment"]);
        assert_eq!(
            options.flags.as_deref(),
            Some(&["seen".to_owned(), "flagged".to_owned()][..])
        );
        assert_eq!(options.sent_folder, "Sent");
        assert_eq!(options.idle_timeout, Duration::from_secs(60));
        assert!(config.security.detect_spoofing_exception);
    }

    #[test]
    fn the_password_is_filtered_from_debug_output() {
        let account = AccountConfig::new("imap.example.com", "jane", "secret");

        let debug = format!("{account:?}");
        assert!(!debug.contains("secret"), "{debug}");
        assert!(debug.contains("[FILTERED]"), "{debug}");
    }
}
