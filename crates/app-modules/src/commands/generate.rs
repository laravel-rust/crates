//! The `module:make-*` generators, which write files inside a module from stubs.

use std::fs;
use std::path::{Path, PathBuf};

use laravel::console::{Console, command};
use laravel::str::Str;

use super::{Setup, fail};
use crate::Error;
use crate::names::{self, ModuleNames};
use crate::scaffold::{Files, relative, source, stub};

/// The module a generator writes into.
pub(crate) struct Target {
    pub names: ModuleNames,
    pub crate_name: String,
    pub directory: PathBuf,
    pub stubs: PathBuf,
    pub base: PathBuf,
    /// Placeholders that rendered stubs still had, such as a published stub's misspelled one.
    pub leftovers: std::cell::RefCell<Vec<String>>,
}

impl Target {
    /// The module's own placeholders.
    fn values(&self) -> Vec<(&'static str, String)> {
        vec![
            ("MODULE", self.names.studly.clone()),
            ("MODULE_SNAKE", self.crate_name.clone()),
            ("MODULE_KEBAB", self.names.kebab.clone()),
            ("MODULE_LOWER", self.names.lower.clone()),
            ("MODULE_UPPER", self.names.snake.to_uppercase()),
        ]
    }

    /// A stub, with the module's placeholders and `extra` replaced.
    pub fn render(&self, name: &str, extra: &[(&str, String)]) -> Result<String, Error> {
        let template = stub::stub(name, &self.stubs)?;
        let mut values: Vec<(&str, String)> = extra.to_vec();
        values.extend(self.values());
        let pairs: Vec<(&str, &str)> = values
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let rendered = stub::render(&template, &pairs);
        for leftover in stub::leftover_placeholders(&rendered) {
            let warning =
                format!("The stub {name} has the placeholder {leftover}, which nothing replaces.");
            let mut leftovers = self.leftovers.borrow_mut();
            if !leftovers.contains(&warning) {
                leftovers.push(warning);
            }
        }
        Ok(rendered)
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.directory.join(relative)
    }

    /// Declare a module in a file, such as `pub mod models;` in `src/lib.rs`.
    fn declare(
        &self,
        files: &mut Files,
        file: &str,
        declaration: &str,
        doc: &str,
    ) -> Result<(), Error> {
        files.update(&self.path(file), |text| {
            let text = if text.is_empty() {
                format!("//! {doc}\n")
            } else {
                text.to_owned()
            };
            Ok(source::ensure_mod(&text, declaration))
        })
    }

    /// Re-export an item from a `mod.rs`, such as `pub use post::Post;`.
    fn export(&self, files: &mut Files, file: &str, line: &str) -> Result<(), Error> {
        files.update(&self.path(file), |text| Ok(source::ensure_use(text, line)))
    }

    /// Declare `mod {file};` in a directory's `mod.rs`, export `item` from it when given, and
    /// declare the directory in `parent`.
    fn wire(
        &self,
        files: &mut Files,
        directory: &str,
        file: &str,
        item: Option<&str>,
        public: bool,
        parent: (&str, &str),
    ) -> Result<(), Error> {
        let module_file = format!("{directory}/mod.rs");
        let doc = format!(
            "The {} module's {}.",
            self.names.studly,
            directory.rsplit('/').next().unwrap_or(directory)
        );
        let declaration = if item.is_some() || !public {
            format!("mod {file};")
        } else {
            format!("pub mod {file};")
        };
        self.declare(files, &module_file, &declaration, &doc)?;
        if let Some(item) = item {
            self.export(files, &module_file, &format!("pub use {file}::{item};"))?;
        }
        let (parent_file, parent_declaration) = parent;
        self.declare(
            files,
            parent_file,
            parent_declaration,
            &format!("The {} module.", self.names.studly),
        )
    }
}

/// The name of an existing module: one compiled into the application, or a directory in the
/// modules directory with a `Cargo.toml`, which a module made since the last build has.
pub(crate) fn module_name(setup: &Setup, given: &str) -> Result<String, Error> {
    if let Some(info) = setup.registry.find(given) {
        return Ok(info.name().to_owned());
    }
    let names = ModuleNames::of(&names::studly(given));
    if setup
        .config
        .path
        .join(&names.kebab)
        .join("Cargo.toml")
        .is_file()
    {
        return Ok(names.studly);
    }
    Err(Error::NotFound(given.to_owned()))
}

