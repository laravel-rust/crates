//! A query with common table expressions before it, and the methods that run it.

use std::fmt;
use std::panic::Location;

use laravel::db::{
    Builder, Decode, FromRow, IntoColumn, MultipleRecordsFound, Query, RecordNotFound, Value,
};
use laravel::pagination::Paginator;
use laravel::stream::BoxStream;
// For `at`, which points an error at the application's call: Laravel exports it for its own crates.
use laravel_database::error::ErrorInternals as _;

use crate::expression::{Cycle, Expression, IntoExpressionQuery};
use crate::internals;
use crate::sql;
use crate::statement::{Piece, Statement, with_model_columns};

/// What [`WithExpressions::to_sql`] returns: a statement's SQL text, with the connection's
/// placeholders, such as `$1` on PostgreSQL, and the values it binds, in placeholder order.
#[derive(Clone, Debug)]
pub struct Sql {
    text: String,
    bindings: Vec<Value<'static>>,
}

impl Sql {
    /// The SQL text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The bound values, in placeholder order.
    #[must_use]
    pub fn bindings(&self) -> &[Value<'static>] {
        &self.bindings
    }
}

/// Adds common table expressions to Laravel Rust's query builder: `with` and `with recursive`
/// clauses whose named queries the query reads like tables.
///
/// Each method turns the query into a [`WithExpressions`], which runs it with the expressions
/// before it. Add the query's other clauses first, or afterwards with
/// [`WithExpressions::scope`].
///
/// ```no_run
/// # #[derive(laravel::db::FromRow)] struct Post { id: i64, name: String }
/// # async fn example() -> laravel::Result<()> {
/// use laravel::db::{self, col};
/// use laravel_query_cte::QueriesExpressions as _;
///
/// let posts: Vec<Post> = db::table("p")
///     .select(["p.id", "u.name"])
///     .join("u", col("u.id").eq(col("p.user_id")))
///     .with_expression("p", db::table("posts"))
///     .with_expression("u", db::table("users"))
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
pub trait QueriesExpressions<M>: Sized {
    /// Name `query` for this query to read, as `with name as (query)`.
    fn with_expression(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
    ) -> WithExpressions<M>;

    /// Name a query that reads itself, as `with recursive name as (query)`, for trees, graphs
    /// and series. The query is a union of a query that starts the rows and one that reads the
    /// expression's own name to find the next ones.
    fn with_recursive_expression(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
    ) -> WithExpressions<M>;

    /// Name a query that runs once and keeps its rows, as `name as materialized (query)`, on
    /// PostgreSQL and SQLite. MySQL and MariaDB decide for themselves, so the hint is left out
    /// there.
    fn with_materialized_expression(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
    ) -> WithExpressions<M>;

    /// Name a query that the database folds into the query that reads it, as
    /// `name as not materialized (query)`, on PostgreSQL and SQLite. MySQL and MariaDB decide for
    /// themselves, so the hint is left out there.
    fn with_non_materialized_expression(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
    ) -> WithExpressions<M>;

    /// Name a recursive query that stops where its rows come back to values of `columns` that it
    /// has already read, instead of following a cycle in the data forever. It needs PostgreSQL 14
    /// or later, or MariaDB 10.5.2 or later.
    ///
    /// On PostgreSQL the expression gets two more columns: `is_cycle`, which is true for the row
    /// that closes a cycle, and `path`, the rows it took to get there. Rename them with
    /// [`WithExpressions::cycle_mark`] and [`WithExpressions::cycle_path`]. MariaDB leaves out
    /// the row that would close the cycle, and adds no columns.
    fn with_recursive_expression_and_cycle_detection<C>(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
        columns: C,
    ) -> WithExpressions<M>
    where
        C: IntoIterator,
        C::Item: Into<String>;
}

impl<M> QueriesExpressions<M> for Builder<M> {
    fn with_expression(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
    ) -> WithExpressions<M> {
        WithExpressions::new(self).push(Expression::new(name.into(), query.into_expression_query()))
    }

    fn with_recursive_expression(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
    ) -> WithExpressions<M> {
        WithExpressions::new(self).with_recursive_expression(name, query)
    }

