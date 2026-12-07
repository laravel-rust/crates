//! The framework items this crate uses that the framework's documentation hides.
//!
//! `#[model]`, `create!` and `update!` expand to calls of these items in an application's own
//! code, which is why they're public, but they aren't part of the documented API. Writes need
//! them: a crate has no documented way to set a column that it only knows as a typed `Column`.
//! Every use is in this file, so that a framework release that changes one of them breaks only
//! this file:
//!
//! - `Column::get`, which reads a model's value for a column;
//! - `Assignments::__set`, which sets a column among a create's or an update's values, and the
//!   `Fill` trait's `__fill`, which [`Keys`](crate::Keys) implements with it;
//! - `CreateBuilder` (`new`, `fill`), which every model's create builder wraps;
//! - `UpdateBuilder` (`new`, `fill`), which every model's update builder wraps.

use laravel::db::IntoExpr;
use laravel::model::{Assignments, Column, CreateBuilder, Fill, FillValue, Model, UpdateBuilder};

/// The value of `column` in `model`.
pub(crate) fn get<M, T>(column: Column<M, T>, model: &M) -> &T {
    column.get(model)
}

/// Sets `column` to `value` among the values of a create or an update.
pub(crate) fn set<M, T, V>(values: &mut Assignments<M>, column: Column<M, T>, value: V)
where
    M: Model,
    T: IntoExpr + Clone + Send + Sync + 'static,
    V: FillValue<T>,
{
    values.__set(column, value);
}

/// A create of `M` with the values of `fill`, as `M::create().fill(fill)` starts one.
#[track_caller]
pub(crate) fn create<M: Model>(fill: impl Fill<M>) -> M::Create {
    CreateBuilder::<M>::new().fill(fill).into()
}

/// `create` with the values of `fill` added, as a factory state adds them.
pub(crate) fn fill_create<M: Model>(create: M::Create, fill: impl Fill<M>) -> M::Create {
    let builder: CreateBuilder<M> = create.into();
    builder.fill(fill).into()
}

/// The update of `model` that writes the values of `fill`, as `update!(model { ..fill })` does.
#[track_caller]
pub(crate) fn update<M: Model>(model: &mut M, fill: impl Fill<M>) -> UpdateBuilder<'_, M> {
    UpdateBuilder::new(model).fill(fill)
}
