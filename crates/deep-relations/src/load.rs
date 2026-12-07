//! Loading a deep relation for a list of parents.

use std::collections::HashSet;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;

use laravel::db::{AnyRow, Builder, FromRow, IntoSelections};
use laravel::model::{IntoEager, Joined, Model, ModelList};

use crate::error::Error;
use crate::kind::{Kind, Many};
use crate::path::THROUGH;
use crate::relation::{CHUNK, DeepRelation, distinct_keys, untyped};

/// Clauses that a caller adds to the query of the related rows.
type Clauses = Box<dyn FnOnce(Builder) -> Builder + Send>;

/// A load of relations of the related model into the models a deep relation found.
type NestedLoad<N> = Box<
    dyn for<'a> FnOnce(
            &'a mut [N],
        ) -> Pin<Box<dyn Future<Output = laravel::Result<()>> + Send + 'a>>
        + Send,
>;

/// What a deep relation's rows hold beside the related model: [`NoColumns`], or the columns
/// that [`with_columns`](DeepLoad::with_columns) adds, [`WithColumns`].
///
/// This crate implements the trait for those two types only.
pub trait Extra<N>: Send + 'static {
    /// What a row holds beside the related model.
    #[doc(hidden)]
    type Value: Send;

    /// What the relation gives for each row: the model, or a [`Joined`] of the model and the
    /// columns.
    type Item: Send;

    /// Whether the query selects more columns, which mustn't repeat a column's name.
    #[doc(hidden)]
    const SELECTS: bool;

    #[doc(hidden)]
    fn read(row: &AnyRow) -> laravel::Result<Self::Value>;

    #[doc(hidden)]
    fn item(model: N, value: Self::Value) -> Self::Item;
}

/// Rows that hold only the related model.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoColumns;

impl<N: Model> Extra<N> for NoColumns {
    type Value = ();
    type Item = N;

    const SELECTS: bool = false;

    fn read(_: &AnyRow) -> laravel::Result<()> {
        Ok(())
    }

    fn item(model: N, (): ()) -> N {
        model
    }
}

/// Rows that hold the related model and more columns, which `X` reads.
pub struct WithColumns<X>(PhantomData<fn() -> X>);

impl<X> fmt::Debug for WithColumns<X> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("WithColumns")
    }
}

impl<N: Model, X: FromRow + Send + 'static> Extra<N> for WithColumns<X> {
    type Value = X;
    type Item = Joined<N, X>;

    const SELECTS: bool = true;

    fn read(row: &AnyRow) -> laravel::Result<X> {
        X::from_row(row)
    }

    fn item(model: N, value: X) -> Joined<N, X> {
        Joined { model, join: value }
    }
}

/// A deep relation about to load, with the clauses, nested relations and columns of the load.
///
/// [`DeepRelation::query`], [`with`](DeepRelation::with),
/// [`with_columns`](DeepRelation::with_columns) and
/// [`limit_per_parent`](DeepRelation::limit_per_parent) start one, and [`load`](Self::load) or
/// [`get`](Self::get) runs it:
///
/// ```no_run
/// # use laravel::model::{BelongsTo, model};
/// # #[model] pub struct Country { pub id: i64 }
/// # #[model] pub struct User { pub id: i64, pub country_id: i64 }
/// # #[model] pub struct Post { pub id: i64, pub user_id: i64 }
/// # #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub user_id: i64, pub approved: bool, #[belongs_to] pub user: BelongsTo<User> }
/// # use laravel_deep_relations::HasManyDeep;
/// # impl Country { pub fn comments() -> HasManyDeep<Country, Comment> {
/// #     HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)
/// # } }
/// # async fn example(countries: Vec<Country>) -> laravel::Result<()> {
/// let comments = Country::comments()
///     .query(|query| query.filter(Comment::approved.eq(true)).order_by(Comment::id.desc()))
///     .with(Comment::user)
///     .load(&countries)
///     .await?;
///
/// for comment in comments.get(&countries[0]) {
///     println!("{} wrote comment {}", comment.user.id, comment.id);
/// }
/// # Ok(()) }
/// ```
#[must_use = "a load does nothing until `load` or `get` runs it"]
pub struct DeepLoad<P: Model, N: Model, H: Kind, E: Extra<N> = NoColumns> {
    relation: DeepRelation<P, N, H>,
    clauses: Vec<Clauses>,
    nested: Vec<NestedLoad<N>>,
    selections: Vec<Clauses>,
    limit: Option<usize>,
    extra: PhantomData<fn() -> E>,
}

impl<P: Model, N: Model, H: Kind, E: Extra<N>> fmt::Debug for DeepLoad<P, N, H, E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DeepLoad")
            .field("relation", &self.relation)
            .field("clauses", &self.clauses.len())
            .field("nested", &self.nested.len())
            .field("columns", &self.selections.len())
            .field("limit_per_parent", &self.limit)
            .finish()
    }
}