/// The module a generator writes into: the one given, or the one chosen with `module:use`.
pub(crate) fn target(setup: &Setup, module: Option<&str>) -> Result<Target, Error> {
    let used = fs::read_to_string(&setup.config.used_file).ok();
    let given = module
        .map(ToOwned::to_owned)
        .or_else(|| {
            used.map(|used| used.trim().to_owned())
                .filter(|used| !used.is_empty())
        })
        .ok_or(Error::NoModule)?;

    let compiled = setup
        .registry
        .find(&given)
        .filter(|info| info.path().is_some_and(Path::is_dir));
    let (names, crate_name, directory) = match compiled {
        Some(info) => {
            let names = ModuleNames::of(info.name());
            let crate_name = info
                .crate_name()
                .map_or_else(|| names.snake.clone(), ToOwned::to_owned);
            let directory = info
                .path()
                .expect("the module has a directory")
                .to_path_buf();
            (names, crate_name, directory)
        }
        None => {
            let names = ModuleNames::of(&names::studly(&given));
            let directory = setup.config.path.join(&names.kebab);
            if !directory.join("Cargo.toml").is_file() {
                return Err(Error::NotFound(given));
            }
            let crate_name = names.snake.clone();
            (names, crate_name, directory)
        }
    };

    Ok(Target {
        names,
        crate_name,
        directory,
        stubs: setup.config.stubs_path.clone(),
        base: setup.base.clone(),
        leftovers: std::cell::RefCell::default(),
    })
}

/// Load the module, run a generator, and print what it wrote.
fn generate(
    console: &mut Console,
    module: Option<&str>,
    force: bool,
    generator: impl FnOnce(&Target, &mut Files, &mut Vec<String>) -> Result<(), Error>,
) -> u8 {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return fail(console, &error),
    };
    let target = match target(&setup, module) {
        Ok(target) => target,
        Err(error) => return fail(console, &error),
    };

    let mut files = Files::new(force);
    let mut notes = Vec::new();
    let result = generator(&target, &mut files, &mut notes);
    for path in files.written() {
        console.success(format!("Wrote {}", relative(path, &target.base)));
    }
    for note in notes {
        console.info(note);
    }
    for leftover in target.leftovers.borrow().iter() {
        console.warn(leftover);
    }
    match result {
        Ok(()) => 0,
        Err(error) => fail(console, &error),
    }
}

/// The name of a Rust item: `Post` from `post`, `blog post` or `Post`.
fn item_names(name: &str) -> Result<(String, String), Error> {
    let studly = names::studly(name);
    let valid = studly
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && studly
            .chars()
            .all(|character| character.is_ascii_alphanumeric());
    if !valid {
        return Err(Error::InvalidName(format!(
            "The name [{name}] is invalid. Use letters and digits, starting with a letter."
        )));
    }
    let snake = studly.snake();
    Ok((studly, snake))
}

fn without_suffix<'a>(name: &'a str, suffix: &str) -> &'a str {
    let lower = name.to_ascii_lowercase();
    if lower.len() > suffix.len() && lower.ends_with(&suffix.to_ascii_lowercase()) {
        &name[..name.len() - suffix.len()]
    } else {
        name
    }
}

fn write_model(
    target: &Target,
    files: &mut Files,
    studly: &str,
    snake: &str,
    factory: bool,
) -> Result<(), Error> {
    let table = snake.plural();
    let mut contents = target.render(
        "model.stub",
        &[("NAME", studly.to_owned()), ("TABLE", table)],
    )?;
    if factory {
        contents.push_str(&target.render("factory.stub", &[("NAME", studly.to_owned())])?);
    }
    files.create(&target.path(&format!("src/models/{snake}.rs")), &contents)?;
    target.wire(
        files,
        "src/models",
        snake,
        Some(studly),
        true,
        ("src/lib.rs", "pub mod models;"),
    )?;
    if factory {
        target.export(
            files,
            "src/models/mod.rs",
            &format!("pub use {snake}::{studly}Factory;"),
        )?;
    }
    Ok(())
}

