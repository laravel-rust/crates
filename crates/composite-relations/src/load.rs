//! Loading a composite relation for one parent or a list of them.

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use laravel::db::Builder;
use laravel::model::{IntoEager, Model, ModelList};

use crate::kind::{Kind, Many};
use crate::relation::CompositeRelation;
use crate::sql::{self, Tuple};

/// Clauses that a caller adds to the query of the related rows.
type Clauses = Box<dyn FnOnce(Builder) -> Builder + Send>;

/// A load of relations of the related model into the models a composite relation found.
type NestedLoad<N> = Box<
    dyn for<'a> FnOnce(
            &'a mut [N],
        ) -> Pin<Box<dyn Future<Output = laravel::Result<()>> + Send + 'a>>
        + Send,
>;

/// A composite relation about to load, with the clauses and nested relations of the load.
///
/// [`CompositeRelation::query`], [`with`](CompositeRelation::with) and
/// [`limit_per_parent`](CompositeRelation::limit_per_parent) start one, and
/// [`load`](Self::load) or [`get`](Self::get) runs it:
///
/// ```no_run
/// # use laravel::model::{BelongsTo, model};
/// # #[model] pub struct Project { pub id: i64, pub name: String }
/// # #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
/// # #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub project_id: i64, pub done: bool, #[belongs_to] pub project: BelongsTo<Project> }
/// # use laravel_composite_relations::CompositeHasMany;
/// # impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
/// #     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
/// # } }
/// # async fn example(users: Vec<User>) -> laravel::Result<()> {
/// let tasks = User::tasks()
///     .query(|query| query.filter(Task::done.eq(false)).order_by(Task::id.desc()))
///     .with(Task::project)
///     .limit_per_parent(5)
///     .load(&users)
///     .await?;
///
/// for task in tasks.get(&users[0]) {
///     println!("{} is in {}", task.id, task.project.name);
/// }
/// # Ok(()) }
/// ```
#[must_use = "a load does nothing until `load` or `get` runs it"]
pub struct CompositeLoad<P: Model, N: Model, K: Kind> {
    relation: CompositeRelation<P, N, K>,
    clauses: Vec<Clauses>,
    nested: Vec<NestedLoad<N>>,
    limit: Option<usize>,
}

impl<P: Model, N: Model, K: Kind> fmt::Debug for CompositeLoad<P, N, K> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CompositeLoad")
            .field("relation", &self.relation)
            .field("clauses", &self.clauses.len())
            .field("nested", &self.nested.len())
            .field("limit_per_parent", &self.limit)
            .finish()
    }
}

impl<P: Model, N: Model> CompositeLoad<P, N, Many> {
    /// Keeps at most `limit` related models for each parent, the first ones in the query's
    /// order.
    ///
    /// A load for a list of parents reads every related row and keeps the first ones of each
    /// key; a load for one parent limits its query.
    pub const fn limit_per_parent(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }
}

impl<P: Model, N: Model, K: Kind> CompositeLoad<P, N, K> {
    pub(crate) fn new(relation: CompositeRelation<P, N, K>) -> Self {
        Self {
            relation,
            clauses: Vec::new(),
            nested: Vec::new(),
            limit: None,
        }
    }

    /// Adds clauses to the query of the related rows, as [`CompositeRelation::query`]
    /// describes.
    pub fn query(mut self, clauses: impl FnOnce(Builder) -> Builder + Send + 'static) -> Self {
        self.clauses.push(Box::new(clauses));
        self
    }

    /// Loads `relations` into every related model, as [`CompositeRelation::with`] describes.
    pub fn with(mut self, relations: impl IntoEager<N> + Send + 'static) -> Self {
        let load: NestedLoad<N> = Box::new(move |models: &mut [N]| models.load(relations));
        self.nested.push(load);
        self
    }

    /// Loads the relation for every parent in `parents`, as [`CompositeRelation::load`]
    /// describes.
    ///
    /// # Errors
    ///
    /// Returns an error when a query fails or a row can't be read.
    pub async fn load(self, parents: &[P]) -> laravel::Result<K::Loaded<P, N>> {
        let Self {
            relation,
            clauses,
            nested,
            limit,
        } = self;
        let keys = relation.parent_keys();
        let tuples = keys.distinct(parents);
        if tuples.is_empty() {
            return Ok(K::collect(relation.name(), Vec::new(), limit, keys));
        }

        let driver = sql::driver::<N>()?;
        let query = models_of::<N>(&relation, clauses);
        let table = N::META.table;
        let columns = relation.related_columns();
        let tuples: Vec<&Tuple<'_>> = tuples.iter().collect();
        let mut models = Vec::new();
        for chunk in tuples.chunks(sql::chunk_size(columns.len())) {
            let rows = query
                .clone()
                .filter(sql::tuples_in(driver, table, &columns, chunk))
                .into_query()
                .select()
                .await?;
            for row in &rows {
                models.push(N::from_row(row)?);
            }
        }
        for load in nested {
            load(&mut models).await?;
        }

        let rows = models
            .into_iter()
            .map(|model| (relation.related_key(&model), model))
            .collect();
        Ok(K::collect(relation.name(), rows, limit, keys))
    }

    /// Loads the relation for `parent`, as [`CompositeRelation::get`] describes.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a row can't be read.
    pub async fn get(self, parent: &P) -> laravel::Result<K::Single<N>> {
        let Self {
            relation,
            clauses,
            nested,
            limit,
        } = self;
        let Some((tuple, _)) = relation.parent_keys().tuple(parent) else {
            return Ok(K::single(Vec::new()));
        };

        let condition = sql::equal(N::META.table, &relation.related_columns(), &tuple);
        let mut query = models_of::<N>(&relation, clauses).filter(condition);
        let limit = if K::ONE { Some(1) } else { limit };
        if let Some(limit) = limit {
            query = query.limit(u64::try_from(limit).unwrap_or(u64::MAX));
        }
        let rows = query.into_query().select().await?;
        let mut models = rows
            .iter()
            .map(N::from_row)
            .collect::<laravel::Result<Vec<_>>>()?;
        for load in nested {
            load(&mut models).await?;
        }

        Ok(K::single(models))
    }
}

/// The query of the related models: the relation's conditions and ordering, then `clauses`,
/// selecting every column of the related table.
fn models_of<N: Model>(
    relation: &CompositeRelation<impl Model, N, impl Kind>,
    clauses: Vec<Clauses>,
) -> Builder {
    clauses
        .into_iter()
        .fold(relation.ordered(relation.rows()), |query, clauses| {
            clauses(query)
        })
        .select([format!("{}.*", N::META.table)])
}
