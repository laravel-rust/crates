//! Access tokens: a user's, as the application keeps it, and the ones this crate gets from
//! Google.

use std::fmt;

use laravel::auth::social;
use laravel::context::Context;
use laravel::time::Timestamp;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::Error;

/// How many seconds before it expires a token counts as expired, as in Google's PHP client.
pub(crate) const EXPIRY_MARGIN_SECONDS: i64 = 30;

/// A Google OAuth access token, with what came with it: the refresh token, how long it lasts,
/// and its scopes.
///
/// It reads and writes the same JSON as the PHP package's token array, so a token stored by a
/// PHP application reads as it is:
///
/// ```
/// use laravel_google_sheets_api::AccessToken;
///
/// let token: AccessToken = serde_json::from_value(serde_json::json!({
///     "access_token": "test-access-token",
///     "refresh_token": "test-refresh-token",
///     "expires_in": 3599,
///     "created": 1_700_000_000,
/// }))
/// .unwrap();
///
/// assert_eq!(token.refresh_token(), Some("test-refresh-token"));
/// assert_eq!(token.expires_at().unwrap().as_second(), 1_700_003_599);
/// ```
///
/// It also converts from the [`Token`](laravel::auth::social::Token) that Laravel Rust's social
/// login gives for a Google sign-in, and back. Its `Debug` output leaves the tokens out.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessToken {
    access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refresh_token: Option<String>,
    #[serde(
        default,
        deserialize_with = "lenient_seconds",
        skip_serializing_if = "Option::is_none"
    )]
    expires_in: Option<i64>,
    #[serde(
        default,
        deserialize_with = "lenient_seconds",
        skip_serializing_if = "Option::is_none"
    )]
    created: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id_token: Option<String>,
}

impl AccessToken {
    /// A token, without a refresh token or an expiry.
    #[must_use]
    pub fn new(access_token: impl Into<String>) -> Self {
        Self {
            access_token: access_token.into(),
            refresh_token: None,
            expires_in: None,
            created: None,
            scope: None,
            token_type: None,
            id_token: None,
        }
    }

    /// The same token, with the refresh token that renews it when it expires.
    #[must_use]
    pub fn with_refresh_token(mut self, refresh_token: impl Into<String>) -> Self {
        self.refresh_token = Some(refresh_token.into()).filter(|token| !token.is_empty());
        self
    }

    /// The same token, lasting `seconds` from when it was [created](Self::with_created), or
    /// from now.
    #[must_use]
    pub fn with_expires_in(mut self, seconds: i64) -> Self {
        self.expires_in = Some(seconds);
        if self.created.is_none() {
            self.created = Some(now_seconds());
        }
        self
    }

    /// The same token, created at this time, as the PHP package's `created`.
    #[must_use]
    pub fn with_created(mut self, created: Timestamp) -> Self {
        self.created = Some(created.as_second());
        self
    }

    /// The same token, expiring at this time.
    #[must_use]
    pub fn with_expires_at(mut self, expires_at: Timestamp) -> Self {
        let created = self.created.unwrap_or_else(now_seconds);
        self.created = Some(created);
        self.expires_in = Some(expires_at.as_second() - created);
        self
    }

