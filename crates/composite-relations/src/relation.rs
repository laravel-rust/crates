//! Composite relations: their pairs of columns, the queries they build, and the writes through
//! them.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;

use laravel::db::{self, Builder, Condition, Decode, Expr, IntoCondition, Order, Selection, col};
use laravel::model::{Column, Faker, IntoEager, Many as Factory, Model};
use serde::de::DeserializeOwned;

use crate::error::Error;
use crate::internals;
use crate::key::{CompositeKey, Joinable, KeyColumn};
use crate::kind::{Has, Kind, Many, One, Owner, describe};
use crate::load::CompositeLoad;
use crate::loaded::Counts;
use crate::pair::{Pair, ParentKeys, Write};
use crate::sql::{self, Tuple};
use crate::write::Keys;

/// A relation from the model `P` to the model `N` on a key of one or more pairs of columns, of
/// the kind `K`.
///
/// Use it under one of its three names:
///
/// - [`CompositeHasMany<P, N>`](CompositeHasMany): every row of `N` whose columns hold the
///   parent's values, such as a user's tasks by `(team_id, category_id)`.
/// - [`CompositeHasOne<P, N>`](CompositeHasOne): the first such row in the relation's order.
/// - [`CompositeBelongsTo<P, N>`](CompositeBelongsTo): the row of `N` whose columns hold the
///   values of the parent's foreign key columns, such as a task's user.
///
/// Start with [`new`](Self::new) and add one pair of columns with each `on`. Each pair takes the
/// typed columns that `#[model]` generates, so the compiler checks the models and the column
/// types:
///
/// ```no_run
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
/// # #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64 }
/// use laravel_composite_relations::{CompositeBelongsTo, CompositeHasMany};
///
/// impl User {
///     pub fn tasks() -> CompositeHasMany<User, Task> {
///         CompositeHasMany::new("tasks")
///             .on(Task::team_id, User::team_id)
///             .on(Task::category_id, User::category_id)
///     }
/// }
///
/// impl Task {
///     pub fn user() -> CompositeBelongsTo<Task, User> {
///         CompositeBelongsTo::new("user")
///             .on(Task::team_id, User::team_id)
///             .on(Task::category_id, User::category_id)
///     }
/// }
/// ```
///
/// A has-many pair names the related model's column first, and a belongs-to pair the parent's,
/// so each pair reads as the ORM's `foreign_key` and `local_key` or `owner_key`. A column of the
/// wrong model doesn't compile:
///
/// ```compile_fail,E0308
/// # use laravel::model::model;
/// # use laravel_composite_relations::CompositeHasMany;
/// # #[model] pub struct User { pub id: i64, pub team_id: i64 }
/// # #[model] pub struct Task { pub id: i64, pub team_id: i64 }
/// fn tasks() -> CompositeHasMany<User, Task> {
///     CompositeHasMany::new("tasks").on(User::team_id, Task::team_id)
/// }
/// ```
#[must_use]
pub struct CompositeRelation<P: Model, N: Model, K: Kind> {
    name: &'static str,
    pairs: Vec<Pair<P, N>>,
    filters: Vec<Condition>,
    orders: Vec<Order>,
    nulls_match: bool,
    marker: Types<P, N, K>,
}

/// The models a composite relation goes between, and its kind, of which it holds no values.
type Types<P, N, K> = PhantomData<fn() -> (P, N, K)>;

/// Every row of `N` whose key columns hold the values of the parent's, such as a user's tasks by
/// `(team_id, category_id)`.
///
/// [`CompositeRelation`] has its methods.
pub type CompositeHasMany<P, N> = CompositeRelation<P, N, Many>;

/// The first row of `N`, in the relation's order, whose key columns hold the values of the
/// parent's, such as a user's latest task.
///
/// [`CompositeRelation`] has its methods.
pub type CompositeHasOne<P, N> = CompositeRelation<P, N, One>;

/// The row of `N` whose key columns hold the values of the parent's foreign key columns, such as
/// a task's user by `(team_id, category_id)`.
///
/// [`CompositeRelation`] has its methods.
pub type CompositeBelongsTo<P, N> = CompositeRelation<P, N, Owner>;

