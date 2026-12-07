//! What the page logged to its console.

use serde::Serialize;

/// How serious a console message is, as Chrome's browser log names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Level {
    /// `console.error`, an uncaught exception, or a resource that failed to load.
    Severe,
    /// `console.warn`, and Chrome's own warnings.
    Warning,
    /// `console.log` and `console.info`.
    Info,
    /// `console.debug`.
    Debug,
}

/// A message from the page's console: what `console.log` and friends wrote, uncaught
/// JavaScript errors, and resources that failed to load.
///
/// Saved console logs hold these as JSON, as Dusk's do:
/// `{"level": "SEVERE", "message": "...", "source": "javascript", "timestamp": 1765084415123}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ConsoleMessage {
    /// How serious the message is.
    pub level: Level,
    /// The message's text.
    pub message: String,
    /// Where it came from: `console-api`, `javascript` for uncaught errors, `network`, and
    /// Chrome's other log sources.
    pub source: String,
    /// When it was logged, in milliseconds since the Unix epoch.
    pub timestamp: i64,
}

impl ConsoleMessage {
    /// Whether the message reports an error.
    #[must_use]
    pub fn is_error(&self) -> bool {
        self.level == Level::Severe
    }
}
