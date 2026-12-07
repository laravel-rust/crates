//! The events a repository dispatches around its writes, the counterpart of the PHP package's
//! `RepositoryEntity*` events.
//!
//! Each event is generic over the model, so a listener names the model it wants:
//!
//! ```
//! use laravel::event::Event;
//! use laravel::model::model;
//! use laravel_repositories::events::RepositoryEntityCreated;
//!
//! #[model]
//! pub struct Post {
//!     pub id: i64,
//!     pub title: String,
//! }
//!
//! pub async fn announce_new_post(event: Event<RepositoryEntityCreated<Post>>) -> laravel::Result<()> {
//!     println!("{} created post {}", event.repository, event.model.id);
//!
//!     Ok(())
//! }
//! # let _ = announce_new_post;
//! ```
//!
//! The model's own events (`laravel::model::Created` and the others) and hooks run as well,
//! because the repository writes through the model.

use std::fmt;
use std::marker::PhantomData;

/// Dispatched before `create` inserts a row, and before `update_or_create` looks for one. It
/// carries the input as JSON, as the PHP event carries the attributes array.
#[derive(laravel::event::Event)]
pub struct RepositoryEntityCreating<M> {
    /// The repository's name, the model's name unless [`named`](crate::Repository::named) set
    /// another.
    pub repository: String,
    /// The input, as JSON.
    pub attributes: serde_json::Map<String, serde_json::Value>,
    model: PhantomData<fn() -> M>,
}

impl<M> RepositoryEntityCreating<M> {
    pub(crate) fn new(
        repository: String,
        attributes: serde_json::Map<String, serde_json::Value>,
    ) -> Self {
        Self {
            repository,
            attributes,
            model: PhantomData,
        }
    }

    /// `creating`, as the PHP event's `getAction` returns.
    #[must_use]
    pub const fn action(&self) -> &'static str {
        "creating"
    }
}

/// Dispatched after `create` inserted a row.
#[derive(Debug, Clone, laravel::event::Event)]
pub struct RepositoryEntityCreated<M> {
    /// The repository's name.
    pub repository: String,
    /// The created model.
    pub model: M,
}

/// Dispatched before `update` writes, with the model as it was.
#[derive(Debug, Clone, laravel::event::Event)]
pub struct RepositoryEntityUpdating<M> {
    /// The repository's name.
    pub repository: String,
    /// The model before the update.
    pub model: M,
}

/// Dispatched after `update`, `update_or_create` and `sync` wrote.
#[derive(Debug, Clone, laravel::event::Event)]
pub struct RepositoryEntityUpdated<M> {
    /// The repository's name.
    pub repository: String,
    /// The model after the write.
    pub model: M,
}

/// Dispatched before `delete` and `delete_where` delete.
///
/// `model` is `None` for `delete_where`, which deletes rows without loading them, as the PHP
/// event carries an empty model then.
#[derive(Debug, Clone, laravel::event::Event)]
pub struct RepositoryEntityDeleting<M> {
    /// The repository's name.
    pub repository: String,
    /// The model to delete, or `None` for `delete_where`.
    pub model: Option<M>,
}

/// Dispatched after `delete` and `delete_where` deleted.
#[derive(Debug, Clone, laravel::event::Event)]
pub struct RepositoryEntityDeleted<M> {
    /// The repository's name.
    pub repository: String,
    /// The deleted model, or `None` for `delete_where`.
    pub model: Option<M>,
    /// How many rows were deleted.
    pub deleted: u64,
}

macro_rules! actions {
    ($($event:ident => $action:literal),* $(,)?) => { $(
        impl<M> $event<M> {
            #[doc = concat!("`", $action, "`, as the PHP event's `getAction` returns.")]
            #[must_use]
            pub const fn action(&self) -> &'static str {
                $action
            }
        }
    )* };
}

actions!(
    RepositoryEntityCreated => "created",
    RepositoryEntityUpdating => "updating",
    RepositoryEntityUpdated => "updated",
    RepositoryEntityDeleting => "deleting",
    RepositoryEntityDeleted => "deleted",
);

impl<M> fmt::Debug for RepositoryEntityCreating<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RepositoryEntityCreating")
            .field("repository", &self.repository)
            .field("attributes", &self.attributes)
            .finish()
    }
}

impl<M> Clone for RepositoryEntityCreating<M> {
    fn clone(&self) -> Self {
        Self::new(self.repository.clone(), self.attributes.clone())
    }
}
