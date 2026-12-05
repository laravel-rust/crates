/// A short URL couldn't be made, or the package isn't set up.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The service provider isn't registered, so there is no configuration to work with.
    #[error(
        "The short URL configuration isn't loaded. Add `ShortUrlServiceProvider` in `with_providers`."
    )]
    ProviderNotRegistered,

    /// The destination doesn't start with one of the allowed schemes.
    #[error("The destination URL must begin with one of: {}.", allowed.join(", "))]
    DisallowedDestination {
        /// The schemes the configuration allows, such as `https://`.
        allowed: Vec<String>,
    },

    /// The destination has a scheme and nothing after it.
    #[error("The destination URL has no host.")]
    EmptyDestination,

    /// The status isn't one a browser follows to another address.
    #[error("{0} isn't a redirect status. Use 301, 302, 303, 307 or 308.")]
    InvalidStatusCode(u16),

    /// The activation time has already passed.
    #[error("The activation time must not be in the past.")]
    ActivationInPast,

    /// The deactivation time has already passed.
    #[error("The deactivation time must not be in the past.")]
    DeactivationInPast,

    /// The short URL would stop working before it starts.
    #[error("The deactivation time must not be before the activation time.")]
    DeactivationBeforeActivation,

    /// Another short URL already has this key.
    #[error("A short URL with the key `{0}` already exists.")]
    KeyTaken(String),

    /// The key can't be part of a URL as it is.
    #[error(
        "`{0}` can't be a short URL key. Use 1 to 191 letters, digits, `-`, `_`, `.` or `~`, and not only dots."
    )]
    InvalidKey(String),

    /// No unused key was found, which means nearly every key of this length is taken.
    #[error("No free key was found. Raise `SHORT_URL_KEY_LENGTH`.")]
    NoFreeKey,

    /// A setting has a value the package can't work with.
    #[error("The short URL setting `{setting}` is invalid: {problem}.")]
    InvalidSetting {
        /// The environment variable that sets it.
        setting: &'static str,
        /// What is wrong with the value.
        problem: String,
    },
}
