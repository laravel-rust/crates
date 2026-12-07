//! The `make:*` commands, the counterpart of the PHP package's generators.

mod files;
mod names;
mod rules;
mod schema;

use laravel::console::{Console, command};

use self::files::{STUBS, Workspace, render};
use self::names::Name;
use self::rules::FieldRules;
use self::schema::Column;
use crate::Error;

/// What `make:entity` and `make:repository` know about an entity.
struct Entity {
    name: Name,
    /// The columns of `--fillable`, or `None` without it.
    columns: Option<Vec<Column>>,
    rules: Vec<FieldRules>,
}

impl Entity {
    fn new(name: &str, fillable: Option<&str>, rules: Option<&str>) -> Result<Self, Error> {
        Ok(Self {
            name: Name::parse(name, "model")?,
            columns: fillable.map(schema::parse).transpose()?,
            rules: rules.map(rules::parse).transpose()?.unwrap_or_default(),
        })
    }
}

/// The workspace of the running application, with its generator settings.
fn workspace(force: bool) -> laravel::Result<Workspace> {
    let config = crate::cache::config();
    let root = laravel::config().app.base_path.clone();
    let workspace = Workspace::new(root, config.generator, force);
    workspace.check()?;
    Ok(workspace)
}

/// Whether an option such as `--validator` (yes), `--validator=no` or no option at all (`None`)
/// asks for the file.
fn wanted(option: Option<&str>) -> Option<bool> {
    option.map(|value| {
        !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "no" | "n" | "false" | "0"
        )
    })
}

/// Prints what `workspace` wrote, or the error, and returns the exit code.
fn finish(
    console: &mut Console,
    workspace: &mut Workspace,
    result: Result<(), Error>,
    what: &str,
) -> u8 {
    match result {
        Ok(()) => {
            for path in &workspace.written {
                console.info(format!("Wrote {path}"));
            }
            console.success(format!("{what} created successfully."));
            0
        }
        Err(error) => {
            console.error(error.to_string());
            if workspace.undo() {
                console.warn("The files written before the error were put back as they were.");
            }
            1
        }
    }
}

/// The import of `Sometimes`, for the fields a create may leave out.
const SOMETIMES: &str = "laravel::validation::Sometimes";

/// The paths of the generated items of an entity.
struct Paths {
    model: String,
    model_class: String,
    repository: String,
    eloquent: String,
    validator: String,
    presenter: String,
    transformer: String,
}

impl Paths {
    fn of(workspace: &Workspace, name: &Name) -> Self {
        let paths = &workspace.config.paths;
        let item = |module: &str, suffix: &str| {
            format!(
                "{}::{}{suffix}",
                workspace.module_path(module, &name.modules),
                name.class
            )
        };
        Self {
            model: item(&paths.models, ""),
            model_class: name.class.clone(),
            repository: item(&paths.interfaces, "Repository"),
            eloquent: item(&paths.repositories, "RepositoryEloquent"),
            validator: item(&paths.validators, "Validator"),
            presenter: item(&paths.presenters, "Presenter"),
            transformer: item(&paths.transformers, "Transformer"),
        }
    }
}

fn write_model(workspace: &mut Workspace, entity: &Entity) -> Result<(), Error> {
    let name = &entity.name;
    let columns = entity.columns.as_deref().unwrap_or_default();
    let mut imports = vec![
        "laravel::model::model".to_owned(),
        "laravel::time::Timestamp".to_owned(),
    ];
    for column in columns {
        if let Some(import) = column.import
            && !imports.iter().any(|existing| existing == import)
        {
            imports.push(import.to_owned());
        }
    }
    imports.sort();
    let imports: String = imports
        .iter()
        .map(|import| format!("use {import};\n"))
        .collect();
    let fields: String = columns
        .iter()
        .map(|column| {
            let default = if column.has_default {
                "    #[default]\n"
            } else {
                ""
            };
            format!(
                "{default}    pub {}: {},\n",
                column.name,
                column.field_type()
            )
        })
        .collect();

    let contents = render(
        &workspace.stub("model.stub")?,
        &[
            ("IMPORTS", imports),
            ("CLASS", name.class.clone()),
            ("WORDS", name.words()),
            ("TABLE", name.table()),
            ("FIELDS", fields),
        ],
    );
    let directory = workspace.directory(&workspace.config.paths.models.clone(), &name.modules);
    workspace.write(&directory.join(format!("{}.rs", name.snake())), &contents)?;
    workspace.declare(&directory, &name.snake(), &[&name.class], false)
}

