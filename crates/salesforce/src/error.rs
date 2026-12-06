//! What can go wrong, with Salesforce's own error codes where it gave them.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One error Salesforce reported, as its REST API writes it: a code such as
/// `MALFORMED_QUERY` or `REQUIRED_FIELD_MISSING`, a message, and the fields it concerns.
///
/// Most resources name the code `errorCode`; sObject Collections name it `statusCode`. Both
/// are read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ApiError {
    /// Salesforce's code for the error, such as `INVALID_SESSION_ID`.
    #[serde(rename = "errorCode", alias = "statusCode", default)]
    pub error_code: String,
    /// What went wrong, in Salesforce's words.
    #[serde(default)]
    pub message: String,
    /// The fields the error concerns, when it concerns fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
}

impl ApiError {
    /// An error with a code and a message.
    #[must_use]
    pub fn new(error_code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            error_code: error_code.into(),
            message: message.into(),
            fields: Vec::new(),
        }
    }

    /// The same error, about these fields.
    #[must_use]
    pub fn with_fields<S: Into<String>>(mut self, fields: impl IntoIterator<Item = S>) -> Self {
        self.fields = fields.into_iter().map(Into::into).collect();
        self
    }

    /// The errors in a body Salesforce sent with an error status: an array of errors, a single
    /// error, or an object that lists errors under `errors`.
    pub(crate) fn list(body: &Value) -> Vec<Self> {
        let one = |value: &Value| -> Option<Self> {
            let error = Self::deserialize(value).ok()?;
            (!error.error_code.is_empty() || !error.message.is_empty()).then_some(error)
        };

        match body {
            Value::Array(errors) => errors.iter().filter_map(one).collect(),
            Value::Object(object) => match object.get("errors") {
                Some(Value::Array(errors)) => errors.iter().filter_map(one).collect(),
                _ => one(body).into_iter().collect(),
            },
            _ => Vec::new(),
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.error_code.is_empty(), self.message.is_empty()) {
            (false, false) => write!(formatter, "{}: {}", self.error_code, self.message)?,
            (false, true) => formatter.write_str(&self.error_code)?,
            _ => formatter.write_str(&self.message)?,
        }
        if !self.fields.is_empty() {
            write!(formatter, " ({})", self.fields.join(", "))?;
        }
        Ok(())
    }
}

