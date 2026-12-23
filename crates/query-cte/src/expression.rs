//! A common table expression: a query with a name, which the statement after it reads like a
//! table.

use laravel::db::AssertSqlSafe;
use laravel::db::{self, Builder, Driver, Raw, Source};

use crate::Error;
use crate::internals::{self, PROBE};
use crate::sql;
use crate::statement::Piece;

/// The query a common table expression names: a query builder, raw SQL with values from
/// [`db::raw!`](laravel::db::raw), or SQL text.
///
/// You don't build one yourself: every method that takes an expression's query takes anything
/// that is [`IntoExpressionQuery`].
#[derive(Clone, Debug)]
pub struct ExpressionQuery(Body);

#[derive(Clone, Debug)]
enum Body {
    /// A query builder, as a subquery the builder compiles.
    Query(Source),
    /// `db::raw!`, as a source the builder compiles with its values.
    Raw(Source),
    /// SQL text, written as it is.
    Text(String),
}

/// A value that can be the query of a common table expression.
///
/// - A query builder: `db::table("users").filter(..)`, a model's `query()`, or a
///   [`db::union_all`](laravel::db::union_all) of two queries for a recursive expression.
/// - SQL with values: `db::raw!("select {start} union all select n + 1 from numbers where n < {end}")`.
/// - SQL text: a `&'static str`, or a string you built and checked, in
///   [`AssertSqlSafe`](laravel::db::AssertSqlSafe).
///
/// ```
/// use laravel::db::{self, col};
/// use laravel::db::AssertSqlSafe;
/// use laravel_query_cte::{ExpressionQuery, IntoExpressionQuery};
///
/// let from_builder = db::table("users").filter(col("active").eq(true)).into_expression_query();
/// let start = 1;
/// let from_raw = db::raw!("select {start} as n").into_expression_query();
/// let from_text = "select 1 as n".into_expression_query();
/// let checked = AssertSqlSafe(format!("select {} as n", 1)).into_expression_query();
/// ```
pub trait IntoExpressionQuery {
    /// The value as the query of an expression.
    fn into_expression_query(self) -> ExpressionQuery;
}

impl IntoExpressionQuery for ExpressionQuery {
    fn into_expression_query(self) -> ExpressionQuery {
        self
    }
}

impl<M> IntoExpressionQuery for Builder<M> {
    fn into_expression_query(self) -> ExpressionQuery {
        ExpressionQuery(Body::Query(db::sub(self, PROBE)))
    }
}

impl IntoExpressionQuery for Raw {
    fn into_expression_query(self) -> ExpressionQuery {
        ExpressionQuery(Body::Raw(Source::from(self)))
    }
}

impl IntoExpressionQuery for &'static str {
    fn into_expression_query(self) -> ExpressionQuery {
        ExpressionQuery(Body::Text(self.to_owned()))
    }
}

impl IntoExpressionQuery for AssertSqlSafe<String> {
    fn into_expression_query(self) -> ExpressionQuery {
        ExpressionQuery(Body::Text(self.0))
    }
}

impl ExpressionQuery {
    /// The query's SQL and values for `driver`, compiled on the connection `main` runs on.
    pub(crate) fn compile<M>(&self, main: &Builder<M>, driver: Driver) -> laravel::Result<Piece> {
        match &self.0 {
            Body::Query(source) => {
                let compiled =
                    internals::compile(&internals::on_connection_of(main, source.clone()))?;
                let suffix = format!(") as {}", sql::quote(driver, PROBE));
                let text = sql::between(compiled.text(), "select * from (", &suffix)?;
                // SQLite can't read a recursive expression's name inside the subqueries that its
                // query builder puts around the members of a union.
                let text = match driver {
                    Driver::Sqlite => {
                        sql::unwrapped_union(text)?.unwrap_or_else(|| text.to_owned())
                    }
                    Driver::Postgres | Driver::MySql | Driver::MariaDb => text.to_owned(),
                };
                Ok(Piece::new(text, compiled.bindings().to_vec()))
            }
            Body::Raw(source) => {
                let compiled =
                    internals::compile(&internals::on_connection_of(main, source.clone()))?;
                let text = sql::between(compiled.text(), "select * from ", "")?;
                Ok(Piece::new(
                    text.trim().to_owned(),
                    compiled.bindings().to_vec(),
                ))
            }
            Body::Text(text) => {
                let text = text.trim();
                if text.is_empty() {
                    return Err(
                        Error::invalid("The SQL of a common table expression is empty.").into(),
                    );
                }
                Ok(Piece::new(text.to_owned(), Vec::new()))
            }
        }
    }
}

/// How a recursive expression stops at a cycle in the data.
#[derive(Clone, Debug)]
pub(crate) struct Cycle {
    /// The columns whose values repeat when the recursion comes back to a row it has seen.
    pub(crate) columns: Vec<String>,
    /// PostgreSQL's column that says whether a row closes a cycle.
    pub(crate) mark: String,
    /// PostgreSQL's column that holds the path to each row.
    pub(crate) path: String,
}

impl Cycle {
    /// Detection on `columns`, with PostgreSQL's default names for the mark and the path.
    pub(crate) fn new(columns: Vec<String>) -> Self {
        Self {
            columns,
            mark: "is_cycle".to_owned(),
            path: "path".to_owned(),
        }
    }
}

/// One named query of a `with` clause.
#[derive(Clone, Debug)]
pub(crate) struct Expression {
    pub(crate) name: String,
    pub(crate) columns: Vec<String>,
    pub(crate) query: ExpressionQuery,
    pub(crate) recursive: bool,
    pub(crate) materialized: Option<bool>,
    pub(crate) cycle: Option<Cycle>,
}

impl Expression {
    pub(crate) fn new(name: String, query: ExpressionQuery) -> Self {
        Self {
            name,
            columns: Vec::new(),
            query,
            recursive: false,
            materialized: None,
            cycle: None,
        }
    }

    /// Check the names before they go into SQL.
    pub(crate) fn validate(&self) -> Result<(), Error> {
        if self.name.trim().is_empty() {
            return Err(Error::invalid("A common table expression needs a name."));
        }
        if self.name.contains('.') {
            return Err(Error::invalid(format!(
                "The common table expression `{}` can't have a `.` in its name, because a query reads it as one table name.",
                self.name
            )));
        }
        let empty_column =
            |columns: &[String]| columns.iter().any(|column| column.trim().is_empty());
        if empty_column(&self.columns) {
            return Err(Error::invalid(format!(
                "The columns of the common table expression `{}` need names.",
                self.name
            )));
        }
        if let Some(cycle) = &self.cycle {
            if cycle.columns.is_empty() || empty_column(&cycle.columns) {
                return Err(Error::invalid(format!(
                    "The cycle detection of `{}` needs at least one column, whose values repeat at a cycle. Name them with `with_recursive_expression_and_cycle_detection`.",
                    self.name
                )));
            }
            if cycle.mark.trim().is_empty() || cycle.path.trim().is_empty() {
                return Err(Error::invalid(format!(
                    "The cycle detection of `{}` needs names for its mark and path columns.",
                    self.name
                )));
            }
        }
        Ok(())
    }
}
