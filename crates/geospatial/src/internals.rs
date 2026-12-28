//! The parts of Laravel Rust that it doesn't document for applications, all in one place:
//!
//! - the driver of the connection a query runs on (`BuilderInternals`, which the framework
//!   exports from its database crate for its own crates);
//! - raw SQL followed by a bound value (`Raw::__value`, what `db::raw!` expands to);
//! - whether a table query selects columns yet, which only its `Debug` output tells;
//! - the database a row came from, which only its `Debug` output tells;
//! - the trait that a field of a validated request struct implements (`Project`, which
//!   `#[derive(Validate)]` and `#[laravel::input]` use), so a geometry can be one.

use laravel::db::{AssertSqlSafe, Builder, Driver, Raw, Row, Value};
use laravel_database::db::BuilderInternals;

/// Whether `row` came from MySQL or MariaDB.
///
/// A row keeps its database to itself, and PostGIS and MySQL both call a column's type
/// `geometry` while they send different bytes for it. The row's `Debug` output starts with the
/// database: `Row(MySql(`.
pub(crate) fn is_mysql(row: &Row) -> bool {
    use std::fmt::Write as _;

    const START: &[u8] = b"Row(MySql(";

    /// Compares what is written to it with `START`, and stops the writer at the first byte
    /// that differs or after the last one, so that the rest of the row is never formatted.
    struct Start {
        seen: usize,
    }

    impl std::fmt::Write for Start {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            for byte in text.bytes() {
                if START.get(self.seen) != Some(&byte) {
                    return Err(std::fmt::Error);
                }
                self.seen += 1;
            }
            Ok(())
        }
    }

    let mut start = Start { seen: 0 };
    // An error is how the writer stops: at the end of `START`, or where the output differs.
    let _ = write!(start, "{row:?}");
    start.seen == START.len()
}

/// The database of the connection that `query` would run on now.
pub(crate) fn driver<M>(query: &Builder<M>) -> laravel::Result<Driver> {
    BuilderInternals::driver(query)
}

/// SQL that this crate wrote, verbatim.
pub(crate) fn sql(sql: String) -> Raw {
    laravel::db::raw!(AssertSqlSafe(sql))
}

/// SQL that this crate wrote, then a bound value.
pub(crate) fn sql_then_value(sql: String, value: Value<'static>) -> Raw {
    let mut raw = self::sql(sql);
    raw.__value(value);
    raw
}

/// A bound value on its own, such as one that fails the query.
pub(crate) fn value(value: Value<'static>) -> Raw {
    let mut raw = Raw::__template();
    raw.__value(value);
    raw
}

/// Whether a table query selects no columns yet, so that it reads `*`.
///
/// The query's `Debug` output shows its `select` clause, whose first fields are `distinct` and
/// `columns`.
pub(crate) fn selects_nothing(query: &Builder) -> bool {
    let shown = format!("{query:?}");
    let Some(start) = shown.find("select: Select {") else {
        return false;
    };
    let rest = &shown[start..];
    rest.find("columns: ")
        .is_some_and(|at| rest[at + "columns: ".len()..].starts_with("[]"))
}

/// A geometry in a validated request struct is its GeoJSON to the validation rules, as a
/// `serde_json::Value` field is.
macro_rules! validated_field {
    ($($type:ty),+) => { $(
        impl laravel::validation::__private::Project for $type {
            fn project<'a>(
                &'a self,
                _raw: Option<&'a laravel::validation::InputValue>,
                _context: &laravel::validation::__private::ProjectContext,
            ) -> laravel::validation::__private::Decoded<'a> {
                laravel::validation::__private::project_json(self)
            }
        }
    )+ };
}

validated_field!(
    crate::Point,
    crate::LineString,
    crate::Polygon,
    crate::MultiPoint,
    crate::MultiLineString,
    crate::MultiPolygon,
    crate::GeometryCollection,
    crate::Geometry
);

#[cfg(test)]
mod tests {
    use laravel::db::{self, col};

    use super::*;

    #[test]
    fn a_query_without_columns_selects_nothing() {
        assert!(selects_nothing(&db::table("places")));
        assert!(!selects_nothing(&db::table("places").select(["id"])));
        assert!(!selects_nothing(
            &db::table("places").add_select([col("id").count().alias("count")])
        ));
    }
}