    fn with_materialized_expression(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
    ) -> WithExpressions<M> {
        WithExpressions::new(self).with_materialized_expression(name, query)
    }

    fn with_non_materialized_expression(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
    ) -> WithExpressions<M> {
        WithExpressions::new(self).with_non_materialized_expression(name, query)
    }

    fn with_recursive_expression_and_cycle_detection<C>(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
        columns: C,
    ) -> WithExpressions<M>
    where
        C: IntoIterator,
        C::Item: Into<String>,
    {
        WithExpressions::new(self)
            .with_recursive_expression_and_cycle_detection(name, query, columns)
    }
}

/// A query with common table expressions before it, from the methods of
/// [`QueriesExpressions`].
///
/// It runs as one statement: `with` (or `with recursive`), the named queries, then the query
/// itself, which reads them by name. `M` is the query's model, as in the query builder: a
/// [`db::table`](laravel::db::table) query maps its rows into the type each method names, and a
/// model query returns models.
///
/// The query keeps its values as bound parameters and runs on its own connection, or in the
/// transaction that is open when it runs, as the query builder does.
#[must_use = "a query does nothing until it runs"]
pub struct WithExpressions<M = ()> {
    query: Builder<M>,
    expressions: Vec<Expression>,
    write: bool,
}

impl<M> Clone for WithExpressions<M> {
    fn clone(&self) -> Self {
        Self {
            query: self.query.clone(),
            expressions: self.expressions.clone(),
            write: self.write,
        }
    }
}

impl<M> fmt::Debug for WithExpressions<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WithExpressions")
            .field("expressions", &self.expressions)
            .field("query", &self.query)
            .field("use_write_connection", &self.write)
            .finish()
    }
}

impl<M> WithExpressions<M> {
    const fn new(query: Builder<M>) -> Self {
        Self {
            query,
            expressions: Vec::new(),
            write: false,
        }
    }

    fn push(mut self, expression: Expression) -> Self {
        self.expressions.push(expression);
        self
    }

    fn last(&mut self) -> &mut Expression {
        self.expressions
            .last_mut()
            .unwrap_or_else(|| unreachable!("a query with expressions starts with one"))
    }

    /// Name another query, which may read the ones before it.
    pub fn with_expression(self, name: impl Into<String>, query: impl IntoExpressionQuery) -> Self {
        self.push(Expression::new(name.into(), query.into_expression_query()))
    }

    /// Name another query that reads itself. See
    /// [`QueriesExpressions::with_recursive_expression`].
    pub fn with_recursive_expression(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
    ) -> Self {
        let mut query = self.with_expression(name, query);
        query.last().recursive = true;
        query
    }

    /// Name another query that runs once and keeps its rows. See
    /// [`QueriesExpressions::with_materialized_expression`].
    pub fn with_materialized_expression(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
    ) -> Self {
        self.with_expression(name, query).materialized()
    }

    /// Name another query that the database folds into the query that reads it. See
    /// [`QueriesExpressions::with_non_materialized_expression`].
    pub fn with_non_materialized_expression(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
    ) -> Self {
        self.with_expression(name, query).not_materialized()
    }

    /// Name another recursive query that stops at cycles. See
    /// [`QueriesExpressions::with_recursive_expression_and_cycle_detection`].
    pub fn with_recursive_expression_and_cycle_detection<C>(
        self,
        name: impl Into<String>,
        query: impl IntoExpressionQuery,
        columns: C,
    ) -> Self
    where
        C: IntoIterator,
        C::Item: Into<String>,
    {
        let mut query = self.with_recursive_expression(name, query);
        query.last().cycle = Some(Cycle::new(columns.into_iter().map(Into::into).collect()));
        query
    }

    /// Name the columns of the last expression, as `name (a, b) as (query)`. The query's own
    /// column names don't matter then, which suits SQL such as
    /// `select 1 union all select n + 1 from numbers where n < 10`.
    pub fn columns<C>(mut self, columns: C) -> Self
    where
        C: IntoIterator,
        C::Item: Into<String>,
    {
        self.last().columns = columns.into_iter().map(Into::into).collect();
        self
    }

