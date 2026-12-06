//! PostgreSQL's index options: unique indexes, partial indexes, included columns, `nulls not
//! distinct`, storage parameters, expressions, index methods, weighted full-text indexes, and
//! building or dropping an index concurrently.

use laravel::db::Condition;

use super::table::StorageValue;
use crate::Error;
use crate::on::Requirement;
use crate::render;
use crate::sql::{fragment, name, quote, quote_list, quote_path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndexKind {
    Index,
    Unique,
    FullText,
    Spatial,
}

impl IndexKind {
    /// The last word of an index's conventional name, as Laravel Rust names its own indexes.
    pub(crate) const fn suffix(self) -> &'static str {
        match self {
            Self::Index => "index",
            Self::Unique => "unique",
            Self::FullText => "fulltext",
            Self::Spatial => "spatialindex",
        }
    }
}

/// The conventional name of an index on `columns`: `{table}_{columns}_{suffix}`, lowercase, with
/// `.` and `-` replaced by `_`, as Laravel Rust names its own indexes.
pub(crate) fn index_name(table: &str, columns: &[String], suffix: &str) -> String {
    format!("{table}_{}_{suffix}", columns.join("_"))
        .to_lowercase()
        .replace(['-', '.'], "_")
}

/// An index that [`Table`](crate::Table)'s index methods add. Each option returns the index, so
/// you may chain them.
///
/// A column is a name, such as `email`; a name followed by its options, such as
/// `last_name asc nulls first`, `attributes jsonb_path_ops` or `title collate "C"`; a quoted name;
/// or an expression in parentheses, such as `(lower(email))`. An index on an expression needs a
/// [`name`](Self::name), because no name follows from it.
#[derive(Clone, Debug)]
pub struct IndexDefinition {
    pub(crate) kind: IndexKind,
    columns: Vec<String>,
    name: Option<String>,
    algorithm: Option<String>,
    pub(crate) concurrently: bool,
    if_not_exists: bool,
    filter: Option<Condition>,
    include: Vec<String>,
    pub(crate) nulls_not_distinct: bool,
    with: Vec<(String, StorageValue)>,
    language: Option<String>,
    weights: Vec<String>,
}

impl IndexDefinition {
    pub(crate) const fn new(kind: IndexKind, columns: Vec<String>) -> Self {
        Self {
            kind,
            columns,
            name: None,
            algorithm: None,
            concurrently: false,
            if_not_exists: false,
            filter: None,
            include: Vec::new(),
            nulls_not_distinct: false,
            with: Vec::new(),
            language: None,
            weights: Vec::new(),
        }
    }

    /// Name the index, instead of `{table}_{columns}_{kind}`.
    pub fn name(&mut self, name: impl Into<String>) -> &mut Self {
        self.name = Some(name.into());
        self
    }

    /// The index method, such as `gin`, `gist`, `brin` or `hash`. The default is `btree`, and
    /// `gin` for a full-text index and `gist` for a spatial one.
    pub fn algorithm(&mut self, algorithm: impl Into<String>) -> &mut Self {
        self.algorithm = Some(algorithm.into());
        self
    }

    /// Build the index without blocking writes to the table, which takes longer. PostgreSQL can't
    /// do it inside a transaction, so run the change on a connection, such as in a migration that
    /// takes `&AnyConnection`.
    pub const fn concurrently(&mut self) -> &mut Self {
        self.concurrently = true;
        self
    }

    /// Skip the index when one of the same name exists, whatever its definition.
    pub const fn if_not_exists(&mut self) -> &mut Self {
        self.if_not_exists = true;
        self
    }

    /// Index only the rows that meet `condition`, such as `col("deleted_at").is_null()`. The
    /// condition's values are written into the index as literals.
    pub fn filter(&mut self, condition: impl Into<Condition>) -> &mut Self {
        self.filter = Some(condition.into());
        self
    }

