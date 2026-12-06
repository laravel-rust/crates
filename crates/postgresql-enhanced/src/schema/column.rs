//! Columns of PostgreSQL's own types.
//!
//! Laravel Rust's blueprint has a fixed set of column types. A column of another type is added to
//! the blueprint as a `text` column under a placeholder name, so it keeps its place among the
//! other columns and every modifier the framework writes. Its SQL is then edited: the placeholder
//! and `text` become the column's name and type, and the placeholder's other uses become the name.

use laravel::db::schema::ColumnDefinition;
use laravel::db::{Expr, IntoExpr};

use crate::Error;
use crate::on::Requirement;
use crate::render;
use crate::sql::{fragment, name, quote, replace_names};

/// What becomes of one column of a PostgreSQL type when its change runs.
#[derive(Clone, Debug)]
pub(crate) struct ColumnPlan {
    pub(crate) placeholder: String,
    pub(crate) name: String,
    pub(crate) sql_type: String,
    /// `Some(always)` for an identity column.
    pub(crate) identity: Option<bool>,
    pub(crate) compression: Option<String>,
    pub(crate) change: bool,
    pub(crate) unique: bool,
    pub(crate) index: bool,
    /// The column's default for new rows, when `initial` gave the existing rows another value.
    pub(crate) initial: bool,
    pub(crate) default: Option<Expr>,
    pub(crate) default_after_initial: Option<Expr>,
    pub(crate) requirement: Option<Requirement>,
    pub(crate) misuse: Option<String>,
}

impl ColumnPlan {
    pub(crate) fn new(placeholder: String, name: String, sql_type: String) -> Self {
        Self {
            placeholder,
            name,
            sql_type,
            identity: None,
            compression: None,
            change: false,
            unique: false,
            index: false,
            initial: false,
            default: None,
            default_after_initial: None,
            requirement: None,
            misuse: None,
        }
    }

    fn misused(&mut self, message: String) {
        self.misuse.get_or_insert(message);
    }

    /// The type as it's written after the name.
    fn full_type(&self) -> Result<String, Error> {
        let mut sql_type = match self.identity {
            Some(always) => format!(
                "bigint generated {} as identity",
                if always { "always" } else { "by default" }
            ),
            None => fragment("column type", &self.sql_type)?.to_owned(),
        };
        if let Some(method) = &self.compression
            && !self.change
        {
            sql_type.push_str(" compression ");
            sql_type.push_str(name("compression method", method, false)?);
        }
        Ok(sql_type)
    }

    /// Put the column's name and type where the framework wrote the placeholder.
    pub(crate) fn swap_into(&self, statements: &mut [String]) -> laravel::Result<()> {
        if let Some(misuse) = &self.misuse {
            return Err(Error::invalid(misuse.clone()).into());
        }
        if self.change && self.initial {
            return Err(Error::invalid(format!(
                "`initial` fills the rows when a column is added, so it doesn't apply to the changed column `{}`.",
                self.name
            ))
            .into());
        }
        let placeholder = quote(&self.placeholder);
        let name = quote(&self.name);
        let full_type = self.full_type()?;
        let (pattern, replacement) = if self.change {
            (
                format!("alter column {placeholder} type text"),
                format!("alter column {name} type {full_type}"),
            )
        } else {
            (
                format!("{placeholder} text "),
                format!("{name} {full_type} "),
            )
        };
        let found = statements
            .iter()
            .filter(|statement| statement.contains(&pattern))
            .count();
        if found != 1 {
            return Err(Error::Unrecognized(statements.join("; ")).into());
        }
        for statement in statements.iter_mut() {
            *statement = statement.replacen(&pattern, &replacement, 1);
            *statement = replace_names(statement, |quoted| {
                (quoted == placeholder).then_some(name.as_str())
            })?;
            if statement.contains(&placeholder) {
                return Err(Error::Unrecognized(statement.clone()).into());
            }
        }
        Ok(())
    }

    /// The statements that follow the table's change for this column: its compression when it's
    /// changed, and its default when `initial` filled the existing rows.
    pub(crate) fn after(&self, table: &str) -> laravel::Result<Vec<String>> {
        let mut statements = Vec::new();
        let column = quote(&self.name);
        if self.change
            && let Some(method) = &self.compression
        {
            statements.push(format!(
                "alter table {table} alter column {column} set compression {}",
                name("compression method", method, false)?
            ));
        }
        if self.initial {
            statements.push(match &self.default_after_initial {
                Some(default) => format!(
                    "alter table {table} alter column {column} set default {}",
                    render::expression(default.clone())?
                ),
                None => format!("alter table {table} alter column {column} drop default"),
            });
        }
        Ok(statements)
    }
}