    /// The same token, with these scopes, separated by spaces.
    #[must_use]
    pub fn with_scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = Some(scope.into()).filter(|scope| !scope.is_empty());
        self
    }

    /// The access token, to call Google with.
    #[must_use]
    pub fn access_token(&self) -> &str {
        &self.access_token
    }

    /// The refresh token, when Google issued one: when the user signed in with
    /// `access_type=offline`.
    #[must_use]
    pub fn refresh_token(&self) -> Option<&str> {
        self.refresh_token.as_deref()
    }

    /// How many seconds the token lasts from when it was created.
    #[must_use]
    pub fn expires_in(&self) -> Option<i64> {
        self.expires_in
    }

    /// When the token was created.
    #[must_use]
    pub fn created(&self) -> Option<Timestamp> {
        self.created
            .and_then(|seconds| Timestamp::from_second(seconds).ok())
    }

    /// When the token expires, when it says.
    #[must_use]
    pub fn expires_at(&self) -> Option<Timestamp> {
        Timestamp::from_second(self.created? + self.expires_in?).ok()
    }

    /// The scopes the token was issued for.
    #[must_use]
    pub fn scopes(&self) -> Vec<&str> {
        self.scope
            .as_deref()
            .unwrap_or_default()
            .split([' ', ','])
            .filter(|scope| !scope.is_empty())
            .collect()
    }

    /// The kind of token Google issued, `Bearer`.
    #[must_use]
    pub fn token_type(&self) -> Option<&str> {
        self.token_type.as_deref()
    }

    /// The OpenID Connect ID token, when Google issued one with the access token.
    #[must_use]
    pub fn id_token(&self) -> Option<&str> {
        self.id_token.as_deref()
    }

    /// Whether the token has expired, or expires within 30 seconds, as Google's PHP client
    /// decides: a token that doesn't say when it expires counts as expired, so that one with a
    /// refresh token is refreshed before it is used.
    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.is_expired_at(now_seconds())
    }

    pub(crate) fn is_expired_at(&self, now: i64) -> bool {
        match self.expires_in {
            None => true,
            Some(expires_in) => {
                self.created.unwrap_or(0) + expires_in - EXPIRY_MARGIN_SECONDS < now
            }
        }
    }

    /// How many seconds the token still counts as valid, for keeping it in the cache.
    pub(crate) fn seconds_left(&self, now: i64) -> i64 {
        match self.expires_in {
            None => 0,
            Some(expires_in) => {
                self.created.unwrap_or(0) + expires_in - EXPIRY_MARGIN_SECONDS - now
            }
        }
    }

    /// A token from the token endpoint's or the metadata server's answer, created at `now`.
    pub(crate) fn issued(body: &Value, now: i64) -> Result<Self, Error> {
        let access_token = body["access_token"]
            .as_str()
            .filter(|token| !token.is_empty())
            .ok_or_else(|| {
                Error::UnreadableAnswer("the token endpoint sent no access token".to_owned())
            })?;
        let text = |name: &str| {
            body[name]
                .as_str()
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };

        Ok(Self {
            access_token: access_token.to_owned(),
            refresh_token: text("refresh_token"),
            expires_in: body["expires_in"].as_i64().or_else(|| {
                body["expires_in"]
                    .as_str()
                    .and_then(|text| text.parse().ok())
            }),
            created: Some(now),
            scope: text("scope"),
            token_type: text("token_type"),
            id_token: text("id_token"),
        })
    }

    /// The token that a refresh gave, keeping the refresh token when Google sent no new one, as
    /// Google's PHP client does.
    pub(crate) fn refreshed(mut self, previous: &Self) -> Self {
        if self.refresh_token.is_none() {
            self.refresh_token.clone_from(&previous.refresh_token);
        }
        if self.scope.is_none() {
            self.scope.clone_from(&previous.scope);
        }
        self
    }
}

impl From<String> for AccessToken {
    fn from(access_token: String) -> Self {
        Self::new(access_token)
    }
}

impl From<&str> for AccessToken {
    fn from(access_token: &str) -> Self {
        Self::new(access_token)
    }
}

impl From<&AccessToken> for AccessToken {
    fn from(token: &AccessToken) -> Self {
        token.clone()
    }
}

impl From<social::Token> for AccessToken {
    fn from(token: social::Token) -> Self {
        Self::from(&token)
    }
}

impl From<&social::Token> for AccessToken {
    fn from(token: &social::Token) -> Self {
        let mut converted = Self::new(token.access.clone());
        if let Some(refresh) = &token.refresh {
            converted = converted.with_refresh_token(refresh.clone());
        }
        if let Some(expires_at) = token.expires_at {
            converted = converted.with_expires_at(expires_at);
        }
        if !token.scopes.is_empty() {
            converted.scope = Some(token.scopes.join(" "));
        }
        converted
    }
}

impl From<&AccessToken> for social::Token {
    fn from(token: &AccessToken) -> Self {
        Self {
            access: token.access_token.clone(),
            refresh: token.refresh_token.clone(),
            expires_at: token.expires_at(),
            scopes: token.scopes().into_iter().map(str::to_owned).collect(),
        }
    }
}

impl From<AccessToken> for social::Token {
    fn from(token: AccessToken) -> Self {
        Self::from(&token)
    }
}