fn write_migration(workspace: &mut Workspace, entity: &Entity) -> Result<(), Error> {
    let table = entity.name.table();
    let columns: String = entity
        .columns
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|column| format!("            {}\n", column.migration_line()))
        .collect();
    let contents = render(
        &workspace.stub("migration.stub")?,
        &[("TABLE", table.clone()), ("COLUMNS", columns)],
    );

    let path = match workspace.migration_for(&table) {
        Some(existing) if workspace.force => existing,
        Some(existing) => {
            return Err(Error::FileExists {
                path: workspace.relative(&existing),
            });
        }
        None => workspace.root.join(format!(
            "database/migrations/{}_create_{table}_table.rs",
            laravel::now().strftime("%Y_%m_%d_%H%M%S")
        )),
    };
    workspace.write(&path, &contents)
}

/// What the repository is given besides its searchable fields: the validator and the presenter
/// that make:entity writes with it.
#[derive(Debug, Clone, Copy, Default)]
struct Wiring {
    validator: bool,
    presenter: bool,
}

fn write_repository_files(
    workspace: &mut Workspace,
    entity: &Entity,
    wiring: Wiring,
    model_known: bool,
) -> Result<(), Error> {
    let name = &entity.name;
    let paths = Paths::of(workspace, name);

    let interface = render(
        &workspace.stub("repository.stub")?,
        &[
            ("MODEL_PATH", paths.model.clone()),
            ("MODEL", paths.model_class.clone()),
            ("CLASS", name.class.clone()),
            ("PLURAL_WORDS", name.plural_words()),
        ],
    );
    let interfaces = workspace.directory(&workspace.config.paths.interfaces.clone(), &name.modules);
    let file = format!("{}_repository", name.snake());
    workspace.write(&interfaces.join(format!("{file}.rs")), &interface)?;
    workspace.declare(
        &interfaces,
        &file,
        &[&format!("{}Repository", name.class)],
        false,
    )?;

    // The fields a request may search: the key and the columns of --fillable, text with `like`...
    let mut definition = String::new();
    if model_known {
        definition.push_str(&format!(
            "                .searchable(\"id\", {}::id, Operator::Equals)\n",
            paths.model_class
        ));
        for column in entity.columns.as_deref().unwrap_or_default() {
            if column.is_searchable() {
                let operator = if column.is_text() { "Like" } else { "Equals" };
                definition.push_str(&format!(
                    "                .searchable({:?}, {}::{}, Operator::{operator})\n",
                    column.name, paths.model_class, column.name
                ));
            }
        }
    }
    if wiring.validator {
        definition.push_str(&format!(
            "                .validator({}Validator)\n",
            name.class
        ));
    }
    if wiring.presenter {
        definition.push_str(&format!(
            "                .presenter({}Presenter)\n",
            name.class
        ));
    }

    let mut imports = Vec::new();
    let mut crate_items = vec![paths.model.clone(), paths.repository.clone()];
    if wiring.validator {
        crate_items.push(paths.validator.clone());
    }
    if wiring.presenter {
        crate_items.push(paths.presenter.clone());
    }
    crate_items.sort();
    let package = if definition.contains("Operator::") {
        "use laravel_repositories::{Operator, Repository, RequestCriteria};"
    } else {
        "use laravel_repositories::{Repository, RequestCriteria};"
    };
    imports.push(format!("{package}\n"));
    imports.push("\n".to_owned());
    for item in crate_items {
        imports.push(format!("use {item};\n"));
    }

    let eloquent = render(
        &workspace.stub("eloquent.stub")?,
        &[
            ("IMPORTS", imports.concat()),
            ("MODEL", paths.model_class.clone()),
            ("CLASS", name.class.clone()),
            ("PLURAL_WORDS", name.plural_words()),
            ("DEFINITION", definition),
        ],
    );
    let repositories =
        workspace.directory(&workspace.config.paths.repositories.clone(), &name.modules);
    let file = format!("{}_repository_eloquent", name.snake());
    workspace.write(&repositories.join(format!("{file}.rs")), &eloquent)?;
    workspace.declare(
        &repositories,
        &file,
        &[&format!("{}RepositoryEloquent", name.class)],
        false,
    )
}

