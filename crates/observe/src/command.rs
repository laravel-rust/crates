//! The package's console commands.

use laravel::console::{Console, command};

use crate::store::Observe;
use crate::store::prune::prune;

/// Clear out recorded data that is older than the settings keep, and fold old figures
/// from minutes into hours.
///
/// The server and the queue workers do this by themselves once an hour. Run the command
/// when neither is running for long, or after lowering `OBSERVE_KEEP_DAYS`.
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
        console.warn("The tables of laravel-observe are missing. Run `migrate` first.");
        return Ok(());
    }

    let pruned = prune(&observe).await?;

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
