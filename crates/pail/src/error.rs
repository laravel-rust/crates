/// The `pail` command can't do what was asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// `--level` names something that isn't a log level.
    #[error("`{0}` isn't a log level. Use error, warn, info, debug or trace.")]
    UnknownLevel(String),

    /// The service provider isn't registered, or `PAIL_ENABLED` is `false`.
    #[error(
        "Pail is switched off, so the application isn't sending its logs. Add `PailServiceProvider` in `with_providers`, and check that `PAIL_ENABLED` isn't `false`."
    )]
    Disabled,

    /// The directory the command and the application meet in can't be used.
    #[error("Pail can't use the directory `{directory}`: {reason}.")]
    Directory {
        /// The directory, normally `storage/pail`.
        directory: String,
        /// What the operating system said.
        reason: String,
    },
}
