//! The `module:*` commands.

mod database;
mod generate;
mod make;
mod manage;
mod stubs;

use std::path::PathBuf;

use laravel::console::{Console, clap};

use crate::registry::{ModuleInfo, Registry};
use crate::{Error, ModulesConfig};

/// The order of modules a command selects with `--all`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Direction {
    /// Lowest priority first.
    Asc,
    /// Highest priority first.
    Desc,
}

/// What every command reads: the modules, the settings, and the application's directory.
pub(crate) struct Setup {
    pub registry: Registry,
    pub config: ModulesConfig,
    pub base: PathBuf,
}

impl Setup {
    pub fn load() -> Result<Self, Error> {
        let config = laravel::config();
        let registry = config.get::<Registry>().cloned().ok_or_else(|| {
            Error::Scaffold(
                "The modules aren't registered. Add `.with_modules(..)` to src/app.rs.".to_owned(),
            )
        })?;
        let mut settings = config.section::<ModulesConfig>().clone();
        settings.path = crate::scaffold::absolute(&settings.path);

        Ok(Self {
            registry,
            config: settings,
            base: crate::scaffold::absolute(&config.app.base_path),
        })
    }

    /// The modules a command named, or every module with `--all`, in priority order. A command
    /// that changes the database only works on enabled modules.
    pub fn select(
        &self,
        names: &[String],
        all: bool,
        enabled_only: bool,
        direction: Direction,
    ) -> Result<Vec<ModuleInfo>, Error> {
        let mut selected: Vec<ModuleInfo> = if all {
            self.registry
                .all()
                .iter()
                .filter(|info| !enabled_only || info.is_enabled())
                .cloned()
                .collect()
        } else if names.is_empty() {
            return Err(Error::Scaffold(
                "No module given. Pass a module name or --all.".to_owned(),
            ));
        } else {
            let missing: Vec<String> = names
                .iter()
                .filter(|name| self.registry.find(name).is_none())
                .cloned()
                .collect();
            match missing.len() {
                0 => {}
                1 => return Err(Error::NotFound(missing[0].clone())),
                _ => return Err(Error::NotFoundMany(missing)),
            }

            let mut selected: Vec<ModuleInfo> = Vec::new();
            for name in names {
                let info = self
                    .registry
                    .find(name)
                    .cloned()
                    .expect("every name was found");
                if enabled_only && !info.is_enabled() {
                    return Err(Error::Disabled(info.name().to_owned()));
                }
                if !selected
                    .iter()
                    .any(|existing| existing.name() == info.name())
                {
                    selected.push(info);
                }
            }
            return Ok(selected);
        };

        if direction == Direction::Desc {
            selected.reverse();
        }
        Ok(selected)
    }
}

/// Ask before changing data in production, unless the command was forced.
pub(crate) async fn confirmed(
    force: bool,
    console: &mut Console,
    question: &str,
) -> laravel::Result<bool> {
    if force || !laravel::config().app.env.is_production() {
        return Ok(true);
    }

    Ok(console.confirm(question).default(false).await?)
}

/// Print an error the command can't go on after, and exit with status 1.
pub(crate) fn fail(console: &mut Console, error: &Error) -> u8 {
    console.error(error.to_string());
    1
}
