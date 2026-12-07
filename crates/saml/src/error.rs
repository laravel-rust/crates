//! What can go wrong.

use laravel::errors::Status;
use serde::{Deserialize, Serialize};

/// Something that stopped a SAML login, logout or setting.
///
/// Returned with `?` from a handler, [`Error::UnknownIdp`] answers `404`, [`Error::Invalid`]
/// answers `400` and the rest `500`. The routes of this crate don't return
/// [`Error::Invalid`]: they send the user to `SAML2_ERROR_ROUTE` with a [`Failure`] instead.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Status)]
#[non_exhaustive]
pub enum Error {
    /// The service provider isn't registered.
    #[error("SAML isn't set up. Add `SamlServiceProvider` in `with_providers`.")]
    NotRegistered,

    /// No identity provider has this name.
    #[error(
        "There's no identity provider named `{0}`. Name it in `SAML2_IDPS`, or add it in `with_config`."
    )]
    #[status(404)]
    UnknownIdp(String),

    /// The settings of an identity provider can't be used, such as a certificate that doesn't
    /// parse or a missing single sign-on URL.
    #[error("The SAML settings of `{idp}` are wrong: {message}")]
    Config {
        /// The identity provider's name.
        idp: String,
        /// What is wrong.
        message: String,
    },

    /// A message from the identity provider was refused.
    #[error("The SAML message from `{idp}` was refused ({code}): {reason}")]
    #[status(400)]
    Invalid {
        /// The identity provider's name.
        idp: String,
        /// A short, stable name for the reason, such as `invalid_signature` or `expired`.
        code: &'static str,
        /// What was wrong, in a sentence.
        reason: String,
    },
}

impl Error {
    pub(crate) fn config(idp: &str, message: impl Into<String>) -> Self {
        Self::Config {
            idp: idp.to_owned(),
            message: message.into(),
        }
    }
}

/// Why a login or logout failed, as the routes flash it into the session under `saml2_error`
/// before they redirect to `SAML2_ERROR_ROUTE`. Read it with [`failure`](crate::failure).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// The identity provider's name.
    pub idp: String,
    /// A short, stable name for the reason, such as `invalid_signature`, `expired`,
    /// `replayed` or `unsolicited`.
    pub error: String,
    /// What was wrong, in a sentence. It may name values from the message, so show it to
    /// your developers rather than to everyone.
    pub reason: String,
}

/// A message refused by validation, before it is tied to an identity provider's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Invalid {
    pub(crate) code: &'static str,
    pub(crate) reason: String,
}

/// The longest reason kept, in characters. Reasons quote values from messages that anyone can
/// send, and they go to the log and the session.
const MAX_REASON: usize = 300;
/// The longest value quoted in a reason, in characters.
const MAX_QUOTED: usize = 100;

impl Invalid {
    pub(crate) fn new(code: &'static str, reason: impl Into<String>) -> Self {
        Self {
            code,
            reason: clean(&reason.into(), MAX_REASON),
        }
    }
}

/// A value from a message, for quoting in a reason: shortened, with control characters
/// escaped, so it can't forge log lines or fill the session.
pub(crate) fn quoted(value: &str) -> String {
    clean(value, MAX_QUOTED)
}

/// `text` with control characters escaped (a newline becomes `\n`) and cut at `max`
/// characters.
fn clean(text: &str, max: usize) -> String {
    let mut cleaned = String::with_capacity(text.len().min(max * 2));
    for (count, character) in text.chars().enumerate() {
        if count == max {
            cleaned.push('\u{2026}');
            break;
        }
        if character.is_control() {
            cleaned.extend(character.escape_default());
        } else {
            cleaned.push(character);
        }
    }
    cleaned
}

impl std::fmt::Display for Invalid {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} ({})", self.reason, self.code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_are_short_and_on_one_line() {
        let long = format!(
            "the identity provider answered {}\nWARN forged",
            "A".repeat(10_000)
        );
        let reason = Invalid::new("status", long).reason;
        assert!(reason.chars().count() <= MAX_REASON + 1, "{}", reason.len());
        assert!(!reason.contains('\n'));
        assert_eq!(quoted("a\r\nb\u{1b}[31m"), r"a\r\nb\u{1b}[31m");
        assert_eq!(quoted(&"x".repeat(500)).chars().count(), MAX_QUOTED + 1);
    }
}