/// What a factory's `after_creating` runs: a creation of related rows for a new parent.
type Creating = Pin<Box<dyn Future<Output = laravel::Result<()>> + Send>>;

impl<P: Model, N: Model, K: Kind> Clone for CompositeRelation<P, N, K> {
    fn clone(&self) -> Self {
        Self {
            name: self.name,
            pairs: self.pairs.clone(),
            filters: self.filters.clone(),
            orders: self.orders.clone(),
            nulls_match: self.nulls_match,
            marker: PhantomData,
        }
    }
}

impl<P: Model, N: Model, K: Kind> fmt::Debug for CompositeRelation<P, N, K> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        describe::<K, P>(formatter, self.name)?;
        formatter
            .debug_list()
            .entries(self.pairs.iter().map(|pair| {
                format!(
                    "{}.{} = {}.{}",
                    N::META.table,
                    pair.related,
                    P::META.table,
                    pair.parent
                )
            }))
            .finish()
    }
}

/// The definition of every composite relation, and its queries.
impl<P: Model, N: Model, K: Kind> CompositeRelation<P, N, K> {
    /// Starts a relation of `P` named `name`, with no columns yet.
    ///
    /// The name is what [`Loaded::nest`](crate::Loaded::nest) puts the related models under, and
    /// what `Debug` and errors show. Name it as you name the function that returns it.
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            pairs: Vec::new(),
            filters: Vec::new(),
            orders: Vec::new(),
            nulls_match: true,
            marker: PhantomData,
        }
    }

    /// Keeps only the related rows that meet `condition`, such as `Task::done.eq(false)`, in
    /// every query of the relation.
    ///
    /// Each call adds a condition; all of them apply. A `None` adds none.
    pub fn filter(mut self, condition: impl IntoCondition) -> Self {
        if let Some(condition) = condition.into_condition() {
            self.filters.push(condition);
        }
        self
    }

    /// Orders the related rows, as a [`CompositeHasOne`] needs to pick its first row, such as
    /// `Task::id.desc()` for the latest task.
    ///
    /// Each call adds an ordering after the earlier ones. Counts and existence checks ignore it.
    pub fn order_by(mut self, order: impl Into<Order>) -> Self {
        self.orders.push(order.into());
        self
    }

    /// Makes NULL match nothing, as in SQL.
    ///
    /// By default the relation follows the PHP package: in a pair of columns that both hold
    /// NULL, NULL matches NULL, so a parent whose `vehicle_id` is NULL has the related rows
    /// whose `vehicle_id` is NULL too, and only a key that is NULL in every column matches
    /// nothing. With this, a key that is NULL in any column matches nothing, and the relation
    /// runs no query for it.
    pub const fn nulls_never_match(mut self) -> Self {
        self.nulls_match = false;
        self
    }

    /// The relation's name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The pairs of columns, each as the parent's column and the related model's, in the order
    /// the relation names them.
    #[must_use]
    pub fn columns(&self) -> Vec<(&'static str, &'static str)> {
        self.pairs
            .iter()
            .map(|pair| (pair.parent, pair.related))
            .collect()
    }

    /// The key of `parent` that the relation matches related rows by, or `None` when the key
    /// matches nothing, as a key that is NULL in every column.
    #[must_use]
    pub fn key(&self, parent: &P) -> Option<CompositeKey> {
        self.parent_keys().key(parent)
    }

    /// Returns a scope that narrows a query of the related model to the related rows of
    /// `parent`, for [`Builder::scope`]:
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
    /// # #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub done: bool }
    /// # use laravel_composite_relations::CompositeHasMany;
    /// # impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
    /// #     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
    /// # } }
    /// # async fn example(user: User) -> laravel::Result<()> {
    /// let open = Task::query()
    ///     .scope(User::tasks().of(&user))
    ///     .filter(Task::done.eq(false))
    ///     .paginate(15)
    ///     .await?;
    /// # Ok(()) }
    /// ```
    ///
    /// It's a model query, so everything a query of the related model does works, such as
    /// `with`, `count`, `exists`, `update`, `delete` and the paginators. A parent whose key
    /// matches nothing gets a query that finds nothing.
    pub fn of(&self, parent: &P) -> impl FnOnce(Builder<N>) -> Builder<N> + Send + 'static {
        let condition = match self.parent_keys().tuple(parent) {
            Some((tuple, _)) => sql::equal(N::META.table, &self.related_columns(), &tuple),
            None => db::any(Vec::<Condition>::new()),
        };
        let filters = self.filters.clone();
        let orders = self.orders.clone();
        move |query| {
            let query = filters
                .into_iter()
                .fold(query.filter(condition), |query, filter| {
                    query.filter(filter)
                });
            orders
                .into_iter()
                .fold(query, |query, order| query.order_by(order))
        }
    }

    /// Returns the condition that a parent has at least one related row, for a query of the
    /// parent model, as the PHP package's `has` filters:
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
    /// # #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64 }
    /// # use laravel_composite_relations::CompositeHasMany;
    /// # impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
    /// #     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
    /// # } }
    /// # async fn example() -> laravel::Result<()> {
    /// let busy = User::query().filter(User::tasks().exists()).get().await?;
    /// let idle = User::query().filter(!User::tasks().exists()).get().await?;
    /// # Ok(()) }
    /// ```
    ///
    /// The condition is a correlated `exists` subquery, so it combines with `&`, `|` and `!`, and
    /// nests in the ORM's own `has_where`.
    #[must_use]
    pub fn exists(&self) -> Condition {
        self.exists_where(None::<Condition>)
    }

    /// Returns the condition that a parent has at least one related row that meets `condition`,
    /// as the PHP package's `whereHas` filters.
    #[must_use]
    pub fn exists_where(&self, condition: impl IntoCondition) -> Condition {
        db::exists(self.correlated(condition.into_condition()))
    }

    /// Returns the number of a parent's related rows, as a subquery for a query of the parent
    /// model. Compare it, as in `User::tasks().count().ge(3)`, or order by it.
    #[must_use]
    pub fn count(&self) -> Expr {
        self.count_where(None::<Condition>)
    }

    /// Returns the number of a parent's related rows that meet `condition`, like
    /// [`count`](Self::count).
    #[must_use]
    pub fn count_where(&self, condition: impl IntoCondition) -> Expr {
        db::expr(
            self.correlated(condition.into_condition())
                .select([col("*").count()]),
        )
    }

    /// Counts the related rows of every parent in `parents`, with one grouped query for each
    /// thousand distinct keys.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a row can't be read.
    pub async fn count_for(&self, parents: &[P]) -> laravel::Result<Counts<P>> {
        let keys = self.parent_keys();
        let tuples = keys.distinct(parents);
        let mut counts = HashMap::new();
        if tuples.is_empty() {
            return Ok(Counts::new(counts, keys));
        }

        let driver = sql::driver::<N>()?;
        let table = N::META.table;
        let pairs = self.pairs();
        let columns: Vec<Expr> = pairs
            .iter()
            .map(|pair| col(format!("{table}.{}", pair.related)))
            .collect();
        let mut selections: Vec<Selection> = columns
            .iter()
            .enumerate()
            .map(|(index, column)| column.clone().alias(sql::key_alias(index)))
            .collect();
        selections.push(col("*").count().alias(sql::COUNT));
        let grouped = self.rows().select(selections).group_by(columns);
        let related = self.related_columns();
        let tuples: Vec<&Tuple<'_>> = tuples.iter().collect();
        for chunk in tuples.chunks(sql::chunk_size(pairs.len())) {
            let rows = grouped
                .clone()
                .filter(sql::tuples_in(driver, table, &related, chunk))
                .into_query()
                .select()
                .await?;
            for row in &rows {
                let parts = pairs
                    .iter()
                    .enumerate()
                    .map(|(index, pair)| (pair.read_related)(row, &sql::key_alias(index)))
                    .collect::<laravel::Result<Vec<_>>>()?;
                counts.insert(CompositeKey(parts), row.try_get::<u64>(sql::COUNT)?);
            }
        }

        Ok(Counts::new(counts, keys))
    }

    /// Starts loading the relation with clauses on its query, which reads the related table, so
    /// `clauses` may filter and order its rows.
    ///
    /// The query is a plain `db::Builder`: typed conditions and orderings work in it. A `limit`
    /// or an `offset` there would count the rows of every parent together, so use
    /// [`CompositeLoad::limit_per_parent`] instead.
    pub fn query(
        &self,
        clauses: impl FnOnce(Builder) -> Builder + Send + 'static,
    ) -> CompositeLoad<P, N, K> {
        CompositeLoad::new(self.clone()).query(clauses)
    }

    /// Starts loading the relation, and loads `relations`, relations of the related model such as
    /// `Task::project`, into every related model, with one query for each.
    pub fn with(&self, relations: impl IntoEager<N> + Send + 'static) -> CompositeLoad<P, N, K> {
        CompositeLoad::new(self.clone()).with(relations)
    }

    /// Loads the relation for every parent in `parents`, with one query for each thousand
    /// distinct keys. Parents whose keys match nothing need no query.
    ///
    /// A [`CompositeHasMany`] returns a [`Loaded`](crate::Loaded), the others a
    /// [`LoadedOne`](crate::LoadedOne).
    ///
    /// # Errors
    ///
    /// Returns an error when a query fails or a row can't be read.
    pub async fn load(&self, parents: &[P]) -> laravel::Result<K::Loaded<P, N>> {
        CompositeLoad::new(self.clone()).load(parents).await
    }

    /// Loads the relation for `parent` with one query: a `Vec` of the related models for a
    /// [`CompositeHasMany`], an `Option` for the others.
    ///
    /// A parent whose key matches nothing gets none, without a query.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a row can't be read.
    pub async fn get(&self, parent: &P) -> laravel::Result<K::Single<N>> {
        CompositeLoad::new(self.clone()).get(parent).await
    }

    /// The pairs of columns.
    ///
    /// # Panics
    ///
    /// Panics when the relation has none.
    pub(crate) fn pairs(&self) -> &[Pair<P, N>] {
        assert!(
            !self.pairs.is_empty(),
            "the composite relation `{}::{}` needs a pair of columns, which `on` adds",
            P::META.name,
            self.name
        );
        &self.pairs
    }

    /// How the relation reads its parents' keys.
    pub(crate) fn parent_keys(&self) -> ParentKeys<P> {
        ParentKeys::new(self.pairs(), self.nulls_match)
    }

    /// The key of a related model, read from its columns of the pairs.
    pub(crate) fn related_key(&self, model: &N) -> CompositeKey {
        CompositeKey(
            self.pairs
                .iter()
                .map(|pair| crate::key::Part::of(&(pair.related_value)(model)))
                .collect(),
        )
    }

    /// The related model's columns of the pairs.
    pub(crate) fn related_columns(&self) -> Vec<&'static str> {
        self.pairs().iter().map(|pair| pair.related).collect()
    }

    /// A query of the related table with the relation's conditions.
    pub(crate) fn rows(&self) -> Builder {
        sql::filtered(sql::table::<N>(), self.filters.iter().cloned())
    }

    /// Returns `query` ordered as the relation orders its rows.
    pub(crate) fn ordered(&self, query: Builder) -> Builder {
        self.orders
            .iter()
            .cloned()
            .fold(query, |query, order| query.order_by(order))
    }

    /// The related rows of the outer query's parent row, with `condition`, as a correlated
    /// subquery.
    ///
    /// In a pair of columns that both hold NULL, NULL matches NULL, unless the relation turned
    /// that off; a parent whose key columns are all NULL matches nothing. A self-relation reads
    /// its rows from a derived table named `laravel_composite`, so that the conditions on the
    /// table, which name it by its own name, apply to the subquery's rows and the correlation
    /// still names the outer row.
    fn correlated(&self, condition: Option<Condition>) -> Builder {
        let rows = sql::filtered(self.rows(), condition);
        let (query, related) = if P::META.table == N::META.table {
            let derived = sql::on_connection::<N>(db::table(db::sub(rows, sql::INNER)));
            (derived, sql::INNER)
        } else {
            (rows, N::META.table)
        };
        let parent = P::META.table;
        let pairs = self.pairs();
        let mut query = query;
        for pair in pairs {
            let theirs = col(format!("{related}.{}", pair.related));
            let ours = col(format!("{parent}.{}", pair.parent));
            query = query.filter(if pair.nullable && self.nulls_match {
                theirs.clone().eq(ours.clone()) | (theirs.is_null() & ours.is_null())
            } else {
                theirs.eq(ours)
            });
        }
        if self.nulls_match && pairs.iter().all(|pair| pair.nullable) {
            query = query.filter(!db::all(
                pairs
                    .iter()
                    .map(|pair| col(format!("{parent}.{}", pair.parent)).is_null()),
            ));
        }
        query
    }
}

