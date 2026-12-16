//! `module:migrate`, `module:migrate-status`, `module:migrate-rollback`, `module:migrate-reset`,
//! `module:migrate-refresh` and `module:seed`.

use std::collections::BTreeSet;

use laravel::console::{Console, command};
use laravel::container::Inject;
use laravel::db::{Connection, Seeders};
use laravel_database::db::migrations::{Migrator, Ran};
use laravel_database::db::seeders::SeedersInternals as _;
use serde_json::json;

use super::{Direction, Setup, confirmed, fail};
use crate::Error;
use crate::registry::ModuleInfo;

/// The connection a command uses: the one named with `--database`, or the default one.
fn connection(database: Option<&str>) -> laravel::Result<Connection> {
    match database {
        Some(name) => laravel::db::connection(name),
        None => laravel::db::default_connection(),
    }
}

/// Run `future` with the named connection as the default one, as the framework's database
/// commands do, so that queries in migrations and seeders use it.
async fn on_database<T>(database: Option<&str>, future: impl Future<Output = T>) -> T {
    match database {
        Some(name) => laravel::db::using_connection(name, future).await,
        None => future.await,
    }
}

/// The rows of the `migrations` table that belong to a module.
fn ran_by(info: &ModuleInfo, ran: &[Ran]) -> Vec<(String, i64)> {
    let names = info.migrations();
    ran.iter()
        .filter(|ran| names.contains(&ran.name.as_str()))
        .map(|ran| (ran.name.clone(), ran.batch))
        .collect()
}

/// Run modules' pending migrations.
///
/// Only the modules' own migrations run, not the application's or other modules'.
#[command("module:migrate")]
pub async fn migrate(
    /// The modules to migrate.
    #[arg(value_name = "MODULE")]
    modules: Vec<String>,
    /// Migrate every enabled module.
    #[arg(long, short)]
    all: bool,
    /// The order of the modules `--all` selects, by priority.
    #[arg(long, short, value_enum, default_value_t = Direction::Asc)]
    direction: Direction,
    /// The database connection to use.
    #[arg(long, value_name = "CONNECTION")]
    database: Option<String>,
    /// Run without asking for confirmation in production.
    #[arg(long)]
    force: bool,
    /// Run each module's seeder after its migrations.
    #[arg(long)]
    seed: bool,
    seeders: Inject<Seeders>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return Ok(fail(console, &error)),
    };
    let selected = match setup.select(&modules, all, true, direction) {
        Ok(selected) => selected,
        Err(error) => return Ok(fail(console, &error)),
    };
    if !confirmed(
        force,
        console,
        "The application is in production. Run the modules' migrations?",
    )
    .await?
    {
        return Ok(1);
    }

    let database = database.as_deref();
    let mut failed = false;
    for info in &selected {
        failed |= migrate_module(info, database, console).await? != 0;
        if seed && !failed {
            failed |= seed_module(info, None, database, &seeders, console).await? != 0;
        }
    }
    Ok(u8::from(failed))
}

async fn migrate_module(
    info: &ModuleInfo,
    database: Option<&str>,
    console: &mut Console,
) -> laravel::Result<u8> {
    if info.migrations().is_empty() {
        console.info(format!("Module [{}] has no migrations.", info.name()));
        return Ok(0);
    }

    let connection = connection(database)?;
    let migrations = info.module().migration_set();
    let migrator = Migrator {
        connection,
        migrations,
    };
    let mut started = Vec::new();
    let count = on_database(
        database,
        migrator.migrate(|name| started.push(name.to_owned())),
    )
    .await;
    for name in &started {
        console.step(format!("Migrated {name}"));
    }
    match count? {
        0 => console.info(format!("Module [{}] has nothing to migrate.", info.name())),
        1 => console.success(format!("Module [{}] migrated: 1 migration.", info.name())),
        count => console.success(format!(
            "Module [{}] migrated: {count} migrations.",
            info.name()
        )),
    }
    Ok(0)
}

