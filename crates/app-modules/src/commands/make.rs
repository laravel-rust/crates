//! `module:make`: a new module crate, wired into the application.

use std::fs;
use std::path::Path;

use laravel::console::{Console, command};

use super::generate::Target;
use super::{Setup, fail};
use crate::Error;
use crate::names::ModuleNames;
use crate::scaffold::cargo::Manifest;
use crate::scaffold::{Files, manifest_path, relative, source};

/// What `module:make` puts in a module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Web and API routes, views, translations, public files, config, a provider, seeders and a
    /// test.
    Web,
    /// API routes, translations, config, a provider, seeders and a test.
    Api,
    /// The crate and its `module` function.
    Plain,
}

/// Create modules.
///
/// Each module is a crate in the modules directory, added to the workspace, the application's
/// dependencies, src/modules.rs and the statuses.
#[command("module:make")]
pub async fn make(
    /// The modules' names, such as `Blog`.
    #[arg(required = true, value_name = "NAME")]
    names: Vec<String>,
    /// Make a plain module: its crate and `module` function only.
    #[arg(long, short)]
    plain: bool,
    /// Make an API module, without views or public files.
    #[arg(long)]
    api: bool,
    /// Make a web module, the default. It wins over `--plain` and `--api`.
    #[arg(long)]
    web: bool,
    /// Make the module disabled.
    #[arg(long, short)]
    disabled: bool,
    /// Make the module again when it exists, replacing its files.
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return Ok(fail(console, &error)),
    };
    let kind = match (web, plain, api) {
        (true, _, _) | (false, true, true) => Kind::Web,
        (false, true, false) => Kind::Plain,
        (false, false, true) => Kind::Api,
        (false, false, false) => Kind::Web,
    };

    let mut failed = false;
    for name in &names {
        match make_module(&setup, name, kind, disabled, force) {
            Ok(made) => {
                console.success(format!(
                    "Module [{}] created successfully in {}.",
                    made.names.studly,
                    relative(&made.directory, &setup.base)
                ));
                if console.is_verbose() {
                    for path in &made.files {
                        console.verbose(format!("  {}", relative(path, &setup.base)));
                    }
                }
                for warning in &made.warnings {
                    console.warn(warning);
                }
                if !made.registered {
                    console.warn(
                        "src/app.rs doesn't call `with_modules`. Add `.with_modules(crate::modules::modules())` to the application's configure function, as the README shows.",
                    );
                }
            }
            Err(error) => {
                console.error(error.to_string());
                failed = true;
            }
        }
    }
    if !failed {
        console.info("Build the application to load the new modules.");
    }

    Ok(u8::from(failed))
}

/// A module `module:make` made.
pub(crate) struct Made {
    pub names: ModuleNames,
    pub directory: std::path::PathBuf,
    pub files: Vec<std::path::PathBuf>,
    /// Whether src/app.rs registers the modules.
    pub registered: bool,
    /// Placeholders the stubs still had.
    pub warnings: Vec<String>,
}

pub(crate) fn make_module(
    setup: &Setup,
    name: &str,
    kind: Kind,
    disabled: bool,
    force: bool,
) -> Result<Made, Error> {
    let names = ModuleNames::new(name)?;
    let directory = setup.config.path.join(&names.kebab);
    let member = manifest_path(&directory, &setup.base)?;

    let manifest_file = setup.base.join("Cargo.toml");
    let manifest_text = fs::read_to_string(&manifest_file).map_err(Error::io(format!(
        "Couldn't read {}. Run the command from the application's directory",
        manifest_file.display()
    )))?;
    let mut manifest = Manifest::parse(&manifest_text)?;

    // A module the running binary knows counts while its directory is there: after
    // `module:delete`, the binary keeps it until the application is built again.
    let ours = manifest.depends_on_path(&names.kebab, &member)
        || directory.exists()
        || setup
            .registry
            .find(&names.studly)
            .is_some_and(|info| info.path().is_none_or(Path::exists));
    if ours && !force {
        return Err(Error::ModuleExists(names.studly));
    }
    if !ours
        && (manifest.dependency_names().contains(&names.snake)
            || manifest
                .package_name()
                .is_some_and(|package| package.replace('-', "_") == names.snake))
    {
        return Err(Error::InvalidName(format!(
            "The module name [{name}] is taken: the application already has a crate named `{}`. Choose another name.",
            names.snake
        )));
    }
    if force && directory.exists() {
        fs::remove_dir_all(&directory).map_err(Error::io(format!(
            "Couldn't delete {}",
            directory.display()
        )))?;
    }

    let target = Target {
        crate_name: names.snake.clone(),
        names: names.clone(),
        directory: directory.clone(),
        stubs: setup.config.stubs_path.clone(),
        base: setup.base.clone(),
        leftovers: std::cell::RefCell::default(),
    };
    let mut files = Files::new(true);
    write_skeleton(&target, &mut files, kind)?;

    manifest.add_module(&names.kebab, &member)?;
    let changed = manifest.to_string();
    if changed != manifest_text {
        fs::write(&manifest_file, changed).map_err(Error::io("Couldn't write Cargo.toml"))?;
    }

    let list = setup.base.join("src/modules.rs");
    files.update(&list, |text| {
        if text.is_empty() {
            Ok(source::list_file(&[&names.snake]))
        } else {
            source::add_to_list(text, &names.snake)
        }
    })?;
    let lib = setup.base.join("src/lib.rs");
    if lib.is_file() {
        files.update(&lib, |text| {
            if text
                .lines()
                .any(|line| line.trim().ends_with("mod modules;"))
            {
                Ok(text.to_owned())
            } else {
                Ok(source::ensure_mod(text, "pub mod modules;"))
            }
        })?;
    }

    setup
        .registry
        .activator()
        .set_status(&names.studly, !disabled)?;

    let registered = fs::read_to_string(setup.base.join("src/app.rs"))
        .is_ok_and(|app| app.contains("with_modules"));

    Ok(Made {
        names,
        directory,
        files: files.written().to_vec(),
        registered,
        warnings: target.leftovers.into_inner(),
    })
}

