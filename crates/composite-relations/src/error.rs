//! The errors of composite relations.

/// An error that a write through a composite relation returns, beside the database's own errors.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The write would copy a NULL key value into a column whose type isn't an `Option`, as when
    /// a parent whose `team_id` is `None` creates a related row whose `team_id` is an `i64`.
    #[error(
        "`{relation}` can't set `{column}`: the key value it copies is NULL, and the column's type isn't an `Option`"
    )]
    NullKey {
        /// The relation's name.
        relation: &'static str,
        /// The column the write would set.
        column: &'static str,
    },
    /// `dissociate` would set a foreign key column to NULL, but the column's type isn't an
    /// `Option`. Nothing was written.
    #[error(
        "`{relation}` can't dissociate: `{column}` can't hold NULL, because its type isn't an `Option`"
    )]
    NotNullable {
        /// The relation's name.
        relation: &'static str,
        /// The column that can't hold NULL.
        column: &'static str,
    },
}
