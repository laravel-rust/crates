//! What the database says about the application's tables, for the index advice.

use std::collections::HashMap;
use std::sync::PoisonError;
use std::time::{Duration, Instant};

use laravel::db::{self, Driver};

use super::Observe;
use crate::advise::index::{KnownIndex, KnownTable};

/// How long a table's description is trusted. An index that was just added shows up within
/// a minute.
const TRUSTED: Duration = Duration::from_secs(60);

/// What is known about the tables, and when it was read.
#[derive(Debug, Default)]
pub(crate) struct Known {
    /// The names of the tables that exist, in the database's own spelling.
    names: Option<(Vec<String>, Instant)>,
    /// A table by its name in lower case. `None` for one that could not be described.
    tables: HashMap<String, (Option<KnownTable>, Instant)>,
}

/// The application's own database, whatever connection the work around this runs on. The
/// tables that get advice are the application's; Observe's own may be kept elsewhere.
fn application_connection() -> laravel::Result<db::AnyConnection> {
    db::connection(&laravel::config().database.default)
}

/// The character Laravel puts around names for the application's database: double quotes
/// on PostgreSQL, backticks everywhere else.
pub(crate) fn quote() -> char {
    match application_connection().map(|connection| connection.driver()) {
        Ok(Driver::Postgres) => '"',
        _ => '`',
    }
}

impl Observe {
    /// The tables with these names, as the database describes them: their columns and their
    /// indexes. Names are matched whatever their case. A table that doesn't exist, or that
    /// the database won't describe, is left out.
    pub(crate) async fn known_tables(&self, names: &[String]) -> Vec<KnownTable> {
        let mut found = Vec::new();

        for name in names {
            let key = name.to_lowercase();
            let cached = {
                let known = self.schema.lock().unwrap_or_else(PoisonError::into_inner);

                known
                    .tables
                    .get(&key)
                    .filter(|(_, read)| read.elapsed() < TRUSTED)
                    .map(|(table, _)| table.clone())
            };

            let table = match cached {
                Some(table) => table,
                None => {
                    let table = self.describe(&key).await;

                    self.schema
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .tables
                        .insert(key, (table.clone(), Instant::now()));

                    table
                }
            };

            if let Some(table) = table
                && !found
                    .iter()
                    .any(|other: &KnownTable| other.name == table.name)
            {
                found.push(table);
            }
        }

        found
    }

    /// The names of the tables that exist.
    async fn table_names(&self) -> Vec<String> {
        {
            let known = self.schema.lock().unwrap_or_else(PoisonError::into_inner);

            if let Some((names, read)) = &known.names
                && read.elapsed() < TRUSTED
            {
                return names.clone();
            }
        }

        let names: Vec<String> = match application_connection() {
            Ok(connection) => connection
                .schema()
                .tables()
                .await
                .map(|tables| tables.into_iter().map(|table| table.name).collect())
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };

        self.schema
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .names = Some((names.clone(), Instant::now()));

        names
    }

    /// Ask the database about one table, by its name in lower case.
    async fn describe(&self, key: &str) -> Option<KnownTable> {
        let name = self
            .table_names()
            .await
            .into_iter()
            .find(|name| name.to_lowercase() == key)?;
        let connection = application_connection().ok()?;
        let columns = connection.schema().columns(name.as_str()).await.ok()?;
        let indexes = connection.schema().indexes(name.as_str()).await.ok()?;

        Some(KnownTable {
            name,
            columns: columns.into_iter().map(|column| column.name).collect(),
            indexes: indexes
                .into_iter()
                .map(|index| KnownIndex {
                    name: index.name,
                    columns: index.columns,
                    unique: index.unique,
                    primary: index.primary,
                })
                .collect(),
        })
    }
}
