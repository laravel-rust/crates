//! The package's settings.

use std::time::Duration;

use laravel::config::Env;

use crate::Error;

/// The package's settings, which [`PostgresServiceProvider`](crate::PostgresServiceProvider)
/// reads from the environment. Change them in your application's `with_config` callback:
///
/// ```
/// use std::time::Duration;
///
/// use laravel_postgresql_enhanced::PostgresConfig;
///
/// let mut config = PostgresConfig::default();
/// assert_eq!(config.zero_downtime_timeout, Duration::from_secs(1));
///
/// config.zero_downtime_timeout = Duration::from_secs(5);
/// config.zero_downtime_lock_timeout = Some(Duration::from_millis(500));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PostgresConfig {
    /// How long a [zero-downtime migration](crate::zero_downtime) may run, as a whole and per
    /// statement.
    pub zero_downtime_timeout: Duration,

    /// How long a statement of a zero-downtime migration may wait for a lock. `None` waits as
    /// long as the timeout.
    pub zero_downtime_lock_timeout: Option<Duration>,
}

impl Default for PostgresConfig {
    fn default() -> Self {
        Self {
            zero_downtime_timeout: Duration::from_secs(1),
            zero_downtime_lock_timeout: None,
        }
    }
}

/// A number of seconds from the environment, `Some(Duration::ZERO)` when it isn't a positive
/// number, so that [`PostgresConfig::validate`] reports it.
fn seconds(env: &Env, key: &str) -> Option<Duration> {
    let seconds = env.get::<f64>(key)?;
    Some(if seconds.is_finite() && seconds > 0.0 {
        Duration::from_secs_f64(seconds)
    } else {
        Duration::ZERO
    })
}

impl PostgresConfig {
    /// Read the `POSTGRES_*` variables. A variable that isn't set keeps its default.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();
        Self {
            zero_downtime_timeout: seconds(env, "POSTGRES_ZERO_DOWNTIME_TIMEOUT")
                .unwrap_or(defaults.zero_downtime_timeout),
            zero_downtime_lock_timeout: seconds(env, "POSTGRES_ZERO_DOWNTIME_LOCK_TIMEOUT"),
        }
    }

    /// Check the settings, which the service provider does when the application boots.
    ///
    /// # Errors
    ///
    /// Fails when a timeout isn't longer than zero.
    pub fn validate(&self) -> Result<(), Error> {
        if self.zero_downtime_timeout.is_zero() {
            return Err(Error::invalid(
                "POSTGRES_ZERO_DOWNTIME_TIMEOUT must be a number of seconds greater than zero, such as 1 or 0.5.",
            ));
        }
        if self
            .zero_downtime_lock_timeout
            .is_some_and(|timeout| timeout.is_zero())
        {
            return Err(Error::invalid(
                "POSTGRES_ZERO_DOWNTIME_LOCK_TIMEOUT must be a number of seconds greater than zero, such as 0.5.",
            ));
        }
        Ok(())
    }

    /// The application's settings, or the defaults outside an application or without the
    /// provider.
    pub(crate) fn current() -> Self {
        if laravel::context::Context::current().is_none() {
            return Self::default();
        }
        laravel::config().get::<Self>().cloned().unwrap_or_default()
    }
}
