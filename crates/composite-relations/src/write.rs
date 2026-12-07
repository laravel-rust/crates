//! Writes through a composite relation: the key columns a create or an update sets.

use std::fmt;
use std::future::{Future, ready};

use laravel::model::{Assignments, Fill, FillValue, Model};

use crate::error::Error;
use crate::pair::Setter;

/// The key columns of a related row, with the values a parent gives them, as a fill for a
/// create or an update of the model `C` that holds the key.
///
/// The `keys` method of a [`CompositeHasMany`](crate::CompositeHasMany) or a
/// [`CompositeHasOne`](crate::CompositeHasOne) returns the related model's key columns for a
/// parent, and that of a [`CompositeBelongsTo`](crate::CompositeBelongsTo) the child's for an
/// owner. Like any [fill struct](https://laravel.com/rust/docs/models), a `Keys`
/// goes into `create!` and `update!` with `..`, and into a create's or an update's `fill`:
///
/// ```no_run
/// # use laravel::model::{create, model};
/// # use laravel_composite_relations::CompositeHasMany;
/// # #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
/// # #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub title: String }
/// # impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
/// #     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
/// # } }
/// # async fn example(user: User) -> laravel::Result<()> {
/// let task = create!(Task { title: "Write the report", ..User::tasks().keys(&user) }).await?;
///
/// assert_eq!((task.team_id, task.category_id), (user.team_id, user.category_id));
/// # Ok(()) }
/// ```
///
/// The fill sets each key column before the fields that follow it, so a field for one of the key
/// columns replaces the relation's value. A value that is NULL can't go into a column whose type
/// isn't an `Option`: the write then fails with [`Error::NullKey`] and writes nothing.
#[must_use = "a fill does nothing until a create or an update takes it"]
pub struct Keys<C: Model> {
    relation: &'static str,
    setters: Vec<Setter<C>>,
}

impl<C: Model> Keys<C> {
    pub(crate) fn new(relation: &'static str, setters: Vec<Setter<C>>) -> Self {
        Self { relation, setters }
    }
}

impl<C: Model> Clone for Keys<C> {
    fn clone(&self) -> Self {
        Self {
            relation: self.relation,
            setters: self.setters.clone(),
        }
    }
}

impl<C: Model> fmt::Debug for Keys<C> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Keys")
            .field("model", &C::META.name)
            .field("relation", &self.relation)
            .field("columns", &self.setters.len())
            .finish()
    }
}

/// Sets each key column. The framework calls this when a create or an update takes the fill.
impl<C: Model> Fill<C> for Keys<C> {
    fn __fill(self, values: &mut Assignments<C>) {
        for setter in &self.setters {
            setter(values);
        }
    }
}

/// A key column's value, or the error that it's NULL where the column can't hold NULL, which the
/// write returns when it resolves its values.
pub(crate) struct KeyValue<T> {
    value: Option<T>,
    relation: &'static str,
    column: &'static str,
}

impl<T> KeyValue<T> {
    pub(crate) const fn new(
        value: Option<T>,
        relation: &'static str,
        column: &'static str,
    ) -> Self {
        Self {
            value,
            relation,
            column,
        }
    }
}

impl<T: Send + 'static> FillValue<T> for KeyValue<T> {
    fn fill(self) -> impl Future<Output = laravel::Result<T>> + Send + 'static {
        let Self {
            value,
            relation,
            column,
        } = self;
        ready(value.ok_or_else(|| Error::NullKey { relation, column }.into()))
    }
}
