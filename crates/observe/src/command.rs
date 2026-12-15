//! The package's console commands.

use laravel::console::{Console, command};
use laravel_database::db::migrations::Migrator;

use crate::store::Observe;
use crate::store::prune::prune;

/// Create the tables of laravel-observe, or bring them up to this version of the package,
/// on the database they are kept in.
///
/// Tables on the application's own database are created by `migrate` as well. Tables on a
/// database of their own, named with `OBSERVE_DATABASE_URL` or `OBSERVE_DB_CONNECTION`,
/// are created by this command alone. Run it once when you deploy, from any one of the
/// applications that share the database.
#[command("observe:migrate")]
pub async fn observe_migrate(
    /// Run without asking for confirmation in production.
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    let Ok(observe) = laravel::resolve::<Observe>().await else {
        console.warn("laravel-observe is switched off (OBSERVE_ENABLED=false), so its tables are left as they are.");
        return Ok(());
    };

    if laravel::config().app.env.is_production() && !force {
        console.warn("The application is in production.");

        if !console
            .confirm("Are you sure you want to run this command?")
            .default(false)
            .await?
        {
            console.info("Command cancelled.");
            return Ok(());
        }
    }

    let connection = match observe.unconnected() {
        Some(reason) => {
            return Err(laravel::Error::msg(format!(
                "laravel-observe has no database to migrate: {reason}"
            )));
        }
        None => observe.connection()?,
    };
    let name = connection.name().to_owned();
    let migrations = crate::provider::migrations();
    let migrator = Migrator {
        connection,
        migrations: &migrations,
    };
    let ran = observe
        .stored(migrator.migrate(|migration| console.step(format!("Migrating `{migration}`..."))))
        .await?;

    match ran {
        0 => console.info(format!(
            "The tables of laravel-observe on the `{name}` connection are up to date."
        )),
        1 => console.success(format!("1 migration ran on the `{name}` connection.")),
        ran => console.success(format!("{ran} migrations ran on the `{name}` connection.")),
    }

    Ok(())
}

/// Clear out recorded data that is older than the settings keep, and fold old figures
/// from minutes into hours.
///
/// The server and the queue workers do this by themselves once an hour. Run the command
/// when neither is running for long, or after lowering `OBSERVE_KEEP_DAYS`.
///
/// An application that records clears its own data. One that only serves the dashboard
/// clears the data of the services it shows that no process records for any more.
#[command("observe:prune")]
pub async fn observe_prune(console: &mut Console) -> laravel::Result<()> {
    let observe = match laravel::resolve::<Observe>().await {
        Ok(observe) => observe,
        Err(_) => {
            console.warn("laravel-observe is switched off (OBSERVE_ENABLED=false), so there is nothing to clear.");
            return Ok(());
        }
    };

    if !observe.has_tables().await {
        if let Some(reason) = observe.unconnected() {
            console.warn(format!(
                "laravel-observe has no database to clear: {reason}."
            ));
            return Ok(());
        }

        console.warn(if observe.config.store().is_some() {
            "The tables of laravel-observe are missing. Run `observe:migrate` first."
        } else {
            "The tables of laravel-observe are missing. Run `migrate` first."
        });
        return Ok(());
    }

    let pruned = observe.stored(prune(&observe)).await?;

    let counted = |count: u64, one: &str, many: &str| {
        format!("{count} {}", if count == 1 { one } else { many })
    };

    console.line(format!(
        "Cleared {}, {}, {}, {} and {}. Folded the figures of {} into hourly rows.",
        counted(pruned.entries, "execution", "executions"),
        counted(pruned.logs, "log line", "log lines"),
        counted(pruned.figures, "row of figures", "rows of figures"),
        counted(pruned.errors, "error", "errors"),
        counted(pruned.operations, "operation", "operations"),
        counted(pruned.hours_folded, "hour", "hours"),
    ));

    Ok(())
}