fn write_bindings(workspace: &mut Workspace, name: &Name) -> Result<(), Error> {
    let paths = Paths::of(workspace, name);
    let directory = workspace.directory(&workspace.config.paths.bindings.clone(), &[]);
    let path = directory.join("bindings.rs");
    let mut contents = if path.exists() {
        std::fs::read_to_string(&path).map_err(|source| Error::Io {
            action: "read",
            path: path.clone(),
            source,
        })?
    } else {
        workspace.stub("bindings.stub")?
    };

    let function = if name.modules.is_empty() {
        format!("{}_repository", name.snake())
    } else {
        format!("{}_{}_repository", name.modules.join("_"), name.snake())
    };
    if contents.contains(&format!("async fn {function}(")) {
        if !workspace.force {
            return Err(Error::FileExists {
                path: workspace.relative(&path).join(format!("{function}()")),
            });
        }
        return Ok(());
    }

    contents.push_str(&render(
        &workspace.stub("binding.stub")?,
        &[
            ("REPOSITORY", format!("{}Repository", name.class)),
            ("ELOQUENT", format!("{}RepositoryEloquent", name.class)),
            ("REPOSITORY_PATH", paths.repository),
            ("ELOQUENT_PATH", paths.eloquent),
            ("SNAKE", function.trim_end_matches("_repository").to_owned()),
        ],
    ));
    // The file grows by one binding at a time, so it is written even when it exists...
    let force = std::mem::replace(&mut workspace.force, true);
    let written = workspace.write(&path, &contents);
    workspace.force = force;
    written?;
    workspace.declare(&directory, "bindings", &[], false)
}

fn write_criteria(workspace: &mut Workspace, name: &str) -> Result<(), Error> {
    let mut name = Name::parse(name, "criterion")?;
    if !name.class.ends_with("Criteria") {
        name.class.push_str("Criteria");
    }
    let contents = render(
        &workspace.stub("criteria.stub")?,
        &[("CLASS", name.class.clone())],
    );
    let directory = workspace.directory(&workspace.config.paths.criteria.clone(), &name.modules);
    workspace.write(&directory.join(format!("{}.rs", name.snake())), &contents)?;
    workspace.declare(&directory, &name.snake(), &[&name.class], false)
}

fn write_transformer(
    workspace: &mut Workspace,
    name: &Name,
    columns: Option<&[Column]>,
) -> Result<(), Error> {
    let paths = Paths::of(workspace, name);
    let variable = name.snake();
    let (imports, body) = match columns {
        Some(columns) => {
            let mut lines = vec![format!("            \"id\": {variable}.id,")];
            for column in columns {
                lines.push(format!(
                    "            {:?}: {variable}.{},",
                    column.name, column.name
                ));
            }
            lines.push(format!(
                "            \"created_at\": {variable}.created_at,"
            ));
            lines.push(format!(
                "            \"updated_at\": {variable}.updated_at,"
            ));
            (
                "use serde_json::{Value, json};\n".to_owned(),
                format!("        json!({{\n{}\n        }})", lines.join("\n")),
            )
        }
        None => (
            "use serde_json::Value;\n".to_owned(),
            format!(
                "        // List the fields the API shows, as `json!({{ \"id\": {variable}.id }})`...\n        serde_json::to_value({variable}).unwrap_or_default()"
            ),
        ),
    };
    let contents = render(
        &workspace.stub("transformer.stub")?,
        &[
            ("IMPORTS", imports),
            ("MODEL_PATH", paths.model),
            ("MODEL", paths.model_class),
            ("CLASS", name.class.clone()),
            ("WORDS", name.words()),
            ("SNAKE", variable),
            ("BODY", body),
        ],
    );
    let directory =
        workspace.directory(&workspace.config.paths.transformers.clone(), &name.modules);
    let file = format!("{}_transformer", name.snake());
    workspace.write(&directory.join(format!("{file}.rs")), &contents)?;
    workspace.declare(
        &directory,
        &file,
        &[&format!("{}Transformer", name.class)],
        false,
    )
}

