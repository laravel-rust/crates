use std::any::{Any, TypeId, type_name};
use std::fmt;
use std::sync::Arc;

use laravel::db::Builder;
use laravel::model::Model;

use crate::Repository;

/// A reusable change to a repository's query, such as "only the signed-in user's posts", the
/// counterpart of the PHP package's `CriteriaInterface`.
///
/// Push criteria onto a repository with
/// [`push_criteria`](Repository::push_criteria). Every read applies them, in the order they
/// were pushed, until they are popped. A criterion gets the query and the repository, and
/// returns the changed query, or an error that the read returns, such as a validation error:
///
/// ```
/// use laravel::db::Builder;
/// use laravel::model::model;
/// use laravel_repositories::{Criterion, Repository};
///
/// #[model]
/// pub struct Post {
///     pub id: i64,
///     pub user_id: i64,
///     pub published: bool,
/// }
///
/// /// Only the posts of one user.
/// pub struct OwnedBy(pub i64);
///
/// impl Criterion<Post> for OwnedBy {
///     fn apply(&self, query: Builder<Post>, _: &Repository<Post>) -> laravel::Result<Builder<Post>> {
///         Ok(query.filter(Post::user_id.eq(self.0)))
///     }
///
///     fn cache_key(&self) -> String {
///         format!("owned-by:{}", self.0)
///     }
/// }
///
/// let posts = Repository::<Post>::new().push_criteria(OwnedBy(7));
/// assert_eq!(posts.get_criteria().len(), 1);
/// ```
///
/// A closure from a query to a query is a criterion too:
///
/// ```
/// # use laravel::db::Builder;
/// # use laravel::model::model;
/// # use laravel_repositories::Repository;
/// # #[model] pub struct Post { pub id: i64, pub published: bool }
/// let posts = Repository::<Post>::new()
///     .push_criteria(|query: Builder<Post>| query.filter(Post::published.eq(true)));
/// ```
pub trait Criterion<M: Model>: Send + Sync + 'static {
    /// Changes `query`, the query of `repository`'s next read.
    ///
    /// # Errors
    ///
    /// Returns an error that the read returns instead of running, such as a validation error.
    fn apply(&self, query: Builder<M>, repository: &Repository<M>) -> laravel::Result<Builder<M>>;

    /// What this criterion adds to the key of a cached read, beside the read's SQL.
    ///
    /// The SQL already holds every condition, ordering and limit that `apply` adds, so the
    /// default, the criterion's type name, is enough for most criteria. A criterion that loads
    /// relations (with `with` or `with_count`, which run their own queries) depending on its own
    /// values should name those values here.
    fn cache_key(&self) -> String {
        type_name::<Self>().to_owned()
    }
}

impl<M, F> Criterion<M> for F
where
    M: Model,
    F: Fn(Builder<M>) -> Builder<M> + Send + Sync + 'static,
{
    fn apply(&self, query: Builder<M>, _: &Repository<M>) -> laravel::Result<Builder<M>> {
        Ok(self(query))
    }
}

/// A criterion pushed onto a repository, with its type, which
/// [`pop_criteria`](Repository::pop_criteria) matches.
pub struct Pushed<M: Model> {
    criterion: Arc<dyn Criterion<M>>,
    any: Arc<dyn Any + Send + Sync>,
    type_id: TypeId,
    type_name: &'static str,
}

impl<M: Model> Pushed<M> {
    pub(crate) fn new<C: Criterion<M>>(criterion: C) -> Self {
        let criterion = Arc::new(criterion);
        Self {
            any: Arc::clone(&criterion) as Arc<dyn Any + Send + Sync>,
            criterion,
            type_id: TypeId::of::<C>(),
            type_name: type_name::<C>(),
        }
    }

    /// The criterion.
    #[must_use]
    pub fn criterion(&self) -> &dyn Criterion<M> {
        &*self.criterion
    }

    /// The criterion as its own type, when it is a `C`.
    #[must_use]
    pub fn downcast_ref<C: Criterion<M>>(&self) -> Option<&C> {
        self.any.downcast_ref()
    }

    /// Whether the criterion is a `C`.
    #[must_use]
    pub fn is<C: 'static>(&self) -> bool {
        self.type_id == TypeId::of::<C>()
    }

    /// The criterion's type name, such as `app::criteria::OwnedBy`.
    #[must_use]
    pub const fn type_name(&self) -> &'static str {
        self.type_name
    }
}

impl<M: Model> Clone for Pushed<M> {
    fn clone(&self) -> Self {
        Self {
            criterion: Arc::clone(&self.criterion),
            any: Arc::clone(&self.any),
            type_id: self.type_id,
            type_name: self.type_name,
        }
    }
}

impl<M: Model> fmt::Debug for Pushed<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Pushed")
            .field(&self.type_name)
            .finish()
    }
}
