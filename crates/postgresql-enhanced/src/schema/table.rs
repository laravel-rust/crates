//! Tables with PostgreSQL's column types, index options, triggers, policies and table options.

use std::ops::{Deref, DerefMut};

use laravel::db::schema::Blueprint;

use super::column::{Column, ColumnPlan};
use super::index::{DropIndex, IndexDefinition, IndexKind, IntoIndexName, storage_parameters};
use super::policy::PolicyDefinition;
use super::trigger::TriggerDefinition;
use crate::Error;
use crate::on::{On, Operation, Requirement, change, check_driver};
use crate::sql::{name, quote, quote_path, text};

/// A storage parameter's value, for [`Table::with`] and [`IndexDefinition::with`].
#[derive(Clone, Debug, PartialEq)]
pub enum StorageValue {
    /// `on` or `off`.
    Boolean(bool),
    /// A whole number.
    Integer(i64),
    /// A number with a fraction.
    Float(f64),
    /// A word, such as `auto` for `vacuum_index_cleanup`.
    Text(String),
}

impl StorageValue {
    pub(crate) fn sql(&self) -> Result<String, Error> {
        match self {
            Self::Boolean(value) => Ok(if *value { "on" } else { "off" }.to_owned()),
            Self::Integer(value) => Ok(value.to_string()),
            Self::Float(value) if value.is_finite() => Ok(value.to_string()),
            Self::Float(value) => Err(Error::invalid(format!(
                "A storage parameter can't be {value}."
            ))),
            Self::Text(value) => text(value),
        }
    }
}

impl From<bool> for StorageValue {
    fn from(value: bool) -> Self {
        Self::Boolean(value)
    }
}

macro_rules! integers {
    ($($type:ty),+) => { $(
        impl From<$type> for StorageValue {
            fn from(value: $type) -> Self {
                Self::Integer(value.into())
            }
        }
    )+ };
}

integers!(i8, i16, i32, i64, u8, u16, u32);

impl From<f64> for StorageValue {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<f32> for StorageValue {
    fn from(value: f32) -> Self {
        Self::Float(value.into())
    }
}

impl From<&str> for StorageValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for StorageValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowSecurity {
    Enable,
    Disable,
    Force,
    NoForce,
}

/// A change to the table that the package writes itself, in the order the closure made it.
#[derive(Clone, Debug)]
enum Command {
    Index(IndexDefinition),
    DropIndex(DropIndex),
    DropConstraint { name: String },
    DropPrimary,
    Trigger(TriggerDefinition),
    DropTrigger { name: String, if_exists: bool },
    Policy(PolicyDefinition),
    DropPolicy { name: String, if_exists: bool },
    Logged(bool),
    Set(Vec<(String, StorageValue)>),
    Reset(Vec<String>),
    RowSecurity(RowSecurity),
    Compression { column: String, method: String },
}

/// What the closure of [`Postgres::create`](crate::Postgres::create) or
/// [`alter`](crate::Postgres::alter) asked of the package.
#[derive(Clone, Debug, Default)]
pub(crate) struct TablePlan {
    table: String,
    columns: Vec<ColumnPlan>,
    commands: Vec<Command>,
}

impl TablePlan {
    fn requirements(&self) -> Vec<Requirement> {
        let columns = self.columns.iter().flat_map(|column| {
            let compression = column
                .compression
                .as_ref()
                .map(|_| Requirement::new(14, "a column's `compression`"));
            column.requirement.clone().into_iter().chain(compression)
        });
        let commands = self.commands.iter().filter_map(|command| match command {
            Command::Index(index) => index.requirement(),
            Command::Trigger(trigger) => trigger.requirement(),
            Command::Compression { .. } => Some(Requirement::new(14, "`compression`")),
            _ => None,
        });
        columns.chain(commands).collect()
    }

    fn concurrently(&self) -> bool {
        self.commands.iter().any(|command| match command {
            Command::Index(index) => index.concurrently,
            Command::DropIndex(drop) => drop.concurrently,
            _ => false,
        })
    }

