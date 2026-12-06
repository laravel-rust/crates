//! Queries with PostgreSQL's own features.

mod conditions;
mod cte;
mod explain;
mod search;

use laravel::db::sqlx::AssertSqlSafe;
use laravel::db::{self, Builder, Condition, Source};

pub use self::conditions::{
    all_values, any_value, between_symmetric, cast, integer_array_matches, nulls_first, nulls_last,
    uuid7, uuid7_native,
};
pub use self::cte::{IntoCteQuery, With, WithQuery, with_query};
pub use self::explain::Explain;
pub use self::search::{FullTextSearch, full_text_search};
use crate::render;
use crate::sql::quote;

/// A subquery that may read the columns of the tables before it in the `from` clause, as
/// PostgreSQL's `lateral`, for `join`, `left_join` and `cross_join`.
///
/// PostgreSQL runs the subquery once for each row it's joined to, like a loop. The subquery's
/// values are written into the SQL as literals.
///
/// ```
/// use laravel::db::{self, col};
/// use laravel_postgresql_enhanced::lateral;
///
/// // Each user with their three most expensive orders.
/// let orders = db::table("orders")
///     .filter(col("orders.user_id").eq(col("users.id")))
///     .order_by(col("price").desc())
///     .limit(3);
/// let query = db::table("users")
///     .select(["users.email", "orders.*"])
///     .left_join(lateral(orders, "orders"), db::raw!("true"));
/// ```
///
/// # Panics
///
/// Panics when the subquery has a value that can't be written into SQL, such as text with a NUL
/// character.
#[track_caller]
pub fn lateral<M>(query: Builder<M>, alias: impl AsRef<str>) -> Source {
    let sql = render::query(query).unwrap_or_else(|error| {
        panic!("laravel-postgresql-enhanced can't write the lateral subquery: {error}")
    });
    Source::from(db::raw!(AssertSqlSafe(format!(
        "lateral ({sql}) as {}",
        quote(alias.as_ref())
    ))))
}

/// Adds PostgreSQL's lateral joins and query plans to Laravel Rust's query builder.
pub trait QueryExt<M>: Sized {
    /// The query's plan, from PostgreSQL's `explain`. Await it for the plan as text.
    ///
    /// ```no_run
    /// # async fn example() -> laravel::Result<()> {
    /// use laravel::db::{self, col};
    /// use laravel_postgresql_enhanced::QueryExt as _;
    ///
    /// let plan = db::table("migrations").filter(col("batch").eq(1)).explain().analyze().await?;
    /// println!("{plan}");
    /// # Ok(()) }
    /// ```
    fn explain(&self) -> Explain<M>;

    /// Join a [`lateral`] subquery on a condition.
    fn join_lateral<N>(self, query: Builder<N>, alias: &str, on: impl Into<Condition>) -> Self;

    /// Join a [`lateral`] subquery, keeping the rows it finds nothing for, with NULL in its
    /// columns.
    fn left_join_lateral<N>(self, query: Builder<N>, alias: &str) -> Self;

    /// Join every row of a [`lateral`] subquery, leaving out the rows it finds nothing for.
    fn cross_join_lateral<N>(self, query: Builder<N>, alias: &str) -> Self;
}

impl<M> QueryExt<M> for Builder<M> {
    fn explain(&self) -> Explain<M> {
        Explain::new(self.clone())
    }

    #[track_caller]
    fn join_lateral<N>(self, query: Builder<N>, alias: &str, on: impl Into<Condition>) -> Self {
        self.join(lateral(query, alias), on)
    }

    #[track_caller]
    fn left_join_lateral<N>(self, query: Builder<N>, alias: &str) -> Self {
        self.left_join(lateral(query, alias), db::raw!("true"))
    }

    #[track_caller]
    fn cross_join_lateral<N>(self, query: Builder<N>, alias: &str) -> Self {
        self.cross_join(lateral(query, alias))
    }
}