/// Make a model in a module, and the files that go with it.
#[command("module:make-model")]
pub async fn make_model(
    /// The model's name, such as `Post`.
    model: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Also make a migration, a factory, a seeder, handlers, a policy, an input and a resource.
    #[arg(long, short)]
    all: bool,
    /// Also make handlers for the model.
    #[arg(long, short)]
    controller: bool,
    /// Also make a factory, below the model.
    #[arg(long, short)]
    factory: bool,
    /// Also make a migration that creates the model's table.
    #[arg(long, short)]
    migration: bool,
    /// Also make an input for the model's forms.
    #[arg(long, short)]
    request: bool,
    /// Also make a resource for the model's API.
    #[arg(long = "resource", short = 'R')]
    resource: bool,
    /// Also make a policy.
    #[arg(long, short)]
    policy: bool,
    /// Also make a seeder.
    #[arg(long, short)]
    seed: bool,
    /// Replace files that exist.
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, notes| {
            let (studly, snake) = item_names(&model)?;
            let plural = snake.plural();
            write_model(target, files, &studly, &snake, all || factory)?;
            if all || migration {
                write_migration(target, files, &format!("create_{plural}_table"), None, None)?;
            }
            if all || seed {
                write_seeder(target, files, &plural)?;
            }
            if all || controller {
                write_controller(target, files, &plural, Controller::Resource)?;
            }
            if all || policy {
                write_item(
                    target,
                    files,
                    "policy.stub",
                    &format!("{studly}Policy"),
                    "src/policies",
                    ("src/lib.rs", "pub mod policies;"),
                )?;
            }
            if all || request {
                write_item(
                    target,
                    files,
                    "request.stub",
                    &format!("{studly}Request"),
                    "src/http/requests",
                    ("src/http/mod.rs", "pub mod requests;"),
                )?;
                target.declare(files, "src/lib.rs", "pub mod http;", "")?;
            }
            if all || resource {
                write_item(
                    target,
                    files,
                    "resource.stub",
                    &format!("{studly}Resource"),
                    "src/http/resources",
                    ("src/http/mod.rs", "pub mod resources;"),
                )?;
                target.declare(files, "src/lib.rs", "pub mod http;", "")?;
            }
            migrations_note(target, notes, all || migration);
            Ok(())
        },
    ))
}

/// Write a file for a struct in a directory of the module, and export it.
fn write_item(
    target: &Target,
    files: &mut Files,
    stub_name: &str,
    name: &str,
    directory: &str,
    parent: (&str, &str),
) -> Result<(), Error> {
    let (studly, snake) = item_names(name)?;
    let contents = target.render(
        stub_name,
        &[
            ("NAME", studly.clone()),
            ("SNAKE", snake.clone()),
            ("TITLE", studly.headline()),
        ],
    )?;
    files.create(&target.path(&format!("{directory}/{snake}.rs")), &contents)?;
    target.wire(files, directory, &snake, Some(&studly), true, parent)
}

fn write_migration(
    target: &Target,
    files: &mut Files,
    name: &str,
    create: Option<&str>,
    table: Option<&str>,
) -> Result<(), Error> {
    let name = name.snake();
    if name.is_empty()
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
    {
        return Err(Error::InvalidName(format!(
            "The migration name [{name}] can only have letters, digits and underscores."
        )));
    }

    let (stub_name, table) = match (table, create) {
        (Some(table), _) => ("migration-alter.stub", table.to_owned()),
        (None, Some(table)) => ("migration-create.stub", table.to_owned()),
        (None, None) => guess_migration(&name),
    };
    let contents = target.render(stub_name, &[("TABLE", table)])?;
    let directory = target.path("database/migrations");
    let stamp = migration_stamp(&laravel::now().strftime(STAMP).to_string(), &directory);
    files.create(&directory.join(format!("{stamp}_{name}.rs")), &contents)
}

/// The format of a migration's time, which starts its file name.
const STAMP: &str = "%Y_%m_%d_%H%M%S";

