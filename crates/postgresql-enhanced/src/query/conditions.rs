//! Conditions and orders PostgreSQL has and Laravel Rust's builder doesn't write.

use laravel::db::AssertSqlSafe;
use laravel::db::{self, Condition, Direction, IntoColumn, Order, Raw, Value};

use crate::raw::RawSql;
use crate::render;
use crate::sql::fragment;

/// A column or expression as SQL, parenthesized unless it's a plain column, so that an operator
/// after it applies to all of it.
///
/// # Panics
///
/// Panics when the expression has a value that can't be written into SQL, such as text with a
/// NUL character.
#[track_caller]
pub(crate) fn column_sql(column: impl IntoColumn) -> String {
    let sql = render::expression(column.into_column()).unwrap_or_else(|error| {
        panic!("laravel-postgresql-enhanced can't write the column: {error}")
    });
    if is_column(&sql) {
        sql
    } else {
        format!("({sql})")
    }
}

/// Whether `sql` names a column, as `"email"` or `"users"."email"`.
fn is_column(sql: &str) -> bool {
    let mut rest = sql;
    loop {
        let Some(quoted) = rest.strip_prefix('"') else {
            return false;
        };
        let mut end = None;
        let bytes = quoted.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'"' {
                if bytes.get(index + 1) == Some(&b'"') {
                    index += 2;
                    continue;
                }
                end = Some(index);
                break;
            }
            index += 1;
        }
        let Some(end) = end else {
            return false;
        };
        rest = &quoted[end + 1..];
        match rest.strip_prefix('.') {
            Some(next) => rest = next,
            None => return rest.is_empty(),
        }
    }
}

/// An operator that may precede `any (..)` or `all (..)`.
#[track_caller]
fn array_operator(operator: &str) -> String {
    let words = operator
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if matches!(words.as_str(), "like" | "ilike" | "not like" | "not ilike") {
        return words;
    }
    let symbolic = !operator.is_empty()
        && operator.chars().all(|c| "+-*/<>=~!@#%^&|`?".contains(c))
        && !operator.contains("--")
        && !operator.contains("/*");
    assert!(
        symbolic,
        "`{operator}` isn't an operator laravel-postgresql-enhanced compares with `any` or `all`; use a symbol such as `=` or `@>`, or `like`, `ilike`, `not like` or `not ilike`"
    );
    operator.to_owned()
}

fn array_condition<'a>(
    keyword: &'static str,
    column: impl IntoColumn,
    operator: &str,
    values: impl IntoIterator<Item: Into<Value<'a>>>,
    empty: &'static str,
) -> Condition {
    let operator = array_operator(operator);
    let column = column_sql(column);
    let mut values = values.into_iter().peekable();
    if values.peek().is_none() {
        // An empty array has no type, so PostgreSQL can't compare with it.
        return db::raw!(empty).into();
    }
    let mut raw = RawSql::new(format!("{column} {operator} {keyword}(array["));
    let mut first = true;
    for value in values {
        if !first {
            raw = raw.sql(", ");
        }
        first = false;
        raw = raw.value(value);
    }
    raw.sql("])").finish().into()
}

/// A condition that holds when `column operator value` holds for at least one of the values, as
/// PostgreSQL's `any`. With no values, it never holds.
///
/// ```
/// use laravel::db;
/// use laravel_postgresql_enhanced::any_value;
///
/// // invoice like 'RV-%' or invoice like 'RZ-%'
/// let query = db::table("invoices").filter(any_value("invoice", "like", ["RV-%", "RZ-%"]));
/// ```
///
/// # Panics
///
/// Panics when `operator` isn't a symbol such as `=` or `@>`, or `like`, `ilike`, `not like` or
/// `not ilike`.
#[track_caller]
pub fn any_value<'a>(
    column: impl IntoColumn,
    operator: &str,
    values: impl IntoIterator<Item: Into<Value<'a>>>,
) -> Condition {
    array_condition("any", column, operator, values, "false")
}

/// A condition that holds when `column operator value` holds for every one of the values, as
/// PostgreSQL's `all`. With no values, it always holds.
///
/// ```
/// use laravel::db;
/// use laravel_postgresql_enhanced::all_values;
///
/// // The JSON document has both keys.
/// let query = db::table("events").filter(all_values("payload", "?", ["user", "action"]));
/// ```
///
/// # Panics
///
/// Panics as [`any_value`] does.
#[track_caller]
pub fn all_values<'a>(
    column: impl IntoColumn,
    operator: &str,
    values: impl IntoIterator<Item: Into<Value<'a>>>,
) -> Condition {
    array_condition("all", column, operator, values, "true")
}

/// A condition that holds when the column is between the two values, in either order, as
/// PostgreSQL's `between symmetric`.
///
/// ```
/// use laravel::db;
/// use laravel_postgresql_enhanced::between_symmetric;
///
/// // The bounds a visitor entered, whichever way round.
/// let query = db::table("products").filter(between_symmetric("price", 80, 4));
/// ```
#[track_caller]
pub fn between_symmetric<'a>(
    column: impl IntoColumn,
    low: impl Into<Value<'a>>,
    high: impl Into<Value<'a>>,
) -> Condition {
    let column = column_sql(column);
    RawSql::new(format!("{column} between symmetric "))
        .value(low)
        .sql(" and ")
        .value(high)
        .finish()
        .into()
}