impl fmt::Debug for AccessToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AccessToken")
            .field("access_token", &"[redacted]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[redacted]"),
            )
            .field("expires_in", &self.expires_in)
            .field("created", &self.created)
            .field("scope", &self.scope)
            .field("token_type", &self.token_type)
            .field("id_token", &self.id_token.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

/// Seconds as a number, or as text, as a database column may give them back.
fn lenient_seconds<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<i64>, D::Error> {
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(Value::Number(number)) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|seconds| seconds as i64)),
        Some(Value::String(text)) => text.trim().parse().ok(),
        _ => None,
    })
}

/// Now, in seconds since the epoch: the application's clock, which tests can move, or the
/// system's outside an application.
pub(crate) fn now_seconds() -> i64 {
    if Context::current().is_some() {
        return laravel::now().timestamp().as_second();
    }

    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_token_reads_the_php_packages_array() {
        let token: AccessToken = serde_json::from_value(json!({
            "access_token": "test-access-token",
            "refresh_token": "test-refresh-token",
            "expires_in": "3599",
            "created": 1_700_000_000,
            "scope": "https://www.googleapis.com/auth/spreadsheets https://www.googleapis.com/auth/drive",
            "token_type": "Bearer",
        }))
        .unwrap();

        assert_eq!(token.access_token(), "test-access-token");
        assert_eq!(token.expires_in(), Some(3599));
        assert_eq!(token.created().unwrap().as_second(), 1_700_000_000);
        assert_eq!(token.scopes().len(), 2);
        assert_eq!(
            serde_json::to_value(&token).unwrap()["created"],
            1_700_000_000
        );
    }

    #[test]
    fn a_token_expires_thirty_seconds_early_as_in_googles_php_client() {
        let token = AccessToken::new("a")
            .with_created(Timestamp::from_second(1_000).unwrap())
            .with_expires_in(3600);

        assert!(!token.is_expired_at(1_000 + 3600 - 31));
        assert!(token.is_expired_at(1_000 + 3600 - 29));
        assert_eq!(token.seconds_left(1_000), 3570);

        // Without an expiry a token counts as expired, so that a refresh token renews it.
        assert!(AccessToken::new("a").is_expired_at(0));
    }

    #[test]
    fn a_refresh_keeps_the_refresh_token_google_didnt_send_again() {
        let old = AccessToken::new("old")
            .with_refresh_token("refresh")
            .with_scope("spreadsheets");
        let new = AccessToken::issued(
            &json!({ "access_token": "new", "expires_in": 3599, "token_type": "Bearer" }),
            5_000,
        )
        .unwrap()
        .refreshed(&old);

        assert_eq!(new.access_token(), "new");
        assert_eq!(new.refresh_token(), Some("refresh"));
        assert_eq!(new.expires_at().unwrap().as_second(), 8_599);
        assert_eq!(new.scopes(), ["spreadsheets"]);

        assert!(matches!(
            AccessToken::issued(&json!({ "expires_in": 3599 }), 0),
            Err(Error::UnreadableAnswer(_))
        ));
    }

    #[test]
    fn a_social_login_token_converts_both_ways() {
        let social = social::Token {
            access: "access".to_owned(),
            refresh: Some("refresh".to_owned()),
            expires_at: Some(Timestamp::from_second(2_000_000_000).unwrap()),
            scopes: vec![
                "openid".to_owned(),
                "https://www.googleapis.com/auth/spreadsheets".to_owned(),
            ],
        };

        let token = AccessToken::from(&social);
        assert_eq!(token.refresh_token(), Some("refresh"));
        assert_eq!(token.expires_at().unwrap().as_second(), 2_000_000_000);
        assert_eq!(token.scopes().len(), 2);

        let back = social::Token::from(&token);
        assert_eq!(back.access, "access");
        assert_eq!(back.refresh.as_deref(), Some("refresh"));
        assert_eq!(back.expires_at, social.expires_at);
        assert_eq!(back.scopes, social.scopes);
    }

    #[test]
    fn tokens_stay_out_of_debug_output() {
        let token = AccessToken::new("access-secret").with_refresh_token("refresh-secret");
        let printed = format!("{token:?}");

        assert!(!printed.contains("access-secret"));
        assert!(!printed.contains("refresh-secret"));
    }
}
