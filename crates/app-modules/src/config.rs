//! [`ModulesConfig`]: where modules live and which locale their translations use.

use std::path::{Path, PathBuf};

use laravel::config::Env;
use laravel::config::app::App;

/// Where modules, their statuses and the published stubs are, and the locale translations use.
///
/// [`ModulesServiceProvider`](crate::ModulesServiceProvider) reads it from the environment.
/// Relative paths are relative to the application's directory. Change it in your application's
/// `with_config` callback:
///
/// ```
/// use laravel_app_modules::ModulesConfig;
///
/// laravel::Application::configure().with_config(|config, _| {
///     let modules = config.section_mut::<ModulesConfig>();
///     modules.path = modules.path.with_file_name("packages");
///     modules.fallback_locale = "fr".to_owned();
/// });
/// ```
///
/// The statuses file is the exception: the application reads it while it starts, before
/// `with_config` runs, so set it with `MODULES_STATUSES_FILE`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModulesConfig {
    /// The file the default activator keeps statuses in. `MODULES_STATUSES_FILE`, default
    /// `modules_statuses.json`.
    pub statuses_file: PathBuf,

    /// The directory `module:make` creates modules in. `MODULES_PATH`, default `modules`.
    pub path: PathBuf,

    /// The directory of the stubs `module:publish-stubs` copies, which the generators use in place
    /// of their own. `MODULES_STUBS_PATH`, default `stubs/modules`.
    pub stubs_path: PathBuf,

    /// The file `module:use` keeps the module name in, `storage/app/modules/modules.used`.
    pub used_file: PathBuf,

    /// The locale translations use while nothing has chosen another one with
    /// `laravel::lang::set_locale`. `APP_LOCALE`, default `en`, as Laravel's own.
    pub locale: String,

    /// The locale a missing translation falls back to. `APP_FALLBACK_LOCALE`, default `en`.
    pub fallback_locale: String,
}

impl ModulesConfig {
    /// Read the variables, resolving relative paths against the application's directory.
    #[must_use]
    pub fn from_env(env: &Env, app: &App) -> Self {
        let base = &app.base_path;
        let path = |key: &str, default: &str| {
            let value = env
                .get::<String>(key)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| default.to_owned());
            resolve(base, &value)
        };
        let locale = |key: &str| {
            env.get::<String>(key)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "en".to_owned())
        };

        Self {
            statuses_file: path("MODULES_STATUSES_FILE", "modules_statuses.json"),
            path: path("MODULES_PATH", "modules"),
            stubs_path: path("MODULES_STUBS_PATH", "stubs/modules"),
            used_file: base.join("storage/app/modules/modules.used"),
            locale: locale("APP_LOCALE"),
            fallback_locale: locale("APP_FALLBACK_LOCALE"),
        }
    }
}

fn resolve(base: &Path, value: &str) -> PathBuf {
    let path = Path::new(value);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_resolve_against_the_application_directory() {
        let env = Env::from_iter([
            ("APP_BASE_PATH", "/srv/app"),
            ("MODULES_PATH", "packages"),
            ("MODULES_STATUSES_FILE", "/etc/app/modules.json"),
            ("APP_LOCALE", "fr"),
        ]);
        let app = laravel::config::Config::from_env(&env).app;
        let config = ModulesConfig::from_env(&env, &app);

        assert_eq!(config.path, Path::new("/srv/app/packages"));
        assert_eq!(config.statuses_file, Path::new("/etc/app/modules.json"));
        assert_eq!(config.stubs_path, Path::new("/srv/app/stubs/modules"));
        assert_eq!(
            config.used_file,
            Path::new("/srv/app/storage/app/modules/modules.used")
        );
        assert_eq!(config.locale, "fr");
        assert_eq!(config.fallback_locale, "en");
    }
}