    /// Run the last expression once and keep its rows, on PostgreSQL and SQLite. MySQL and
    /// MariaDB decide for themselves, so the hint is left out there.
    pub fn materialized(mut self) -> Self {
        self.last().materialized = Some(true);
        self
    }

    /// Fold the last expression into the query that reads it, on PostgreSQL and SQLite. MySQL and
    /// MariaDB decide for themselves, so the hint is left out there.
    pub fn not_materialized(mut self) -> Self {
        self.last().materialized = Some(false);
        self
    }

    /// On PostgreSQL, name the column that says whether a row closes a cycle, instead of
    /// `is_cycle`. It applies to the last expression, which needs cycle detection.
    pub fn cycle_mark(mut self, column: impl Into<String>) -> Self {
        let column = column.into();
        self.cycle(|cycle| cycle.mark = column);
        self
    }

    /// On PostgreSQL, name the column that holds the path to each row, instead of `path`. It
    /// applies to the last expression, which needs cycle detection.
    pub fn cycle_path(mut self, column: impl Into<String>) -> Self {
        let column = column.into();
        self.cycle(|cycle| cycle.path = column);
        self
    }

    /// Change the cycle detection of the last expression. Without cycle detection, it has no
    /// columns, and the statement fails before it runs with an error that says so.
    fn cycle(&mut self, change: impl FnOnce(&mut Cycle)) {
        change(
            self.last()
                .cycle
                .get_or_insert_with(|| Cycle::new(Vec::new())),
        );
    }

    /// Apply `clauses` to the query that reads the expressions, such as a filter or an order.
    ///
    /// ```
    /// use laravel::db::{self, col};
    /// use laravel_query_cte::QueriesExpressions as _;
    ///
    /// let tree = db::table("tree")
    ///     .with_recursive_expression("tree", "select 1 as id, 0 as depth")
    ///     .scope(|query| query.filter(col("depth").lt(3)).order_by("depth"));
    /// ```
    pub fn scope(mut self, clauses: impl FnOnce(Builder<M>) -> Builder<M>) -> Self {
        self.query = clauses(self.query);
        self
    }

    /// Run the statement on the connection named `name`. The expressions' queries run there too.
    pub fn connection(mut self, name: impl Into<String>) -> Self {
        self.query = self.query.connection(name);
        self
    }

    /// Read from the write connection, for reads that must see writes made earlier in the same
    /// request.
    pub const fn use_write_connection(mut self) -> Self {
        self.write = true;
        self
    }

    /// The query that reads the expressions.
    pub const fn query(&self) -> &Builder<M> {
        &self.query
    }

    pub(crate) fn expressions(&self) -> &[Expression] {
        &self.expressions
    }

    /// The statement that reads `main`, a version of this query, with the expressions before it.
    /// With `model`, it selects every column of the model's table first.
    pub(crate) fn select_statement<N>(
        &self,
        main: &Builder<N>,
        model: Option<&str>,
    ) -> laravel::Result<Statement> {
        let driver = internals::driver(main)?;
        let mut statement = Statement::new(driver);
        statement.with_clause(main, &self.expressions)?;
        statement.push(" ");
        let compiled = internals::compile(main)?;
        let text = match model {
            Some(table) => with_model_columns(driver, compiled.text(), table),
            None => compiled.text().to_owned(),
        };
        statement.piece(Piece::new(text, compiled.bindings().to_vec()))?;
        Ok(statement)
    }

