#![doc = include_str!("../README.md")]

mod error;
mod expression;
mod internals;
mod model;
mod query;
mod sql;
mod statement;
mod write;

pub use error::Error;
pub use expression::{ExpressionQuery, IntoExpressionQuery};
pub use model::{FromExpression, ReturnsModels};
pub use query::{QueriesExpressions, Sql, WithExpressions};
pub use write::Values;

/// The traits that add common table expressions to queries and models.
///
/// ```
/// use laravel_query_cte::prelude::*;
/// ```
pub mod prelude {
    pub use crate::{FromExpression as _, QueriesExpressions as _, ReturnsModels as _};
}

#[cfg(test)]
mod tests;
