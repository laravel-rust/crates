//! The errors of deep relations.

/// An error that loading a deep relation returns, beside the database's own errors.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A row of a load with [`with_columns`](crate::DeepLoad::with_columns) has two columns of
    /// this name, because a selected column's alias is the name of one of the related table's
    /// columns. Give the selected column another alias.
    #[error(
        "the column `{0}` is in the row twice: give the column that `with_columns` selects an alias that the related table doesn't have"
    )]
    RepeatedColumn(String),
}
