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

    /// `OBSERVE_MODE` is none of the modes.
    #[error("the mode `{0}` isn't one of `standalone`, `record` and `dashboard`")]
    InvalidMode(String),

    /// `OBSERVE_PROPAGATE` is none of its values.
    #[error("`OBSERVE_PROPAGATE` is `{0}`: it must be `true`, `false` or `outgoing`")]
    InvalidPropagate(String),

    /// Both `OBSERVE_DATABASE_URL` and `OBSERVE_DB_CONNECTION` are set.
    #[error(
        "`OBSERVE_DATABASE_URL` and `OBSERVE_DB_CONNECTION` both say where the data is kept: set one of them"
    )]
    TwoStores,

    /// `OBSERVE_DATABASE_URL` is set to nothing.
    #[error("`OBSERVE_DATABASE_URL` is empty: give it the URL of a database, or remove it")]
    InvalidDatabaseUrl,
}