/// Signing in to Salesforce or calling its API failed.
///
/// No message here includes a token, a password or a secret. Returned from a handler with `?`,
/// each variant answers with the status its documentation names, or `500`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, laravel::errors::Status)]
#[non_exhaustive]
pub enum Error {
    /// The service provider isn't registered, or the code runs outside the application, so
    /// there is no configuration to use.
    #[error(
        "The Salesforce configuration isn't loaded. Add `SalesforceServiceProvider` in `with_providers`, and call Salesforce from inside the application: a handler, a job, a command or a test."
    )]
    ProviderNotRegistered,

    /// A setting the flow needs isn't set. It holds the variable to set, such as
    /// `SF_CONSUMER_KEY`.
    #[error("Salesforce can't be used without `{0}`. Set it in your `.env` file.")]
    MissingConfig(&'static str),

    /// A setting is set to something that can't work.
    #[error("The Salesforce configuration is invalid: {0}.")]
    InvalidConfig(String),

    /// The private key of the JWT bearer flow can't be read or used.
    #[error("The private key for Salesforce's JWT bearer flow can't be used: {0}.")]
    InvalidPrivateKey(String),

    /// The web server flow signs in through a browser, so the application can't sign in by
    /// itself: send the person to [`redirect`](crate::redirect) instead.
    #[error(
        "The web server flow signs in through the browser: send the person to `laravel_salesforce::redirect()`, or choose a flow that signs in by itself."
    )]
    SignInThroughBrowser,

    /// No token is stored: nobody has signed in to Salesforce yet, in this session or for the
    /// application. The response is a `401`.
    #[error("Salesforce isn't connected yet. Sign in to Salesforce first.")]
    #[status(401)]
    NotConnected,

    /// Tokens are kept in the session, and this code runs where there is none, such as a route
    /// outside the `web` group, a queued job or a command.
    #[error(
        "Salesforce tokens are kept in the session, and there is no session here. Only routes in the `web` group have one: use `SF_STORAGE=cache` for API routes, queued jobs and commands."
    )]
    NoSession,

    /// The person cancelled signing in at Salesforce. The response is a `403`.
    #[error("Signing in to Salesforce was cancelled.")]
    #[status(403)]
    Denied,

    /// The callback doesn't belong to a sign-in this session started: its state doesn't match,
    /// the sign-in already finished, or Salesforce sent no code. The response is a `403`.
    #[error("The Salesforce sign-in has expired. Please try again.")]
    #[status(403)]
    InvalidState,

    /// Salesforce's OAuth endpoints refused a request, such as signing in with a wrong
    /// password or using a revoked refresh token. The response is a `502`.
    ///
    /// When a flow that signs in by itself is refused, the same credentials aren't tried again
    /// for `SF_LOGIN_RETRY_SECONDS`: calls fail with this error meanwhile, without reaching
    /// Salesforce.
    #[error("Salesforce refused to sign in: {}", oauth_message(error, description.as_deref()))]
    #[status(502)]
    Authentication {
        /// The HTTP status of Salesforce's answer.
        status: u16,
        /// Salesforce's OAuth error code, such as `invalid_grant`.
        error: String,
        /// Salesforce's description of the error, such as `authentication failure`.
        description: Option<String>,
    },

    /// The session expired and couldn't be renewed: the token has no refresh token, or
    /// Salesforce refused it. The stored token is forgotten, so signing in again starts afresh.
    /// The response is a `401`.
    #[error("The Salesforce session expired and couldn't be renewed. Sign in to Salesforce again.")]
    #[status(401)]
    SessionExpired,

    /// Salesforce answered with an error status. `errors` holds the errors it listed, each
    /// with its code, such as `MALFORMED_QUERY`.
    #[error("{}", api_message(*status, errors, body))]
    Api {
        /// The HTTP status of Salesforce's answer.
        status: u16,
        /// The errors Salesforce listed.
        errors: Vec<ApiError>,
        /// The start of the body, when it listed no errors.
        body: String,
    },

    /// An upsert's external ID matches more than one record, so Salesforce didn't know which
    /// to update. It holds the address of each record. The response is a `409`.
    #[error("The external ID matches {} Salesforce records, so none was changed.", matches.len())]
    #[status(409)]
    MultipleMatches {
        /// The address of each record that matches.
        matches: Vec<String>,
    },

    /// A composite or batch request holds more subrequests than Salesforce takes.
    #[error(
        "A Salesforce {kind} request takes at most {limit} subrequests, and this one has {count}."
    )]
    TooManySubrequests {
        /// `composite`, `batch` or `collection`.
        kind: &'static str,
        /// How many Salesforce takes.
        limit: usize,
        /// How many there were.
        count: usize,
    },

    /// Salesforce couldn't be reached. The response is a `502`.
    #[error("Salesforce couldn't be reached at {url}: {reason}")]
    #[status(502)]
    Unreachable {
        /// The address, without its query string.
        url: String,
        /// Why the connection failed.
        reason: String,
    },

    /// Salesforce didn't answer in time. The response is a `504`.
    #[error("Salesforce didn't answer in time at {url}.")]
    #[status(504)]
    TimedOut {
        /// The address, without its query string.
        url: String,
    },

    /// Salesforce answered with something that isn't what its API documents. The response is
    /// a `502`.
    #[error("Salesforce's answer couldn't be read: {0}")]
    #[status(502)]
    UnreadableAnswer(String),

    /// The token couldn't be stored or read back, for instance because the application has no
    /// `APP_KEY` to encrypt it with.
    #[error("The Salesforce token couldn't be stored: {0}")]
    Storage(String),
}

impl Error {
    /// The errors Salesforce listed, when it answered with an error status.
    #[must_use]
    pub fn api_errors(&self) -> &[ApiError] {
        match self {
            Self::Api { errors, .. } => errors,
            _ => &[],
        }
    }

    /// Whether Salesforce reported an error with this code, such as `DUPLICATE_VALUE`.
    #[must_use]
    pub fn has_code(&self, code: &str) -> bool {
        self.api_errors()
            .iter()
            .any(|error| error.error_code == code)
    }

    /// The HTTP status of Salesforce's answer, for errors that come from one.
    #[must_use]
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Api { status, .. } | Self::Authentication { status, .. } => Some(*status),
            Self::MultipleMatches { .. } => Some(300),
            _ => None,
        }
    }

    /// Whether Salesforce answered `404 Not Found`.
    #[must_use]
    pub fn is_not_found(&self) -> bool {
        self.status() == Some(404)
    }

    /// Whether Salesforce refused a sign-in because of the credentials or the grant, such as
    /// with `invalid_grant` or `invalid_client`, rather than failing to answer. Such a refusal
    /// starts the cool-down; a `5xx` answer, a timeout or a lost connection doesn't.
    #[must_use]
    pub fn is_refused_sign_in(&self) -> bool {
        matches!(self, Self::Authentication { status, .. } if *status < 500 && *status != 408)
    }
}

fn oauth_message(error: &str, description: Option<&str>) -> String {
    match description.filter(|description| !description.is_empty()) {
        Some(description) => format!("{error} ({description})"),
        None => error.to_owned(),
    }
}

