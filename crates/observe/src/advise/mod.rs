//! Reading a recorded statement and saying which index would serve it.
//!
//! Nothing here touches a database. [`sql::shape`] reads a statement as Laravel records it,
//! with every value already replaced by `?`, and works out which columns it filters, joins,
//! sorts and groups by. [`index::advise`] takes that shape together with what is known
//! about each table, and answers per table: an index that exists already serves the
//! statement, this index would, or there is nothing to suggest and why.
//!
//! The reader is no SQL parser. It understands the statements Laravel's query builder
//! writes and the common shapes of hand-written SQL. Where a statement goes beyond that (an
//! OR, a subquery, a window function), it keeps what is safe to keep and marks the shape as
//! [`partial`](sql::Shape::partial), so that the advice built on it says it is less certain.
//! It never guesses, and it never fails: text it cannot read at all gives `None`.

mod clause;
mod condition;
mod expr;
mod from;
pub(crate) mod index;
mod reading;
mod render;
pub(crate) mod sql;
mod token;

#[cfg(test)]
mod tests;
