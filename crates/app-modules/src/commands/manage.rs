//! `module:list`, `module:enable`, `module:disable`, `module:delete`, `module:use` and
//! `module:unuse`.

use std::fs;

use laravel::console::{Console, command};
use serde_json::json;

use super::{Direction, Setup, fail};
use crate::registry::ModuleInfo;
use crate::scaffold::cargo::Manifest;
use crate::scaffold::{relative, source};
use crate::{Error, Statuses, names};

/// List the modules with their status, priority and directory.
#[command("module:list")]
pub async fn list(
    /// Show only the `enabled` or the `disabled` modules, or the enabled ones by `priority`.
    #[arg(long, short, value_name = "ONLY")]
    only: Option<String>,
    /// The order of `--only=priority`.
    #[arg(long, short, value_enum, default_value_t = Direction::Asc)]
    direction: Direction,
    /// Print the modules as JSON.
    #[arg(long)]
    json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return Ok(fail(console, &error)),
    };
    let statuses = match setup.registry.activator().statuses() {
        Ok(statuses) => statuses,
        Err(error) => return Ok(fail(console, &error)),
    };
    let default = setup.registry.activator().default_status();
    let stored = |info: &ModuleInfo| statuses.get(info.name()).unwrap_or(default);

    let mut modules: Vec<&ModuleInfo> = setup
        .registry
        .all()
        .iter()
        .filter(|info| match only.as_deref() {
            Some("enabled" | "priority") => stored(info),
            Some("disabled") => !stored(info),
            _ => true,
        })
        .collect();
    if only.as_deref() == Some("priority") && direction == Direction::Desc {
        modules.reverse();
    }

    let status = |info: &ModuleInfo| match (stored(info), info.is_enabled()) {
        (true, false)
            if setup
                .registry
                .unmet()
                .iter()
                .any(|problem| problem.starts_with(&format!("Module [{}]", info.name()))) =>
        {
            "Enabled, requirements not met"
        }
        (true, _) => "Enabled",
        (false, _) => "Disabled",
    };
    let path = |info: &ModuleInfo| {
        info.path()
            .map(|path| relative(path, &setup.base))
            .unwrap_or_default()
    };

    if json {
        let list: Vec<_> = modules
            .iter()
            .map(|info| {
                json!({
                    "name": info.name(),
                    "alias": info.alias(),
                    "description": info.description(),
                    "status": status(info),
                    "enabled": stored(info),
                    "running": info.is_enabled(),
                    "priority": info.priority(),
                    "requires": info.requires(),
                    "path": path(info),
                    "version": info.version(),
                })
            })
            .collect();
        console.line(serde_json::Value::Array(list).to_string());
        return Ok(0);
    }

    if modules.is_empty() {
        console.info("No modules.");
        return Ok(0);
    }

    console.table(
        ["Module", "Status", "Priority", "Path"],
        modules.iter().map(|info| {
            [
                info.name().to_owned(),
                status(info).to_owned(),
                info.priority().to_string(),
                path(info),
            ]
        }),
    );
    for problem in setup.registry.unmet() {
        console.warn(problem);
    }

    Ok(0)
}

/// Enable modules.
///
/// The change takes effect when the application starts again.
#[command("module:enable")]
pub async fn enable(
    /// The modules to enable.
    #[arg(value_name = "MODULE")]
    modules: Vec<String>,
    /// Enable every module.
    #[arg(long, short)]
    all: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    change_statuses(&modules, all, true, console)
}

/// Disable modules.
///
/// The change takes effect when the application starts again.
#[command("module:disable")]
pub async fn disable(
    /// The modules to disable.
    #[arg(value_name = "MODULE")]
    modules: Vec<String>,
    /// Disable every module.
    #[arg(long, short)]
    all: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    change_statuses(&modules, all, false, console)
}

