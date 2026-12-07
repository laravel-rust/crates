//! Inserts, updates and deletes with common table expressions before them.

use std::fmt;

use laravel::db::{Builder, Driver, Expr, IntoExpr};

use crate::Error;
use crate::expression::IntoExpressionQuery;
use crate::query::WithExpressions;
use crate::sql;
use crate::statement::{self, Statement};

/// The columns an [`update`](WithExpressions::update) sets, and their values, which
/// [`values!`](crate::values!) builds.
///
/// It works like the query builder's [`Values`](laravel::db::Values), which only the query builder
/// itself can read: use this crate's `values!` for an update with expressions.
///
/// ```
/// use laravel::db::{self, col};
/// use laravel_query_cte::{Values, values};
///
/// let changes = values! { views: col("views") + 1, title: "Hello" };
/// let same = Values::new().set("views", col("views") + 1).set("title", "Hello");
/// ```
#[derive(Clone, Default)]
pub struct Values(Vec<(String, Expr)>);

impl fmt::Debug for Values {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_map()
            .entries(self.0.iter().map(|(column, value)| (column, value)))
            .finish()
    }
}

impl Values {
    /// No values.
    #[must_use]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Set `column` to `value`, replacing an earlier value for the same column. A value may be
    /// anything the query builder takes as a value: a number, a string, `col("votes") + 1`, a
    /// subquery, or `db::raw!(..)`.
    #[must_use]
    pub fn set(mut self, column: impl AsRef<str>, value: impl IntoExpr) -> Self {
        let column = column.as_ref().to_owned();
        let value = value.into_expr();
        match self.0.iter_mut().find(|(existing, _)| *existing == column) {
            Some((_, existing)) => *existing = value,
            None => self.0.push((column, value)),
        }
        self
    }

    /// Whether no column is set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Build [`Values`] from `column: value` pairs, as [`db::values!`](laravel::db::values) does, for
/// an [`update`](WithExpressions::update) with expressions.
///
/// ```
/// use laravel::db::col;
/// use laravel_query_cte::values;
///
/// let changes = values! { views: col("views") + 1, "title": "Hello" };
/// ```
#[macro_export]
macro_rules! values {
    (@key $key:ident) => {
        ::std::stringify!($key)
    };
    (@key $key:literal) => {
        $key
    };
    ($($key:tt : $value:expr),* $(,)?) => {
        $crate::Values::new() $(.set($crate::values!(@key $key), $value))*
    };
}

/// The name a column has in a write: the query builder writes `posts.views` as `views`.
fn column_name(statement: &str, column: &str) -> Result<String, Error> {
    if column.contains("->") {
        return Err(Error::invalid(format!(
            "`{statement}` with expressions writes whole columns, so it can't write the JSON path `{column}`."
        )));
    }
    let name = column.rsplit('.').next().unwrap_or(column).trim();
    if name.is_empty() {
        return Err(Error::invalid(format!(
            "`{statement}` needs column names, and one is empty."
        )));
    }
    Ok(name.to_owned())
}

/// The table a write changes, read from the query's own select.
fn target(statement: &str, driver: Driver, query: &Builder) -> laravel::Result<sql::Target> {
    let compiled = query.to_sql()?;
    sql::target(driver, compiled.text())?.ok_or_else(|| {
        Error::invalid(format!(
            "`{statement}` needs a table, not a subquery, a union, or raw SQL."
        ))
        .into()
    })
}

/// MariaDB runs `with` before a select and inside an insert, but not before an update or a delete.
fn check_mariadb(statement: &str, driver: Driver) -> Result<(), Error> {
    if driver == Driver::MariaDb {
        return Err(Error::unsupported(
            &format!("`{statement}` with common table expressions"),
            "PostgreSQL, MySQL and SQLite",
            driver,
        ));
    }
    Ok(())
}

/// Updates and deletes change the filtered rows of one table, as the query builder's own do.
fn check_single_table(statement: &str, driver: Driver, target: &sql::Target) -> Result<(), Error> {
    if let Some(clause) = sql::clause_a_write_refuses(driver, &target.rest)? {
        return Err(Error::invalid(format!(
            "`{statement}` can't use {clause}; filter with a subquery instead."
        )));
    }
    Ok(())
}

/// The methods that write rows with expressions before the statement.
impl WithExpressions {
    pub(crate) fn insert_statement<K, N>(
        &self,
        columns: K,
        source: Builder<N>,
    ) -> laravel::Result<Statement>
    where
        K: IntoIterator<Item: AsRef<str>>,
    {
        let query = self.query();
        let driver = crate::internals::driver(query)?;
        let target = target("insert_using", driver, query)?;
        let columns = columns
            .into_iter()
            .map(|column| column_name("insert_using", column.as_ref()))
            .collect::<Result<Vec<_>, _>>()?;
        let mut insert = format!("insert into {}", target.table);
        if !columns.is_empty() {
            insert.push_str(&format!(" ({})", sql::quote_list(driver, &columns)));
        }
        let source = source.into_expression_query().compile(query, driver)?;

        let mut statement = Statement::new(driver);
        match driver {
            // MySQL and MariaDB take `with` only in the insert's select.
            Driver::MySql | Driver::MariaDb => {
                statement.push(&insert);
                statement.push(" ");
                statement.with_clause(query, self.expressions())?;
            }
            Driver::Postgres | Driver::Sqlite => {
                statement.with_clause(query, self.expressions())?;
                statement.push(" ");
                statement.push(&insert);
            }
        }
        statement.push(" ");
        statement.piece(source)?;
        Ok(statement)
    }