    /// The raw query of `statement`, on this query's connection, on the write connection when
    /// the query asks for it or locks rows.
    #[track_caller]
    pub(crate) fn statement(
        &self,
        statement: laravel::Result<Statement>,
        read: bool,
    ) -> laravel::Result<Query<'static>> {
        let location = Location::caller();
        let statement = statement.map_err(|error| error.at(location))?;
        let writer = read
            && (self.write
                || internals::uses_write_connection(&self.query)
                || sql::locks_rows(statement.driver, &statement.sql)
                    .map_err(|error| laravel::Error::from(error).at(location))?);
        let query = internals::statement(&self.query, statement.sql, statement.bindings);
        Ok(if writer {
            query.use_write_connection()
        } else {
            query
        })
    }

    /// The raw query that reads `main` with the expressions before it.
    #[track_caller]
    fn select<N>(&self, main: &Builder<N>, model: Option<&str>) -> laravel::Result<Query<'static>> {
        self.statement(self.select_statement(main, model), true)
    }

    /// Return the select's SQL and the values it binds, for debugging and tests.
    ///
    /// ```
    /// # fn example() -> laravel::Result<()> {
    /// use laravel::config::database::{ConnectionConfig, Database};
    /// use laravel::db::{self, DatabaseManager, col};
    /// use laravel_query_cte::QueriesExpressions as _;
    ///
    /// let connection = DatabaseManager::new(&Database::default(), "/tmp")
    ///     .connect(ConnectionConfig::new("sqlite::memory:"))?;
    ///
    /// let sql = connection
    ///     .table("u")
    ///     .with_expression("u", db::table("users").filter(col("active").eq(true)))
    ///     .to_sql()?;
    ///
    /// assert_eq!(sql.text(), "with `u` as (select * from `users` where `active` = ?) select * from `u`");
    /// # Ok(()) }
    /// # example().unwrap();
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the connection can't be resolved, a query can't compile, or the database
    /// lacks a feature the expressions use.
    #[track_caller]
    pub fn to_sql(&self) -> laravel::Result<Sql> {
        let location = Location::caller();
        let statement = self
            .select_statement(&self.query, None)
            .map_err(|error| error.at(location))?;
        Ok(Sql {
            text: statement.sql,
            bindings: statement.bindings,
        })
    }

    /// Return the select as a raw query, for reading [`Row`](laravel::db::Row)s or setting
    /// query options.
    ///
    /// # Errors
    ///
    /// Fails when the connection can't be resolved, a query can't compile, or the database
    /// lacks a feature the expressions use.
    #[track_caller]
    pub fn into_query(self) -> laravel::Result<Query<'static>> {
        let location = Location::caller();
        self.select(&self.query, None)
            .map_err(|error| error.at(location))
    }

    /// The statement that counts the rows of `main`, with the expressions before it.
    pub(crate) fn count_statement(&self, main: &Builder<M>) -> laravel::Result<Statement> {
        let driver = internals::driver(main)?;
        let compiled = internals::compile(main)?;
        // The columns don't change how many rows there are, and the `*` of a join would repeat
        // names such as `id`, which MySQL and MariaDB refuse in a derived table.
        let text = match compiled.text().strip_prefix("select * from ") {
            Some(rest) => format!("select 1 from {rest}"),
            None => compiled.text().to_owned(),
        };
        let mut statement = Statement::new(driver);
        statement.with_clause(main, &self.expressions)?;
        statement.push(" select count(*) from (");
        statement.piece(Piece::new(text, compiled.bindings().to_vec()))?;
        statement.push(&format!(") as {}", sql::quote(driver, "aggregate")));
        Ok(statement)
    }

    /// Count the rows the query returns.
    ///
    /// # Errors
    ///
    /// Fails when the statement can't be written or the query fails.
    #[track_caller]
    pub fn count(&self) -> impl Future<Output = laravel::Result<u64>> + use<M> {
        let query = self.statement(self.count_statement(&self.query.clone().unordered()), true);
        async move {
            let count = query?.scalar::<i64>().await?.unwrap_or(0);
            Ok(u64::try_from(count).unwrap_or(0))
        }
    }

    /// Whether the query returns any row.
    ///
    /// # Errors
    ///
    /// Fails when the statement can't be written or the query fails.
    #[track_caller]
    pub fn exists(&self) -> impl Future<Output = laravel::Result<bool>> + use<M> {
        let query = self.statement(
            self.count_statement(&self.query.clone().unordered().limit(1)),
            true,
        );
        async move { Ok(query?.scalar::<i64>().await?.unwrap_or(0) > 0) }
    }
}

