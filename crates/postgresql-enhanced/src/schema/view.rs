//! Views and materialized views.

use laravel::db::sqlx::AssertSqlSafe;
use laravel::db::{Builder, Raw};

use crate::Error;
use crate::on::{On, Operation, change};
use crate::render;
use crate::sql::{fragment, quote_list, quote_path, quote_paths};

/// A query a view selects: SQL, a query builder or `db::raw!`.
///
/// PostgreSQL stores a view's query without parameters, so the values of a query builder or of
/// `db::raw!` are written into its SQL as literals, the way Laravel Rust writes a column's default.
pub trait IntoViewQuery {
    /// The query's SQL.
    ///
    /// # Errors
    ///
    /// Fails when the query can't be written as SQL.
    fn into_view_query(self) -> laravel::Result<String>;
}

impl IntoViewQuery for &'static str {
    fn into_view_query(self) -> laravel::Result<String> {
        sql_query(self)
    }
}

impl IntoViewQuery for AssertSqlSafe<String> {
    fn into_view_query(self) -> laravel::Result<String> {
        sql_query(&self.0)
    }
}

impl<M> IntoViewQuery for Builder<M> {
    fn into_view_query(self) -> laravel::Result<String> {
        render::query(self)
    }
}

impl IntoViewQuery for Raw {
    fn into_view_query(self) -> laravel::Result<String> {
        render::expression(self)
    }
}

/// SQL as it's given, without a final `;`.
fn sql_query(sql: &str) -> laravel::Result<String> {
    let sql = sql.trim().trim_end_matches(';').trim_end();
    Ok(fragment("view query", sql)?.to_owned())
}

/// A view to create, from [`Postgres::create_view`](crate::Postgres::create_view) or
/// [`create_recursive_view`](crate::Postgres::create_recursive_view).
///
/// ```no_run
/// # async fn example(tx: &mut laravel::db::AnyTransaction<'_>) -> laravel::Result<()> {
/// use laravel::db::{self, col};
/// use laravel_postgresql_enhanced::TransactionExt as _;
///
/// tx.postgres()
///     .create_view("users_with_2fa", "select * from users where two_factor_secret is not null")
///     .await?;
///
/// let without = db::table("users").select(["id"]).filter(col("two_factor_secret").is_null());
/// tx.postgres().create_view("users_without_2fa", without).columns(["user_id"]).or_replace().await?;
/// # Ok(()) }
/// ```
#[must_use = "a change runs only when you `.await` it"]
pub struct CreateView<'a> {
    on: On<'a>,
    name: String,
    query: laravel::Result<String>,
    columns: Vec<String>,
    recursive: bool,
    or_replace: bool,
}

impl<'a> CreateView<'a> {
    pub(crate) const fn new(
        on: On<'a>,
        name: String,
        query: laravel::Result<String>,
        columns: Vec<String>,
        recursive: bool,
    ) -> Self {
        Self {
            on,
            name,
            query,
            columns,
            recursive,
            or_replace: false,
        }
    }

    /// Name the view's columns, in the order the query selects them, instead of taking the
    /// query's names.
    pub fn columns(mut self, columns: impl laravel::db::schema::IntoColumns) -> Self {
        self.columns = columns.into_columns();
        self
    }

    /// Replace a view of the same name. PostgreSQL only lets the new query add columns at the
    /// end; it can't drop, rename or retype the existing ones.
    pub const fn or_replace(mut self) -> Self {
        self.or_replace = true;
        self
    }
}

impl<'a> Operation<'a> for CreateView<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        if self.recursive {
            "create_recursive_view"
        } else {
            "create_view"
        }
    }

    fn statements(&self, _version: u32) -> laravel::Result<Vec<String>> {
        let query = self.query.clone()?;
        if self.recursive && self.columns.is_empty() {
            return Err(Error::invalid(format!(
                "The recursive view `{}` needs its column names.",
                self.name
            ))
            .into());
        }
        let mut sql = format!(
            "create {}{}view {}",
            if self.or_replace { "or replace " } else { "" },
            if self.recursive { "recursive " } else { "" },
            quote_path(&self.name)
        );
        if !self.columns.is_empty() {
            sql.push_str(&format!(" ({})", quote_list(&self.columns)));
        }
        sql.push_str(" as ");
        sql.push_str(&query);
        Ok(vec![sql])
    }
}

change!(CreateView);

/// A materialized view to create, from
/// [`Postgres::create_materialized_view`](crate::Postgres::create_materialized_view).
///
/// ```no_run
/// # async fn example(tx: &mut laravel::db::AnyTransaction<'_>) -> laravel::Result<()> {
/// use laravel_postgresql_enhanced::TransactionExt as _;
///
/// tx.postgres()
///     .create_materialized_view("monthly_sales", "select date_trunc('month', paid_at) as month, sum(total) as total from orders group by 1")
///     .with_no_data()
///     .await?;
/// # Ok(()) }
/// ```
#[must_use = "a change runs only when you `.await` it"]
pub struct CreateMaterializedView<'a> {
    on: On<'a>,
    name: String,
    query: laravel::Result<String>,
    columns: Vec<String>,
    with_data: bool,
    if_not_exists: bool,
}