    /// Store these columns in the index too, so a query that reads only them and the indexed ones
    /// never reads the table.
    pub fn include(&mut self, columns: impl laravel::db::schema::IntoColumns) -> &mut Self {
        self.include = columns.into_columns();
        self
    }

    /// On a unique index, treat NULLs as equal, so two rows can't have the same values with NULL
    /// in the same columns. Needs PostgreSQL 15 or later.
    pub const fn nulls_not_distinct(&mut self) -> &mut Self {
        self.nulls_not_distinct = true;
        self
    }

    /// Set a storage parameter of the index, such as `("fillfactor", 70)` or
    /// `("fastupdate", false)` for `gin`.
    pub fn with(
        &mut self,
        parameter: impl Into<String>,
        value: impl Into<StorageValue>,
    ) -> &mut Self {
        self.with.push((parameter.into(), value.into()));
        self
    }

    /// On a full-text index, the text search configuration, such as `spanish` or `simple`. The
    /// default is `english`. Searches use the index only with the same configuration.
    pub fn language(&mut self, language: impl Into<String>) -> &mut Self {
        self.language = Some(language.into());
        self
    }

    /// On a full-text index, the weight of each column, from `A`, the most relevant, to `D`.
    /// Searches use the index only with the same weights.
    pub fn weight(&mut self, weights: impl laravel::db::schema::IntoColumns) -> &mut Self {
        self.weights = weights.into_columns();
        self
    }

    pub(crate) fn requirement(&self) -> Option<Requirement> {
        self.nulls_not_distinct
            .then(|| Requirement::new(15, "`nulls_not_distinct`"))
    }