/// The methods that run a [`db::table`](laravel::db::table) query and map its rows.
impl WithExpressions {
    /// Run the query and map every row with [`FromRow`].
    ///
    /// # Errors
    ///
    /// Fails when the statement can't be written, the query fails, or a row doesn't map into
    /// `T`.
    #[track_caller]
    pub fn get<T: FromRow>(&self) -> impl Future<Output = laravel::Result<Vec<T>>> + use<T> {
        let query = self.select(&self.query, None);
        async move { query?.select_as::<T>().await }
    }

    /// Run the query and return the first row, or `None` when there's none.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    #[track_caller]
    pub fn first<T: FromRow>(&self) -> impl Future<Output = laravel::Result<Option<T>>> + use<T> {
        let query = self.select(&self.query.clone().limit(1), None);
        async move { query?.select_one_as::<T>().await }
    }

    /// Run the query and return its only row.
    ///
    /// # Errors
    ///
    /// Fails with [`RecordNotFound`] when there's no row, which answers `404`, and with
    /// [`MultipleRecordsFound`] when there are several, and as [`get`](Self::get) does.
    #[track_caller]
    pub fn sole<T: FromRow>(&self) -> impl Future<Output = laravel::Result<T>> + use<T> {
        let location = Location::caller();
        let query = self.select(&self.query.clone().limit(2), None);
        async move {
            let mut rows = query?.select_as::<T>().await?;
            match rows.len() {
                0 => Err(laravel::Error::from(RecordNotFound).at(location)),
                1 => Ok(rows.remove(0)),
                _ => Err(laravel::Error::from(MultipleRecordsFound).at(location)),
            }
        }
    }

    /// Return the value of `column` in the first row, or `None` when there's no row.
    ///
    /// # Errors
    ///
    /// Fails when the statement can't be written, the query fails, or the value doesn't decode
    /// into `T`.
    #[track_caller]
    pub fn value<T, C>(
        &self,
        column: C,
    ) -> impl Future<Output = laravel::Result<Option<T>>> + use<T, C>
    where
        T: Decode + Send + 'static,
        C: IntoColumn,
    {
        let query = self.select(
            &self.query.clone().select([column.into_column()]).limit(1),
            None,
        );
        async move { query?.scalar::<T>().await }
    }

    /// Return the values of `column`, one for each row.
    ///
    /// # Errors
    ///
    /// Fails when the statement can't be written, the query fails, or a value doesn't decode
    /// into `T`.
    #[track_caller]
    pub fn pluck<T, C>(
        &self,
        column: C,
    ) -> impl Future<Output = laravel::Result<Vec<T>>> + use<T, C>
    where
        T: Decode + Send + 'static,
        C: IntoColumn,
    {
        let query = self.select(&self.query.clone().select([column.into_column()]), None);
        async move {
            let rows = query?.select().await?;
            rows.iter().map(|row| row.try_get::<T>(0)).collect()
        }
    }

    /// Stream the rows from one query, without loading them all into memory.
    #[track_caller]
    pub fn cursor<T: FromRow + Send + 'static>(&self) -> BoxStream<'static, laravel::Result<T>> {
        match self.select(&self.query, None) {
            Ok(query) => query.cursor_as::<T>(),
            Err(error) => Box::pin(laravel::stream::once(async move { Err(error) })),
        }
    }

    /// Count the rows, then fetch the page of `per_page` rows that the current request's `page`
    /// query parameter asks for. Each of the two queries runs the expressions.
    ///
    /// # Errors
    ///
    /// Fails as [`count`](Self::count) and [`get`](Self::get) do.
    #[track_caller]
    pub fn paginate<T: FromRow + Send + 'static>(
        &self,
        per_page: u64,
    ) -> impl Future<Output = laravel::Result<Paginator<T>>> + use<T> {
        let per_page = per_page.max(1);
        let page = laravel::pagination::current_page();
        let offset = page.saturating_sub(1).saturating_mul(per_page);
        let total = self.count();
        let items = self.select(&self.query.clone().offset(offset).limit(per_page), None);
        async move {
            let total = total.await?;
            let items = if offset < total {
                items?.select_as::<T>().await?
            } else {
                Vec::new()
            };
            Ok(Paginator::new(items, total, per_page, page))
        }
    }
}