    /// The statements that follow the framework's: the columns' indexes, then the rest, in order.
    fn statements(&self) -> laravel::Result<Vec<String>> {
        let table = &self.table;
        let quoted = quote_path(table);
        let mut statements = Vec::new();
        for column in &self.columns {
            if column.unique {
                let name =
                    super::index::index_name(table, std::slice::from_ref(&column.name), "unique");
                statements.push(format!(
                    "alter table {quoted} add constraint {} unique ({})",
                    quote(&name),
                    quote(&column.name)
                ));
            }
            if column.index {
                let mut index = IndexDefinition::new(IndexKind::Index, vec![quote(&column.name)]);
                index.name(super::index::index_name(
                    table,
                    std::slice::from_ref(&column.name),
                    "index",
                ));
                statements.push(index.sql(table)?);
            }
            statements.extend(column.after(&quoted)?);
        }
        for command in &self.commands {
            statements.push(match command {
                Command::Index(index) => index.sql(table)?,
                Command::DropIndex(drop) => drop.sql(table),
                Command::DropConstraint { name } => {
                    format!(
                        "alter table {quoted} drop constraint if exists {}",
                        quote(name)
                    )
                }
                Command::DropPrimary => {
                    let name = table.rsplit('.').next().unwrap_or(table);
                    format!(
                        "alter table {quoted} drop constraint if exists {}",
                        quote(&format!("{name}_pkey"))
                    )
                }
                Command::Trigger(trigger) => trigger.sql(table)?,
                Command::DropTrigger { name, if_exists } => format!(
                    "drop trigger {}{} on {quoted}",
                    if *if_exists { "if exists " } else { "" },
                    quote(name)
                ),
                Command::Policy(policy) => policy.sql(table)?,
                Command::DropPolicy { name, if_exists } => format!(
                    "drop policy {}{} on {quoted}",
                    if *if_exists { "if exists " } else { "" },
                    quote(name)
                ),
                Command::Logged(logged) => format!(
                    "alter table {quoted} set {}",
                    if *logged { "logged" } else { "unlogged" }
                ),
                Command::Set(parameters) => format!(
                    "alter table {quoted} set ({})",
                    storage_parameters(parameters)?
                ),
                Command::Reset(parameters) => {
                    let parameters = parameters
                        .iter()
                        .map(|parameter| {
                            name("storage parameter", parameter, true).map(str::to_owned)
                        })
                        .collect::<Result<Vec<_>, Error>>()?;
                    format!("alter table {quoted} reset ({})", parameters.join(", "))
                }
                Command::RowSecurity(security) => format!(
                    "alter table {quoted} {} row level security",
                    match security {
                        RowSecurity::Enable => "enable",
                        RowSecurity::Disable => "disable",
                        RowSecurity::Force => "force",
                        RowSecurity::NoForce => "no force",
                    }
                ),
                Command::Compression { column, method } => format!(
                    "alter table {quoted} alter column {} set compression {}",
                    quote(column),
                    name("compression method", method, false)?
                ),
            });
        }
        Ok(statements)
    }
}

/// The blueprint of a table that [`Postgres::create`](crate::Postgres::create) creates or
/// [`alter`](crate::Postgres::alter) changes.
///
/// It has every method of Laravel Rust's [`Blueprint`], which it dereferences to, and adds
/// PostgreSQL's column types, index options, triggers, policies and table options. Its
/// [`index`](Self::index), [`full_text`](Self::full_text) and
/// [`spatial_index`](Self::spatial_index) replace the blueprint's, with PostgreSQL's options.
///
/// The framework's changes run first, then the package's, in the order you wrote them.
///
/// ```no_run
/// # async fn example(tx: &mut laravel::db::AnyTransaction<'_>) -> laravel::Result<()> {
/// use laravel::db::col;
/// use laravel_postgresql_enhanced::TransactionExt as _;
///
/// tx.postgres()
///     .create("bookings", |table| {
///         table.id();
///         table.foreign_id("room_id").constrained();
///         table.timestamp_tz_range("during");
///         table.integer_array("tags").default(laravel::db::raw!("'{{}}'"));
///         table.timestamps();
///
///         table.index("tags").algorithm("gin");
///         table.index("room_id").include(["during"]).filter(col("cancelled").eq(false));
///     })
///     .await?;
/// # Ok(()) }
/// ```
pub struct Table<'b> {
    blueprint: &'b mut Blueprint,
    plan: &'b mut TablePlan,
}

