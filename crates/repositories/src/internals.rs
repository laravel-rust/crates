//! The framework items this package uses that the framework's documentation hides.
//!
//! A model's own `Post::query()`, `Post::create()`, `post.update()` and `post.delete()` are
//! functions that `#[model]` generates for each model, so code that is generic over the model
//! can't name them. They call the public but doc-hidden items below, which this module keeps in
//! one place. `laravel-composite-relations` does the same.

use laravel::db::{Builder, IntoCondition};
use laravel::model::{Fill, FoundOrCreated, IntoCreate, Model};

/// A new query of `M`, what `M::query()` returns.
pub(crate) fn query<M: Model>() -> Builder<M> {
    laravel::model::__query::<M>()
}

/// Creates a row of `M` from `input`, as `M::create().fill(input)` does, with the model's
/// `creating` hook and `Created` event.
#[track_caller]
pub(crate) fn create<M: Model>(
    input: impl Fill<M>,
) -> impl Future<Output = laravel::Result<M>> + Send {
    let create = laravel::model::CreateBuilder::<M>::new().fill(input);
    async move { create.await }
}

/// The create of a row of `M` from `input`, which hasn't run, as `M::create().fill(input)`.
#[track_caller]
pub(crate) fn create_builder<M: Model>(input: impl Fill<M>) -> M::Create {
    laravel::model::CreateBuilder::<M>::new().fill(input).into()
}

/// Updates `model` from `input`, as `model.update().fill(input)` does, with the model's
/// `updating` hook and `Updated` event.
pub(crate) async fn update<M: Model>(model: &mut M, input: impl Fill<M>) -> laravel::Result<()> {
    laravel::model::UpdateBuilder::new(model).fill(input).await
}

/// Deletes `model`, as `model.delete()` does, with the model's `deleting` hook and `Deleted`
/// event.
#[track_caller]
pub(crate) fn delete<M: Model>(model: M) -> impl Future<Output = laravel::Result<()>> + Send {
    laravel::model::__delete(model)
}

/// `M::first_or_create(condition, values)`.
pub(crate) async fn first_or_create<M: Model>(
    condition: impl IntoCondition,
    values: impl IntoCreate<M>,
) -> laravel::Result<FoundOrCreated<M>> {
    laravel::model::__first_or_create(condition, values)
        .found_or_created()
        .await
}

/// `M::update_or_create(condition, values)`.
pub(crate) async fn update_or_create<M: Model>(
    condition: impl IntoCondition,
    values: impl IntoCreate<M>,
) -> laravel::Result<FoundOrCreated<M>> {
    laravel::model::__update_or_create(condition, values)
        .found_or_created()
        .await
}
