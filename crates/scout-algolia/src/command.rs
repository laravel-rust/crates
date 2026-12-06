//! The `algolia:sync` command, Laravel Rust's `scout:sync`.

use laravel::config::search::Search;
use laravel::console::{Console, command};
use serde_json::Value as Json;

use crate::Error;
use crate::api::Api;
use crate::config::Registered;
use crate::plan::unknown_attributes;
use crate::provider::DRIVER;
use crate::sync::{Inspection, Status, inspect, send};

/// Compare the settings of each model's Algolia index with your code's, and send yours.
///
/// It compares the models registered with `AlgoliaConfig::index`, in the application that
/// `AlgoliaConfig` describes, and fails unless `SEARCH_ENGINE` chooses the `algolia` engine.
/// Settings changed only in your code are sent. Settings someone changed in the Algolia
/// dashboard since they were last sent are shown, with the code that keeps them, and replaced
/// only when you say so.
#[command("algolia:sync")]
pub async fn sync(
    /// A model's struct name, such as `Post`, or its index's name. Without it, every registered model
    model: Option<String>,
    /// Replace settings changed in the Algolia dashboard without asking
    #[arg(long)]
    force: bool,
    /// Show what differs and change nothing. Exits with status 1 when an index differs from your code
    #[arg(long)]
    dry_run: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    // Another engine, such as one registered for a second Algolia application, has settings and
    // credentials of its own, which this command can't see.
    let engine = laravel::config().get::<Search>().map_or_else(
        || "database".to_owned(),
        |search| search.engine.driver().to_owned(),
    );
    if !engine.eq_ignore_ascii_case(DRIVER) {
        return Err(Error::OtherEngine(engine).into());
    }

    let api = Api::current()?;
    let registered = api.config.registered().to_vec();
    let chosen: Vec<&Registered> = match &model {
        None => registered.iter().collect(),
        Some(name) => {
            let found: Vec<&Registered> = registered
                .iter()
                .filter(|entry| entry.model == name || (entry.index)().name == *name)
                .collect();
            if found.is_empty() {
                return Err(unknown(name, &registered).into());
            }
            found
        }
    };
    if chosen.is_empty() {
        console.info(
            "No model is registered with `AlgoliaConfig::index`, so there's nothing to compare. `search:index` sends \
             every searchable model's settings.",
        );
        return Ok(0);
    }

    let mut differs = false;
    for entry in chosen {
        let index = (entry.index)();
        let inspection = inspect(&api, &index).await?;
        let status = inspection.status();
        let name = &index.name;
        let unknown = unknown_attributes(&index, &inspection.plan.settings);
        if !unknown.is_empty() {
            console.warn(format!(
                "The settings of index `{name}` name attributes that its records don't have, so Algolia can't use \
                 them: {}. A record holds only the fields marked with `#[search(..)]`, such as \
                 `#[search(filterable)]` on a number.",
                unknown.join(", ")
            ));
        }
        match status {
            Status::InSync => {
                console.success(format!("Index `{name}` has your code's settings."));
                if !dry_run {
                    send(&api, &inspection).await?;
                }
            }
            Status::Missing => {
                differs = true;
                if dry_run {
                    console.warn(format!("Index `{name}` doesn't exist yet."));
                } else {
                    send(&api, &inspection).await?;
                    console.success(format!("Index `{name}` created with your code's settings."));
                }
            }
            Status::CodeChanged => {
                differs = true;
                let changed = inspection.differences.join(", ");
                if dry_run {
                    console.warn(format!(
                        "Your code changed the settings of index `{name}`: {changed}."
                    ));
                } else {
                    send(&api, &inspection).await?;
                    console.success(format!(
                        "Sent your code's settings to index `{name}`: {changed}."
                    ));
                }
            }
            Status::DashboardChanged | Status::BothChanged | Status::Unsynced => {
                differs = true;
                console.warn(format!(
                    "These settings of index `{name}` {}:",
                    match status {
                        Status::DashboardChanged => "were changed in the Algolia dashboard",
                        Status::BothChanged =>
                            "were changed in the Algolia dashboard and in your code",
                        _ => "differ from your code, which hasn't sent them before",
                    }
                ));
                table(console, &inspection);
                console.note(
                    format!(
                        "To keep Algolia's values, add them to the settings of `{}` in your code:",
                        entry.model
                    ),
                    snippet(&inspection),
                );
                if dry_run {
                    continue;
                }
                let replace = force
                    || console
                        .confirm(format!(
                            "Replace them with your code's settings in index `{name}`?"
                        ))
                        .default(false)
                        .await?;
                if replace {
                    send(&api, &inspection).await?;
                    console.success(format!("Sent your code's settings to index `{name}`."));
                } else {
                    console.info(format!("Left index `{name}` as it is."));
                }
            }
        }
    }

    Ok(u8::from(dry_run && differs))
}

/// The settings that differ, with the index's value and the code's.
fn table(console: &mut Console, inspection: &Inspection) {
    let rows: Vec<[String; 3]> = inspection
        .differences
        .iter()
        .map(|name| {
            [
                name.clone(),
                shown(&inspection.current_value(name)),
                shown(&inspection.wanted[name.as_str()]),
            ]
        })
        .collect();
    console.table(["Setting", "In Algolia", "In your code"], rows);
}

/// A setting's value as the table shows it.
fn shown(value: &Json) -> String {
    match value {
        Json::Null => "(default)".to_owned(),
        other => other.to_string(),
    }
}

/// The `IndexSettings` calls that keep the index's values of the settings that differ.
fn snippet(inspection: &Inspection) -> String {
    inspection
        .differences
        .iter()
        .filter(|name| name.as_str() != "replicas")
        .map(|name| {
            format!(
                "    .set({}, json!({}))",
                Json::String(name.clone()),
                inspection.current_value(name)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The error for a model or index name that isn't registered.
fn unknown(name: &str, registered: &[Registered]) -> Error {
    let mut models: Vec<String> = registered
        .iter()
        .map(|entry| format!("`{}`", entry.model))
        .collect();
    models.sort();
    Error::Unsupported(if models.is_empty() {
        format!(
            "no model is registered with `AlgoliaConfig::index`, so there's no `{name}` to compare; register the \
             model's settings, or run `search:index`, which sends every searchable model's settings"
        )
    } else {
        format!(
            "no model registered with `AlgoliaConfig::index` is called `{name}` or has an index of that name; the \
             registered models are {}",
            models.join(", ")
        )
    })
}