impl std::fmt::Debug for Table<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Table")
            .field("table", &self.plan.table)
            .finish_non_exhaustive()
    }
}

impl Deref for Table<'_> {
    type Target = Blueprint;

    fn deref(&self) -> &Blueprint {
        self.blueprint
    }
}

impl DerefMut for Table<'_> {
    fn deref_mut(&mut self) -> &mut Blueprint {
        self.blueprint
    }
}

impl Table<'_> {
    fn add(&mut self, name: impl Into<String>, sql_type: impl Into<String>) -> Column<'_> {
        let placeholder = format!("__laravel_postgresql_enhanced_{}", self.plan.columns.len());
        let definition = self.blueprint.text(placeholder.clone());
        self.plan
            .columns
            .push(ColumnPlan::new(placeholder, name.into(), sql_type.into()));
        let plan = self
            .plan
            .columns
            .last_mut()
            .unwrap_or_else(|| unreachable!("a column was just added"));
        Column { definition, plan }
    }

    fn add_requiring(&mut self, name: impl Into<String>, sql_type: &str, major: u32) -> Column<'_> {
        let column = self.add(name, sql_type);
        column.plan.requirement = Some(Requirement::new(major, format!("a `{sql_type}` column")));
        column
    }

    /// Add a column of any type, such as `boolean`, `point` or `text[]`, with the modifiers of
    /// [`Column`], such as [`initial`](Column::initial) and [`compression`](Column::compression).
    pub fn column(&mut self, name: impl Into<String>, sql_type: impl Into<String>) -> Column<'_> {
        self.add(name, sql_type)
    }

    /// Add a `bigint` identity column, whose values the database generates. Unless you make it
    /// [`always`](Column::always), an insert may set it.
    pub fn identity(&mut self, name: impl Into<String>) -> Column<'_> {
        let column = self.add(name, "bigint");
        column.plan.identity = Some(false);
        column
    }

    /// Add a column of a [domain](crate::Postgres::create_domain).
    pub fn domain(&mut self, name: impl Into<String>, domain: impl AsRef<str>) -> Column<'_> {
        let domain = quote_path(domain.as_ref());
        self.add(name, domain)
    }

    /// Add an `integer[]` column, which the `intarray` extension can index and
    /// [search](crate::integer_array_matches).
    pub fn integer_array(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "integer[]")
    }

    /// Add an `int8range` column.
    pub fn big_integer_range(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "int8range")
    }

    /// Add an `int8multirange` column. Needs PostgreSQL 14 or later.
    pub fn big_integer_multi_range(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add_requiring(name, "int8multirange", 14)
    }

    /// Add a `daterange` column.
    pub fn date_range(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "daterange")
    }

    /// Add a `datemultirange` column. Needs PostgreSQL 14 or later.
    pub fn date_multi_range(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add_requiring(name, "datemultirange", 14)
    }

    /// Add a `numrange` column.
    pub fn decimal_range(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "numrange")
    }

    /// Add a `nummultirange` column. Needs PostgreSQL 14 or later.
    pub fn decimal_multi_range(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add_requiring(name, "nummultirange", 14)
    }

    /// Add an `int4range` column.
    pub fn integer_range(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "int4range")
    }

    /// Add an `int4multirange` column. Needs PostgreSQL 14 or later.
    pub fn integer_multi_range(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add_requiring(name, "int4multirange", 14)
    }

    /// Add a `tsrange` column, a range of times without a time zone.
    pub fn timestamp_range(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "tsrange")
    }

    /// Add a `tsmultirange` column. Needs PostgreSQL 14 or later.
    pub fn timestamp_multi_range(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add_requiring(name, "tsmultirange", 14)
    }

    /// Add a `tstzrange` column, a range of moments in time.
    pub fn timestamp_tz_range(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "tstzrange")
    }

    /// Add a `tstzmultirange` column. Needs PostgreSQL 14 or later.
    pub fn timestamp_tz_multi_range(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add_requiring(name, "tstzmultirange", 14)
    }

    /// Add a `bit(length)` column, which holds exactly `length` bits.
    pub fn bit(&mut self, name: impl Into<String>, length: u32) -> Column<'_> {
        self.add(name, format!("bit({length})"))
    }

    /// Add a `varbit` column, which holds up to `length` bits, or any number without one.
    pub fn varbit(&mut self, name: impl Into<String>, length: Option<u32>) -> Column<'_> {
        match length {
            Some(length) => self.add(name, format!("varbit({length})")),
            None => self.add(name, "varbit"),
        }
    }

    /// Add a `citext` column, text that compares without regard to case, such as an email
    /// address. Needs the `citext` extension.
    pub fn case_insensitive_text(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "citext")
    }

    /// Add a `tsvector` column, a document prepared for full-text search.
    pub fn tsvector(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "tsvector")
    }

    /// Add an `inet` column, an IPv4 or IPv6 address with an optional netmask. Laravel Rust's
    /// `ip_address` is text instead.
    pub fn inet(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "inet")
    }

    /// Add a `cidr` column, an IPv4 or IPv6 network.
    pub fn ip_network(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "cidr")
    }

    /// Add a `macaddr` column. Laravel Rust's `mac_address` is text instead.
    pub fn macaddr(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "macaddr")
    }

    /// Add a `macaddr8` column, an EUI-64 MAC address.
    pub fn macaddr8(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "macaddr8")
    }

    /// Add an `hstore` column of text keys and values. Needs the `hstore` extension.
    pub fn hstore(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "hstore")
    }

    /// Add an `ltree` column, a label's path in a tree, such as `top.science.astronomy`. Needs the
    /// `ltree` extension.
    pub fn label_tree(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "ltree")
    }

    /// Add an `xml` column.
    pub fn xml(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "xml")
    }

    /// Add an `ean13` column. Needs the `isn` extension.
    pub fn european_article_number13(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "ean13")
    }

    /// Add an `isbn` column. Needs the `isn` extension.
    pub fn international_standard_book_number(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "isbn")
    }

    /// Add an `isbn13` column. Needs the `isn` extension.
    pub fn international_standard_book_number13(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "isbn13")
    }

    /// Add an `ismn` column. Needs the `isn` extension.
    pub fn international_standard_music_number(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "ismn")
    }

    /// Add an `ismn13` column. Needs the `isn` extension.
    pub fn international_standard_music_number13(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "ismn13")
    }

    /// Add an `issn` column. Needs the `isn` extension.
    pub fn international_standard_serial_number(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "issn")
    }

    /// Add an `issn13` column. Needs the `isn` extension.
    pub fn international_standard_serial_number13(
        &mut self,
        name: impl Into<String>,
    ) -> Column<'_> {
        self.add(name, "issn13")
    }

    /// Add a `upc` column. Needs the `isn` extension.
    pub fn universal_product_number(&mut self, name: impl Into<String>) -> Column<'_> {
        self.add(name, "upc")
    }

    fn command(&mut self, command: Command) -> &mut Command {
        self.plan.commands.push(command);
        self.plan
            .commands
            .last_mut()
            .unwrap_or_else(|| unreachable!("a command was just added"))
    }

    fn index_command(&mut self, kind: IndexKind, columns: Vec<String>) -> &mut IndexDefinition {
        match self.command(Command::Index(IndexDefinition::new(kind, columns))) {
            Command::Index(index) => index,
            _ => unreachable!("an index was just added"),
        }
    }

    fn drop_index_command(
        &mut self,
        index: impl IntoIndexName,
        kind: IndexKind,
        if_exists: bool,
    ) -> &mut DropIndex {
        match self.command(Command::DropIndex(DropIndex::new(
            index.into_index_name(),
            kind,
            if_exists,
        ))) {
            Command::DropIndex(drop) => drop,
            _ => unreachable!("a drop was just added"),
        }
    }

    /// Add an index, with PostgreSQL's options. Unless you name it, it's named
    /// `{table}_{columns}_index`.
    pub fn index(
        &mut self,
        columns: impl laravel::db::schema::IntoColumns,
    ) -> &mut IndexDefinition {
        self.index_command(IndexKind::Index, columns.into_columns())
    }

    /// Add a unique index, named `{table}_{columns}_unique` unless you name it. Unlike
    /// the blueprint's `unique`, which adds a constraint, a unique index can be partial, include
    /// columns or index expressions.
    pub fn unique_index(
        &mut self,
        columns: impl laravel::db::schema::IntoColumns,
    ) -> &mut IndexDefinition {
        self.index_command(IndexKind::Unique, columns.into_columns())
    }

    /// Add a full-text index on the columns, as Laravel Rust's `db::search` and
    /// [`full_text_search`](crate::full_text_search) search them, with a language and weights.
    pub fn full_text(
        &mut self,
        columns: impl laravel::db::schema::IntoColumns,
    ) -> &mut IndexDefinition {
        self.index_command(IndexKind::FullText, columns.into_columns())
    }

    /// Add a `gist` index on geometric or range columns.
    pub fn spatial_index(
        &mut self,
        columns: impl laravel::db::schema::IntoColumns,
    ) -> &mut IndexDefinition {
        self.index_command(IndexKind::Spatial, columns.into_columns())
    }

    /// Drop an index if it exists, by its name or by its columns.
    pub fn drop_index_if_exists(&mut self, index: impl IntoIndexName) -> &mut DropIndex {
        self.drop_index_command(index, IndexKind::Index, true)
    }

    /// Drop a unique index that [`unique_index`](Self::unique_index) added.
    pub fn drop_unique_index(&mut self, index: impl IntoIndexName) -> &mut DropIndex {
        self.drop_index_command(index, IndexKind::Unique, false)
    }

    /// Drop a unique index if it exists.
    pub fn drop_unique_index_if_exists(&mut self, index: impl IntoIndexName) -> &mut DropIndex {
        self.drop_index_command(index, IndexKind::Unique, true)
    }

    /// Drop a full-text index if it exists.
    pub fn drop_full_text_if_exists(&mut self, index: impl IntoIndexName) -> &mut DropIndex {
        self.drop_index_command(index, IndexKind::FullText, true)
    }

    /// Drop a spatial index if it exists.
    pub fn drop_spatial_index_if_exists(&mut self, index: impl IntoIndexName) -> &mut DropIndex {
        self.drop_index_command(index, IndexKind::Spatial, true)
    }

    /// Drop the unique constraint the blueprint's `unique` added, if it exists.
    pub fn drop_unique_if_exists(&mut self, index: impl IntoIndexName) {
        let name = match index.into_index_name() {
            super::index::IndexName::Name(name) => name,
            super::index::IndexName::Columns(columns) => {
                super::index::index_name(&self.plan.table, &columns, "unique")
            }
        };
        self.command(Command::DropConstraint { name });
    }

    /// Drop the table's primary key, if it has one.
    pub fn drop_primary_if_exists(&mut self) {
        self.command(Command::DropPrimary);
    }

    /// Add a trigger that calls `function`, such as `update_quota()`, when `fire` happens, such as
    /// `after insert or delete` or `before update of status`.
    pub fn trigger(
        &mut self,
        name: impl Into<String>,
        function: impl Into<String>,
        fire: impl Into<String>,
    ) -> &mut TriggerDefinition {
        let trigger = TriggerDefinition::new(name.into(), function.into(), fire.into());
        match self.command(Command::Trigger(trigger)) {
            Command::Trigger(trigger) => trigger,
            _ => unreachable!("a trigger was just added"),
        }
    }

    /// Drop a trigger.
    pub fn drop_trigger(&mut self, name: impl Into<String>) {
        self.command(Command::DropTrigger {
            name: name.into(),
            if_exists: false,
        });
    }

    /// Drop a trigger if it exists.
    pub fn drop_trigger_if_exists(&mut self, name: impl Into<String>) {
        self.command(Command::DropTrigger {
            name: name.into(),
            if_exists: true,
        });
    }

    /// Make the table unlogged: much faster writes, emptied after a crash and never replicated.
    /// For data you can lose, such as sessions or caches.
    pub fn unlogged(&mut self) {
        self.command(Command::Logged(false));
    }

    /// Make an unlogged table logged again, which writes the whole table to the log.
    pub fn logged(&mut self) {
        self.command(Command::Logged(true));
    }

    /// Set a storage parameter of the table, such as `("fillfactor", 90)` or
    /// `("autovacuum_analyze_scale_factor", 0.02)`.
    pub fn with(&mut self, parameter: impl Into<String>, value: impl Into<StorageValue>) {
        self.command(Command::Set(vec![(parameter.into(), value.into())]));
    }

    /// Reset a storage parameter of the table to the server's default.
    pub fn reset(&mut self, parameter: impl Into<String>) {
        self.command(Command::Reset(vec![parameter.into()]));
    }

    /// Turn on row level security, so the table shows each role only the rows its
    /// [policies](Self::policy) let it.
    pub fn row_level_security(&mut self) {
        self.command(Command::RowSecurity(RowSecurity::Enable));
    }

    /// Turn off row level security.
    pub fn disable_row_level_security(&mut self) {
        self.command(Command::RowSecurity(RowSecurity::Disable));
    }

    /// Bind the table's owner by its policies too.
    pub fn force_row_level_security(&mut self) {
        self.command(Command::RowSecurity(RowSecurity::Force));
    }

    /// Exempt the table's owner from its policies again.
    pub fn no_force_row_level_security(&mut self) {
        self.command(Command::RowSecurity(RowSecurity::NoForce));
    }

    /// Create a row level security policy.
    pub fn policy(&mut self, name: impl Into<String>) -> &mut PolicyDefinition {
        match self.command(Command::Policy(PolicyDefinition::new(name.into(), false))) {
            Command::Policy(policy) => policy,
            _ => unreachable!("a policy was just added"),
        }
    }

    /// Change a policy's roles and conditions.
    pub fn alter_policy(&mut self, name: impl Into<String>) -> &mut PolicyDefinition {
        match self.command(Command::Policy(PolicyDefinition::new(name.into(), true))) {
            Command::Policy(policy) => policy,
            _ => unreachable!("a policy was just added"),
        }
    }

    /// Drop a policy.
    pub fn drop_policy(&mut self, name: impl Into<String>) {
        self.command(Command::DropPolicy {
            name: name.into(),
            if_exists: false,
        });
    }

    /// Drop a policy if it exists.
    pub fn drop_policy_if_exists(&mut self, name: impl Into<String>) {
        self.command(Command::DropPolicy {
            name: name.into(),
            if_exists: true,
        });
    }

    /// Compress a column's large values with `pglz`, `lz4` or the server's `default`, as
    /// [`Column::compression`] does for a column the table adds. Values already stored keep their
    /// compression. Needs PostgreSQL 14 or later.
    pub fn compression(&mut self, column: impl Into<String>, method: impl Into<String>) {
        self.command(Command::Compression {
            column: column.into(),
            method: method.into(),
        });
    }
}

