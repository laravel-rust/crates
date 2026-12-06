//! Refused sign-ins, remembered for a while, so that a wrong password isn't sent to Salesforce
//! on every call. Salesforce locks a user out after too many failed logins.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::digest::{SHA256, digest};
use serde::{Deserialize, Serialize};

use crate::Error;

/// A sign-in Salesforce refused, and until when the same credentials aren't tried again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Refusal {
    /// The fingerprint of the credentials Salesforce refused.
    fingerprint: String,
    /// Until when, in seconds since the epoch, they aren't tried again.
    until: i64,
    status: u16,
    error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
}

impl Refusal {
    /// The refusal of a sign-in with these credentials, cooling down until `until`. `None`
    /// when the error isn't a refusal of the credentials or the grant.
    pub(crate) fn of(error: &Error, fingerprint: &str, until: i64) -> Option<Self> {
        if !error.is_refused_sign_in() {
            return None;
        }
        let Error::Authentication {
            status,
            error,
            description,
        } = error
        else {
            return None;
        };

        Some(Self {
            fingerprint: fingerprint.to_owned(),
            until,
            status: *status,
            error: error.clone(),
            description: description.clone(),
        })
    }

    /// Whether the refusal still holds for these credentials at `now`, in seconds since the
    /// epoch.
    pub(crate) fn holds(&self, fingerprint: &str, now: i64) -> bool {
        self.fingerprint == fingerprint && now < self.until
    }

    /// How many seconds are left at `now`.
    pub(crate) fn seconds_left(&self, now: i64) -> i64 {
        (self.until - now).max(0)
    }

    /// The error Salesforce answered with, which every call gets while the refusal holds.
    pub(crate) fn error(&self) -> Error {
        Error::Authentication {
            status: self.status,
            error: self.error.clone(),
            description: self.description.clone(),
        }
    }
}

/// A fingerprint of the settings a sign-in uses: when any of them changes, an earlier refusal
/// no longer holds. It is a digest, so the settings themselves aren't kept.
pub(crate) fn fingerprint(parts: &[&str]) -> String {
    let mut text = String::new();
    for part in parts {
        // The length goes first, so that no two lists of parts write the same text.
        text.push_str(&part.len().to_string());
        text.push(':');
        text.push_str(part);
    }

    URL_SAFE_NO_PAD.encode(digest(&SHA256, text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrong_password() -> Error {
        Error::Authentication {
            status: 400,
            error: "invalid_grant".to_owned(),
            description: Some("authentication failure".to_owned()),
        }
    }

    #[test]
    fn a_refusal_holds_for_the_same_credentials_until_it_ends() {
        let refusal = Refusal::of(&wrong_password(), "abc", 1_000).unwrap();

        assert!(refusal.holds("abc", 999));
        assert!(!refusal.holds("abc", 1_000));
        assert!(!refusal.holds("other credentials", 999));
        assert_eq!(refusal.seconds_left(940), 60);
        assert_eq!(refusal.seconds_left(2_000), 0);
        assert_eq!(refusal.error(), wrong_password());
    }

    #[test]
    fn only_refused_credentials_make_a_refusal() {
        let unavailable = Error::Authentication {
            status: 503,
            error: "HTTP 503".to_owned(),
            description: None,
        };
        let unreachable = Error::Unreachable {
            url: "https://login.salesforce.com/services/oauth2/token".to_owned(),
            reason: "connection refused".to_owned(),
        };

        assert!(Refusal::of(&unavailable, "abc", 1_000).is_none());
        assert!(Refusal::of(&unreachable, "abc", 1_000).is_none());
    }

    #[test]
    fn a_fingerprint_changes_with_any_setting_and_hides_them() {
        let one = fingerprint(&[
            "UserPassword",
            "https://login.salesforce.com",
            "user",
            "hunter2",
        ]);

        assert_eq!(
            one,
            fingerprint(&[
                "UserPassword",
                "https://login.salesforce.com",
                "user",
                "hunter2"
            ])
        );
        assert_ne!(
            one,
            fingerprint(&[
                "UserPassword",
                "https://login.salesforce.com",
                "user",
                "hunter3"
            ])
        );
        assert_ne!(
            one,
            fingerprint(&[
                "UserPassword",
                "https://test.salesforce.com",
                "user",
                "hunter2"
            ])
        );
        // Moving text between parts makes another fingerprint.
        assert_ne!(fingerprint(&["ab", "c"]), fingerprint(&["a", "bc"]));
        assert!(!one.contains("hunter2"));
        assert_eq!(one.len(), 43);
    }

    #[test]
    fn a_refusal_is_kept_without_the_credentials() {
        let refusal =
            Refusal::of(&wrong_password(), &fingerprint(&["user", "hunter2"]), 1_000).unwrap();
        let kept = serde_json::to_string(&refusal).unwrap();

        assert!(!kept.contains("hunter2"));
        assert_eq!(serde_json::from_str::<Refusal>(&kept).unwrap(), refusal);
    }
}
