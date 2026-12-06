//! SQL that Laravel Rust's own compiler writes, for the places where PostgreSQL takes no
//! parameters: index predicates, trigger conditions, policies, domain checks, views and lateral
//! subqueries.
//!
//! The framework writes values as literals in DDL. So a condition is rendered as the check of a
//! constraint, and an expression or a query as the expression of a generated column, on a
//! PostgreSQL connection that never connects. The statement around it is checked and stripped.

use std::sync::OnceLock;

use laravel::config::database::{ConnectionConfig, Database};
use laravel::db::{AnyConnection, Builder, Condition, DatabaseManager, IntoExpr};

use crate::Error;
use crate::sql::quote;

const TABLE: &str = "__laravel_postgresql_enhanced";
const COLUMN: &str = "__expression";
const CHECK: &str = "__condition";

/// A PostgreSQL connection that only compiles SQL. Its pool opens lazily, so it never connects.
fn renderer() -> laravel::Result<&'static AnyConnection> {
    static RENDERER: OnceLock<Result<AnyConnection, String>> = OnceLock::new();
    RENDERER
        .get_or_init(|| {
            DatabaseManager::new(&Database::default(), std::env::temp_dir())
                .connect(ConnectionConfig::new(
                    "postgres://laravel-postgresql-enhanced@127.0.0.1/rendering-only",
                ))
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(|error| Error::Unrecognized(error.clone()).into())
}

/// An expression as SQL, with its values written as literals.
pub(crate) fn expression(expr: impl IntoExpr) -> laravel::Result<String> {
    let statements = renderer()?
        .schema()
        .alter(TABLE, |table| {
            table.text(COLUMN).stored_as(expr);
        })
        .to_sql()?;
    let prefix = format!(
        "alter table {} add column {} text generated always as (",
        quote(TABLE),
        quote(COLUMN)
    );
    strip(&statements, &prefix, ") stored")
}

/// A condition as SQL, with its values written as literals.
pub(crate) fn condition(condition: impl Into<Condition>) -> laravel::Result<String> {
    let statements = renderer()?
        .schema()
        .alter(TABLE, |table| table.check(CHECK, condition))
        .to_sql()?;
    let prefix = format!(
        "alter table {} add constraint {} check (",
        quote(TABLE),
        quote(CHECK)
    );
    strip(&statements, &prefix, ")")
}

/// A query as SQL, with its values written as literals.
pub(crate) fn query<M>(query: Builder<M>) -> laravel::Result<String> {
    // A query in an expression is a parenthesized subquery.
    let sql = expression(query)?;
    match sql.strip_prefix('(').and_then(|sql| sql.strip_suffix(')')) {
        Some(select) => Ok(select.to_owned()),
        None => Err(Error::Unrecognized(sql).into()),
    }
}

/// The SQL between `prefix` and `suffix` of the one statement the framework wrote.
fn strip(statements: &[String], prefix: &str, suffix: &str) -> laravel::Result<String> {
    if let [statement] = statements
        && let Some(inner) = statement
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(suffix))
    {
        return Ok(inner.to_owned());
    }
    Err(Error::Unrecognized(statements.join("; ")).into())
}

#[cfg(test)]
mod tests {
    use laravel::db::{self, col};

    use super::*;

    #[test]
    fn conditions_have_their_values_as_literals() {
        let sql =
            condition(col("deleted_at").is_null() & col("status").eq("it's") & col("votes").gt(-5))
                .unwrap();
        assert_eq!(
            sql,
            "\"deleted_at\" is null and \"status\" = E'it''s' and \"votes\" > (-5)"
        );
    }

    #[test]
    fn raw_conditions_keep_their_sql_and_write_their_values() {
        let role = "admin";
        let sql = condition(db::raw!("role = {role} and active")).unwrap();
        assert_eq!(sql, "role = E'admin' and active");
    }

    #[test]
    fn expressions_and_queries_render() {
        assert_eq!(expression(col("price") * 2).unwrap(), "\"price\" * 2");
        let orders = renderer()
            .unwrap()
            .table("orders")
            .select(["id"])
            .filter(col("total").gt(100))
            .limit(3);
        assert_eq!(
            query(orders).unwrap(),
            "select \"id\" from \"orders\" where \"total\" > 100 limit 3"
        );
    }
}