fn write_presenter(workspace: &mut Workspace, name: &Name) -> Result<(), Error> {
    let paths = Paths::of(workspace, name);
    let contents = render(
        &workspace.stub("presenter.stub")?,
        &[
            ("MODEL_PATH", paths.model),
            ("MODEL", paths.model_class),
            ("TRANSFORMER_PATH", paths.transformer),
            ("CLASS", name.class.clone()),
            ("PLURAL_WORDS", name.plural_words()),
        ],
    );
    let directory = workspace.directory(&workspace.config.paths.presenters.clone(), &name.modules);
    let file = format!("{}_presenter", name.snake());
    workspace.write(&directory.join(format!("{file}.rs")), &contents)?;
    workspace.declare(
        &directory,
        &file,
        &[&format!("{}Presenter", name.class)],
        false,
    )
}

fn transformer_exists(workspace: &Workspace, name: &Name) -> bool {
    workspace
        .directory(&workspace.config.paths.transformers, &name.modules)
        .join(format!("{}_transformer.rs", name.snake()))
        .exists()
}

fn write_validator(
    workspace: &mut Workspace,
    name: &Name,
    fields: &[FieldRules],
) -> Result<(), Error> {
    let paths = Paths::of(workspace, name);
    let table = name.table();
    let (create, create_database, _) = rules::rules_code(fields, &paths.model_class, &table, false);
    let (update, update_database, uses_id) =
        rules::rules_code(fields, &paths.model_class, &table, true);
    let imports = if create_database || update_database {
        "use laravel::validation::{DatabaseRules, Rule, Rules};"
    } else if fields.is_empty() || (create == "Rules::new()" && update == "Rules::new()") {
        "use laravel::validation::Rules;"
    } else {
        "use laravel::validation::{Rule, Rules};"
    };
    let contents = render(
        &workspace.stub("validator.stub")?,
        &[
            ("IMPORTS", imports.to_owned()),
            ("MODEL_PATH", paths.model),
            ("MODEL", paths.model_class),
            ("CLASS", name.class.clone()),
            ("WORDS", name.words()),
            ("CREATE_RULES", create),
            ("UPDATE_RULES", update),
            ("ID", if uses_id { "id" } else { "_" }.to_owned()),
        ],
    );
    let directory = workspace.directory(&workspace.config.paths.validators.clone(), &name.modules);
    let file = format!("{}_validator", name.snake());
    workspace.write(&directory.join(format!("{file}.rs")), &contents)?;
    workspace.declare(
        &directory,
        &file,
        &[&format!("{}Validator", name.class)],
        false,
    )
}

