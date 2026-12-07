use std::path::PathBuf;

/// The errors of this package that aren't the framework's own.
///
/// A query that fails, a model that isn't found and input that fails validation keep the
/// framework's errors, so they answer with the framework's responses: a `404` for a missing
/// model, a `422` for invalid input.
#[derive(Debug, thiserror::Error, laravel::errors::Status)]
#[non_exhaustive]
pub enum Error {
    /// A setting has a value the package can't use.
    #[error("{setting}: {problem}")]
    #[status(500)]
    InvalidSetting {
        /// The variable or field that holds the setting.
        setting: &'static str,
        /// What's wrong with it.
        problem: String,
    },

    /// A generator would overwrite a file that exists. Pass `--force` to overwrite it.
    #[error("`{}` already exists; pass --force to overwrite it", path.display())]
    #[status(500)]
    FileExists {
        /// The file.
        path: PathBuf,
    },

    /// A generator was given a name it can't turn into Rust names.
    #[error("`{name}` can't name a {kind}: {problem}")]
    #[status(500)]
    InvalidName {
        /// The name on the command line.
        name: String,
        /// What the name was for, such as `repository`.
        kind: &'static str,
        /// What's wrong with it.
        problem: String,
    },

    /// A generator couldn't read or write a file.
    #[error("couldn't {action} `{}`: {source}", path.display())]
    #[status(500)]
    Io {
        /// What the generator was doing, such as `write`.
        action: &'static str,
        /// The file.
        path: PathBuf,
        /// The error from the file system.
        source: std::io::Error,
    },

    /// A cached read couldn't be turned back into models.
    #[error("the cached `{key}` isn't a list of models: {source}")]
    #[status(500)]
    CachedValue {
        /// The cache key.
        key: String,
        /// The error from deserializing it.
        source: serde_json::Error,
    },
}
