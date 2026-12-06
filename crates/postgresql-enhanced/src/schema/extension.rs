//! `create extension` and `drop extension`.

use crate::on::{On, Operation, change};
use crate::sql::{quote, quote_list};

/// An extension to install, from [`Postgres::create_extension`](crate::Postgres::create_extension)
/// or [`create_extension_if_not_exists`](crate::Postgres::create_extension_if_not_exists).
///
/// ```no_run
/// # async fn example(tx: &mut laravel::db::AnyTransaction<'_>) -> laravel::Result<()> {
/// use laravel_postgresql_enhanced::TransactionExt as _;
///
/// tx.postgres().create_extension_if_not_exists("hstore").await?;
/// # Ok(()) }
/// ```
#[must_use = "a change runs only when you `.await` it"]
pub struct CreateExtension<'a> {
    on: On<'a>,
    name: String,
    if_not_exists: bool,
    schema: Option<String>,
    cascade: bool,
}

impl<'a> CreateExtension<'a> {
    pub(crate) const fn new(on: On<'a>, name: String, if_not_exists: bool) -> Self {
        Self {
            on,
            name,
            if_not_exists,
            schema: None,
            cascade: false,
        }
    }

    /// Install the extension's objects in this schema, which must exist already, instead of the first
    /// one on the search path. A connection then finds its types and functions only when the schema
    /// is on its search path too.
    pub fn schema(mut self, schema: impl Into<String>) -> Self {
        self.schema = Some(schema.into());
        self
    }

    /// Also install the extensions it needs.
    pub const fn cascade(mut self) -> Self {
        self.cascade = true;
        self
    }
}

impl<'a> Operation<'a> for CreateExtension<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        "create_extension"
    }

    fn statements(&self, _version: u32) -> laravel::Result<Vec<String>> {
        let mut sql = format!(
            "create extension {}{}",
            if self.if_not_exists {
                "if not exists "
            } else {
                ""
            },
            quote(&self.name)
        );
        if let Some(schema) = &self.schema {
            sql.push_str(" schema ");
            sql.push_str(&quote(schema));
        }
        if self.cascade {
            sql.push_str(" cascade");
        }
        Ok(vec![sql])
    }
}

change!(CreateExtension);

/// Extensions to remove, from [`Postgres::drop_extension`](crate::Postgres::drop_extension) or
/// [`drop_extension_if_exists`](crate::Postgres::drop_extension_if_exists).
#[must_use = "a change runs only when you `.await` it"]
pub struct DropExtensions<'a> {
    on: On<'a>,
    names: Vec<String>,
    if_exists: bool,
    cascade: bool,
}

impl<'a> DropExtensions<'a> {
    pub(crate) const fn new(on: On<'a>, names: Vec<String>, if_exists: bool) -> Self {
        Self {
            on,
            names,
            if_exists,
            cascade: false,
        }
    }

    /// Also drop the objects that depend on the extensions, such as columns of their types.
    pub const fn cascade(mut self) -> Self {
        self.cascade = true;
        self
    }
}

impl<'a> Operation<'a> for DropExtensions<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        "drop_extension"
    }

    fn statements(&self, _version: u32) -> laravel::Result<Vec<String>> {
        if self.names.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![format!(
            "drop extension {}{}{}",
            if self.if_exists { "if exists " } else { "" },
            quote_list(&self.names),
            if self.cascade { " cascade" } else { "" }
        )])
    }
}

change!(DropExtensions);