fn write_controller(
    workspace: &mut Workspace,
    name: &Name,
    columns: Option<&[Column]>,
) -> Result<(), Error> {
    let paths = Paths::of(workspace, name);
    let mut imports = vec![
        "laravel::model::Model".to_owned(),
        "laravel::prelude::*".to_owned(),
        "serde::Serialize".to_owned(),
        "serde_json::{Value, json}".to_owned(),
    ];
    let fields = |create: bool, imports: &mut Vec<String>| -> String {
        let Some(columns) = columns else {
            return "    // The fields a request may write, such as `pub title: String,`.\n"
                .to_owned();
        };
        let mut fields = String::new();
        for column in columns {
            if let Some(import) = column.import
                && !imports.iter().any(|existing| existing == import)
            {
                imports.push(import.to_owned());
            }
            // A create may leave out a column with a default, which the database then fills...
            if create && column.has_default {
                if !imports.iter().any(|existing| existing == SOMETIMES) {
                    imports.push(SOMETIMES.to_owned());
                }
                fields.push_str(&format!(
                    "    #[serde(skip_serializing_if = \"Sometimes::is_missing\", serialize_with = \"laravel_repositories::sometimes::serialize\")]\n    pub {}: Sometimes<{}>,\n",
                    column.name,
                    column.field_type()
                ));
            } else {
                let rule = if column.nullable {
                    ""
                } else {
                    "    #[validate(required)]\n"
                };
                fields.push_str(&format!(
                    "{rule}    pub {}: {},\n",
                    column.name,
                    column.field_type()
                ));
            }
        }
        fields
    };
    let create_fields = fields(true, &mut imports);
    let update_fields = fields(false, &mut imports);
    imports.sort();
    let imports: String = imports
        .iter()
        .map(|import| format!("use {import};\n"))
        .collect();
    let module = name.table();
    let human = {
        let words = name.words();
        let mut characters = words.chars();
        characters
            .next()
            .map(|first| first.to_uppercase().chain(characters).collect())
            .unwrap_or_default()
    };
    let contents = render(
        &workspace.stub("controller.stub")?,
        &[
            ("MODEL_PATH", paths.model),
            ("MODEL", paths.model_class),
            ("REPOSITORY_PATH", paths.repository),
            ("CLASS", name.class.clone()),
            ("WORDS", name.words()),
            ("PLURAL_WORDS", name.plural_words()),
            ("HUMAN", human),
            ("SNAKE", name.snake()),
            ("MODULE", module.clone()),
            ("ROUTE", module.replace('_', "-")),
            ("IMPORTS", imports),
            ("CREATE_FIELDS", create_fields),
            ("UPDATE_FIELDS", update_fields),
        ],
    );
    let directory = workspace.directory(&workspace.config.paths.controllers.clone(), &name.modules);
    workspace.write(&directory.join(format!("{module}.rs")), &contents)?;
    workspace.declare(&directory, &module, &[], true)
}

/// Create a repository: its trait, its implementation, and the model and the migration.
///
/// The repository declares the key and the columns of --fillable as searchable, and pushes
/// RequestCriteria. Bind it in the container with make:bindings.
#[command("make:repository")]
pub async fn make_repository(
    /// The model's name, such as Post, or Blog/Post for a module of its own.
    name: String,
    /// The columns, as title:string,body:text:nullable,price:decimal(8,2):default(0).
    #[arg(long)]
    fillable: Option<String>,
    /// The validation rules, as "title=>required|min:2, body=>sometimes|min:10".
    #[arg(long)]
    rules: Option<String>,
    /// Gives the repository the entity's validator (make:validator writes it).
    #[arg(long, num_args = 0..=1, default_missing_value = "yes", value_name = "yes|no")]
    validator: Option<String>,
    /// Overwrite files that exist.
    #[arg(short, long)]
    force: bool,
    /// Don't write a migration.
    #[arg(long)]
    skip_migration: bool,
    /// Don't write a model.
    #[arg(long)]
    skip_model: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let mut workspace = workspace(force)?;
    let result = Entity::new(&name, fillable.as_deref(), rules.as_deref()).and_then(|entity| {
        let wiring = Wiring {
            validator: wanted(validator.as_deref()).unwrap_or(false),
            presenter: false,
        };
        write_repository(&mut workspace, &entity, wiring, skip_migration, skip_model)
    });
    Ok(finish(console, &mut workspace, result, "Repository"))
}

fn write_repository(
    workspace: &mut Workspace,
    entity: &Entity,
    wiring: Wiring,
    skip_migration: bool,
    skip_model: bool,
) -> Result<(), Error> {
    if !skip_migration {
        write_migration(workspace, entity)?;
    }
    if !skip_model {
        write_model(workspace, entity)?;
    }
    write_repository_files(
        workspace,
        entity,
        wiring,
        !skip_model || entity.columns.is_some(),
    )
}