/// The time for a new migration: now, or a second after the module's newest migration when that
/// one has the same time or a later one, so that migrations made in the same second, such as by
/// `module:make-model --all` and then `module:make-migration`, run in the order they were made.
fn migration_stamp(now: &str, directory: &Path) -> String {
    let newest = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().to_string_lossy().into_owned();
            let stamp = name.get(..17)?.to_owned();
            laravel::time::civil::DateTime::strptime(STAMP, &stamp).ok()?;
            Some(stamp)
        })
        .max();

    match newest {
        Some(newest) if newest.as_str() >= now => {
            laravel::time::civil::DateTime::strptime(STAMP, &newest)
                .ok()
                .and_then(|time| time.checked_add(laravel::time::Span::new().seconds(1)).ok())
                .map_or_else(|| now.to_owned(), |time| time.strftime(STAMP).to_string())
        }
        _ => now.to_owned(),
    }
}

/// The stub and table of a migration named like `create_posts_table` or `add_slug_to_posts_table`,
/// as the framework's `make:migration` guesses them.
pub(crate) fn guess_migration(name: &str) -> (&'static str, String) {
    let table = |name: &str| name.strip_suffix("_table").unwrap_or(name).to_owned();
    if let Some(rest) = name.strip_prefix("create_")
        && !rest.is_empty()
    {
        return ("migration-create.stub", table(rest));
    }
    for separator in ["_to_", "_from_", "_in_"] {
        if let Some(index) = name.rfind(separator) {
            let rest = &name[index + separator.len()..];
            if !rest.is_empty() && index > 0 {
                return ("migration-alter.stub", table(rest));
            }
        }
    }
    ("migration-blank.stub", String::new())
}

fn migrations_note(target: &Target, notes: &mut Vec<String>, wrote_migration: bool) {
    let registers =
        fs::read_to_string(target.path("src/lib.rs")).is_ok_and(|lib| lib.contains("migrations!"));
    if wrote_migration && !registers {
        notes.push(format!(
            "Register the module's migrations in {}: `laravel::db::migrations!(fn migrations = \"database/migrations\");` and `.migrations(migrations())`.",
            relative(&target.path("src/lib.rs"), &target.base)
        ));
    }
}

/// Make a migration in a module.
#[command("module:make-migration")]
pub async fn make_migration(
    /// What the migration does, such as `create_posts_table`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// The table to create.
    #[arg(long, value_name = "TABLE", conflicts_with = "table")]
    create: Option<String>,
    /// The table to change.
    #[arg(long, value_name = "TABLE")]
    table: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        false,
        |target, files, notes| {
            write_migration(target, files, &name, create.as_deref(), table.as_deref())?;
            migrations_note(target, notes, true);
            Ok(())
        },
    ))
}

fn write_seeder(target: &Target, files: &mut Files, name: &str) -> Result<(), Error> {
    let (studly, snake) = item_names(without_suffix(name, "Seeder"))?;
    let function = format!("{}_{snake}", target.crate_name);
    let contents = target.render(
        "seeder.stub",
        &[
            ("FUNCTION", function.clone()),
            ("TITLE", studly.headline().to_lowercase()),
        ],
    )?;
    files.create(
        &target.path(&format!("database/seeders/{snake}.rs")),
        &contents,
    )?;

    let doc = format!(
        "The {} module's seeders. `laravel module:seed {}` runs `{}`.",
        target.names.studly, target.names.studly, target.crate_name
    );
    target.declare(
        files,
        "database/seeders/mod.rs",
        &format!("mod {snake};"),
        &doc,
    )?;
    target.export(
        files,
        "database/seeders/mod.rs",
        &format!("pub use {snake}::{function};"),
    )?;
    files.update(&target.path("src/lib.rs"), |lib| {
        if lib
            .lines()
            .any(|line| line.trim().ends_with("mod seeders;"))
        {
            return Ok(lib.to_owned());
        }
        let lib = source::ensure_mod(lib, "pub mod seeders;");
        Ok(lib.replace(
            "\npub mod seeders;",
            "\n#[path = \"../database/seeders/mod.rs\"]\npub mod seeders;",
        ))
    })
}

/// Make a seeder in a module.
///
/// Its function is named after the module and the seeder, such as `blog_posts`, because seeder
/// names are shared by the whole application.
#[command("module:make-seed")]
pub async fn make_seed(
    /// The seeder's name, such as `posts`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| write_seeder(target, files, &name),
    ))
}

