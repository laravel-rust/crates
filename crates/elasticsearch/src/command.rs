//! The console commands: the cluster at a glance, and indices and aliases by hand.

use std::path::Path;

use laravel::console::{Console, command};
use serde_json::{Value, json};

use crate::connection::Connection;
use crate::error::Error;
use crate::manager::Manager;

/// The connection a command works on: the one it names, or the default one.
fn connection(name: Option<&str>) -> Result<Connection, Error> {
    let manager = Manager::current()?;

    match name {
        Some(name) => manager.connection(name),
        None => manager.default_connection(),
    }
}

/// A file of JSON a command was pointed at. A relative path is taken from where the command
/// is run.
fn read(path: &str) -> Result<Value, Error> {
    let wrong = |reason: String| Error::File {
        path: path.to_owned(),
        reason,
    };
    let text =
        std::fs::read_to_string(Path::new(path)).map_err(|error| wrong(error.to_string()))?;

    serde_json::from_str(&text).map_err(|error| wrong(format!("it isn't JSON: {error}")))
}

/// Show the cluster a connection reaches: its name, its version and its health.
#[command("elasticsearch:info")]
pub async fn info(
    /// The connection, instead of the default one
    #[arg(long, value_name = "NAME")]
    connection: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let cluster = self::connection(connection.as_deref())?;
    let about = match cluster.info().await {
        Ok(about) => about,
        Err(error) => {
            console.error(error.to_string());
            return Ok(1);
        }
    };
    let health = cluster.health().await.unwrap_or(Value::Null);
    let text = |name: &str| match health.get(name) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => "unknown".to_owned(),
        Some(other) => other.to_string(),
    };

    console.table(
        ["Connection".to_owned(), cluster.name().to_owned()],
        [
            ["Hosts".to_owned(), cluster.config().hosts.join(", ")],
            ["Cluster".to_owned(), about.cluster_name],
            ["Version".to_owned(), about.version.number],
            ["Answered by".to_owned(), about.name],
            ["Health".to_owned(), text("status")],
            ["Nodes".to_owned(), text("number_of_nodes")],
            ["Shards not assigned".to_owned(), text("unassigned_shards")],
        ],
    );

    Ok(u8::from(
        health.get("status").and_then(Value::as_str) == Some("red"),
    ))
}

/// List the indices a connection can see, with their health, documents and size.
#[command("elasticsearch:indices")]
pub async fn indices(
    /// The connection, instead of the default one
    #[arg(long, value_name = "NAME")]
    connection: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let rows = self::connection(connection.as_deref())?.indices().await?;
    if rows.is_empty() {
        console.info("The cluster has no indices that this connection can see.");
        return Ok(());
    }

    let cell = |row: &Value, name: &str| {
        row.get(name)
            .and_then(Value::as_str)
            .unwrap_or("-")
            .to_owned()
    };
    console.table(
        [
            "Index",
            "Health",
            "Status",
            "Documents",
            "Size",
            "Shards",
            "Replicas",
        ],
        rows.iter().map(|row| {
            let size = row
                .get("store.size")
                .and_then(Value::as_str)
                .and_then(|bytes| bytes.parse::<u64>().ok());

            [
                cell(row, "index"),
                cell(row, "health"),
                cell(row, "status"),
                cell(row, "docs.count"),
                size.map_or_else(|| "-".to_owned(), bytes),
                cell(row, "pri"),
                cell(row, "rep"),
            ]
        }),
    );

    Ok(())
}