/// The step a [`CompositeHasMany`] takes after loading starts.
impl<P: Model, N: Model> CompositeRelation<P, N, Many> {
    /// Starts loading the relation with at most `limit` related models for each parent, the
    /// first ones in the relation's order.
    pub fn limit_per_parent(&self, limit: usize) -> CompositeLoad<P, N, Many> {
        CompositeLoad::new(self.clone()).limit_per_parent(limit)
    }
}

/// The columns of a [`CompositeHasMany`] and a [`CompositeHasOne`], and the writes through them.
impl<P: Model, N: Model, K: Has> CompositeRelation<P, N, K> {
    /// Adds a pair of columns: `foreign`, a column of the related model, holds `local`, a column
    /// of the parent.
    ///
    /// `.on(Task::team_id, User::team_id)` matches the tasks whose `team_id` is the user's. The
    /// two columns have one type, or that type and an `Option` of it.
    pub fn on<F, L>(mut self, foreign: Column<N, F>, local: Column<P, L>) -> Self
    where
        F: Joinable<L> + KeyColumn,
        L: Decode + Send + Sync + 'static,
    {
        self.pairs
            .push(Pair::<P, N>::has::<F, L>(self.name, foreign, local));
        self
    }

    /// The related model's key columns, with the values of `parent`'s, as a fill for
    /// `create!`, `update!`, or a create's or an update's `fill`.
    pub fn keys(&self, parent: &P) -> Keys<N> {
        let setters = self
            .pairs()
            .iter()
            .map(|pair| match &pair.write {
                Write::Related(copy) => copy(parent),
                Write::Parent { .. } => {
                    unreachable!("a has relation's pairs set the related model")
                }
            })
            .collect();
        Keys::new(self.name, setters)
    }