/// Add a factory below a model of a module.
#[command("module:make-factory")]
pub async fn make_factory(
    /// The model's name, such as `Post`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        false,
        |target, files, _| {
            let (studly, snake) = item_names(without_suffix(&name, "Factory"))?;
            let model = target.path(&format!("src/models/{snake}.rs"));
            let text = fs::read_to_string(&model).map_err(|_| {
            Error::Scaffold(format!(
                "The {} module has no {studly} model at {}. Make it first with `module:make-model {studly} {}`.",
                target.names.studly,
                relative(&model, &target.base),
                target.names.studly
            ))
        })?;
            if text.contains(&format!("struct {studly}Factory")) {
                return Err(Error::Scaffold(format!(
                    "The {studly} model has a factory already."
                )));
            }
            let factory = target.render("factory.stub", &[("NAME", studly.clone())])?;
            files.update(&model, |text| Ok(format!("{}{factory}", text)))?;
            target.export(
                files,
                "src/models/mod.rs",
                &format!("pub use {snake}::{studly}Factory;"),
            )
        },
    ))
}

/// Which handlers `module:make-controller` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Controller {
    Resource,
    Api,
    Plain,
    Invokable,
}

fn write_controller(
    target: &Target,
    files: &mut Files,
    name: &str,
    kind: Controller,
) -> Result<(), Error> {
    let (studly, snake) = item_names(without_suffix(name, "Controller"))?;
    let stub_name = match kind {
        Controller::Resource => "controller.stub",
        Controller::Api => "controller-api.stub",
        Controller::Plain => "controller-plain.stub",
        Controller::Invokable => "controller-invokable.stub",
    };
    let contents = target.render(
        stub_name,
        &[
            ("TITLE", studly.headline()),
            ("KEBAB", studly.kebab()),
            ("SNAKE", snake.clone()),
        ],
    )?;
    files.create(
        &target.path(&format!("src/http/handlers/{snake}.rs")),
        &contents,
    )?;
    target.wire(
        files,
        "src/http/handlers",
        &snake,
        None,
        true,
        ("src/http/mod.rs", "pub mod handlers;"),
    )?;
    target.declare(files, "src/lib.rs", "pub mod http;", "")
}

/// Make handlers in a module.
///
/// They are the actions of a resource, or one handler.
#[command("module:make-controller")]
pub async fn make_controller(
    /// The handlers' name, such as `Posts` or `PostController`.
    controller: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Handlers without create and edit forms, which answer with JSON.
    #[arg(long)]
    api: bool,
    /// A module without handlers.
    #[arg(long, short)]
    plain: bool,
    /// A single handler.
    #[arg(long, short)]
    invokable: bool,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let kind = match (plain, api, invokable) {
        (true, _, _) => Controller::Plain,
        (_, true, _) => Controller::Api,
        (_, _, true) => Controller::Invokable,
        _ => Controller::Resource,
    };
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, notes| {
            write_controller(target, files, &controller, kind)?;
            let (studly, snake) = item_names(without_suffix(&controller, "Controller"))?;
            let handler = match kind {
                Controller::Plain => None,
                Controller::Invokable => Some("handle"),
                Controller::Resource | Controller::Api => Some("index"),
            };
            if let Some(handler) = handler {
                let path = studly.kebab();
                notes.push(format!(
                "Add routes for the handlers in the module's route files, such as `route.get(\"/{path}\", crate::http::handlers::{snake}::{handler})`."
            ));
            }
            Ok(())
        },
    ))
}

/// Make an input struct in a module.
///
/// It is validated before a handler that takes `Valid<T>` runs.
#[command("module:make-request")]
pub async fn make_request(
    /// The input's name, such as `StorePost`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| {
            write_item(
                target,
                files,
                "request.stub",
                &name,
                "src/http/requests",
                ("src/http/mod.rs", "pub mod requests;"),
            )?;
            target.declare(files, "src/lib.rs", "pub mod http;", "")
        },
    ))
}

