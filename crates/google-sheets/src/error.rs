//! What can go wrong, with Google's own error where it gave one.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One entry of the `errors` list that some Google APIs, such as Drive, add to an error.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ErrorItem {
    /// The error's domain, such as `global` or `usageLimits`.
    #[serde(default)]
    pub domain: String,
    /// The error's reason, such as `notFound` or `userRateLimitExceeded`.
    #[serde(default)]
    pub reason: String,
    /// What went wrong, in Google's words.
    #[serde(default)]
    pub message: String,
    /// The part of the request the error is about, such as `q` or `fileId`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// What kind of part `location` names, such as `parameter`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_type: Option<String>,
}

/// An error Google's API answered with, as it writes it:
///
/// ```json
/// { "error": { "code": 429, "message": "Quota exceeded for quota metric 'Read requests' ...",
///   "status": "RESOURCE_EXHAUSTED",
///   "details": [{ "@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "RATE_LIMIT_EXCEEDED" }] } }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GoogleError {
    /// The HTTP status, such as `404`.
    pub code: u16,
    /// Google's name for the status, such as `NOT_FOUND`, `PERMISSION_DENIED` or
    /// `RESOURCE_EXHAUSTED`. Drive's errors have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// The reason Google gave, such as `RATE_LIMIT_EXCEEDED` or `ACCESS_TOKEN_SCOPE_INSUFFICIENT`
    /// from the error's details, or `notFound` from Drive's `errors` list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What went wrong, in Google's words.
    #[serde(default)]
    pub message: String,
    /// The `errors` list, when Google sent one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<ErrorItem>,
    /// The `details` list, when Google sent one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<Value>,
}

impl GoogleError {
    /// An error with this HTTP status, status name and message, such as
    /// `GoogleError::new(404, "NOT_FOUND", "Requested entity was not found.")`.
    #[must_use]
    pub fn new(code: u16, status: impl Into<String>, message: impl Into<String>) -> Self {
        let status = status.into();
        Self {
            code,
            status: (!status.is_empty()).then_some(status),
            reason: None,
            message: message.into(),
            errors: Vec::new(),
            details: Vec::new(),
        }
    }

    /// The same error, with this reason.
    #[must_use]
    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// The error in an answer with an error status. A body that isn't Google's error JSON gives an
    /// error with the start of the body as its message.
    pub(crate) fn from_body(code: u16, body: &str) -> Self {
        let parsed = serde_json::from_str::<Value>(body).ok();
        let error = parsed.as_ref().and_then(|body| match body {
            // A few endpoints wrap the error in an array.
            Value::Array(items) => items.first().and_then(|item| item.get("error")),
            _ => body.get("error"),
        });

        let Some(error) = error.filter(|error| error.is_object()) else {
            let text = excerpt(body);
            return Self {
                code,
                status: None,
                reason: None,
                message: if text.is_empty() {
                    default_message(code).to_owned()
                } else {
                    text
                },
                errors: Vec::new(),
                details: Vec::new(),
            };
        };

        let errors: Vec<ErrorItem> = error
            .get("errors")
            .and_then(|errors| serde_json::from_value(errors.clone()).ok())
            .unwrap_or_default();
        let details: Vec<Value> = error
            .get("details")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        // The reason of a `google.rpc.ErrorInfo` detail, or else of the first listed error.
        let reason = details
            .iter()
            .filter(|detail| {
                detail["@type"]
                    .as_str()
                    .is_some_and(|kind| kind.ends_with("google.rpc.ErrorInfo"))
            })
            .find_map(|detail| detail["reason"].as_str())
            .or_else(|| {
                errors
                    .iter()
                    .map(|item| item.reason.as_str())
                    .find(|reason| !reason.is_empty())
            })
            .map(str::to_owned);

        let message = error["message"]
            .as_str()
            .filter(|message| !message.is_empty())
            .map(str::to_owned)
            .or_else(|| errors.first().map(|item| item.message.clone()))
            .unwrap_or_else(|| default_message(code).to_owned());

        Self {
            code: error["code"]
                .as_u64()
                .and_then(|code| u16::try_from(code).ok())
                .filter(|given| *given >= 400)
                .unwrap_or(code),
            status: error["status"]
                .as_str()
                .filter(|status| !status.is_empty())
                .map(str::to_owned),
            reason,
            message,
            errors,
            details,
        }
    }

    /// Whether Google asks to try again later: a `429`, a `408`, a `5xx`, or a `403` that says a
    /// rate limit was hit, as Drive answers.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        matches!(self.code, 408 | 429 | 500..=599) || (self.code == 403 && self.is_rate_limit())
    }

    /// Whether the error says a quota or rate limit was hit.
    #[must_use]
    pub fn is_rate_limit(&self) -> bool {
        self.code == 429
            || self.status.as_deref() == Some("RESOURCE_EXHAUSTED")
            || self.reason.as_deref().is_some_and(|reason| {
                matches!(
                    reason,
                    "rateLimitExceeded"
                        | "userRateLimitExceeded"
                        | "RATE_LIMIT_EXCEEDED"
                        | "RESOURCE_EXHAUSTED"
                )
            })
    }
}