    /// Starts creating a related row of `parent`, with every key column set to the parent's
    /// value, as the PHP package's `create` does.
    ///
    /// Set the other columns on the builder, then await it:
    /// `User::tasks().create(&user).title("Plan").await?`. A setter for a key column replaces
    /// the parent's value.
    #[track_caller]
    pub fn create(&self, parent: &P) -> N::Create {
        internals::create(self.keys(parent))
    }

    /// Moves `child`, an existing row, to `parent`: sets its key columns to the parent's values
    /// and writes them, as the PHP package's `save` does.
    ///
    /// Like an update, the write sets `updated_at`, runs the model's `updating` hook and
    /// dispatches `Updated`, and the model holds the new values afterwards.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NullKey`] when a value of the parent's key is NULL and the child's
    /// column can't hold NULL, or the update's error.
    pub async fn save(&self, parent: &P, child: &mut N) -> laravel::Result<()> {
        let keys = self.keys(parent);
        internals::update(child, keys).await
    }

    /// A factory state that sets every key column to `parent`'s value, for the related model's
    /// factory: `Task::factory().count(3).state(User::tasks().state_for(&user))`.
    pub fn state_for(
        &self,
        parent: &P,
    ) -> impl Fn(N::Create, &mut Faker) -> N::Create + Send + Sync + 'static {
        let keys = self.keys(parent);
        move |create, _| internals::fill_create(create, keys.clone())
    }

    /// A callback for the parent's factory that creates `children` through the relation for
    /// each parent it creates, inside the same transaction, as the PHP package's factory `has`
    /// does:
    ///
    /// ```no_run
    /// # use laravel::model::{Faker, IntoCreate, create, factory, model};
    /// # use laravel_composite_relations::CompositeHasMany;
    /// # #[model] pub struct User { pub id: i64, pub team_id: i64, pub category_id: i64 }
    /// # #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category_id: i64, pub title: String }
    /// # #[factory(User)] pub struct UserFactory;
    /// # impl UserFactory { fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
    /// #     create!(User { team_id: 1, category_id: fake.number(1..10_i64) })
    /// # } }
    /// # #[factory(Task)] pub struct TaskFactory;
    /// # impl TaskFactory { fn definition(fake: &mut Faker) -> impl IntoCreate<Task> {
    /// #     create!(Task { team_id: 1, category_id: 1, title: fake.sentence() })
    /// # } }
    /// # impl User { pub fn tasks() -> CompositeHasMany<User, Task> {
    /// #     CompositeHasMany::new("tasks").on(Task::team_id, User::team_id).on(Task::category_id, User::category_id)
    /// # } }
    /// # async fn example() -> laravel::Result<()> {
    /// let user = User::factory()
    ///     .after_creating(User::tasks().creating(Task::factory().count(2)))
    ///     .create()
    ///     .await?;
    /// # Ok(()) }
    /// ```
    pub fn creating(&self, children: Factory<N>) -> impl Fn(P) -> Creating + Send + Sync + 'static {
        let relation = self.clone();
        move |parent: P| {
            let children = children.clone().state(relation.state_for(&parent));
            Box::pin(async move { children.create().await.map(drop) })
        }
    }
}

