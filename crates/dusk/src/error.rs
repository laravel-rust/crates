//! What can go wrong while serving the application or driving Chrome.

use std::path::PathBuf;

/// An error from Dusk.
///
/// Browser steps and assertions panic with this error's message and the line of your test
/// that added the step. Functions that set Dusk up, such as [`chrome_binary`](crate::chrome_binary),
/// return it.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Chrome or Chromium isn't installed where Dusk looks for it.
    #[error(
        "Dusk couldn't find Chrome. It looked for {searched}. Install Google Chrome or Chromium, or set DUSK_CHROME_BINARY to its executable"
    )]
    ChromeNotFound {
        /// The places Dusk looked in, as a sentence.
        searched: String,
    },
    /// `DUSK_CHROME_BINARY` names a file that doesn't exist.
    #[error("DUSK_CHROME_BINARY is `{0}`, which doesn't exist")]
    ChromeMissing(PathBuf),
    /// Chrome didn't start, or didn't open its DevTools connection.
    #[error("Chrome didn't start: {0}")]
    Launch(String),
    /// The application couldn't be served.
    #[error("Dusk couldn't serve the application: {0}")]
    Serve(String),
    /// Chrome answered a DevTools command with an error, or didn't answer.
    #[error("Chrome failed: {0}")]
    Chrome(String),
    /// A step or an assertion failed. The message says what was expected.
    #[error("{0}")]
    Failed(String),
}

impl Error {
    pub(crate) fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }
}

impl From<chromiumoxide::error::CdpError> for Error {
    fn from(error: chromiumoxide::error::CdpError) -> Self {
        Self::Chrome(error.to_string())
    }
}

/// The result of Dusk's own functions.
pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;
