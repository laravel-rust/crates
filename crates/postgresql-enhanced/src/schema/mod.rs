//! PostgreSQL's schema objects beyond tables: extensions, views, functions, domains and grants,
//! and tables with PostgreSQL's own column types, indexes, triggers and policies.

mod column;
mod domain;
mod extension;
mod function;
mod grant;
mod index;
mod policy;
mod table;
mod trigger;
mod view;

use laravel::db::schema::IntoColumns;
use laravel::db::{AnyConnection, AnyTransaction, Condition};

pub use self::column::Column;
pub use self::domain::{ChangeDomainConstraint, CreateDomain, DropDomains};
pub use self::extension::{CreateExtension, DropExtensions};
pub use self::function::{CreateFunction, DropFunction, Parallel, Security, Volatility};
pub use self::grant::Grant;
pub(crate) use self::index::weight_letter;
pub use self::index::{DropIndex, IndexDefinition, IndexName, IntoIndexName};
pub use self::policy::PolicyDefinition;
pub use self::table::{StorageValue, Table, TableChange};
pub use self::trigger::TriggerDefinition;
pub use self::view::{
    CreateMaterializedView, CreateView, DropViews, IntoViewQuery, RefreshMaterializedView,
};
use crate::on::On;

/// PostgreSQL's own schema changes, on a connection or a transaction such as a migration's.
///
/// Get one from `postgres()` on a migration's transaction or on a connection, after importing
/// [`TransactionExt`] or [`ConnectionExt`]. Each method consumes it, so call `postgres()` again for
/// the next change. A change runs when you `.await` it, and `to_sql()` returns its statements
/// without running them.
///
/// ```no_run
/// use laravel::db::AnyTransaction;
/// use laravel_postgresql_enhanced::TransactionExt as _;
///
/// pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
///     tx.postgres().create_extension_if_not_exists("citext").await?;
///     tx.postgres()
///         .create("subscribers", |table| {
///             table.id();
///             table.case_insensitive_text("email");
///             table.unique_index("email").filter(laravel::db::col("unsubscribed_at").is_null());
///         })
///         .await
/// }
/// ```
pub struct Postgres<'a> {
    on: On<'a>,
}

impl std::fmt::Debug for Postgres<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Postgres")
            .field("driver", &self.on.driver())
            .field("transaction", &self.on.is_transaction())
            .finish()
    }
}

/// Adds [`postgres()`](TransactionExt::postgres) to a transaction, such as the one a migration
/// takes.
pub trait TransactionExt {
    /// PostgreSQL's own schema changes, in this transaction.
    fn postgres(&mut self) -> Postgres<'_>;
}

impl TransactionExt for AnyTransaction<'_> {
    fn postgres(&mut self) -> Postgres<'_> {
        Postgres {
            on: On::Transaction(self),
        }
    }
}

/// Adds [`postgres()`](ConnectionExt::postgres) to a connection, whose changes commit as they run.
pub trait ConnectionExt {
    /// PostgreSQL's own schema changes, on this connection.
    fn postgres(&self) -> Postgres<'_>;
}

impl ConnectionExt for AnyConnection {
    fn postgres(&self) -> Postgres<'_> {
        Postgres {
            on: On::Connection(self),
        }
    }
}

impl<'a> Postgres<'a> {
    /// Create a table, with the framework's columns and indexes and with PostgreSQL's own.
    ///
    /// The closure's [`Table`] has every method of Laravel Rust's
    /// [`Blueprint`](laravel::db::schema::Blueprint), and adds PostgreSQL's column types, index
    /// options, triggers, policies and table options.
    pub fn create(
        self,
        table: impl Into<String>,
        define: impl FnOnce(&mut Table<'_>),
    ) -> TableChange<'a> {
        TableChange::new(self.on, table.into(), true, define)
    }

    /// Change a table, as [`create`](Self::create) creates one.
    pub fn alter(
        self,
        table: impl Into<String>,
        define: impl FnOnce(&mut Table<'_>),
    ) -> TableChange<'a> {
        TableChange::new(self.on, table.into(), false, define)
    }