impl<'a> CreateMaterializedView<'a> {
    pub(crate) const fn new(on: On<'a>, name: String, query: laravel::Result<String>) -> Self {
        Self {
            on,
            name,
            query,
            columns: Vec::new(),
            with_data: true,
            if_not_exists: false,
        }
    }

    /// Name the view's columns, in the order the query selects them.
    pub fn columns(mut self, columns: impl laravel::db::schema::IntoColumns) -> Self {
        self.columns = columns.into_columns();
        self
    }

    /// Create the view without running its query, which is instant. It can't be read until it's
    /// refreshed.
    pub const fn with_no_data(mut self) -> Self {
        self.with_data = false;
        self
    }

    /// Do nothing if a relation of the same name exists.
    pub const fn if_not_exists(mut self) -> Self {
        self.if_not_exists = true;
        self
    }
}

impl<'a> Operation<'a> for CreateMaterializedView<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        "create_materialized_view"
    }

    fn statements(&self, _version: u32) -> laravel::Result<Vec<String>> {
        let query = self.query.clone()?;
        let mut sql = format!(
            "create materialized view {}{}",
            if self.if_not_exists {
                "if not exists "
            } else {
                ""
            },
            quote_path(&self.name)
        );
        if !self.columns.is_empty() {
            sql.push_str(&format!(" ({})", quote_list(&self.columns)));
        }
        sql.push_str(" as ");
        sql.push_str(&query);
        sql.push_str(if self.with_data {
            " with data"
        } else {
            " with no data"
        });
        Ok(vec![sql])
    }
}

change!(CreateMaterializedView);

/// Views or materialized views to drop.
#[must_use = "a change runs only when you `.await` it"]
pub struct DropViews<'a> {
    on: On<'a>,
    names: Vec<String>,
    materialized: bool,
    if_exists: bool,
    cascade: bool,
}

impl<'a> DropViews<'a> {
    pub(crate) const fn new(
        on: On<'a>,
        names: Vec<String>,
        materialized: bool,
        if_exists: bool,
    ) -> Self {
        Self {
            on,
            names,
            materialized,
            if_exists,
            cascade: false,
        }
    }

    /// Also drop the objects that depend on the views, such as other views.
    pub const fn cascade(mut self) -> Self {
        self.cascade = true;
        self
    }
}

impl<'a> Operation<'a> for DropViews<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        if self.materialized {
            "drop_materialized_view"
        } else {
            "drop_view"
        }
    }

    fn statements(&self, _version: u32) -> laravel::Result<Vec<String>> {
        if self.names.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![format!(
            "drop {}view {}{}{}",
            if self.materialized {
                "materialized "
            } else {
                ""
            },
            if self.if_exists { "if exists " } else { "" },
            quote_paths(&self.names),
            if self.cascade { " cascade" } else { "" }
        )])
    }
}

change!(DropViews);

/// A materialized view to refresh, from
/// [`Postgres::refresh_materialized_view`](crate::Postgres::refresh_materialized_view).
///
/// ```no_run
/// # async fn example(db: &laravel::db::AnyConnection) -> laravel::Result<()> {
/// use laravel_postgresql_enhanced::ConnectionExt as _;
///
/// db.postgres().refresh_materialized_view("monthly_sales").concurrently().await?;
/// # Ok(()) }
/// ```
#[must_use = "a change runs only when you `.await` it"]
pub struct RefreshMaterializedView<'a> {
    on: On<'a>,
    name: String,
    concurrently: bool,
    with_data: bool,
}

impl<'a> RefreshMaterializedView<'a> {
    pub(crate) const fn new(on: On<'a>, name: String) -> Self {
        Self {
            on,
            name,
            concurrently: false,
            with_data: true,
        }
    }

    /// Refresh without locking out the view's readers. PostgreSQL then needs a unique index on
    /// the view, on plain columns and without a `where` clause, and the view must hold data
    /// already.
    pub const fn concurrently(mut self) -> Self {
        self.concurrently = true;
        self
    }

    /// Empty the view instead, leaving it unreadable until the next refresh with data.
    pub const fn with_no_data(mut self) -> Self {
        self.with_data = false;
        self
    }
}

impl<'a> Operation<'a> for RefreshMaterializedView<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        "refresh_materialized_view"
    }

    fn statements(&self, _version: u32) -> laravel::Result<Vec<String>> {
        if self.concurrently && !self.with_data {
            return Err(Error::invalid(format!(
                "The materialized view `{}` can't be emptied concurrently; drop `concurrently` or `with_no_data`.",
                self.name
            ))
            .into());
        }
        Ok(vec![format!(
            "refresh materialized view {}{}{}",
            if self.concurrently {
                "concurrently "
            } else {
                ""
            },
            quote_path(&self.name),
            if self.with_data { "" } else { " with no data" }
        )])
    }
}

change!(RefreshMaterializedView);