fn change_statuses(
    names: &[String],
    all: bool,
    enable: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return Ok(fail(console, &error)),
    };
    let selected = match setup.select(names, all, false, Direction::Asc) {
        Ok(selected) => selected,
        Err(error) => return Ok(fail(console, &error)),
    };
    let activator = setup.registry.activator();
    let statuses = match activator.statuses() {
        Ok(statuses) => statuses,
        Err(error) => return Ok(fail(console, &error)),
    };
    let default = activator.default_status();

    let problems = if enable {
        missing_requirements(&setup, &selected, &statuses, default)
    } else {
        dependents(&setup, &selected, &statuses, default)
    };
    if !problems.is_empty() {
        for problem in &problems {
            console.error(problem);
        }
        return Ok(1);
    }

    let status = if enable { "enabled" } else { "disabled" };
    let mut changed = false;
    for info in &selected {
        let before = statuses.get(info.name()).unwrap_or(default);
        if let Err(error) = activator.set_status(info.name(), enable) {
            return Ok(fail(console, &error));
        }
        if before == enable {
            console.info(format!("Module [{}] is {status} already.", info.name()));
        } else {
            changed = true;
            console.success(format!("Module [{}] {status}.", info.name()));
        }
    }
    if changed {
        console.info(
            "Restart the application, its server and its queue workers for the change to take effect.",
        );
    }

    Ok(0)
}

/// For each module to enable, the modules it requires that won't be enabled.
fn missing_requirements(
    setup: &Setup,
    selected: &[ModuleInfo],
    statuses: &Statuses,
    default: bool,
) -> Vec<String> {
    let mut problems = Vec::new();
    for info in selected {
        for required in info.requires() {
            match setup.registry.find(required) {
                None => problems.push(format!(
                    "Module [{}] requires [{required}], which does not exist, so it wasn't enabled.",
                    info.name()
                )),
                Some(other) => {
                    let enabled = statuses.get(other.name()).unwrap_or(default)
                        || selected.iter().any(|chosen| chosen.name() == other.name());
                    if !enabled {
                        problems.push(format!(
                            "Module [{}] requires [{}], which is disabled. Enable both with `module:enable {} {}`.",
                            info.name(),
                            other.name(),
                            other.name(),
                            info.name()
                        ));
                    }
                }
            }
        }
    }
    problems
}

/// For each module to disable, the enabled modules that require it and stay enabled.
fn dependents(
    setup: &Setup,
    selected: &[ModuleInfo],
    statuses: &Statuses,
    default: bool,
) -> Vec<String> {
    let mut problems = Vec::new();
    for info in selected {
        for other in setup.registry.all() {
            let stays_enabled = statuses.get(other.name()).unwrap_or(default)
                && !selected.iter().any(|chosen| chosen.name() == other.name());
            let requires = other
                .requires()
                .iter()
                .any(|required| names::matches(required, info.name(), info.crate_name()));
            if stays_enabled && requires {
                problems.push(format!(
                    "Module [{}] requires [{}], so [{}] wasn't disabled. Disable both with `module:disable {} {}`.",
                    other.name(),
                    info.name(),
                    info.name(),
                    other.name(),
                    info.name()
                ));
            }
        }
    }
    problems
}

/// Delete modules and their files.
///
/// Each module's directory is deleted, and the module is removed from Cargo.toml, src/modules.rs
/// and the statuses. The modules stay in the running binary until the application is built again.
#[command("module:delete")]
pub async fn delete(
    /// The modules to delete.
    #[arg(value_name = "MODULE")]
    modules: Vec<String>,
    /// Delete every module.
    #[arg(long, short)]
    all: bool,
    /// Delete without asking.
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return Ok(fail(console, &error)),
    };
    let selected = match setup.select(&modules, all, false, Direction::Asc) {
        Ok(selected) => selected,
        Err(error) => return Ok(fail(console, &error)),
    };
    let problems = requirers(&setup, &selected);
    if !problems.is_empty() {
        for problem in &problems {
            console.error(problem);
        }
        return Ok(1);
    }

    let mut failed = false;
    let mut deleted = false;
    for info in &selected {
        let question = format!(
            "Delete the {} module and every file in its directory?",
            info.name()
        );
        if !force && !console.confirm(question).default(false).await? {
            console.warn(format!("Module [{}] was kept.", info.name()));
            continue;
        }

        match delete_module(&setup, info) {
            Ok(()) => {
                deleted = true;
                console.success(format!("Module [{}] deleted.", info.name()));
            }
            Err(error) => {
                console.error(error.to_string());
                failed = true;
            }
        }
    }
    if deleted {
        console.info("Build the application again: the deleted modules stay in the running binary until then.");
    }

    Ok(u8::from(failed))
}