    /// Install an extension, such as `citext` or `hstore`. Awaiting the change fails if it's
    /// already installed.
    pub fn create_extension(self, name: impl Into<String>) -> CreateExtension<'a> {
        CreateExtension::new(self.on, name.into(), false)
    }

    /// Install an extension unless it's installed.
    pub fn create_extension_if_not_exists(self, name: impl Into<String>) -> CreateExtension<'a> {
        CreateExtension::new(self.on, name.into(), true)
    }

    /// Remove one extension or several. Awaiting the change fails if one isn't installed.
    pub fn drop_extension(self, names: impl IntoColumns) -> DropExtensions<'a> {
        DropExtensions::new(self.on, names.into_columns(), false)
    }

    /// Remove the extensions that are installed of one or several.
    pub fn drop_extension_if_exists(self, names: impl IntoColumns) -> DropExtensions<'a> {
        DropExtensions::new(self.on, names.into_columns(), true)
    }

    /// Create a view of a query: SQL, a query builder or `db::raw!`.
    pub fn create_view(self, name: impl Into<String>, query: impl IntoViewQuery) -> CreateView<'a> {
        CreateView::new(
            self.on,
            name.into(),
            query.into_view_query(),
            Vec::new(),
            false,
        )
    }

    /// Create a recursive view, whose query reads from the view itself. A recursive view needs
    /// its column names.
    pub fn create_recursive_view(
        self,
        name: impl Into<String>,
        query: impl IntoViewQuery,
        columns: impl IntoColumns,
    ) -> CreateView<'a> {
        CreateView::new(
            self.on,
            name.into(),
            query.into_view_query(),
            columns.into_columns(),
            true,
        )
    }

    /// Drop one view or several. Awaiting the change fails if one doesn't exist.
    pub fn drop_view(self, names: impl IntoColumns) -> DropViews<'a> {
        DropViews::new(self.on, names.into_columns(), false, false)
    }

    /// Drop the views that exist of one or several.
    pub fn drop_view_if_exists(self, names: impl IntoColumns) -> DropViews<'a> {
        DropViews::new(self.on, names.into_columns(), false, true)
    }

    /// Create a materialized view, which stores the rows of its query until it's refreshed.
    pub fn create_materialized_view(
        self,
        name: impl Into<String>,
        query: impl IntoViewQuery,
    ) -> CreateMaterializedView<'a> {
        CreateMaterializedView::new(self.on, name.into(), query.into_view_query())
    }

    /// Drop one materialized view or several.
    pub fn drop_materialized_view(self, names: impl IntoColumns) -> DropViews<'a> {
        DropViews::new(self.on, names.into_columns(), true, false)
    }

    /// Drop the materialized views that exist of one or several.
    pub fn drop_materialized_view_if_exists(self, names: impl IntoColumns) -> DropViews<'a> {
        DropViews::new(self.on, names.into_columns(), true, true)
    }

    /// Run a materialized view's query again and store its rows.
    pub fn refresh_materialized_view(self, name: impl Into<String>) -> RefreshMaterializedView<'a> {
        RefreshMaterializedView::new(self.on, name.into())
    }

    /// Create a function. Name its parameters, return type, language and body on the returned
    /// change.
    pub fn create_function(self, name: impl Into<String>) -> CreateFunction<'a> {
        CreateFunction::new(self.on, name.into())
    }

    /// Drop a function. Awaiting the change fails if it doesn't exist, or if several functions
    /// have the name and the change doesn't name the argument types.
    pub fn drop_function(self, name: impl Into<String>) -> DropFunction<'a> {
        DropFunction::new(self.on, name.into(), false)
    }

    /// Drop a function if it exists.
    pub fn drop_function_if_exists(self, name: impl Into<String>) -> DropFunction<'a> {
        DropFunction::new(self.on, name.into(), true)
    }

    /// Create a domain: a type based on another, such as `numeric(9, 2)`, with an optional check
    /// that every value must pass.
    pub fn create_domain(
        self,
        name: impl Into<String>,
        base_type: impl Into<String>,
    ) -> CreateDomain<'a> {
        CreateDomain::new(self.on, name.into(), base_type.into())
    }

    /// Replace a domain's check, the one [`create_domain`](Self::create_domain) added or an
    /// earlier change put in its place.
    pub fn change_domain_constraint(
        self,
        name: impl Into<String>,
        check: impl Into<Condition>,
    ) -> ChangeDomainConstraint<'a> {
        ChangeDomainConstraint::new(self.on, name.into(), Some(check.into()))
    }

    /// Remove a domain's check, so every value of the base type passes.
    pub fn drop_domain_constraint(self, name: impl Into<String>) -> ChangeDomainConstraint<'a> {
        ChangeDomainConstraint::new(self.on, name.into(), None)
    }

    /// Drop one domain or several. The columns of a domain's type must be gone first.
    pub fn drop_domain(self, names: impl IntoColumns) -> DropDomains<'a> {
        DropDomains::new(self.on, names.into_columns(), false)
    }

    /// Drop the domains that exist of one or several.
    pub fn drop_domain_if_exists(self, names: impl IntoColumns) -> DropDomains<'a> {
        DropDomains::new(self.on, names.into_columns(), true)
    }

    /// Let a role connect to the current database.
    pub fn grant_connect(self, role: impl Into<String>) -> Grant<'a> {
        Grant::connect(self.on, role.into())
    }

    /// Let a role read every table of a schema, `public` unless you name another.
    pub fn grant_read_only(self, role: impl Into<String>) -> Grant<'a> {
        Grant::read_only(self.on, role.into())
    }

    /// Let a role read and change the rows of every table of a schema, `public` unless you name
    /// another, and use its sequences.
    pub fn grant_read_write(self, role: impl Into<String>) -> Grant<'a> {
        Grant::read_write(self.on, role.into())
    }
}
