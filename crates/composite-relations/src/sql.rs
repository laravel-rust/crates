//! The statements of composite relations: where they run, and the conditions that match a list
//! of keys.

use laravel::db::sqlx::AssertSqlSafe;
use laravel::db::{self, Builder, Condition, Driver, IntoExpr, Raw, Value, col};
use laravel::model::Model;

/// The most parent keys one statement matches. More parents run as several statements, as the
/// framework's own eager loading does.
pub(crate) const CHUNK: usize = 1000;

/// The most values one statement binds for its keys, under SQLite's limit of 32,766 parameters.
/// PostgreSQL and MySQL take 65,535.
const MAX_BOUND: usize = 30_000;

/// The alias of the table that a self-relation's subquery reads, so that it doesn't take the name
/// of the outer query's table.
pub(crate) const INNER: &str = "laravel_composite";

/// The alias of the count in a grouped count query.
pub(crate) const COUNT: &str = "laravel_count";

/// The alias of a grouped count query's `index`th key column.
pub(crate) fn key_alias(index: usize) -> String {
    format!("laravel_key_{index}")
}

/// The number of keys of `columns` columns each that one statement matches.
pub(crate) fn chunk_size(columns: usize) -> usize {
    (MAX_BOUND / columns.max(1)).clamp(1, CHUNK)
}

/// A query of `N`'s table, on `N`'s connection, that returns rows rather than models.
pub(crate) fn table<N: Model>() -> Builder {
    on_connection::<N>(db::table(N::META.table))
}

/// Runs `query` on `N`'s connection: the one `#[model(connection = "..")]` names, or the default.
pub(crate) fn on_connection<N: Model>(query: Builder) -> Builder {
    match N::META.connection {
        Some(name) => query.connection(name),
        None => query,
    }
}

/// The driver of the connection that `N`'s queries run on, which decides how a statement quotes
/// the names it writes itself.
///
/// The default connection is the one in effect here, so a [`db::using_connection`] around the
/// call counts.
///
/// # Errors
///
/// Returns an error when the connection isn't configured.
pub(crate) fn driver<N: Model>() -> laravel::Result<Driver> {
    let connection = match N::META.connection {
        Some(name) => db::connection(name)?,
        None => db::default_connection()?,
    };
    Ok(connection.driver())
}

/// Quotes `identifier`, which may be qualified, as `tasks.team_id`, for `driver`, as the
/// framework quotes the names it writes: double quotes on PostgreSQL, backticks elsewhere, with
/// a quote character inside a name doubled.
pub(crate) fn quote(driver: Driver, identifier: &str) -> String {
    let quote = match driver {
        Driver::Postgres => '"',
        Driver::MySql | Driver::MariaDb | Driver::Sqlite => '`',
    };
    let mut quoted = String::with_capacity(identifier.len() + 4);
    for (index, part) in identifier.split('.').enumerate() {
        if index > 0 {
            quoted.push('.');
        }
        quoted.push(quote);
        for character in part.chars() {
            if character == quote {
                quoted.push(quote);
            }
            quoted.push(character);
        }
        quoted.push(quote);
    }
    quoted
}

/// The values of one parent's key, with whether any of them is NULL.
#[derive(Debug)]
pub(crate) struct Tuple<'p> {
    pub(crate) values: Vec<Value<'p>>,
    pub(crate) has_null: bool,
}

/// The condition that a row of `table` has one of `tuples` in `columns`.
///
/// Keys without a NULL go into one row-value `in`, as `(t.a, t.b) in ((?, ?), (?, ?))`, which
/// every supported database reads; a single column uses a plain `in`. A key with a NULL can't go
/// into an `in`, where NULL never matches, so it becomes its own `(t.a = ? and t.b is null)`.
pub(crate) fn tuples_in(
    driver: Driver,
    table: &str,
    columns: &[&str],
    tuples: &[&Tuple<'_>],
) -> Condition {
    let (complete, partial): (Vec<&Tuple<'_>>, Vec<&Tuple<'_>>) =
        tuples.iter().partition(|tuple| !tuple.has_null);
    let mut conditions = Vec::with_capacity(partial.len() + 1);
    match (columns, complete.is_empty()) {
        (_, true) => {}
        ([column], false) => conditions.push(
            col(format!("{table}.{column}"))
                .is_in(complete.iter().map(|tuple| tuple.values[0].clone())),
        ),
        (columns, false) => {
            let names: Vec<String> = columns
                .iter()
                .map(|column| quote(driver, &format!("{table}.{column}")))
                .collect();
            let left = db::raw!(AssertSqlSafe(format!("({})", names.join(", "))));
            let rows: Vec<Raw> = complete
                .iter()
                .map(|tuple| {
                    let values = &tuple.values;
                    db::raw!("({...values})")
                })
                .collect();
            conditions.push(left.into_expr().is_in(rows));
        }
    }
    for tuple in partial {
        conditions.push(equal(table, columns, tuple));
    }
    db::any(conditions)
}

/// The condition that a row of `table` has `tuple` in `columns`, with `is null` for a NULL.
pub(crate) fn equal(table: &str, columns: &[&str], tuple: &Tuple<'_>) -> Condition {
    db::all(
        columns
            .iter()
            .zip(&tuple.values)
            .map(|(column, value)| col(format!("{table}.{column}")).eq(value.clone())),
    )
}

/// Returns `query` with each of `conditions`.
pub(crate) fn filtered(query: Builder, conditions: impl IntoIterator<Item = Condition>) -> Builder {
    conditions
        .into_iter()
        .fold(query, |query, condition| query.filter(condition))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_quoted_as_the_framework_quotes_them() {
        assert_eq!(
            quote(Driver::Postgres, "tasks.team_id"),
            r#""tasks"."team_id""#
        );
        assert_eq!(quote(Driver::MySql, "tasks.team_id"), "`tasks`.`team_id`");
        assert_eq!(quote(Driver::MariaDb, "tasks.team_id"), "`tasks`.`team_id`");
        assert_eq!(quote(Driver::Sqlite, "tasks.team_id"), "`tasks`.`team_id`");
        assert_eq!(quote(Driver::Postgres, r#"odd"name"#), r#""odd""name""#);
        assert_eq!(quote(Driver::MySql, "odd`name"), "`odd``name`");
        assert_eq!(
            quote(Driver::Postgres, "app.tasks.team_id"),
            r#""app"."tasks"."team_id""#
        );
    }

    #[test]
    fn a_statement_binds_at_most_a_thousand_keys_and_thirty_thousand_values() {
        assert_eq!(chunk_size(1), 1000);
        assert_eq!(chunk_size(2), 1000);
        assert_eq!(chunk_size(30), 1000);
        assert_eq!(chunk_size(40), 750);
        assert_eq!(chunk_size(0), 1000);
        assert_eq!(chunk_size(100_000), 1);
    }
}