impl<P: Model, N: Model, H: Kind> DeepLoad<P, N, H> {
    pub(crate) fn new(relation: DeepRelation<P, N, H>) -> Self {
        Self {
            relation,
            clauses: Vec::new(),
            nested: Vec::new(),
            selections: Vec::new(),
            limit: None,
            extra: PhantomData,
        }
    }

    /// Selects more columns, which `X` reads from each row, as
    /// [`DeepRelation::with_columns`] describes.
    pub fn with_columns<X>(
        self,
        selections: impl IntoSelections + Send + 'static,
    ) -> DeepLoad<P, N, H, WithColumns<X>>
    where
        X: FromRow + Send + 'static,
    {
        let mut load = DeepLoad {
            relation: self.relation,
            clauses: self.clauses,
            nested: self.nested,
            selections: self.selections,
            limit: self.limit,
            extra: PhantomData,
        };
        load.selections
            .push(Box::new(move |query: Builder| query.add_select(selections)));
        load
    }
}

impl<P: Model, N: Model, E: Extra<N>> DeepLoad<P, N, Many, E> {
    /// Keeps at most `limit` related models for each parent, the first ones in the query's
    /// order.
    ///
    /// The query reads every related row, and the load keeps the first ones of each parent.
    pub const fn limit_per_parent(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }
}

impl<P: Model, N: Model, H: Kind, E: Extra<N>> DeepLoad<P, N, H, E> {
    /// Adds clauses to the query of the related rows, as [`DeepRelation::query`] describes.
    pub fn query(mut self, clauses: impl FnOnce(Builder) -> Builder + Send + 'static) -> Self {
        self.clauses.push(Box::new(clauses));
        self
    }

    /// Loads `relations` into every related model, as [`DeepRelation::with`] describes.
    pub fn with(mut self, relations: impl IntoEager<N> + Send + 'static) -> Self {
        let load: NestedLoad<N> = Box::new(move |models: &mut [N]| models.load(relations));
        self.nested.push(load);
        self
    }

    /// Loads the relation for every parent in `parents`, as [`DeepRelation::load`] describes.
    ///
    /// # Errors
    ///
    /// Returns an error when a query fails or a row can't be read.
    pub async fn load(self, parents: &[P]) -> laravel::Result<H::Loaded<P, E::Item>> {
        let name = self.relation.name();
        let limit = self.limit;
        let rows = self.rows(parents).await?;
        Ok(H::collect(name, rows, limit))
    }

    /// Loads the relation for `parent`, as [`DeepRelation::get`] describes.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a row can't be read.
    pub async fn get(self, parent: &P) -> laravel::Result<H::Single<E::Item>> {
        let loaded = self.load(std::slice::from_ref(parent)).await?;
        Ok(H::single(loaded, parent))
    }

    /// Runs the query for `parents`, and returns each related row with its parent's key, with
    /// the nested relations loaded.
    async fn rows(self, parents: &[P]) -> laravel::Result<Vec<(P::Key, E::Item)>> {
        let keys = distinct_keys(parents);
        if keys.is_empty() {
            return Ok(Vec::new());
        }

        let path = self.relation.path();
        let (query, through) = path.rows(untyped::<N>());
        let query = self
            .clauses
            .into_iter()
            .fold(path.ordered(query), |query, clauses| clauses(query));
        let query = query
            .select([format!("{}.*", N::META.table)])
            .add_select([through.clone().alias(THROUGH)]);
        let query = self
            .selections
            .into_iter()
            .fold(query, |query, selections| selections(query));

        let mut found = Vec::new();
        let mut models = Vec::new();
        for chunk in keys.chunks(CHUNK) {
            let rows = query
                .clone()
                .filter(through.clone().is_in(chunk.iter().cloned()))
                .into_query()
                .select()
                .await?;
            if E::SELECTS
                && let Some(row) = rows.first()
            {
                no_repeated_column(row)?;
            }
            for row in &rows {
                found.push((row.try_get::<P::Key>(THROUGH)?, E::read(row)?));
                models.push(N::from_row(row)?);
            }
        }

        for load in self.nested {
            load(&mut models).await?;
        }

        Ok(found
            .into_iter()
            .zip(models)
            .map(|((key, value), model)| (key, E::item(model, value)))
            .collect())
    }
}

/// Fails when `row` has two columns of one name, which happens when a selected column's alias
/// is the name of a related table's column, so the two would be read as one.
fn no_repeated_column(row: &AnyRow) -> Result<(), Error> {
    let mut seen = HashSet::new();
    match row
        .column_names()
        .into_iter()
        .find(|name| !seen.insert(*name))
    {
        Some(name) => Err(Error::RepeatedColumn(name.to_owned())),
        None => Ok(()),
    }
}
