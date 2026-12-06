use thiserror::Error;

/// What can be wrong with the package's settings.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum Error {
    /// `OBSERVE_PATH` is not a path the dashboard can be served at.
    #[error(
        "the dashboard path `{0}` isn't valid: it must start with `/`, name at least one segment, and contain only letters, digits, `-`, `_` and `/`"
    )]
    InvalidPath(String),

    /// `OBSERVE_SAMPLE_RATE` is outside the range from 0 to 1.
    #[error("the sample rate `{0}` isn't valid: it must be between 0 and 1")]
    InvalidSampleRate(String),

    /// `OBSERVE_FLUSH_SECONDS` is zero or too large.
    #[error("the flush interval of {0} seconds isn't valid: it must be between 1 and 300")]
    InvalidFlushInterval(u64),

    /// `OBSERVE_APPLICATION` is empty or too long.
    #[error("the application name `{0}` isn't valid: it must have between 1 and 64 characters")]
    InvalidApplication(String),

    /// `OBSERVE_TOKEN` is too short to protect the dashboard.
    #[error("the access token is too short: use at least 16 characters")]
    WeakToken,
}