/// For each module to delete, the modules that require it and stay, enabled or not: their crates
/// may use its crate, and they couldn't run without it.
fn requirers(setup: &Setup, selected: &[ModuleInfo]) -> Vec<String> {
    let mut problems = Vec::new();
    for info in selected {
        for other in setup.registry.all() {
            let stays = !selected.iter().any(|chosen| chosen.name() == other.name());
            let requires = other
                .requires()
                .iter()
                .any(|required| names::matches(required, info.name(), info.crate_name()));
            if stays && requires {
                problems.push(format!(
                    "Module [{}] requires [{}], so [{}] wasn't deleted. Delete both with `module:delete {} {}`, or take [{}] out of {}'s requirements first.",
                    other.name(),
                    info.name(),
                    info.name(),
                    other.name(),
                    info.name(),
                    info.name(),
                    other.name()
                ));
            }
        }
    }
    problems
}

fn delete_module(setup: &Setup, info: &ModuleInfo) -> Result<(), Error> {
    let directory = info
        .path()
        .map(crate::scaffold::absolute)
        .filter(|path| path.starts_with(&setup.config.path))
        .ok_or_else(|| {
            Error::Scaffold(format!(
                "Module [{}] isn't in the modules directory {}, so module:delete leaves its files alone. Remove it from src/modules.rs and Cargo.toml yourself.",
                info.name(),
                setup.config.path.display()
            ))
        })?;
    let names = names::ModuleNames::of(info.name());
    let crate_name = info.crate_name().unwrap_or(&names.snake).to_owned();
    let package = directory.file_name().map_or_else(
        || names.kebab.clone(),
        |name| name.to_string_lossy().into_owned(),
    );

    let manifest_file = setup.base.join("Cargo.toml");
    if manifest_file.is_file() {
        let text =
            fs::read_to_string(&manifest_file).map_err(Error::io("Couldn't read Cargo.toml"))?;
        let mut manifest = Manifest::parse(&text)?;
        let member = crate::scaffold::manifest_path(&directory, &setup.base)?;
        manifest.remove_module(&package, &member);
        let changed = manifest.to_string();
        if changed != text {
            fs::write(&manifest_file, changed).map_err(Error::io("Couldn't write Cargo.toml"))?;
        }
    }

    let list = setup.base.join("src/modules.rs");
    if list.is_file() {
        let text = fs::read_to_string(&list).map_err(Error::io("Couldn't read src/modules.rs"))?;
        let changed = source::remove_from_list(&text, &crate_name)?;
        if changed != text {
            fs::write(&list, changed).map_err(Error::io("Couldn't write src/modules.rs"))?;
        }
    }

    setup.registry.activator().forget(info.name())?;
    if fs::read_to_string(&setup.config.used_file)
        .is_ok_and(|used| names::matches(used.trim(), info.name(), None))
    {
        let _ = fs::remove_file(&setup.config.used_file);
    }

    if directory.exists() {
        fs::remove_dir_all(&directory).map_err(Error::io(format!(
            "Couldn't delete {}",
            directory.display()
        )))?;
    }
    Ok(())
}

/// Choose the module that generators write into.
///
/// Generators use it when they're given no module.
#[command("module:use")]
pub async fn use_module(
    /// The module.
    module: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return Ok(fail(console, &error)),
    };
    let name = match super::generate::module_name(&setup, &module) {
        Ok(name) => name,
        Err(error) => return Ok(fail(console, &error)),
    };

    if let Err(error) = crate::scaffold::write(&setup.config.used_file, &name) {
        return Ok(fail(console, &error));
    }
    console.success(format!("Generators use the {name} module now."));

    Ok(0)
}

/// Forget the module chosen with `module:use`.
#[command("module:unuse")]
pub async fn unuse(console: &mut Console) -> laravel::Result<u8> {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return Ok(fail(console, &error)),
    };

    match fs::read_to_string(&setup.config.used_file) {
        Ok(name) if !name.trim().is_empty() => {
            let _ = fs::remove_file(&setup.config.used_file);
            console.success(format!(
                "Generators no longer use the {} module.",
                name.trim()
            ));
        }
        _ => {
            let _ = fs::remove_file(&setup.config.used_file);
            console.info("No module is in use.");
        }
    }

    Ok(0)
}