impl fmt::Display for GoogleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Google answered HTTP {}", self.code)?;
        if let Some(status) = &self.status {
            write!(formatter, " {status}")?;
        }
        if let Some(reason) = self
            .reason
            .as_deref()
            .filter(|reason| Some(*reason) != self.status.as_deref())
        {
            write!(formatter, " ({reason})")?;
        }
        write!(formatter, ": {}", self.message)
    }
}

fn default_message(code: u16) -> &'static str {
    match code {
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        409 => "Conflict",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "no message",
    }
}

/// Reading or writing a spreadsheet failed.
///
/// No message here includes a token, a private key, a secret or an API key. Returned from a
/// handler with `?`, each variant answers with the status its documentation names, or `500`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, laravel::errors::Status)]
#[non_exhaustive]
pub enum Error {
    /// The service provider isn't registered, or the code runs outside the application, so there
    /// is no configuration to use.
    #[error(
        "The Google Sheets configuration isn't loaded. Add `SheetsServiceProvider` in `with_providers`, and call Google Sheets from inside the application: a handler, a job, a command or a test."
    )]
    ProviderNotRegistered,

    /// There is nothing to sign in to Google with: no token was given, the service account isn't
    /// enabled and no API key is set. It says what to set.
    #[error("Google Sheets has no credentials to call Google with: {0}")]
    MissingCredentials(String),

    /// A setting is set to something that can't work.
    #[error("The Google Sheets configuration is invalid: {0}")]
    InvalidConfig(String),

    /// The service account's key can't be read or used.
    #[error("The Google service account key can't be used: {0}")]
    InvalidServiceAccount(String),

    /// Google's API answered with an error, after the retries the configuration allows. It holds
    /// Google's HTTP status, its status name, its reason and its message.
    #[error("{0}")]
    Google(Box<GoogleError>),

    /// Google's token endpoint refused to issue a token, such as for a service account key that
    /// was deleted (`invalid_grant`) or a refresh token the user revoked. The response is a `502`.
    #[error("Google refused to issue an access token: {}", oauth_message(error, description.as_deref()))]
    #[status(502)]
    Authentication {
        /// The HTTP status of Google's answer.
        status: u16,
        /// Google's OAuth error code, such as `invalid_grant`.
        error: String,
        /// Google's description of the error, such as `Invalid JWT Signature.`.
        description: Option<String>,
    },

    /// No spreadsheet with this title was found in Google Drive. The response is a `404`.
    #[error("No spreadsheet titled `{title}` was found in Google Drive.")]
    #[status(404)]
    SpreadsheetNotFound {
        /// The title looked for.
        title: String,
    },

    /// The spreadsheet has no sheet with this title or ID. The response is a `404`.
    #[error("The spreadsheet `{spreadsheet_id}` has no sheet {sheet}.")]
    #[status(404)]
    SheetNotFound {
        /// The spreadsheet's ID.
        spreadsheet_id: String,
        /// The sheet looked for: its title in quotes, or its ID.
        sheet: String,
    },

    /// The values to write aren't rows of cells, or name a column the sheet's header row doesn't
    /// have.
    #[error("The values can't be written: {0}")]
    InvalidValues(String),

    /// Google couldn't be reached. The response is a `502`.
    #[error("Google couldn't be reached at {url}: {reason}")]
    #[status(502)]
    Unreachable {
        /// The address, without its query string.
        url: String,
        /// Why the connection failed.
        reason: String,
    },

    /// Google didn't answer within `GOOGLE_TIMEOUT`. The response is a `504`.
    #[error("Google didn't answer in time at {url}.")]
    #[status(504)]
    TimedOut {
        /// The address, without its query string.
        url: String,
    },

    /// Google answered with something that isn't what its API documents. The response is a
    /// `502`.
    #[error("Google's answer couldn't be read: {0}")]
    #[status(502)]
    UnreadableAnswer(String),
}

impl Error {
    /// The error Google's API answered with, when it answered with one.
    #[must_use]
    pub fn google(&self) -> Option<&GoogleError> {
        match self {
            Self::Google(error) => Some(&**error),
            _ => None,
        }
    }