/// Make a middleware in a module.
#[command("module:make-middleware")]
pub async fn make_middleware(
    /// The middleware's name, such as `EnsureBlogIsOpen`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| {
            write_item(
                target,
                files,
                "middleware.stub",
                &name,
                "src/http/middleware",
                ("src/http/mod.rs", "pub mod middleware;"),
            )?;
            target.declare(files, "src/lib.rs", "pub mod http;", "")
        },
    ))
}

/// Make a console command in a module.
///
/// It exists only while the module is enabled.
#[command("module:make-command")]
pub async fn make_command(
    /// The command function's name, such as `SendDigest`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// The command's name on the command line. The default is `<module>:<name>`, such as
    /// `blog:send-digest`.
    #[arg(long = "command", value_name = "COMMAND")]
    signature: Option<String>,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| {
            let (studly, snake) = item_names(&name)?;
            let signature =
                signature.unwrap_or_else(|| format!("{}:{}", target.names.kebab, studly.kebab()));
            let contents = target.render(
                "command.stub",
                &[
                    ("FUNCTION", snake.clone()),
                    ("COMMAND", signature),
                    ("TITLE", studly.headline()),
                ],
            )?;
            files.create(&target.path(&format!("src/console/{snake}.rs")), &contents)?;
            target.wire(
                files,
                "src/console",
                &snake,
                None,
                false,
                ("src/lib.rs", "mod console;"),
            )
        },
    ))
}

/// Make a queued job in a module.
#[command("module:make-job")]
pub async fn make_job(
    /// The job's name, such as `PublishPost`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| {
            write_item(
                target,
                files,
                "job.stub",
                &name,
                "src/jobs",
                ("src/lib.rs", "pub mod jobs;"),
            )
        },
    ))
}

/// Make an event in a module.
#[command("module:make-event")]
pub async fn make_event(
    /// The event's name, such as `PostPublished`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Derive `Queueable` too, so queued listeners can handle the event.
    #[arg(long)]
    queueable: bool,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let stub_name = if queueable {
        "event-queueable.stub"
    } else {
        "event.stub"
    };
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| {
            write_item(
                target,
                files,
                stub_name,
                &name,
                "src/events",
                ("src/lib.rs", "pub mod events;"),
            )
        },
    ))
}

/// Make an event listener in a module.
///
/// It runs only while the module is enabled.
#[command("module:make-listener")]
pub async fn make_listener(
    /// The listener function's name, such as `NotifySubscribers`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// The event it handles: an event of the module, such as `PostPublished`, or a path such as
    /// `app_events::OrderPlaced`.
    #[arg(long, short, value_name = "EVENT")]
    event: String,
    /// Run the listener on the queue. The event must derive `Queueable`.
    #[arg(long)]
    queued: bool,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| {
            let (_, snake) = item_names(&name)?;
            let (path, event_name) = match event.rsplit_once("::") {
                Some((_, last)) => (event.clone(), last.to_owned()),
                None => {
                    let studly = names::studly(&event);
                    (format!("crate::events::{studly}"), studly)
                }
            };
            let contents = target.render(
                if queued {
                    "listener-queued.stub"
                } else {
                    "listener.stub"
                },
                &[
                    ("FUNCTION", snake.clone()),
                    ("EVENT", path),
                    ("EVENT_NAME", event_name),
                ],
            )?;
            files.create(
                &target.path(&format!("src/listeners/{snake}.rs")),
                &contents,
            )?;
            target.wire(
                files,
                "src/listeners",
                &snake,
                None,
                false,
                ("src/lib.rs", "mod listeners;"),
            )
        },
    ))
}

/// Make a mailable in a module, with its view.
#[command("module:make-mail")]
pub async fn make_mail(
    /// The mailable's name, such as `WelcomeMessage`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Replace the files if they exist.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| {
            let (studly, snake) = item_names(&name)?;
            let view = format!("{}::mail.{}", target.names.lower, studly.kebab());
            let values = [
                ("NAME", studly.clone()),
                ("VIEW", view),
                ("TITLE", studly.headline()),
            ];
            let view_path = target.path(&format!("resources/views/mail/{}.html", studly.kebab()));
            files.check(&view_path)?;
            let contents = target.render("mail.stub", &values)?;
            files.create(&target.path(&format!("src/mail/{snake}.rs")), &contents)?;
            files.create(&view_path, &target.render("mail-view.stub", &values)?)?;
            target.wire(
                files,
                "src/mail",
                &snake,
                Some(&studly),
                true,
                ("src/lib.rs", "pub mod mail;"),
            )
        },
    ))
}

