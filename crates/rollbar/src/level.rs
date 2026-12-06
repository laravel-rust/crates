//! Rollbar's severity levels.

use std::fmt;
use std::str::FromStr;

/// How severe an item is. Rollbar shows the level of an item's first occurrence, and lets you
/// filter and alert by it.
///
/// Levels compare by severity, so `Level::Critical > Level::Error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Debugging detail.
    Debug,
    /// Something worth knowing that went as expected.
    Info,
    /// Something unexpected that the application got past.
    Warning,
    /// Something failed. Errors Laravel reports have this level.
    Error,
    /// Something failed badly. Panics have this level.
    Critical,
}

impl Level {
    /// The level as Rollbar writes it: `critical`, `error`, `warning`, `info` or `debug`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Critical => "critical",
        }
    }

    /// The level of a message logged with `tracing`.
    pub(crate) fn of_log(level: tracing::Level) -> Self {
        match level {
            tracing::Level::ERROR => Self::Error,
            tracing::Level::WARN => Self::Warning,
            tracing::Level::INFO => Self::Info,
            _ => Self::Debug,
        }
    }

    /// The least verbose `tracing` level whose messages have this level or a more severe one.
    pub(crate) const fn as_log(self) -> tracing::Level {
        match self {
            Self::Critical | Self::Error => tracing::Level::ERROR,
            Self::Warning => tracing::Level::WARN,
            Self::Info => tracing::Level::INFO,
            Self::Debug => tracing::Level::TRACE,
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Text that isn't one of Rollbar's levels.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("use critical, error, warning, info or debug")]
pub struct UnknownLevel;

impl FromStr for Level {
    type Err = UnknownLevel;

    /// Reads Rollbar's levels, and the PHP log levels the PHP package accepts: `emergency` and
    /// `alert` are `critical`, `notice` is `info`, and `warn` is `warning`.
    fn from_str(level: &str) -> Result<Self, Self::Err> {
        Ok(match level.trim().to_lowercase().as_str() {
            "critical" | "emergency" | "alert" => Self::Critical,
            "error" => Self::Error,
            "warning" | "warn" => Self::Warning,
            "info" | "notice" => Self::Info,
            "debug" | "trace" => Self::Debug,
            _ => return Err(UnknownLevel),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_compare_by_severity() {
        assert!(Level::Critical > Level::Error);
        assert!(Level::Error > Level::Warning);
        assert!(Level::Warning > Level::Info);
        assert!(Level::Info > Level::Debug);
    }

    #[test]
    fn rollbars_and_phps_level_names_are_read() {
        assert_eq!("critical".parse(), Ok(Level::Critical));
        assert_eq!("Emergency".parse(), Ok(Level::Critical));
        assert_eq!("alert".parse(), Ok(Level::Critical));
        assert_eq!("error".parse(), Ok(Level::Error));
        assert_eq!(" warning ".parse(), Ok(Level::Warning));
        assert_eq!("warn".parse(), Ok(Level::Warning));
        assert_eq!("notice".parse(), Ok(Level::Info));
        assert_eq!("info".parse(), Ok(Level::Info));
        assert_eq!("debug".parse(), Ok(Level::Debug));
        assert_eq!("loud".parse::<Level>(), Err(UnknownLevel));
    }

    #[test]
    fn logged_messages_have_the_level_of_their_tracing_level() {
        assert_eq!(Level::of_log(tracing::Level::ERROR), Level::Error);
        assert_eq!(Level::of_log(tracing::Level::WARN), Level::Warning);
        assert_eq!(Level::of_log(tracing::Level::INFO), Level::Info);
        assert_eq!(Level::of_log(tracing::Level::DEBUG), Level::Debug);
        assert_eq!(Level::of_log(tracing::Level::TRACE), Level::Debug);

        assert_eq!(Level::Critical.as_log(), tracing::Level::ERROR);
        assert_eq!(Level::Warning.as_log(), tracing::Level::WARN);
        assert_eq!(Level::Debug.as_log(), tracing::Level::TRACE);
    }
}
