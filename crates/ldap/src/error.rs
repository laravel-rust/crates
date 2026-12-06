//! What can go wrong when talking to a directory.

use laravel::errors::Status;

/// Something the directory couldn't do, or that couldn't be asked of it.
///
/// Returned with `?` from a handler, an [`Error::NotFound`] answers `404` and everything else
/// `500`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Status)]
#[non_exhaustive]
pub enum Error {
    /// The service provider isn't registered.
    #[error("LDAP isn't set up. Add `LdapServiceProvider` in `with_providers`.")]
    NotRegistered,

    /// No connection has this name.
    #[error(
        "There's no LDAP connection named `{0}`. Name it in `LDAP_CONNECTIONS`, or add it in `with_config`."
    )]
    UnknownConnection(String),

    /// None of the connection's hosts could be reached, or TLS couldn't be set up with them.
    #[error("The LDAP connection `{connection}` couldn't reach {hosts}: {reason}")]
    Unreachable {
        /// The connection's name.
        connection: String,
        /// The hosts that were tried, in order.
        hosts: String,
        /// What went wrong with the last of them.
        reason: String,
    },

    /// The connection's configured account couldn't bind.
    #[error("The LDAP connection `{connection}` couldn't bind as {username}: {message}")]
    BindFailed {
        /// The connection's name.
        connection: String,
        /// The account it binds as, or `anonymous`.
        username: String,
        /// The LDAP result code.
        code: u32,
        /// The result code's name and the server's diagnostic message.
        message: String,
    },

    /// The server refused an operation.
    #[error("The LDAP server refused to {operation} `{dn}`: {message}")]
    Operation {
        /// What was asked: `search`, `add`, `modify`, `delete`, `rename`, `compare`, ...
        operation: &'static str,
        /// The entry it was asked about, or the base of a search.
        dn: String,
        /// The LDAP result code, such as `32` for an entry that doesn't exist or `50` for
        /// insufficient access rights.
        code: u32,
        /// The result code's name and the server's diagnostic message.
        message: String,
    },

    /// An operation didn't finish within the connection's timeout, or the connection was lost
    /// while it ran.
    #[error("The LDAP connection `{connection}` failed during {operation}: {reason}")]
    Connection {
        /// The connection's name.
        connection: String,
        /// What was being done.
        operation: &'static str,
        /// What went wrong.
        reason: String,
    },

    /// An entry that has to exist wasn't found.
    #[error("No LDAP entry matches {0}.")]
    #[status(404)]
    NotFound(String),

    /// A search filter that isn't valid, such as one given to `raw_filter`.
    #[error("`{filter}` isn't a valid LDAP filter: {reason}")]
    InvalidFilter {
        /// The filter, or the part of it that is wrong.
        filter: String,
        /// Why it isn't valid.
        reason: String,
    },

    /// A distinguished name that isn't valid.
    #[error("`{dn}` isn't a valid distinguished name: {reason}")]
    InvalidDn {
        /// The distinguished name.
        dn: String,
        /// Why it isn't valid.
        reason: String,
    },

    /// Something the operation needs is missing, such as a password, or a distinguished name for
    /// a new entry.
    #[error("{0}")]
    Invalid(String),
}

impl Error {
    /// The LDAP result code the server answered with, when it answered.
    #[must_use]
    pub const fn code(&self) -> Option<u32> {
        match self {
            Self::BindFailed { code, .. } | Self::Operation { code, .. } => Some(*code),
            _ => None,
        }
    }

    /// Whether the directory couldn't be reached at all, as opposed to answering with an error.
    #[must_use]
    pub const fn is_unreachable(&self) -> bool {
        matches!(self, Self::Unreachable { .. } | Self::Connection { .. })
    }

    pub(crate) fn operation(operation: &'static str, dn: &str, code: u32, text: &str) -> Self {
        Self::Operation {
            operation,
            dn: dn.to_owned(),
            code,
            message: describe(code, text),
        }
    }
}

/// A result code's name and the server's diagnostic message, as in
/// `noSuchObject (32): no such entry`.
pub(crate) fn describe(code: u32, text: &str) -> String {
    let name = code_name(code);
    let text = text.trim().trim_end_matches('\0');

    if text.is_empty() {
        format!("{name} ({code})")
    } else {
        format!("{name} ({code}): {text}")
    }
}

/// The name RFC 4511 gives a result code.
pub(crate) const fn code_name(code: u32) -> &'static str {
    match code {
        0 => "success",
        1 => "operationsError",
        2 => "protocolError",
        3 => "timeLimitExceeded",
        4 => "sizeLimitExceeded",
        5 => "compareFalse",
        6 => "compareTrue",
        7 => "authMethodNotSupported",
        8 => "strongerAuthRequired",
        10 => "referral",
        11 => "adminLimitExceeded",
        12 => "unavailableCriticalExtension",
        13 => "confidentialityRequired",
        14 => "saslBindInProgress",
        16 => "noSuchAttribute",
        17 => "undefinedAttributeType",
        18 => "inappropriateMatching",
        19 => "constraintViolation",
        20 => "attributeOrValueExists",
        21 => "invalidAttributeSyntax",
        32 => "noSuchObject",
        33 => "aliasProblem",
        34 => "invalidDNSyntax",
        36 => "aliasDereferencingProblem",
        48 => "inappropriateAuthentication",
        49 => "invalidCredentials",
        50 => "insufficientAccessRights",
        51 => "busy",
        52 => "unavailable",
        53 => "unwillingToPerform",
        54 => "loopDetect",
        64 => "namingViolation",
        65 => "objectClassViolation",
        66 => "notAllowedOnNonLeaf",
        67 => "notAllowedOnRDN",
        68 => "entryAlreadyExists",
        69 => "objectClassModsProhibited",
        71 => "affectsMultipleDSAs",
        80 => "other",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_operation_names_the_result_code() {
        let error = Error::operation("add", "uid=jdoe,dc=example,dc=com", 68, "");

        assert_eq!(
            error.to_string(),
            "The LDAP server refused to add `uid=jdoe,dc=example,dc=com`: entryAlreadyExists (68)"
        );
        assert_eq!(error.code(), Some(68));
        assert!(!error.is_unreachable());
    }

    #[test]
    fn the_diagnostic_message_follows_the_code() {
        assert_eq!(
            describe(50, "no write access to parent\0"),
            "insufficientAccessRights (50): no write access to parent"
        );
    }

    #[test]
    fn a_missing_entry_is_a_404() {
        let error = laravel::Error::from(Error::NotFound("`uid=x`".to_owned()));

        assert_eq!(error.status().as_u16(), 404);
    }
}