    /// The HTTP status of Google's answer, for errors that come from one.
    #[must_use]
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Google(error) => Some(error.code),
            Self::Authentication { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// Google's reason for the error, such as `RATE_LIMIT_EXCEEDED` or `notFound`.
    #[must_use]
    pub fn reason(&self) -> Option<&str> {
        self.google().and_then(|error| error.reason.as_deref())
    }

    /// Whether the spreadsheet, the sheet or the range wasn't found: Google answered `404`, or a
    /// title matched nothing.
    #[must_use]
    pub fn is_not_found(&self) -> bool {
        matches!(
            self,
            Self::SpreadsheetNotFound { .. } | Self::SheetNotFound { .. }
        ) || self.status() == Some(404)
    }

    /// Whether Google refused because the credentials may not do this, such as a spreadsheet
    /// that isn't shared with the service account: Google answered `403` for another reason
    /// than a rate limit.
    #[must_use]
    pub fn is_permission_denied(&self) -> bool {
        self.google()
            .is_some_and(|error| error.code == 403 && !error.is_rate_limit())
    }

    /// Whether Google said a quota or rate limit was hit, and the retries didn't get past it.
    #[must_use]
    pub fn is_rate_limited(&self) -> bool {
        self.google().is_some_and(GoogleError::is_rate_limit)
    }
}

fn oauth_message(error: &str, description: Option<&str>) -> String {
    match description.filter(|description| !description.is_empty()) {
        Some(description) => format!("{error} ({description})"),
        None => error.to_owned(),
    }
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
    fn a_sheets_error_names_its_status_and_reason() {
        let body = json!({
            "error": {
                "code": 429,
                "message": "Quota exceeded for quota metric 'Read requests' and limit 'Read requests per minute per user' of service 'sheets.googleapis.com'.",
                "status": "RESOURCE_EXHAUSTED",
                "details": [
                    {
                        "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                        "reason": "RATE_LIMIT_EXCEEDED",
                        "domain": "googleapis.com",
                        "metadata": { "service": "sheets.googleapis.com" }
                    }
                ]
            }
        });

        let error = GoogleError::from_body(429, &body.to_string());

        assert_eq!(error.code, 429);
        assert_eq!(error.status.as_deref(), Some("RESOURCE_EXHAUSTED"));
        assert_eq!(error.reason.as_deref(), Some("RATE_LIMIT_EXCEEDED"));
        assert!(error.is_retryable());
        assert!(error.is_rate_limit());
        assert!(error.to_string().starts_with(
            "Google answered HTTP 429 RESOURCE_EXHAUSTED (RATE_LIMIT_EXCEEDED): Quota exceeded"
        ));
    }

    #[test]
    fn a_drive_error_takes_its_reason_from_the_errors_list() {
        let body = json!({
            "error": {
                "code": 403,
                "message": "User Rate Limit Exceeded",
                "errors": [
                    { "domain": "usageLimits", "reason": "userRateLimitExceeded", "message": "User Rate Limit Exceeded" }
                ]
            }
        });

        let error = GoogleError::from_body(403, &body.to_string());

        assert_eq!(error.reason.as_deref(), Some("userRateLimitExceeded"));
        assert_eq!(error.errors[0].domain, "usageLimits");
        assert!(error.is_retryable());
        assert_eq!(
            error.to_string(),
            "Google answered HTTP 403 (userRateLimitExceeded): User Rate Limit Exceeded"
        );
    }

    #[test]
    fn only_the_answers_google_asks_to_retry_are_retryable() {
        let error = |code: u16, status: &str| GoogleError::new(code, status, "message");

        for code in [408, 429, 500, 502, 503, 504] {
            assert!(error(code, "").is_retryable(), "{code}");
        }
        for code in [400, 401, 404, 409] {
            assert!(!error(code, "").is_retryable(), "{code}");
        }
        assert!(!error(403, "PERMISSION_DENIED").is_retryable());
        assert!(
            error(403, "PERMISSION_DENIED")
                .with_reason("rateLimitExceeded")
                .is_retryable()
        );
    }

    #[test]
    fn a_body_that_isnt_googles_json_is_kept_as_the_message() {
        let error = GoogleError::from_body(502, "<html>Bad Gateway</html>");
        assert_eq!(error.message, "<html>Bad Gateway</html>");
        assert_eq!(error.status, None);

        let empty = GoogleError::from_body(503, "");
        assert_eq!(empty.message, "Service Unavailable");
        assert_eq!(
            empty.to_string(),
            "Google answered HTTP 503: Service Unavailable"
        );
    }

    #[test]
    fn the_crate_error_says_what_kind_of_failure_it_was() {
        let not_found = Error::Google(Box::new(GoogleError::new(
            404,
            "NOT_FOUND",
            "Requested entity was not found.",
        )));
        assert!(not_found.is_not_found());
        assert_eq!(not_found.status(), Some(404));
        assert_eq!(
            not_found.to_string(),
            "Google answered HTTP 404 NOT_FOUND: Requested entity was not found."
        );

        let denied = Error::Google(Box::new(GoogleError::new(
            403,
            "PERMISSION_DENIED",
            "The caller does not have permission",
        )));
        assert!(denied.is_permission_denied());
        assert!(!denied.is_rate_limited());

        let refused = Error::Authentication {
            status: 400,
            error: "invalid_grant".to_owned(),
            description: Some("Invalid JWT Signature.".to_owned()),
        };
        assert_eq!(
            refused.to_string(),
            "Google refused to issue an access token: invalid_grant (Invalid JWT Signature.)"
        );
        assert!(
            Error::SheetNotFound {
                spreadsheet_id: "abc".to_owned(),
                sheet: "`Users`".to_owned()
            }
            .is_not_found()
        );
    }

    #[test]
    fn an_excerpt_is_short() {
        assert_eq!(excerpt("  short  "), "short");
        assert_eq!(excerpt(&"é".repeat(400)).chars().count(), 303);
    }
}