/// Make a notification in a module.
///
/// It is sent by email to any notifiable that has an address.
#[command("module:make-notification")]
pub async fn make_notification(
    /// The notification's name, such as `PostPublished`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| {
            write_item(
                target,
                files,
                "notification.stub",
                &name,
                "src/notifications",
                ("src/lib.rs", "pub mod notifications;"),
            )
        },
    ))
}

/// Make an authorization policy in a module.
#[command("module:make-policy")]
pub async fn make_policy(
    /// The policy's name, such as `PostPolicy`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| {
            write_item(
                target,
                files,
                "policy.stub",
                &name,
                "src/policies",
                ("src/lib.rs", "pub mod policies;"),
            )
        },
    ))
}

/// Make a service provider in a module.
#[command("module:make-provider")]
pub async fn make_provider(
    /// The provider's name, such as `EventServiceProvider`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, notes| {
            write_item(
                target,
                files,
                "provider.stub",
                &name,
                "src/providers",
                ("src/lib.rs", "pub mod providers;"),
            )?;
            let (studly, _) = item_names(&name)?;
            notes.push(format!(
                "Add the provider to the module in src/lib.rs: `.provider(providers::{studly})`."
            ));
            Ok(())
        },
    ))
}

/// Make an API resource in a module.
///
/// It is how the module's API shows a record.
#[command("module:make-resource")]
pub async fn make_resource(
    /// The resource's name, such as `PostResource`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Make a collection, which shows a list of records. A name that ends in `Collection` makes
    /// one too.
    #[arg(long, short)]
    collection: bool,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let collection = collection || name.ends_with("Collection");
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| {
            let stub_name = if collection {
                "resource-collection.stub"
            } else {
                "resource.stub"
            };
            write_item(
                target,
                files,
                stub_name,
                &name,
                "src/http/resources",
                ("src/http/mod.rs", "pub mod resources;"),
            )?;
            target.declare(files, "src/lib.rs", "pub mod http;", "")
        },
    ))
}

/// Make a validation rule in a module.
#[command("module:make-rule")]
pub async fn make_rule(
    /// The rule's name, such as `Slug`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Check missing and empty fields too.
    #[arg(long, short)]
    implicit: bool,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let stub_name = if implicit {
        "rule-implicit.stub"
    } else {
        "rule.stub"
    };
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| {
            write_item(
                target,
                files,
                stub_name,
                &name,
                "src/rules",
                ("src/lib.rs", "pub mod rules;"),
            )
        },
    ))
}

/// Make a test in a module's `tests` directory.
#[command("module:make-test")]
pub async fn make_test(
    /// The test file's name, such as `PostTest`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Make a test that runs the module in an application, instead of a unit test.
    #[arg(long)]
    feature: bool,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, _| {
            let (studly, snake) = item_names(&name)?;
            let contents = target.render(
                if feature {
                    "test-feature.stub"
                } else {
                    "test-unit.stub"
                },
                &[("TITLE", studly.headline())],
            )?;
            files.create(&target.path(&format!("tests/{snake}.rs")), &contents)
        },
    ))
}

/// Make a view in a module, such as `posts.index`.
#[command("module:make-view")]
pub async fn make_view(
    /// The view's name, with dots or slashes for directories, such as `posts.index`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, notes| {
            let path = name.trim().trim_end_matches(".html").replace('.', "/");
            let valid = !path.is_empty()
                && path.split('/').all(|part| {
                    !part.is_empty()
                        && part.chars().all(|character| {
                            character.is_ascii_alphanumeric()
                                || character == '_'
                                || character == '-'
                        })
                });
            if !valid {
                return Err(Error::InvalidName(format!(
                    "The view name [{name}] is invalid. Use names such as `index` or `posts.index`."
                )));
            }
            let title = path.rsplit('/').next().unwrap_or(&path).headline();
            let contents = if target.path("resources/views/layouts/master.html").is_file() {
                target.render("view.stub", &[("TITLE", title)])?
            } else {
                format!("<h1>{title}</h1>\n")
            };
            files.create(
                &target.path(&format!("resources/views/{path}.html")),
                &contents,
            )?;
            notes.push(format!(
                "Render it with `view(\"{}::{}\", ..)`.",
                target.names.lower,
                path.replace('/', ".")
            ));
            Ok(())
        },
    ))
}