/// A table to create or change, from [`Postgres::create`](crate::Postgres::create) or
/// [`alter`](crate::Postgres::alter).
#[must_use = "a change runs only when you `.await` it"]
pub struct TableChange<'a> {
    on: On<'a>,
    create: bool,
    framework: laravel::Result<Vec<String>>,
    plan: TablePlan,
}

impl<'a> TableChange<'a> {
    pub(crate) fn new(
        mut on: On<'a>,
        table: String,
        create: bool,
        define: impl FnOnce(&mut Table<'_>),
    ) -> Self {
        let mut plan = TablePlan {
            table: table.clone(),
            ..TablePlan::default()
        };
        let framework = match check_driver(if create { "create" } else { "alter" }, on.driver()) {
            Ok(()) => {
                let define = |blueprint: &mut Blueprint| {
                    define(&mut Table {
                        blueprint,
                        plan: &mut plan,
                    });
                };
                let schema = on.schema();
                let change = if create {
                    schema.create(table, define)
                } else {
                    schema.alter(table, define)
                };
                change.to_sql()
            }
            Err(error) => Err(error.into()),
        };
        Self {
            on,
            create,
            framework,
            plan,
        }
    }
}

impl<'a> Operation<'a> for TableChange<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        if self.create { "create" } else { "alter" }
    }

    fn requirements(&self) -> Vec<Requirement> {
        self.plan.requirements()
    }

    fn outside_transaction(&self) -> Option<String> {
        self.plan
            .concurrently()
            .then(|| "`concurrently`".to_owned())
    }

    fn statements(&self, _version: u32) -> laravel::Result<Vec<String>> {
        let mut statements = self.framework.clone()?;
        for column in &self.plan.columns {
            column.swap_into(&mut statements)?;
        }
        statements.extend(self.plan.statements()?);
        Ok(statements)
    }
}

change!(TableChange);