/// The columns of a [`CompositeBelongsTo`], and the writes through it.
impl<P: Model, N: Model> CompositeRelation<P, N, Owner> {
    /// Adds a pair of columns: `foreign`, a column of the parent, holds `owner`, a column of the
    /// related model.
    ///
    /// `.on(Task::team_id, User::team_id)` matches the user whose `team_id` is the task's. The
    /// two columns have one type, or that type and an `Option` of it.
    pub fn on<F, O>(mut self, foreign: Column<P, F>, owner: Column<N, O>) -> Self
    where
        F: Joinable<O> + KeyColumn + DeserializeOwned,
        O: KeyColumn,
    {
        self.pairs
            .push(Pair::<P, N>::belongs_to::<F, O>(self.name, foreign, owner));
        self
    }

    /// The parent's foreign key columns, with the values of `owner`'s, as a fill for `create!`,
    /// `update!`, or a create's or an update's `fill`.
    pub fn keys(&self, owner: &N) -> Keys<P> {
        let setters = self
            .pairs()
            .iter()
            .map(|pair| match &pair.write {
                Write::Parent { copy, .. } => copy(owner),
                Write::Related(_) => unreachable!("a belongs-to relation's pairs set the parent"),
            })
            .collect();
        Keys::new(self.name, setters)
    }

