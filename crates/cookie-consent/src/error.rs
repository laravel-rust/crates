/// A setting has a value the package can't work with.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The named setting is wrong. The application doesn't start until it is fixed.
    #[error("The cookie consent setting `{setting}` is invalid: {problem}.")]
    InvalidSetting {
        /// The environment variable that sets it.
        setting: &'static str,
        /// What is wrong with the value.
        problem: &'static str,
    },
}
