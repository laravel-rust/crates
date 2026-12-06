use laravel::config::Env;

use crate::{Error, Library};

/// The settings of the package.
///
/// [`ChartsServiceProvider`](crate::ChartsServiceProvider) reads them from the environment.
/// Change them in your application's `with_config` callback:
///
/// ```
/// use laravel_charts::ChartsConfig;
///
/// let mut config = ChartsConfig::default();
/// assert_eq!(config.default_library, "chartjs");
///
/// config.default_library = "echarts".to_owned();
/// assert!(config.library().is_ok());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartsConfig {
    /// The library `make:chart` uses when it is given none: the key of a
    /// [`Library`], such as `chartjs`. Read from `CHARTS_DEFAULT_LIBRARY`.
    pub default_library: String,
}

impl Default for ChartsConfig {
    fn default() -> Self {
        Self {
            default_library: Library::ChartJs.key().to_owned(),
        }
    }
}

impl ChartsConfig {
    /// Reads the settings from the environment.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();

        Self {
            default_library: env
                .get::<String>("CHARTS_DEFAULT_LIBRARY")
                .map(|library| library.trim().to_owned())
                .filter(|library| !library.is_empty())
                .unwrap_or(defaults.default_library),
        }
    }

    /// The default library.
    ///
    /// # Errors
    ///
    /// Fails when `default_library` isn't the key of a supported library.
    pub fn library(&self) -> Result<Library, Error> {
        self.default_library.parse()
    }
}
