//! The parts of Laravel Rust's query builder that it doesn't document for applications, all in
//! one place: the connection a query runs on (`Builder::on`), a query on that connection
//! (`Builder::new`), the connection's driver and a query's filters (`BuilderInternals`, which
//! the framework exports for its own crates), a raw query whose SQL this crate writes
//! (`Query::__finish_template`, which `db::query!` uses), the place an error is reported at
//! (`ErrorInternals::at`), and the texts a query waits to embed (in the `Debug` output of its
//! SQL).
//!
//! The query builder has no `with` clause, and nothing comes before its `select`. So this crate
//! has the builder write each part of a statement for the right database, puts the parts together
//! itself, and runs the statement as a raw query on the connection the builder would have used.

use laravel::db::AssertSqlSafe;
use laravel::db::{Builder, Condition, Driver, Query, Source, Sql, Value};
use laravel_database::db::BuilderInternals;

use crate::Error;

/// The table name of the queries this crate only compiles, which never run.
pub(crate) const PROBE: &str = "laravel_query_cte";

/// A query of `from` on the connection `query` runs on, without any of its clauses.
pub(crate) fn on_connection_of<M>(query: &Builder<M>, from: impl Into<Source>) -> Builder {
    Builder::new(query.on.clone(), from.into())
}

/// A query of `from`, for model `M`, on the connection `query` runs on.
pub(crate) fn model_query<M, N>(query: &Builder<N>, from: impl Into<Source>) -> Builder<M> {
    Builder::new(query.on.clone(), from.into())
}

/// `query`'s SQL and values, as the query builder writes them.
///
/// Since Laravel Rust 0.5, `similar_to`, `cosine_distance` and `db::vector` take a text in place
/// of an embedding. The query builder embeds it when it runs the query itself, and until then
/// keeps it apart from the values, where only the `Debug` output of the SQL shows it. A statement
/// of this crate is run as a raw query, which embeds nothing, so the database would compare with
/// an empty vector. Such a query is refused instead.
pub(crate) fn compile<M>(query: &Builder<M>) -> laravel::Result<Sql> {
    let compiled = query.to_sql()?;
    if format!("{compiled:?}").contains("pending_vectors: [PendingVector {") {
        return Err(Error::invalid(
            "A text that Laravel would embed, passed to `similar_to`, `cosine_distance` or `db::vector`, can't be \
             used in a statement with common table expressions. Pass its embedding instead.",
        )
        .into());
    }

    Ok(compiled)
}

/// The database of the connection that `query` would run on now.
pub(crate) fn driver<M>(query: &Builder<M>) -> laravel::Result<Driver> {
    BuilderInternals::driver(query)
}

/// The conditions of `query`'s `where` clause.
pub(crate) fn filters<M>(query: &Builder<M>) -> &[Condition] {
    BuilderInternals::filters(query)
}

/// Whether `query` was told to read from the write connection, with `use_write_connection`.
///
/// The query builder keeps this to itself, and its `Debug` output ends with it.
pub(crate) fn uses_write_connection<M>(query: &Builder<M>) -> bool {
    format!("{query:?}").ends_with("use_write_connection: true }")
}

/// A raw query of `sql` with `bindings`, on the connection that `query` runs on, reported where
/// the application called this crate.
#[track_caller]
pub(crate) fn statement<M>(
    query: &Builder<M>,
    sql: String,
    bindings: Vec<Value<'static>>,
) -> Query<'static> {
    // `into_query` resolves the connection as the query builder does: a named connection, the
    // default one, a transaction that is open, or a connection the query was started on.
    let mut statement = on_connection_of(query, PROBE).into_query();
    for value in bindings {
        statement = statement.bind(value);
    }
    statement.__finish_template(AssertSqlSafe(sql), false)
}

#[cfg(test)]
mod tests {
    use laravel::db;

    use super::*;

    #[test]
    fn use_write_connection_is_read_from_the_query() {
        assert!(uses_write_connection(
            &db::table("users").use_write_connection()
        ));
        assert!(!uses_write_connection(&db::table("users")));
        assert!(!uses_write_connection(&db::table(
            "use_write_connection: true }"
        )));
    }
}