    /// The index's name: its own, or the conventional one from its columns.
    pub(crate) fn resolved_name(&self, table: &str) -> Result<String, Error> {
        if let Some(name) = &self.name {
            return Ok(name.clone());
        }
        let names = self
            .columns
            .iter()
            .map(|column| {
                column_name(column).ok_or_else(|| {
                    Error::invalid(format!(
                        "The index on `{column}` needs a name, because its name can't come from an expression."
                    ))
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(index_name(table, &names, self.kind.suffix()))
    }

    pub(crate) fn sql(&self, table: &str) -> laravel::Result<String> {
        if self.columns.is_empty() {
            return Err(Error::invalid(format!(
                "An index on `{table}` needs at least one column."
            ))
            .into());
        }
        if self.nulls_not_distinct && self.kind != IndexKind::Unique {
            return Err(
                Error::invalid("`nulls_not_distinct` applies only to `unique_index`.").into(),
            );
        }
        if self.kind != IndexKind::FullText && (self.language.is_some() || !self.weights.is_empty())
        {
            return Err(
                Error::invalid("`language` and `weight` apply only to `full_text`.").into(),
            );
        }
        let index = self.resolved_name(table)?;
        let algorithm = match (&self.algorithm, self.kind) {
            (Some(algorithm), _) => Some(name("index method", algorithm, false)?),
            (None, IndexKind::FullText) => Some("gin"),
            (None, IndexKind::Spatial) => Some("gist"),
            (None, _) => None,
        };
        let columns = if self.kind == IndexKind::FullText {
            format!("({})", self.vectors()?)
        } else {
            self.columns
                .iter()
                .map(|column| column_spec(column))
                .collect::<Result<Vec<_>, Error>>()?
                .join(", ")
        };

        let mut sql = format!(
            "create {}index {}{}{} on {}",
            if self.kind == IndexKind::Unique {
                "unique "
            } else {
                ""
            },
            if self.concurrently {
                "concurrently "
            } else {
                ""
            },
            if self.if_not_exists {
                "if not exists "
            } else {
                ""
            },
            quote(&index),
            quote_path(table)
        );
        if let Some(algorithm) = algorithm {
            sql.push_str(&format!(" using {algorithm}"));
        }
        sql.push_str(&format!(" ({columns})"));
        if !self.include.is_empty() {
            sql.push_str(&format!(" include ({})", quote_list(&self.include)));
        }
        if self.nulls_not_distinct {
            sql.push_str(" nulls not distinct");
        }
        if !self.with.is_empty() {
            sql.push_str(&format!(" with ({})", storage_parameters(&self.with)?));
        }
        if let Some(filter) = &self.filter {
            sql.push_str(" where ");
            sql.push_str(&render::condition(filter.clone())?);
        }
        Ok(sql)
    }

    /// The `tsvector` a full-text index covers, written as Laravel Rust's `db::search` writes it,
    /// with each column's weight.
    fn vectors(&self) -> Result<String, Error> {
        let language = name(
            "text search configuration",
            self.language.as_deref().unwrap_or("english"),
            true,
        )?;
        if self.weights.len() > self.columns.len() {
            return Err(Error::invalid(
                "A full-text index has more weights than columns.",
            ));
        }
        self.columns
            .iter()
            .enumerate()
            .map(|(position, column)| {
                let column = if column.trim_start().starts_with('(') {
                    fragment("index expression", column)?.to_owned()
                } else {
                    quote(column)
                };
                let vector = format!("to_tsvector('{language}', coalesce({column}, ''))");
                match self.weights.get(position) {
                    Some(weight) => {
                        Ok(format!("setweight({vector}, '{}')", weight_letter(weight)?))
                    }
                    None => Ok(vector),
                }
            })
            .collect::<Result<Vec<_>, Error>>()
            .map(|vectors| vectors.join(" || "))
    }
}

/// A weight of a full-text vector: `A`, `B`, `C` or `D`.
pub(crate) fn weight_letter(weight: &str) -> Result<char, Error> {
    match weight.trim() {
        "A" | "a" => Ok('A'),
        "B" | "b" => Ok('B'),
        "C" | "c" => Ok('C'),
        "D" | "d" => Ok('D'),
        _ => Err(Error::invalid(format!(
            "A full-text weight is `A`, `B`, `C` or `D`, not `{weight}`."
        ))),
    }
}

/// The name of the column an index column spec starts with, or `None` for an expression.
fn column_name(spec: &str) -> Option<String> {
    let spec = spec.trim();
    if spec.starts_with('(') {
        return None;
    }
    if let Some(quoted) = spec.strip_prefix('"') {
        let mut name = String::new();
        let mut characters = quoted.chars().peekable();
        while let Some(character) = characters.next() {
            if character == '"' {
                if characters.peek() == Some(&'"') {
                    characters.next();
                } else {
                    return Some(name);
                }
            }
            name.push(character);
        }
        return Some(name);
    }
    spec.split_whitespace().next().map(str::to_owned)
}

/// An index column spec as SQL: an expression or a quoted name as written, and a plain name
/// quoted with the rest after it as written.
fn column_spec(spec: &str) -> Result<String, Error> {
    let trimmed = spec.trim();
    if trimmed.starts_with('(') || trimmed.starts_with('"') {
        return Ok(fragment("index column", trimmed)?.to_owned());
    }
    match trimmed.split_once(char::is_whitespace) {
        Some((column, options)) => Ok(format!(
            "{} {}",
            quote(column),
            fragment("index column options", options.trim())?
        )),
        None if trimmed.is_empty() => Err(Error::invalid("An index column can't be empty.")),
        None => Ok(quote(trimmed)),
    }
}

/// Storage parameters as `with (..)` and `set (..)` take them.
pub(crate) fn storage_parameters(parameters: &[(String, StorageValue)]) -> Result<String, Error> {
    parameters
        .iter()
        .map(|(parameter, value)| {
            Ok(format!(
                "{} = {}",
                name("storage parameter", parameter, true)?,
                value.sql()?
            ))
        })
        .collect::<Result<Vec<_>, Error>>()
        .map(|parameters| parameters.join(", "))
}

/// An index named directly, or by its columns.
#[derive(Clone, Debug)]
pub enum IndexName {
    /// The index's name.
    Name(String),
    /// The index's columns, which give it the name `{table}_{columns}_{kind}`.
    Columns(Vec<String>),
}

/// A name of an index or a list of its columns, which the drop methods of
/// [`Table`](crate::Table) take, as Laravel Rust's `drop_index` does.
pub trait IntoIndexName {
    /// The index, by name or by columns.
    fn into_index_name(self) -> IndexName;
}

impl IntoIndexName for &str {
    fn into_index_name(self) -> IndexName {
        IndexName::Name(self.to_owned())
    }
}

impl IntoIndexName for String {
    fn into_index_name(self) -> IndexName {
        IndexName::Name(self)
    }
}

impl<T: Into<String>, const N: usize> IntoIndexName for [T; N] {
    fn into_index_name(self) -> IndexName {
        IndexName::Columns(self.into_iter().map(Into::into).collect())
    }
}

impl<T: Into<String>> IntoIndexName for Vec<T> {
    fn into_index_name(self) -> IndexName {
        IndexName::Columns(self.into_iter().map(Into::into).collect())
    }
}

/// An index to drop, which [`Table`](crate::Table)'s drop methods add.
#[derive(Clone, Debug)]
pub struct DropIndex {
    index: IndexName,
    kind: IndexKind,
    if_exists: bool,
    pub(crate) concurrently: bool,
}

impl DropIndex {
    pub(crate) const fn new(index: IndexName, kind: IndexKind, if_exists: bool) -> Self {
        Self {
            index,
            kind,
            if_exists,
            concurrently: false,
        }
    }

    /// Drop the index without blocking reads and writes of the table. PostgreSQL can't do it
    /// inside a transaction, so run the change on a connection.
    pub const fn concurrently(&mut self) -> &mut Self {
        self.concurrently = true;
        self
    }

    pub(crate) fn sql(&self, table: &str) -> String {
        let name = match &self.index {
            IndexName::Name(name) => name.clone(),
            IndexName::Columns(columns) => index_name(table, columns, self.kind.suffix()),
        };
        // An index lives in its table's schema, where `drop index` looks for it.
        let qualified = match table.rsplit_once('.') {
            Some((schema, _)) => format!("{}.{}", quote_path(schema), quote(&name)),
            None => quote(&name),
        };
        format!(
            "drop index {}{}{qualified}",
            if self.concurrently {
                "concurrently "
            } else {
                ""
            },
            if self.if_exists { "if exists " } else { "" }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_specs_follow_the_php_package() {
        assert_eq!(column_spec("email").unwrap(), "\"email\"");
        assert_eq!(
            column_spec("firstname ASC NULLS FIRST").unwrap(),
            "\"firstname\" ASC NULLS FIRST"
        );
        assert_eq!(
            column_spec("attributes jsonb_path_ops").unwrap(),
            "\"attributes\" jsonb_path_ops"
        );
        assert_eq!(column_spec("(lower(email))").unwrap(), "(lower(email))");
        assert_eq!(
            column_spec("\"odd name\" desc").unwrap(),
            "\"odd name\" desc"
        );
        assert!(column_spec("email desc; drop table users").is_err());
        // A `;` in a name is part of the quoted name.
        assert_eq!(column_spec("e;mail").unwrap(), "\"e;mail\"");
        assert!(column_spec("email) where (true").is_err());

        assert_eq!(
            column_name("firstname ASC NULLS FIRST").as_deref(),
            Some("firstname")
        );
        assert_eq!(
            column_name("\"odd \"\"name\" desc").as_deref(),
            Some("odd \"name")
        );
        assert_eq!(column_name("(lower(email))"), None);
    }

    #[test]
    fn names_follow_the_framework() {
        assert_eq!(
            index_name(
                "analytics.Events",
                &["user_id".into(), "created-at".into()],
                "index"
            ),
            "analytics_events_user_id_created_at_index"
        );
    }
}