/// Create an entity: a repository with its model and migration, and the presenter, transformer,
/// validator and handlers you ask for, bound in the container.
#[command("make:entity")]
pub async fn make_entity(
    /// The model's name, such as Post, or Blog/Post for a module of its own.
    name: String,
    /// The columns, as title:string,body:text:nullable,price:decimal(8,2):default(0).
    #[arg(long)]
    fillable: Option<String>,
    /// The validation rules, as "title=>required|min:2, body=>sometimes|min:10".
    #[arg(long)]
    rules: Option<String>,
    /// Write a validator, without asking.
    #[arg(long, num_args = 0..=1, default_missing_value = "yes", value_name = "yes|no")]
    validator: Option<String>,
    /// Write a presenter and a transformer, without asking.
    #[arg(long, num_args = 0..=1, default_missing_value = "yes", value_name = "yes|no")]
    presenter: Option<String>,
    /// Write RESTful handlers, without asking.
    #[arg(long, num_args = 0..=1, default_missing_value = "yes", value_name = "yes|no")]
    controller: Option<String>,
    /// Overwrite files that exist.
    #[arg(short, long)]
    force: bool,
    /// Don't write a migration.
    #[arg(long)]
    skip_migration: bool,
    /// Don't write a model.
    #[arg(long)]
    skip_model: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let mut workspace = workspace(force)?;
    let entity = match Entity::new(&name, fillable.as_deref(), rules.as_deref()) {
        Ok(entity) => entity,
        Err(error) => {
            console.error(error.to_string());
            return Ok(1);
        }
    };

    let with_presenter = match wanted(presenter.as_deref()) {
        Some(answer) => answer,
        None => {
            console
                .confirm("Would you like to create a Presenter?")
                .default(false)
                .await?
        }
    };
    let with_validator = match wanted(validator.as_deref()) {
        Some(answer) => answer,
        None => {
            console
                .confirm("Would you like to create a Validator?")
                .default(false)
                .await?
        }
    };
    let with_controller = match wanted(controller.as_deref()) {
        Some(answer) => answer,
        None => {
            console
                .confirm("Would you like to create a Controller?")
                .default(false)
                .await?
        }
    };

    let result = (|| {
        if with_presenter {
            if !transformer_exists(&workspace, &entity.name) || workspace.force {
                write_transformer(&mut workspace, &entity.name, entity.columns.as_deref())?;
            }
            write_presenter(&mut workspace, &entity.name)?;
        }
        if with_validator {
            write_validator(&mut workspace, &entity.name, &entity.rules)?;
        }
        if with_controller {
            write_controller(&mut workspace, &entity.name, entity.columns.as_deref())?;
        }
        let wiring = Wiring {
            validator: with_validator,
            presenter: with_presenter,
        };
        write_repository(&mut workspace, &entity, wiring, skip_migration, skip_model)?;
        write_bindings(&mut workspace, &entity.name)
    })();
    Ok(finish(console, &mut workspace, result, "Entity"))
}

/// Create a criterion, a reusable change to a repository's query.
#[command("make:criteria")]
pub async fn make_criteria(
    /// The criterion's name, such as Published; Criteria is added to it.
    name: String,
    /// Overwrite the file if it exists.
    #[arg(short, long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let mut workspace = workspace(force)?;
    let result = write_criteria(&mut workspace, &name);
    Ok(finish(console, &mut workspace, result, "Criteria"))
}

/// Create a presenter, which presents a model with its transformer.
#[command("make:presenter")]
pub async fn make_presenter(
    /// The model's name, such as Post.
    name: String,
    /// Write the transformer too, without asking (it's asked for when it doesn't exist).
    #[arg(long, num_args = 0..=1, default_missing_value = "yes", value_name = "yes|no")]
    transformer: Option<String>,
    /// Overwrite files that exist.
    #[arg(short, long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let mut workspace = workspace(force)?;
    let name = match Name::parse(&name, "presenter") {
        Ok(name) => name,
        Err(error) => {
            console.error(error.to_string());
            return Ok(1);
        }
    };
    let with_transformer = match wanted(transformer.as_deref()) {
        Some(answer) => answer,
        None if transformer_exists(&workspace, &name) => false,
        // The presenter names the transformer, so the default is to write it...
        None => {
            console
                .confirm("Would you like to create a Transformer?")
                .default(true)
                .await?
        }
    };
    let result = (|| {
        if with_transformer {
            write_transformer(&mut workspace, &name, None)?;
        }
        write_presenter(&mut workspace, &name)
    })();
    Ok(finish(console, &mut workspace, result, "Presenter"))
}

