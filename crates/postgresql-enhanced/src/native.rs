//! Columns of PostgreSQL's own types, read with SQLx's PostgreSQL types.

use laravel::db::sqlx::{self, Postgres};
use laravel::db::{AnyRow, Decode};

use crate::Error;

/// A column read with SQLx's own PostgreSQL decoding, for the types Laravel Rust's rows don't
/// read: arrays such as `Vec<i32>`, ranges such as `PgRange<i64>`, `PgHstore`, `PgLTree` and
/// the other types in [`sqlx::postgres::types`].
///
/// Use it as a field of a `FromRow` struct, or with `row.try_get`. `Option<Native<T>>` reads
/// NULL as `None`.
///
/// ```no_run
/// # async fn example() -> laravel::Result<()> {
/// use laravel::db::sqlx::postgres::types::PgRange;
/// use laravel::db::{self, FromRow};
/// use laravel_postgresql_enhanced::Native;
///
/// #[derive(FromRow)]
/// struct Booking {
///     id: i64,
///     seats: Native<PgRange<i32>>,
///     tags: Native<Vec<i32>>,
/// }
///
/// let bookings: Vec<Booking> = db::table("bookings").get().await?;
/// # Ok(()) }
/// ```
///
/// Laravel Rust binds text as `text`, so writing these columns needs a [`cast`](crate::cast), and
/// a few types can only be read as text: SQLx can't read multiranges, and the `isn` types have
/// no binary form. Select those with `::text`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Native<T>(pub T);

impl<T> Native<T> {
    /// The value.
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> std::ops::Deref for Native<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> std::ops::DerefMut for Native<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<T> Decode for Native<T>
where
    T: for<'r> sqlx::Decode<'r, Postgres> + sqlx::Type<Postgres>,
{
    fn decode(row: &AnyRow, index: usize) -> laravel::Result<Self> {
        match row {
            AnyRow::Postgres(row) => Ok(Self(sqlx::Row::try_get::<T, _>(row, index)?)),
            _ => Err(Error::NotPostgres {
                what: "`Native`".to_owned(),
                driver: "another database".to_owned(),
            }
            .into()),
        }
    }
}
