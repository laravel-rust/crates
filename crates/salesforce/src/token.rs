//! The token Salesforce issues when signing in, as it is kept between requests.

use std::collections::BTreeMap;
use std::fmt;

use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Error;

/// A version of Salesforce's REST API, as `/services/data` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ApiVersion {
    /// The version number, such as `62.0`.
    pub version: String,
    /// The release's name, such as `Winter '25`.
    #[serde(default)]
    pub label: String,
    /// The path of the version's resources, such as `/services/data/v62.0`.
    pub url: String,
}

impl ApiVersion {
    /// The version `version`, with the path Salesforce gives it.
    #[must_use]
    pub fn new(version: &str) -> Self {
        Self {
            version: version.to_owned(),
            label: String::new(),
            url: format!("/services/data/v{version}"),
        }
    }

    /// The version as numbers, to compare versions with.
    pub(crate) fn number(&self) -> (u32, u32) {
        let (major, minor) = self.version.split_once('.').unwrap_or((&self.version, "0"));
        (major.parse().unwrap_or(0), minor.parse().unwrap_or(0))
    }

    /// The newest of the versions.
    pub(crate) fn newest(versions: Vec<Self>) -> Option<Self> {
        versions.into_iter().max_by_key(Self::number)
    }
}

/// What Salesforce's token endpoint answers.
#[derive(Debug, Deserialize)]
pub(crate) struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    instance_url: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    issued_at: Option<String>,
    #[serde(default)]
    signature: Option<String>,
    #[serde(default)]
    scope: Option<String>,
}

impl TokenResponse {
    /// Read a successful answer of the token endpoint.
    pub(crate) fn read(body: &Value) -> Result<Self, Error> {
        let response = Self::deserialize(body).map_err(|error| {
            Error::UnreadableAnswer(format!(
                "the token endpoint's answer is incomplete: {error}"
            ))
        })?;

        if response.access_token.is_empty() {
            return Err(Error::UnreadableAnswer(
                "the token endpoint sent no access token".to_owned(),
            ));
        }

        Ok(response)
    }
}

/// A Salesforce access token, with what came with it: the instance to call, the identity URL,
/// and the refresh token when there is one.
///
/// It is stored encrypted with your application's key. Its `Debug` output leaves the tokens
/// out.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Token {
    pub(crate) access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) refresh_token: Option<String>,
    pub(crate) instance_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) id: Option<String>,
    pub(crate) token_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) issued_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scope: Option<String>,
    /// The server that issued the token, which refreshes and revokes it.
    pub(crate) login_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) version: Option<ApiVersion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) resources: Option<BTreeMap<String, String>>,
}

impl Token {
    /// A token from the token endpoint's answer. `login_url` is the server that issued it.
    pub(crate) fn issued(response: TokenResponse, login_url: &str) -> Result<Self, Error> {
        let instance_url = response
            .instance_url
            .filter(|url| !url.is_empty())
            .ok_or_else(|| {
                Error::UnreadableAnswer("the token endpoint sent no instance URL".to_owned())
            })?;

        Ok(Self {
            access_token: response.access_token,
            refresh_token: response.refresh_token.filter(|token| !token.is_empty()),
            instance_url: instance_url.trim_end_matches('/').to_owned(),
            id: response.id,
            token_type: response
                .token_type
                .filter(|kind| !kind.is_empty())
                .unwrap_or_else(|| "Bearer".to_owned()),
            issued_at: response.issued_at,
            signature: response.signature,
            scope: response.scope,
            login_url: login_url.trim_end_matches('/').to_owned(),
            version: None,
            resources: None,
        })
    }

    /// The same token, renewed by a refresh: what Salesforce sent replaces what it had, and
    /// the refresh token, the API version and the resources stay unless Salesforce sent new
    /// ones.
    pub(crate) fn renewed(&self, response: TokenResponse) -> Result<Self, Error> {
        let mut renewed = Self::issued(
            TokenResponse {
                instance_url: response
                    .instance_url
                    .clone()
                    .or_else(|| Some(self.instance_url.clone())),
                ..response
            },
            &self.login_url,
        )?;

        if renewed.refresh_token.is_none() {
            renewed.refresh_token.clone_from(&self.refresh_token);
        }
        if renewed.id.is_none() {
            renewed.id.clone_from(&self.id);
        }
        if renewed.instance_url == self.instance_url {
            renewed.version.clone_from(&self.version);
            renewed.resources.clone_from(&self.resources);
        }

        Ok(renewed)
    }

    /// The access token, for calling Salesforce yourself.
    #[must_use]
    pub fn access_token(&self) -> &str {
        &self.access_token
    }

    /// The refresh token, when Salesforce issued one. The web server flow gets one when the
    /// connected app's scopes include `refresh_token`.
    #[must_use]
    pub fn refresh_token(&self) -> Option<&str> {
        self.refresh_token.as_deref()
    }

    /// The instance Salesforce said to call, such as `https://example.my.salesforce.com`.
    #[must_use]
    pub fn instance_url(&self) -> &str {
        &self.instance_url
    }