/// Create a transformer, which turns a model into the JSON of the API.
#[command("make:transformer")]
pub async fn make_transformer(
    /// The model's name, such as Post.
    name: String,
    /// The model's columns, to list in the JSON, as for make:entity.
    #[arg(long)]
    fillable: Option<String>,
    /// Overwrite the file if it exists.
    #[arg(short, long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let mut workspace = workspace(force)?;
    let result = Entity::new(&name, fillable.as_deref(), None).and_then(|entity| {
        write_transformer(&mut workspace, &entity.name, entity.columns.as_deref())
    });
    Ok(finish(console, &mut workspace, result, "Transformer"))
}

/// Create a validator, with the rules a model's writes must pass.
#[command("make:validator")]
pub async fn make_validator(
    /// The model's name, such as Post.
    name: String,
    /// The validation rules, as "title=>required|min:2, body=>sometimes|min:10".
    #[arg(long)]
    rules: Option<String>,
    /// Overwrite the file if it exists.
    #[arg(short, long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let mut workspace = workspace(force)?;
    let result = Entity::new(&name, None, rules.as_deref())
        .and_then(|entity| write_validator(&mut workspace, &entity.name, &entity.rules));
    Ok(finish(console, &mut workspace, result, "Validator"))
}

/// Bind a model's repository trait to its implementation in the container.
#[command("make:bindings")]
pub async fn make_bindings(
    /// The model's name, such as Post.
    name: String,
    /// Don't fail when the binding exists.
    #[arg(short, long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let mut workspace = workspace(force)?;
    let result =
        Name::parse(&name, "binding").and_then(|name| write_bindings(&mut workspace, &name));
    Ok(finish(console, &mut workspace, result, "Bindings"))
}

/// Create RESTful handlers for a model's repository: index, store, show, update and destroy.
#[command("make:rest-controller")]
pub async fn make_rest_controller(
    /// The model's name, such as Post.
    name: String,
    /// The model's columns, for the input of store and update, as for make:entity.
    #[arg(long)]
    fillable: Option<String>,
    /// Overwrite the file if it exists.
    #[arg(short, long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let mut workspace = workspace(force)?;
    let result = Entity::new(&name, fillable.as_deref(), None).and_then(|entity| {
        write_controller(&mut workspace, &entity.name, entity.columns.as_deref())
    });
    Ok(finish(console, &mut workspace, result, "Controller"))
}

/// Copy the generators' stubs into the application, to change what the make commands write.
///
/// The stubs go to the directory REPOSITORY_GENERATOR_STUBS_PATH names, or to
/// stubs/repositories. Set the variable to that directory, and the generators read them there.
#[command("repository:stubs")]
pub async fn publish_stubs(
    /// Overwrite stubs that exist.
    #[arg(short, long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let mut workspace = workspace(force)?;
    let directory = workspace.root.join(
        workspace
            .config
            .stubs_path
            .clone()
            .unwrap_or_else(|| "stubs/repositories".into()),
    );
    let mut result = Ok(());
    for (name, contents) in STUBS {
        let path = directory.join(name);
        if path.exists() && !force {
            console.warn(format!(
                "{} exists; pass --force to overwrite it",
                workspace.relative(&path).display()
            ));
            continue;
        }
        if let Err(error) = workspace.write(&path, contents) {
            result = Err(error);
            break;
        }
    }
    if workspace.config.stubs_path.is_none() {
        console.info(
            "Set REPOSITORY_GENERATOR_STUBS_PATH=stubs/repositories so the generators read them.",
        );
    }
    Ok(finish(console, &mut workspace, result, "Stubs"))
}