/// Make a route file in a module.
#[command("module:make-route")]
pub async fn make_route(
    /// The route file's name, such as `admin`.
    name: String,
    /// The module, or the one chosen with `module:use`.
    module: Option<String>,
    /// Replace the file if it exists.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    Ok(generate(
        console,
        module.as_deref(),
        force,
        |target, files, notes| {
            let (studly, snake) = item_names(&name)?;
            let contents = target.render(
                "routes.stub",
                &[
                    ("SNAKE", snake.clone()),
                    ("KEBAB", studly.kebab()),
                    ("TITLE", studly.headline()),
                ],
            )?;
            files.create(&target.path(&format!("src/routes/{snake}.rs")), &contents)?;
            target.wire(
                files,
                "src/routes",
                &snake,
                None,
                true,
                ("src/lib.rs", "pub mod routes;"),
            )?;
            notes.push(format!(
            "Add the route file to the module in src/lib.rs: `.web(routes::{snake}::routes)` or `.api(routes::{snake}::routes)`."
        ));
            Ok(())
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_names_choose_the_stub_and_table() {
        assert_eq!(
            guess_migration("create_posts_table"),
            ("migration-create.stub", "posts".to_owned())
        );
        assert_eq!(
            guess_migration("create_posts"),
            ("migration-create.stub", "posts".to_owned())
        );
        assert_eq!(
            guess_migration("add_slug_to_posts_table"),
            ("migration-alter.stub", "posts".to_owned())
        );
        assert_eq!(
            guess_migration("remove_slug_from_blog_posts"),
            ("migration-alter.stub", "blog_posts".to_owned())
        );
        assert_eq!(
            guess_migration("backfill_slugs"),
            ("migration-blank.stub", String::new())
        );
    }

    #[test]
    fn a_migration_made_in_the_same_second_comes_after_the_newest() {
        let directory =
            std::env::temp_dir().join(format!("app-modules-stamps-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);

        assert_eq!(
            migration_stamp("2026_12_07_100000", &directory),
            "2026_12_07_100000"
        );

        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("2026_12_07_100000_create_posts_table.rs"),
            "",
        )
        .unwrap();
        fs::write(directory.join(".gitkeep"), "").unwrap();
        assert_eq!(
            migration_stamp("2026_12_07_100000", &directory),
            "2026_12_07_100001"
        );
        assert_eq!(
            migration_stamp("2026_12_07_095959", &directory),
            "2026_12_07_100001"
        );
        assert_eq!(
            migration_stamp("2026_12_07_100005", &directory),
            "2026_12_07_100005"
        );

        fs::write(directory.join("2026_12_31_235959_late.rs"), "").unwrap();
        assert_eq!(
            migration_stamp("2026_12_07_100005", &directory),
            "2027_01_01_000000"
        );

        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn item_names_are_studly_and_snake() {
        assert_eq!(
            item_names("post").unwrap(),
            ("Post".to_owned(), "post".to_owned())
        );
        assert_eq!(
            item_names("BlogPost").unwrap(),
            ("BlogPost".to_owned(), "blog_post".to_owned())
        );
        assert_eq!(
            item_names("send-digest").unwrap(),
            ("SendDigest".to_owned(), "send_digest".to_owned())
        );
        assert!(item_names("../post").is_err());
        assert!(item_names("9lives").is_err());
        assert!(item_names("").is_err());
    }

    #[test]
    fn suffixes_are_removed_only_from_longer_names() {
        assert_eq!(without_suffix("PostController", "Controller"), "Post");
        assert_eq!(without_suffix("postcontroller", "Controller"), "post");
        assert_eq!(without_suffix("Controller", "Controller"), "Controller");
        assert_eq!(without_suffix("PostSeeder", "Seeder"), "Post");
    }
}