    /// Makes `child` belong to `owner`: sets every foreign key column to the owner's value and
    /// writes them, as the PHP package's `associate` followed by `save` does.
    ///
    /// Like an update, the write sets `updated_at`, runs the model's `updating` hook and
    /// dispatches `Updated`, and the model holds the new values afterwards.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NullKey`] when a value of the owner's key is NULL and the child's
    /// column can't hold NULL, or the update's error.
    pub async fn associate(&self, child: &mut P, owner: &N) -> laravel::Result<()> {
        let keys = self.keys(owner);
        internals::update(child, keys).await
    }

    /// Makes `child` belong to nothing: sets every foreign key column to NULL and writes them,
    /// as the PHP package's `dissociate` followed by `save` does.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotNullable`] without writing when a foreign key column's type isn't an
    /// `Option`, or the update's error.
    pub async fn dissociate(&self, child: &mut P) -> laravel::Result<()> {
        let mut setters = Vec::new();
        for pair in self.pairs() {
            match &pair.write {
                Write::Parent {
                    clear: Some(clear), ..
                } => setters.push(Arc::clone(clear)),
                Write::Parent { clear: None, .. } => {
                    return Err(Error::NotNullable {
                        relation: self.name,
                        column: pair.parent,
                    }
                    .into());
                }
                Write::Related(_) => unreachable!("a belongs-to relation's pairs set the parent"),
            }
        }
        internals::update(child, Keys::new(self.name, setters)).await
    }

    /// A factory state that sets every foreign key column to `owner`'s value, for the parent
    /// model's factory: `Task::factory().count(3).state(Task::user().state_for(&user))`.
    pub fn state_for(
        &self,
        owner: &N,
    ) -> impl Fn(P::Create, &mut Faker) -> P::Create + Send + Sync + 'static {
        let keys = self.keys(owner);
        move |create, _| internals::fill_create(create, keys.clone())
    }
}