/// Write the files of a new module.
fn write_skeleton(target: &Target, files: &mut Files, kind: Kind) -> Result<(), Error> {
    let names = &target.names;
    let write = |files: &mut Files,
                 path: &str,
                 stub: &str,
                 extra: &[(&str, String)]|
     -> Result<(), Error> {
        let contents = target.render(stub, extra)?;
        files.create(&target.path(path), &contents)
    };
    let module_file = |doc: &str, declarations: &[&str]| {
        let mut text = format!("//! {doc}\n");
        for declaration in declarations {
            text = source::ensure_mod(&text, declaration);
        }
        text
    };

    write(files, "Cargo.toml", "module/cargo.stub", &[])?;
    match kind {
        Kind::Plain => return write(files, "src/lib.rs", "module/lib-plain.stub", &[]),
        Kind::Web => write(files, "src/lib.rs", "module/lib.stub", &[])?,
        Kind::Api => write(files, "src/lib.rs", "module/lib-api.stub", &[])?,
    }

    let mut watched = vec!["database/migrations", "lang"];
    if kind == Kind::Web {
        watched.extend(["resources/views", "public"]);
    }
    let watched: Vec<String> = watched
        .iter()
        .map(|directory| format!("    println!(\"cargo::rerun-if-changed={directory}\");"))
        .collect();
    write(
        files,
        "build.rs",
        "module/build.stub",
        &[("WATCHED", watched.join("\n"))],
    )?;

    write(files, "src/config.rs", "module/config.stub", &[])?;
    write(
        files,
        "src/provider.rs",
        "provider.stub",
        &[("NAME", format!("{}ServiceProvider", names.studly))],
    )?;

    let routes: &[&str] = if kind == Kind::Web {
        &["pub mod api;", "pub mod web;"]
    } else {
        &["pub mod api;"]
    };
    files.create(
        &target.path("src/routes/mod.rs"),
        &module_file(
            &format!("The {} module's route files.", names.studly),
            routes,
        ),
    )?;
    write(files, "src/routes/api.rs", "module/routes-api.stub", &[])?;
    files.create(
        &target.path("src/http/mod.rs"),
        &module_file(
            &format!("The {} module's handlers.", names.studly),
            &["pub mod handlers;"],
        ),
    )?;
    files.create(
        &target.path("src/http/handlers/mod.rs"),
        &module_file(
            &format!("The {} module's handlers.", names.studly),
            &[&format!("pub mod {};", target.crate_name)],
        ),
    )?;
    let handlers = format!("src/http/handlers/{}.rs", target.crate_name);
    if kind == Kind::Web {
        write(files, "src/routes/web.rs", "module/routes-web.stub", &[])?;
        write(files, &handlers, "module/handlers.stub", &[])?;
        write(
            files,
            "resources/views/index.html",
            "module/view-index.stub",
            &[],
        )?;
        write(
            files,
            "resources/views/layouts/master.html",
            "module/view-layout.stub",
            &[],
        )?;
        write(
            files,
            &format!("public/css/{}.css", names.kebab),
            "module/css.stub",
            &[],
        )?;
    } else {
        write(files, &handlers, "module/handlers-api.stub", &[])?;
    }

    files.create(&target.path("database/migrations/.gitkeep"), "")?;
    write(files, "database/seeders/mod.rs", "module/seeders.stub", &[])?;
    write(files, "lang/en/messages.json", "module/lang.stub", &[])?;
    write(files, "tests/module.rs", "module/test.stub", &[])?;

    Ok(())
}