fn api_message(status: u16, errors: &[ApiError], body: &str) -> String {
    if errors.is_empty() {
        let body = body.trim();
        if body.is_empty() {
            return format!("Salesforce answered HTTP {status}.");
        }
        return format!("Salesforce answered HTTP {status}: {body}");
    }

    let listed: Vec<String> = errors.iter().map(ToString::to_string).collect();
    format!("Salesforce answered HTTP {status}: {}", listed.join("; "))
}

/// The start of a body, for an error message.
pub(crate) fn excerpt(body: &str) -> String {
    const LIMIT: usize = 300;

    let body = body.trim();
    match body.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}...", &body[..end]),
        None => body.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn errors_are_read_from_an_array_an_object_or_a_list() {
        let array = json!([
            { "message": "unexpected token: FORM", "errorCode": "MALFORMED_QUERY" },
            { "message": "Required fields are missing: [LastName]", "errorCode": "REQUIRED_FIELD_MISSING", "fields": ["LastName"] },
        ]);
        let errors = ApiError::list(&array);
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].error_code, "MALFORMED_QUERY");
        assert_eq!(errors[1].fields, ["LastName"]);
        assert_eq!(
            errors[1].to_string(),
            "REQUIRED_FIELD_MISSING: Required fields are missing: [LastName] (LastName)"
        );

        let single =
            json!({ "errorCode": "NOT_FOUND", "message": "The requested resource does not exist" });
        assert_eq!(
            ApiError::list(&single),
            [ApiError::new(
                "NOT_FOUND",
                "The requested resource does not exist"
            )]
        );

        // sObject Collections name the code `statusCode`.
        let listed = json!({ "errors": [{ "statusCode": "INVALID_FIELD", "message": "No such column", "fields": ["Foo"] }] });
        assert_eq!(
            ApiError::list(&listed),
            [ApiError::new("INVALID_FIELD", "No such column").with_fields(["Foo"])]
        );

        assert!(ApiError::list(&json!("Bad_OAuth_Token")).is_empty());
        assert!(ApiError::list(&json!({ "something": "else" })).is_empty());
    }

    #[test]
    fn an_api_error_says_what_salesforce_said() {
        let error = Error::Api {
            status: 400,
            errors: vec![ApiError::new("MALFORMED_QUERY", "unexpected token: FORM")],
            body: String::new(),
        };

        assert_eq!(
            error.to_string(),
            "Salesforce answered HTTP 400: MALFORMED_QUERY: unexpected token: FORM"
        );
        assert!(error.has_code("MALFORMED_QUERY"));
        assert!(!error.has_code("INVALID_FIELD"));
        assert_eq!(error.status(), Some(400));

        let bare = Error::Api {
            status: 503,
            errors: Vec::new(),
            body: "Service Unavailable".to_owned(),
        };
        assert_eq!(
            bare.to_string(),
            "Salesforce answered HTTP 503: Service Unavailable"
        );
    }

    #[test]
    fn an_oauth_error_says_its_code_and_description() {
        let error = Error::Authentication {
            status: 400,
            error: "invalid_grant".to_owned(),
            description: Some("authentication failure".to_owned()),
        };

        assert_eq!(
            error.to_string(),
            "Salesforce refused to sign in: invalid_grant (authentication failure)"
        );
    }

    #[test]
    fn only_a_refusal_of_the_credentials_is_a_refused_sign_in() {
        let refused = |status: u16, error: &str| Error::Authentication {
            status,
            error: error.to_owned(),
            description: None,
        };

        assert!(refused(400, "invalid_grant").is_refused_sign_in());
        assert!(refused(400, "invalid_client_id").is_refused_sign_in());
        assert!(refused(401, "invalid_client").is_refused_sign_in());
        assert!(refused(400, "unsupported_grant_type").is_refused_sign_in());

        assert!(!refused(500, "HTTP 500").is_refused_sign_in());
        assert!(!refused(503, "HTTP 503").is_refused_sign_in());
        assert!(!refused(408, "HTTP 408").is_refused_sign_in());
        assert!(
            !Error::Unreachable {
                url: "https://login.salesforce.com/services/oauth2/token".to_owned(),
                reason: "connection refused".to_owned(),
            }
            .is_refused_sign_in()
        );
        assert!(
            !Error::TimedOut {
                url: "https://login.salesforce.com/services/oauth2/token".to_owned(),
            }
            .is_refused_sign_in()
        );
        assert!(!Error::MissingConfig("SF_USERNAME").is_refused_sign_in());
    }

    #[test]
    fn an_excerpt_is_short() {
        assert_eq!(excerpt("  short  "), "short");
        let long = excerpt(&"é".repeat(400));
        assert_eq!(long.chars().count(), 303);
    }
}