/// A column of a PostgreSQL type that [`Table`](crate::Table) adds, or changes with
/// [`change`](Self::change). Each modifier returns the column, so you may chain them.
///
/// ```no_run
/// # async fn example(tx: &mut laravel::db::AnyTransaction<'_>) -> laravel::Result<()> {
/// use laravel_postgresql_enhanced::TransactionExt as _;
///
/// tx.postgres()
///     .alter("users", |table| {
///         table.case_insensitive_text("email").unique();
///         table.inet("last_login_ip").nullable();
///         table.column("acl_admin", "boolean").initial(false);
///         table.column("acl_read", "boolean").initial(false).default(true);
///     })
///     .await?;
/// # Ok(()) }
/// ```
pub struct Column<'c> {
    pub(crate) definition: &'c mut ColumnDefinition,
    pub(crate) plan: &'c mut ColumnPlan,
}

impl std::fmt::Debug for Column<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Column")
            .field("name", &self.plan.name)
            .field("type", &self.plan.sql_type)
            .finish_non_exhaustive()
    }
}

impl Column<'_> {
    /// Allow NULL in the column.
    pub fn nullable(&mut self) -> &mut Self {
        self.definition.nullable();
        self
    }

    /// The value the column takes when an insert doesn't set it: a plain value, or an expression
    /// such as `db::raw!("'[0,100)'::int4range")` or [`uuid7()`](crate::uuid7).
    pub fn default(&mut self, value: impl IntoExpr) -> &mut Self {
        let value = value.into_expr();
        if self.plan.initial {
            self.plan.default_after_initial = Some(value);
        } else {
            self.definition.default(value.clone());
            self.plan.default = Some(value);
        }
        self
    }

    /// The value the rows that exist when the column is added get. New rows get the column's
    /// [`default`](Self::default) instead, or none.
    ///
    /// The column is added with `initial` as its default, which fills the existing rows, and the
    /// default is then replaced, or dropped.
    pub fn initial(&mut self, value: impl IntoExpr) -> &mut Self {
        if self.plan.change {
            self.plan.misused(format!(
                "`initial` fills the rows when a column is added, so it doesn't apply to the changed column `{}`.",
                self.plan.name
            ));
        }
        self.definition.default(value);
        self.plan.initial = true;
        self.plan.default_after_initial = self.plan.default.take();
        self
    }

    /// Compute the column from other columns, such as
    /// `db::raw!("to_tsvector('english', title)")` for a `tsvector`, and store it in each row.
    pub fn stored_as(&mut self, expr: impl IntoExpr) -> &mut Self {
        self.definition.stored_as(expr);
        self
    }

    /// Set a comment on the column.
    pub fn comment(&mut self, comment: impl Into<String>) -> &mut Self {
        self.definition.comment(comment);
        self
    }

    /// Set the column's collation, such as `C`.
    pub fn collation(&mut self, collation: impl Into<String>) -> &mut Self {
        self.definition.collation(collation);
        self
    }

    /// Make the column the table's primary key.
    pub fn primary(&mut self) -> &mut Self {
        self.definition.primary();
        self
    }

    /// Add a unique constraint on the column, named `{table}_{column}_unique`.
    pub const fn unique(&mut self) -> &mut Self {
        self.plan.unique = true;
        self
    }

    /// Add an index on the column, named `{table}_{column}_index`.
    pub const fn index(&mut self) -> &mut Self {
        self.plan.index = true;
        self
    }

    /// In [`alter`](crate::Postgres::alter), turn the existing column of this name into this
    /// type. List every modifier the column should keep, as with the framework's `change`.
    pub fn change(&mut self) -> &mut Self {
        if self.plan.identity.is_some() {
            self.plan.misused(format!(
                "The identity column `{}` can't be changed with `change`; add it as a new column.",
                self.plan.name
            ));
        }
        self.definition.change();
        self.plan.change = true;
        self
    }

    /// With [`change`](Self::change), convert the existing values with an expression, such as
    /// `db::raw!("jsonb_build_array(email)")`, when PostgreSQL can't cast them by itself.
    pub fn using(&mut self, expr: impl IntoExpr) -> &mut Self {
        self.definition.using(expr);
        self
    }

    /// Store the column's large values compressed with `pglz`, `lz4` or the server's `default`.
    /// Needs PostgreSQL 14 or later.
    pub fn compression(&mut self, method: impl Into<String>) -> &mut Self {
        self.plan.compression = Some(method.into());
        self
    }

    /// On an [`identity`](crate::Table::identity) column, let only the database write its values.
    /// An insert that sets the column then fails, unless it says `overriding system value`.
    pub fn always(&mut self) -> &mut Self {
        match &mut self.plan.identity {
            Some(always) => *always = true,
            None => {
                let message = format!(
                    "`always` applies only to identity columns, not to `{}`.",
                    self.plan.name
                );
                self.plan.misused(message);
            }
        }
        self
    }
}