/// `1536` as `1.5 KB`.
fn bytes(size: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    #[allow(clippy::cast_precision_loss)]
    let mut value = size as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }

    if unit == 0 {
        format!("{size} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Check whether an index exists. The command fails when it doesn't.
#[command("elasticsearch:index-exists")]
pub async fn index_exists(
    /// The index
    index: String,
    /// The connection, instead of the default one
    #[arg(long, value_name = "NAME")]
    connection: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    if self::connection(connection.as_deref())?
        .index(&index)
        .exists()
        .await?
    {
        console.info(format!("Index `{index}` exists."));
        Ok(0)
    } else {
        console.warn(format!("Index `{index}` doesn't exist."));
        Ok(1)
    }
}

/// Create an index, with Elasticsearch's defaults or with the settings, mappings and
/// aliases of a JSON file.
#[command("elasticsearch:index-create")]
pub async fn index_create(
    /// The index
    index: String,
    /// A JSON file with the body of the create index call: `settings`, `mappings`, `aliases`
    #[arg(long, value_name = "FILE")]
    body: Option<String>,
    /// The connection, instead of the default one
    #[arg(long, value_name = "NAME")]
    connection: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let target = self::connection(connection.as_deref())?.index(&index);
    let made = match body {
        Some(path) => target.create_with(read(&path)?).await,
        None => target.create().await,
    };

    match made {
        Ok(_) => {
            console.success(format!("Index `{index}` was created."));
            Ok(0)
        }
        Err(error) if error.kind() == Some("resource_already_exists_exception") => {
            console.warn(format!(
                "Index `{index}` exists already. Nothing was changed."
            ));
            Ok(1)
        }
        Err(error) => Err(error.into()),
    }
}

/// Delete an index and every document in it.
#[command("elasticsearch:index-delete")]
pub async fn index_delete(
    /// The index
    index: String,
    /// Delete without asking, in production too
    #[arg(long)]
    force: bool,
    /// The connection, instead of the default one
    #[arg(long, value_name = "NAME")]
    connection: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let target = self::connection(connection.as_deref())?.index(&index);

    if !target.exists().await? {
        console.warn(format!(
            "Index `{index}` doesn't exist. Nothing was deleted."
        ));
        return Ok(1);
    }
    if !force {
        let documents = match target.count().await.unwrap_or(0) {
            1 => "1 document".to_owned(),
            count => format!("{count} documents"),
        };
        if laravel::config().app.env.is_production() {
            console.warn("The application is in production.");
        }

        // Without a terminal nobody can say yes: nothing is deleted, and the command
        // fails, as Laravel's own commands do when they are not confirmed.
        if !console
            .confirm(format!("Delete index `{index}` and its {documents}?"))
            .default(false)
            .await?
        {
            console.info("Command cancelled.");
            return Ok(1);
        }
    }

    target.delete().await?;
    console.success(format!("Index `{index}` was deleted."));
    Ok(0)
}

/// Create an index with the mapping of a JSON file, or add the file's fields to the
/// mapping of the index that is there.
#[command("elasticsearch:index-mapping")]
pub async fn index_mapping(
    /// The index
    index: String,
    /// A JSON file with the mapping: `{ "properties": { .. } }`
    file: String,
    /// The connection, instead of the default one
    #[arg(long, value_name = "NAME")]
    connection: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let target = self::connection(connection.as_deref())?.index(&index);
    let mut mapping = read(&file)?;
    // The PHP package's files wrap the mapping in `body`, and a file may have been written
    // for the create index call: both are read.
    for wrapper in ["body", "mappings"] {
        if let Some(inner) = mapping.get_mut(wrapper).filter(|inner| inner.is_object()) {
            mapping = inner.take();
        }
    }

    if target.exists().await? {
        target.put_mapping(&mapping).await?;
        console.success(format!("The mapping of index `{index}` was updated."));
    } else {
        target.create_with(json!({ "mappings": mapping })).await?;
        console.success(format!("Index `{index}` was created with the mapping."));
    }

    Ok(())
}

/// Give an index an alias.
#[command("elasticsearch:alias-create")]
pub async fn alias_create(
    /// The index
    index: String,
    /// The alias
    alias: String,
    /// The connection, instead of the default one
    #[arg(long, value_name = "NAME")]
    connection: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    self::connection(connection.as_deref())?
        .index(&index)
        .put_alias(&alias)
        .await?;
    console.success(format!("Alias `{alias}` now points to index `{index}`."));

    Ok(())
}

/// Take an alias away from an index.
#[command("elasticsearch:alias-remove-index")]
pub async fn alias_remove_index(
    /// The index
    index: String,
    /// The alias
    alias: String,
    /// The connection, instead of the default one
    #[arg(long, value_name = "NAME")]
    connection: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    if self::connection(connection.as_deref())?
        .index(&index)
        .delete_alias(&alias)
        .await?
    {
        console.success(format!(
            "Alias `{alias}` no longer points to index `{index}`."
        ));
        Ok(0)
    } else {
        console.warn(format!(
            "Index `{index}` has no alias `{alias}`. Nothing was changed."
        ));
        Ok(1)
    }
}

/// Move an alias from one index to another in a single step, so that it never points to
/// neither or to both.
#[command("elasticsearch:alias-switch-index")]
pub async fn alias_switch_index(
    /// The index the alias moves to
    new_index: String,
    /// The index the alias moves away from
    old_index: String,
    /// The alias
    alias: String,
    /// The connection, instead of the default one
    #[arg(long, value_name = "NAME")]
    connection: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    self::connection(connection.as_deref())?
        .update_aliases(json!([
            { "remove": { "index": old_index, "alias": alias } },
            { "add": { "index": new_index, "alias": alias } },
        ]))
        .await?;
    console.success(format!(
        "Alias `{alias}` moved from index `{old_index}` to index `{new_index}`."
    ));

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_written_in_the_unit_that_fits() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1023), "1023 B");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(bytes(3 * 1024 * 1024 * 1024), "3.0 GB");
    }
}