    pub(crate) fn update_statement(&self, values: Values) -> laravel::Result<Statement> {
        let query = self.query();
        let driver = crate::internals::driver(query)?;
        check_mariadb("update", driver)?;
        if values.is_empty() {
            return Err(Error::invalid("`update` needs at least one column.").into());
        }
        let target = target("update", driver, query)?;
        check_single_table("update", driver, &target)?;

        let mut statement = Statement::new(driver);
        statement.with_clause(query, self.expressions())?;
        statement.push(" update ");
        statement.push(&target.table);
        if let Some(alias) = &target.alias {
            statement.push(" as ");
            statement.push(alias);
        }
        statement.push(" set ");
        for (index, (column, value)) in values.0.into_iter().enumerate() {
            if index > 0 {
                statement.push(", ");
            }
            statement.push(&sql::quote(driver, &column_name("update", &column)?));
            statement.push(" = ");
            statement.piece(statement::expression(query, driver, value)?)?;
        }
        statement.piece(statement::filter(query, driver)?)?;
        Ok(statement)
    }

    pub(crate) fn delete_statement(&self) -> laravel::Result<Statement> {
        let query = self.query();
        let driver = crate::internals::driver(query)?;
        check_mariadb("delete", driver)?;
        let target = target("delete", driver, query)?;
        check_single_table("delete", driver, &target)?;

        let mut statement = Statement::new(driver);
        statement.with_clause(query, self.expressions())?;
        match (&target.alias, driver) {
            // MySQL deletes from an aliased table only when the alias names the target.
            (Some(alias), Driver::MySql) => {
                statement.push(&format!(" delete {alias} from {} as {alias}", target.table));
            }
            (Some(alias), _) => {
                statement.push(&format!(" delete from {} as {alias}", target.table))
            }
            (None, _) => statement.push(&format!(" delete from {}", target.table)),
        }
        statement.piece(statement::filter(query, driver)?)?;
        Ok(statement)
    }

    /// Insert the rows that `query` returns into this query's table, and return how many it
    /// inserted. `query` and the expressions run on this query's connection, in one statement:
    /// `with .. insert into .. select ..`, or `insert into .. with .. select ..` on MySQL and
    /// MariaDB.
    ///
    /// `columns` names the columns to fill, in the order `query` selects them. Without columns,
    /// the selected values fill the table's columns in order. As with the query builder's own
    /// `insert_using`, only this query's table counts, not its other clauses.
    ///
    /// # Errors
    ///
    /// Fails when this query doesn't read a table, a column isn't a plain name, or the query
    /// fails.
    #[track_caller]
    pub fn insert_using<K, N>(
        &self,
        columns: K,
        query: Builder<N>,
    ) -> impl Future<Output = laravel::Result<u64>> + use<K, N>
    where
        K: IntoIterator<Item: AsRef<str>>,
    {
        let insert = self.statement(self.insert_statement(columns, query), false);
        async move { Ok(insert?.insert().await?.rows_affected()) }
    }

    /// Update the rows this query's filters match with `values`, from this crate's
    /// [`values!`](crate::values!), and return how many changed. It runs as
    /// `with .. update .. set .. where ..` on PostgreSQL, MySQL and SQLite.
    ///
    /// # Errors
    ///
    /// Fails on MariaDB, which has no `with` before an update; when the query has a join,
    /// `having`, an order, a limit or an offset, as the query builder's own update does; when a
    /// column is a JSON path; or when the query fails.
    #[track_caller]
    pub fn update(&self, values: Values) -> impl Future<Output = laravel::Result<u64>> + use<> {
        let update = self.statement(self.update_statement(values), false);
        async move { update?.update().await }
    }

    /// Delete the rows this query's filters match, and return how many it deleted. It runs as
    /// `with .. delete from .. where ..` on PostgreSQL, MySQL and SQLite.
    ///
    /// # Errors
    ///
    /// Fails on MariaDB, which has no `with` before a delete; when the query has a join,
    /// `having`, an order, a limit or an offset, as the query builder's own delete does; or when
    /// the query fails.
    #[track_caller]
    pub fn delete(&self) -> impl Future<Output = laravel::Result<u64>> + use<> {
        let delete = self.statement(self.delete_statement(), false);
        async move { delete?.delete().await }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_replace_a_column_set_twice() {
        let values = values! { views: 1, "title": "a", views: 2 };
        assert_eq!(values.0.len(), 2);
        assert_eq!(values.0[0].0, "views");
        assert!(!values.is_empty());
        assert!(Values::new().is_empty());
    }

    #[test]
    fn write_columns_are_plain_names() {
        assert_eq!(column_name("update", "posts.views").unwrap(), "views");
        assert!(column_name("update", "options->theme").is_err());
        assert!(column_name("update", " ").is_err());
    }
}
