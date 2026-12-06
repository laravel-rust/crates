use laravel::config::Env;

/// Whether the application sends its logs to `pail` commands.
///
/// [`PailServiceProvider`](crate::PailServiceProvider) reads it from the environment. Change
/// it in your application's `with_config` callback:
///
/// ```
/// use laravel_pail::PailConfig;
///
/// let mut config = PailConfig::default();
/// assert!(config.enabled);
///
/// config.enabled = false;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PailConfig {
    /// Whether the application passes its log messages on while a `pail` command is running.
    pub enabled: bool,
}

impl Default for PailConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl PailConfig {
    /// Read `PAIL_ENABLED`, which is `true` unless set.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        Self {
            enabled: env.get::<bool>("PAIL_ENABLED").unwrap_or(true),
        }
    }
}