/// Show which migrations of modules have run.
#[command("module:migrate-status")]
pub async fn migrate_status(
    /// The modules.
    #[arg(value_name = "MODULE")]
    modules: Vec<String>,
    /// Every enabled module.
    #[arg(long, short)]
    all: bool,
    /// The order of the modules `--all` selects, by priority.
    #[arg(long, short, value_enum, default_value_t = Direction::Asc)]
    direction: Direction,
    /// The database connection to use.
    #[arg(long, value_name = "CONNECTION")]
    database: Option<String>,
    /// Print the status as JSON.
    #[arg(long)]
    json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return Ok(fail(console, &error)),
    };
    let selected = match setup.select(&modules, all, true, direction) {
        Ok(selected) => selected,
        Err(error) => return Ok(fail(console, &error)),
    };

    let database = database.as_deref();
    let connection = connection(database)?;
    let table = connection.schema().has_table("migrations").await?;
    let migrations = laravel::db::Migrations::default();
    let ran = Migrator {
        connection,
        migrations: &migrations,
    }
    .ran()
    .await?;

    let mut report = Vec::new();
    for info in &selected {
        let rows: Vec<_> = info
            .migrations()
            .into_iter()
            .map(|name| {
                let batch = ran.iter().find(|ran| ran.name == name).map(|ran| ran.batch);
                (name, batch)
            })
            .collect();
        report.push((info.name().to_owned(), rows));
    }

    if json {
        let modules: Vec<_> = report
            .iter()
            .map(|(name, rows)| {
                json!({
                    "name": name,
                    "migrations": rows.iter().map(|(migration, batch)| json!({
                        "name": migration,
                        "ran": batch.is_some(),
                        "batch": batch,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        console.line(json!({ "modules": modules, "migration_table": table }).to_string());
        return Ok(0);
    }

    for (name, rows) in report {
        if rows.is_empty() {
            console.info(format!("Module [{name}] has no migrations."));
            continue;
        }
        console.info(format!("Module [{name}]"));
        console.table(
            ["Migration", "Batch", "Status"],
            rows.iter().map(|(migration, batch)| {
                [
                    (*migration).to_owned(),
                    batch.map(|batch| batch.to_string()).unwrap_or_default(),
                    if batch.is_some() { "ran" } else { "pending" }.to_owned(),
                ]
            }),
        );
    }
    Ok(0)
}

/// Which migrations a rollback undoes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Undo {
    /// The module's last batch.
    LastBatch,
    /// Every migration of the module that ran.
    All,
}

/// Undo the last batch of modules' migrations.
///
/// Each migration is undone by the rollback its module registered.
#[command("module:migrate-rollback")]
pub async fn migrate_rollback(
    /// The modules.
    #[arg(value_name = "MODULE")]
    modules: Vec<String>,
    /// Every enabled module.
    #[arg(long, short)]
    all: bool,
    /// The order of the modules `--all` selects, by priority.
    #[arg(long, short, value_enum, default_value_t = Direction::Desc)]
    direction: Direction,
    /// The database connection to use.
    #[arg(long, value_name = "CONNECTION")]
    database: Option<String>,
    /// Run without asking for confirmation in production.
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    undo(
        &modules,
        all,
        direction,
        database.as_deref(),
        force,
        Undo::LastBatch,
        console,
    )
    .await
}

/// Undo every migration of modules that ran.
///
/// Each migration is undone by the rollback its module registered.
#[command("module:migrate-reset")]
pub async fn migrate_reset(
    /// The modules.
    #[arg(value_name = "MODULE")]
    modules: Vec<String>,
    /// Every enabled module.
    #[arg(long, short)]
    all: bool,
    /// The order of the modules `--all` selects, by priority.
    #[arg(long, short, value_enum, default_value_t = Direction::Desc)]
    direction: Direction,
    /// The database connection to use.
    #[arg(long, value_name = "CONNECTION")]
    database: Option<String>,
    /// Run without asking for confirmation in production.
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    undo(
        &modules,
        all,
        direction,
        database.as_deref(),
        force,
        Undo::All,
        console,
    )
    .await
}

/// Undo modules' migrations and run them again.
///
/// Each migration is undone by the rollback its module registered.
#[command("module:migrate-refresh")]
pub async fn migrate_refresh(
    /// The modules.
    #[arg(value_name = "MODULE")]
    modules: Vec<String>,
    /// Every enabled module.
    #[arg(long, short)]
    all: bool,
    /// The database connection to use.
    #[arg(long, value_name = "CONNECTION")]
    database: Option<String>,
    /// Run without asking for confirmation in production.
    #[arg(long)]
    force: bool,
    /// Run each module's seeder at the end.
    #[arg(long)]
    seed: bool,
    seeders: Inject<Seeders>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return Ok(fail(console, &error)),
    };
    let selected = match setup.select(&modules, all, true, Direction::Asc) {
        Ok(selected) => selected,
        Err(error) => return Ok(fail(console, &error)),
    };
    if !confirmed(
        force,
        console,
        "The application is in production. Undo and run the modules' migrations again?",
    )
    .await?
    {
        return Ok(1);
    }

    let database = database.as_deref();
    for info in &selected {
        if undo_module(info, database, Undo::All, console).await? != 0 {
            return Ok(1);
        }
        if migrate_module(info, database, console).await? != 0 {
            return Ok(1);
        }
        if seed && seed_module(info, None, database, &seeders, console).await? != 0 {
            return Ok(1);
        }
    }
    Ok(0)
}

async fn undo(
    modules: &[String],
    all: bool,
    direction: Direction,
    database: Option<&str>,
    force: bool,
    which: Undo,
    console: &mut Console,
) -> laravel::Result<u8> {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return Ok(fail(console, &error)),
    };
    let selected = match setup.select(modules, all, true, direction) {
        Ok(selected) => selected,
        Err(error) => return Ok(fail(console, &error)),
    };
    if !confirmed(
        force,
        console,
        "The application is in production. Undo the modules' migrations?",
    )
    .await?
    {
        return Ok(1);
    }

    let mut failed = false;
    for info in &selected {
        failed |= undo_module(info, database, which, console).await? != 0;
    }
    Ok(u8::from(failed))
}

/// Undo a module's migrations, newest first, each in a transaction with the removal of its row.
async fn undo_module(
    info: &ModuleInfo,
    database: Option<&str>,
    which: Undo,
    console: &mut Console,
) -> laravel::Result<u8> {
    let connection = connection(database)?;
    let migrations = laravel::db::Migrations::default();
    let ran = Migrator {
        connection: connection.clone(),
        migrations: &migrations,
    }
    .ran()
    .await?;
    let mut ran = ran_by(info, &ran);
    if which == Undo::LastBatch {
        let last = ran.iter().map(|(_, batch)| *batch).max();
        ran.retain(|(_, batch)| Some(*batch) == last);
    }
    ran.sort_by(|a, b| b.0.cmp(&a.0));

    if ran.is_empty() {
        console.info(format!("Nothing to roll back in module [{}].", info.name()));
        return Ok(0);
    }

    let missing: Vec<&str> = ran
        .iter()
        .filter(|(name, _)| info.module().rollback_for(name).is_none())
        .map(|(name, _)| name.as_str())
        .collect();
    if !missing.is_empty() {
        console.error(
            Error::Scaffold(format!(
                "Module [{}] has no rollback for {}. Laravel's migrations only run forward: undo a change with a new migration, or register a rollback with `Module::rollback`.",
                info.name(),
                missing.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ")
            ))
            .to_string(),
        );
        return Ok(1);
    }

    for (name, _) in &ran {
        let rollback = info
            .module()
            .rollback_for(name)
            .expect("every rollback was found");
        let name = name.clone();
        on_database(
            database,
            connection.transaction(async |tx| {
                rollback(tx).await?;
                laravel::db::query!(tx, "DELETE FROM migrations WHERE migration = {name}")
                    .delete()
                    .await?;
                Ok(())
            }),
        )
        .await?;
        console.step(format!("Rolled back {name}"));
    }
    console.success(format!(
        "Module [{}] rolled back: {} migration{}.",
        info.name(),
        ran.len(),
        if ran.len() == 1 { "" } else { "s" }
    ));
    Ok(0)
}

/// Run modules' seeders.
///
/// Each module's own seeder is named after the module. `--class` runs another of its seeders.
#[command("module:seed")]
pub async fn seed(
    /// The modules to seed.
    #[arg(value_name = "MODULE")]
    modules: Vec<String>,
    /// Seed every enabled module.
    #[arg(long, short)]
    all: bool,
    /// The order of the modules `--all` selects, by priority.
    #[arg(long, short, value_enum, default_value_t = Direction::Asc)]
    direction: Direction,
    /// Run this seeder of each module instead, such as `posts` for `blog_posts`.
    #[arg(long, value_name = "SEEDER")]
    class: Option<String>,
    /// The database connection to use.
    #[arg(long, value_name = "CONNECTION")]
    database: Option<String>,
    /// Run without asking for confirmation in production.
    #[arg(long)]
    force: bool,
    seeders: Inject<Seeders>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return Ok(fail(console, &error)),
    };
    let selected = match setup.select(&modules, all, true, direction) {
        Ok(selected) => selected,
        Err(error) => return Ok(fail(console, &error)),
    };
    if !confirmed(
        force,
        console,
        "The application is in production. Seed the modules?",
    )
    .await?
    {
        return Ok(1);
    }

    let mut failed = false;
    for info in &selected {
        failed |= seed_module(
            info,
            class.as_deref(),
            database.as_deref(),
            &seeders,
            console,
        )
        .await?
            != 0;
    }
    Ok(u8::from(failed))
}

async fn seed_module(
    info: &ModuleInfo,
    class: Option<&str>,
    database: Option<&str>,
    seeders: &Seeders,
    console: &mut Console,
) -> laravel::Result<u8> {
    let candidates: Vec<String> = match class {
        Some(class) => {
            let prefix = info
                .crate_name()
                .map_or_else(|| info.module().seeder_name(), ToOwned::to_owned);
            vec![format!("{prefix}_{class}"), class.to_owned()]
        }
        None => vec![info.module().seeder_name()],
    };
    let Some(seeder) = candidates
        .iter()
        .find_map(|name| seeders.find(Some(name)).ok())
    else {
        let message = format!(
            "Module [{}] has no seeder named `{}`.",
            info.name(),
            candidates[0]
        );
        // A module without its own seeder has nothing to seed, but a seeder asked for by name
        // must exist.
        if class.is_some() {
            console.error(message);
            return Ok(1);
        }
        console.warn(message);
        return Ok(0);
    };

    console.info(format!("Seeding module [{}]", info.name()));
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let seeding = on_database(
        database,
        laravel_database::db::seeders::run((seeder.run)(), BTreeSet::new(), Some(sender)),
    );
    let result = seeding.await;
    while let Ok(finished) = receiver.try_recv() {
        let duration = format!("{:.1}ms", finished.duration.as_secs_f64() * 1000.0);
        match (finished.failed, finished.error) {
            (false, _) => console.success(format!("{}  {duration}", finished.name)),
            (true, Some(error)) => {
                console.error(format!("{} failed  {duration}\n{error}", finished.name))
            }
            (true, None) => console.error(format!("{} failed  {duration}", finished.name)),
        }
    }

    match result {
        Ok(_) => {
            console.success(format!("Module [{}] seeded.", info.name()));
            Ok(0)
        }
        Err(error) => {
            console.error(format!(
                "Module [{}] seeding failed: {error:#}",
                info.name()
            ));
            Ok(1)
        }
    }
}