/// A condition that holds when an `integer[]` column matches a query of the `intarray`
/// extension, such as `1&(2|3)&!4`: it holds 1, either 2 or 3, and not 4.
///
/// ```
/// use laravel::db;
/// use laravel_postgresql_enhanced::integer_array_matches;
///
/// let query = db::table("products").filter(integer_array_matches("tags", "3&4&(5|6)&!7"));
/// ```
#[track_caller]
pub fn integer_array_matches(column: impl IntoColumn, query: impl Into<String>) -> Condition {
    let column = column_sql(column);
    RawSql::new(format!("{column} @@ "))
        .value(query.into())
        .sql("::query_int")
        .finish()
        .into()
}

fn nulls(column: impl IntoColumn, direction: Direction, place: &str) -> Order {
    let column = column_sql(column);
    let direction = match direction {
        Direction::Asc => "asc",
        Direction::Desc => "desc",
    };
    // The builder writes a direction after an order's SQL, so the column follows again. Ordering
    // by it a second time changes nothing, and PostgreSQL leaves it out of the plan, so an index
    // on `(column desc nulls last)` still serves the query.
    Order::from(db::raw!(AssertSqlSafe(format!(
        "{column} {direction} nulls {place}, {column}"
    ))))
}

/// Order by the column with NULL first, whichever the direction.
///
/// ```
/// use laravel::db::{self, Direction};
/// use laravel_postgresql_enhanced::nulls_first;
///
/// let query = db::table("users").order_by(nulls_first("last_seen_at", Direction::Asc));
/// ```
#[track_caller]
pub fn nulls_first(column: impl IntoColumn, direction: Direction) -> Order {
    nulls(column, direction, "first")
}

/// Order by the column with NULL last, whichever the direction. PostgreSQL puts NULL first in
/// descending order unless told otherwise.
///
/// ```
/// use laravel::db::{self, Direction};
/// use laravel_postgresql_enhanced::nulls_last;
///
/// let query = db::table("users").order_by(nulls_last("age", Direction::Desc));
/// ```
#[track_caller]
pub fn nulls_last(column: impl IntoColumn, direction: Direction) -> Order {
    nulls(column, direction, "last")
}

/// A value cast to a PostgreSQL type, such as `inet` or `int4range`: `($1)::inet`.
///
/// Laravel Rust leaves the type of a string to PostgreSQL, which reads it as the type of the
/// column it is written to or compared with, so `values! { ip: "10.0.0.1" }` writes an `inet`
/// column as it is. A cast is for where PostgreSQL has no column to take the type from, such as
/// a value in a select list, and does no harm elsewhere.
///
/// ```
/// use laravel::db::{self, col, values};
/// use laravel_postgresql_enhanced::cast;
///
/// let query = db::table("logins").select(("id", cast("10.0.0.0/8", "cidr").alias("network")));
/// let insert = values! { ip: cast("10.0.0.1", "inet"), during: cast("[2026-01-01,2026-02-01)", "daterange") };
/// let query = db::table("logins").filter(col("ip").eq(cast("10.0.0.1", "inet")));
/// ```
///
/// # Panics
///
/// Panics when `sql_type` isn't one piece of a statement, such as a type name with `;` in it.
#[track_caller]
pub fn cast<'a>(value: impl Into<Value<'a>>, sql_type: &'static str) -> Raw {
    if let Err(error) = fragment("type", sql_type) {
        panic!("{error}");
    }
    RawSql::new("(")
        .value(value)
        .sql(")::")
        .sql(sql_type)
        .finish()
}

/// A UUID version 7 that the database generates: 48 bits of the current time in milliseconds,
/// then random bits, so new keys sort by when they were made. For a column's default, such as
/// `table.uuid("id").default(uuid7())`, on PostgreSQL 13 and later.
///
/// ```
/// use laravel_postgresql_enhanced::uuid7;
///
/// let default = uuid7();
/// ```
#[must_use]
pub fn uuid7() -> Raw {
    // A random version 4 UUID with its first six bytes replaced by the time, and its version bits
    // set from 0100 to 0111.
    db::raw!(
        "encode(set_bit(set_bit(overlay(uuid_send(gen_random_uuid()) placing substring(int8send(floor(extract(epoch from clock_timestamp()) * 1000)::bigint) from 3) from 1 for 6), 52, 1), 53, 1), 'hex')::uuid"
    )
}

/// PostgreSQL 18's own `uuidv7()`, which also keeps the keys a session makes in order within a
/// millisecond.
#[must_use]
pub fn uuid7_native() -> Raw {
    db::raw!("uuidv7()")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_columns_stay_unparenthesized() {
        assert!(is_column("\"email\""));
        assert!(is_column("\"users\".\"email\""));
        assert!(is_column("\"we\"\"ird\""));
        assert!(!is_column("\"price\" * 2"));
        assert!(!is_column("\"options\"->>'theme'"));
        assert!(!is_column("lower(\"email\")"));
        assert_eq!(column_sql("users.email"), "\"users\".\"email\"");
        assert_eq!(column_sql(db::col("price") * 2), "(\"price\" * 2)");
    }

    #[test]
    #[should_panic(expected = "isn't an operator")]
    fn operators_are_checked() {
        let _ = any_value("invoice", "= 1 or true or invoice =", ["RV-%"]);
    }

    #[test]
    fn operators_may_be_words() {
        assert_eq!(array_operator("NOT  ILIKE"), "not ilike");
        assert_eq!(array_operator("@>"), "@>");
    }

    #[test]
    #[should_panic(expected = "contains `;`")]
    fn cast_types_are_checked() {
        let _ = cast("x", "inet; drop table users");
    }
}