    /// The identity URL, which says who signed in, such as
    /// `https://login.salesforce.com/id/00Dx0000000BV7z/005x00000012Q9P`.
    #[must_use]
    pub fn identity_url(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// The ID of the org, from the identity URL.
    #[must_use]
    pub fn organization_id(&self) -> Option<&str> {
        self.identity_parts().map(|(organization, _)| organization)
    }

    /// The ID of the user who signed in, from the identity URL.
    #[must_use]
    pub fn user_id(&self) -> Option<&str> {
        self.identity_parts().map(|(_, user)| user)
    }

    /// The kind of token, `Bearer`.
    #[must_use]
    pub fn token_type(&self) -> &str {
        &self.token_type
    }

    /// When Salesforce issued the token.
    #[must_use]
    pub fn issued_at(&self) -> Option<Timestamp> {
        let milliseconds: i64 = self.issued_at.as_deref()?.parse().ok()?;
        Timestamp::from_millisecond(milliseconds).ok()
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

    /// The server the token was issued by, such as `https://login.salesforce.com`.
    #[must_use]
    pub fn login_url(&self) -> &str {
        &self.login_url
    }

    /// The API version the application calls with this token, such as `62.0`, once it is
    /// known.
    #[must_use]
    pub fn api_version(&self) -> Option<&str> {
        self.version
            .as_ref()
            .map(|version| version.version.as_str())
    }

    fn identity_parts(&self) -> Option<(&str, &str)> {
        let url = self.id.as_deref()?;
        let path = url.split_once("/id/")?.1;
        let mut parts = path.trim_end_matches('/').split('/');

        Some((parts.next()?, parts.next()?))
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Token")
            .field("access_token", &"[redacted]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[redacted]"),
            )
            .field("instance_url", &self.instance_url)
            .field("id", &self.id)
            .field("token_type", &self.token_type)
            .field("issued_at", &self.issued_at)
            .field("scope", &self.scope)
            .field("login_url", &self.login_url)
            .field("version", &self.api_version())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn answer() -> Value {
        json!({
            "access_token": "00Dx0000000BV7z!test-access-token-not-a-real-one",
            "refresh_token": "test-refresh-token-not-a-real-one",
            "signature": "CMJ4l+CCaPQiKjoOEwEig9H4wqhpuLSk4J2urAe+fVg=",
            "scope": "id api refresh_token",
            "instance_url": "https://example.my.salesforce.com/",
            "id": "https://login.salesforce.com/id/00Dx0000000BV7z/005x00000012Q9P",
            "token_type": "Bearer",
            "issued_at": "1278448101416"
        })
    }

    #[test]
    fn a_token_keeps_what_salesforce_sent() {
        let token = Token::issued(
            TokenResponse::read(&answer()).unwrap(),
            "https://login.salesforce.com/",
        )
        .unwrap();

        assert_eq!(token.instance_url(), "https://example.my.salesforce.com");
        assert_eq!(token.login_url(), "https://login.salesforce.com");
        assert_eq!(token.token_type(), "Bearer");
        assert_eq!(token.organization_id(), Some("00Dx0000000BV7z"));
        assert_eq!(token.user_id(), Some("005x00000012Q9P"));
        assert_eq!(token.scopes(), ["id", "api", "refresh_token"]);
        assert_eq!(
            token.issued_at().unwrap().as_millisecond(),
            1_278_448_101_416
        );
        assert!(token.refresh_token().is_some());
    }

    #[test]
    fn a_refresh_keeps_the_refresh_token_and_the_version() {
        let mut token = Token::issued(
            TokenResponse::read(&answer()).unwrap(),
            "https://login.salesforce.com",
        )
        .unwrap();
        token.version = Some(ApiVersion::new("62.0"));

        let refreshed = token
            .renewed(
                TokenResponse::read(&json!({
                    "access_token": "00Dx0000000BV7z!new",
                    "instance_url": "https://example.my.salesforce.com",
                    "id": "https://login.salesforce.com/id/00Dx0000000BV7z/005x00000012Q9P",
                    "token_type": "Bearer",
                    "issued_at": "1278448384422",
                    "signature": "SSSbLO/gBhmmyNUvN18ODBDFYHzakxOMgqYtu+hDPsc="
                }))
                .unwrap(),
            )
            .unwrap();

        assert_eq!(refreshed.access_token(), "00Dx0000000BV7z!new");
        assert_eq!(refreshed.refresh_token(), token.refresh_token());
        assert_eq!(refreshed.api_version(), Some("62.0"));
        assert_eq!(refreshed.login_url(), "https://login.salesforce.com");
    }

    #[test]
    fn an_answer_without_an_access_token_or_an_instance_is_refused() {
        assert!(matches!(
            TokenResponse::read(&json!({ "instance_url": "https://x" })),
            Err(Error::UnreadableAnswer(_))
        ));
        assert!(matches!(
            Token::issued(
                TokenResponse::read(&json!({ "access_token": "a" })).unwrap(),
                "https://login.salesforce.com"
            ),
            Err(Error::UnreadableAnswer(_))
        ));
    }

    #[test]
    fn the_newest_version_wins_whatever_the_order() {
        let versions: Vec<ApiVersion> = serde_json::from_value(json!([
            { "label": "Winter '25", "url": "/services/data/v62.0", "version": "62.0" },
            { "label": "Spring '14", "url": "/services/data/v30.0", "version": "30.0" },
            { "label": "Summer '24", "url": "/services/data/v61.0", "version": "61.0" },
            { "label": "Spring '11", "url": "/services/data/v9.0", "version": "9.0" },
        ]))
        .unwrap();

        assert_eq!(ApiVersion::newest(versions).unwrap().version, "62.0");
    }

    #[test]
    fn tokens_stay_out_of_debug_output() {
        let token = Token::issued(
            TokenResponse::read(&answer()).unwrap(),
            "https://login.salesforce.com",
        )
        .unwrap();
        let printed = format!("{token:?}");

        assert!(!printed.contains("test-access-token"));
        assert!(!printed.contains("test-refresh-token"));
        assert!(printed.contains("example.my.salesforce.com"));
    }
}
