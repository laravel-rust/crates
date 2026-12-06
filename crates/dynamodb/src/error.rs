//! What can go wrong when talking to DynamoDB.

use laravel::errors::Status;

/// Something DynamoDB refused, or that couldn't be asked of it.
///
/// Returned with `?` from a handler, [`Error::NotFound`] answers `404`,
/// [`Error::ConditionFailed`] answers `409`, [`Error::InvalidCursor`] answers `400`, and
/// everything else `500`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Status)]
#[non_exhaustive]
pub enum Error {
    /// The service provider isn't registered, or the code runs outside the application.
    #[error(
        "DynamoDB isn't set up. Add `DynamoDbServiceProvider` in `with_providers`, and use DynamoDB inside the application: in a handler, a job, a command or a test that takes `app`."
    )]
    NotRegistered,

    /// No connection has this name.
    #[error(
        "There's no DynamoDB connection named `{0}`. Use aws, aws_iam_role, local or test, or add it in `with_config`."
    )]
    UnknownConnection(String),

    /// No credentials could be found to sign requests with.
    #[error("The DynamoDB connection `{connection}` has no credentials: {reason}")]
    Credentials {
        /// The connection's name.
        connection: String,
        /// Where credentials were looked for, and why each place gave none.
        reason: String,
    },

    /// DynamoDB didn't answer: the endpoint couldn't be reached, or the request timed out.
    #[error("DynamoDB at {endpoint} couldn't be reached: {reason}")]
    Unreachable {
        /// The endpoint the request was sent to.
        endpoint: String,
        /// What went wrong.
        reason: String,
    },

    /// DynamoDB answered with an error, such as a `ValidationException`.
    #[error("DynamoDB refused the {operation}: {message} ({code})")]
    Service {
        /// The operation, such as `PutItem`.
        operation: String,
        /// The HTTP status DynamoDB answered with.
        status: u16,
        /// The error's name, such as `ValidationException` or `ResourceNotFoundException`.
        code: String,
        /// DynamoDB's explanation.
        message: String,
    },

    /// The condition of a write wasn't met, so nothing was written.
    #[error("The condition of the {operation} on `{table}` wasn't met, so nothing was written.")]
    #[status(409)]
    ConditionFailed {
        /// The operation, such as `PutItem`.
        operation: String,
        /// The table, with its prefix.
        table: String,
    },

    /// A model that has to exist wasn't found.
    #[error("No {model} matches {key}.")]
    #[status(404)]
    NotFound {
        /// The model's type name.
        model: String,
        /// The key or the query that found nothing.
        key: String,
    },

    /// A value couldn't be turned into a DynamoDB item or attribute.
    #[error("A value couldn't be written as a DynamoDB attribute: {0}")]
    Marshal(String),

    /// An item couldn't be read into the type that was asked for.
    #[error("An item from `{table}` couldn't be read as {target}: {reason}")]
    Unmarshal {
        /// The table the item came from.
        table: String,
        /// The type it was read into.
        target: String,
        /// What didn't fit.
        reason: String,
    },

    /// A key value doesn't fit the table's key.
    #[error("Invalid key for `{table}`: {reason}")]
    InvalidKey {
        /// The table.
        table: String,
        /// What is wrong with the key.
        reason: String,
    },

    /// A cursor that this application didn't make, such as one a client changed.
    #[error("The cursor `{0}` isn't one this application made.")]
    #[status(400)]
    InvalidCursor(String),

    /// A query or a write that can't be sent as it is.
    #[error("Invalid DynamoDB request: {0}")]
    InvalidRequest(String),

    /// DynamoDB's answer couldn't be read.
    #[error("DynamoDB's answer to the {operation} couldn't be read: {reason}")]
    InvalidResponse {
        /// The operation.
        operation: String,
        /// What was wrong with the answer.
        reason: String,
    },

    /// A table didn't become active, or didn't go away, in time.
    #[error("The table `{table}` {what} within {seconds} seconds.")]
    Timeout {
        /// The table.
        table: String,
        /// What was waited for, such as `didn't become active`.
        what: String,
        /// How long was waited.
        seconds: u64,
    },
}

impl Error {
    /// The name of the error DynamoDB answered with, such as `ResourceNotFoundException`.
    /// A failed condition gives `ConditionalCheckFailedException`.
    #[must_use]
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Service { code, .. } => Some(code),
            Self::ConditionFailed { .. } => Some("ConditionalCheckFailedException"),
            _ => None,
        }
    }

    /// Whether the condition of a write wasn't met.
    #[must_use]
    pub fn is_condition_failed(&self) -> bool {
        matches!(self, Self::ConditionFailed { .. })
    }

    /// Whether DynamoDB turned the request away because of too much traffic, after every
    /// retry.
    #[must_use]
    pub fn is_throttled(&self) -> bool {
        self.code().is_some_and(is_throttling)
    }

    /// Whether the table, or the index, doesn't exist.
    #[must_use]
    pub fn is_missing_table(&self) -> bool {
        self.code() == Some("ResourceNotFoundException")
    }
}

/// Error names that mean "too much traffic, try again later".
pub(crate) fn is_throttling(code: &str) -> bool {
    matches!(
        code,
        "ProvisionedThroughputExceededException"
            | "ThrottlingException"
            | "RequestLimitExceeded"
            | "Throttling"
            | "ThrottledException"
            | "TooManyRequestsException"
            | "LimitExceededException"
            | "TransactionInProgressException"
    )
}

pub(crate) fn marshal(error: impl std::fmt::Display) -> Error {
    Error::Marshal(error.to_string())
}
