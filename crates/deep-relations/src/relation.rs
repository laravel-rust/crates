//! Deep relations: their steps, and the queries they build.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::marker::PhantomData;

use laravel::db::{
    self, Builder, Condition, Expr, FromRow, IntoCondition, IntoSelections, Order, col,
};
use laravel::model::{Column, IntoEager, Model, ModelList};

use crate::keys::Joinable;
use crate::kind::{Ancestor, AnyStep, Kind, Many, One, describe};
use crate::load::{DeepLoad, NoColumns, WithColumns};
use crate::loaded::{Counts, key_of};
use crate::path::{COUNT, DEEP, Link, Path, Side, THROUGH};
use crate::pivot::{MorphPivot, Pivot, Steps};

/// The most parent keys one query binds. More parents run as several queries, so that no query
/// goes past a database's limit on bound parameters, as the framework's own eager loading does.
pub(crate) const CHUNK: usize = 1000;

/// A relation from the model `P` to the model `N` through any number of tables, of the kind `H`.
///
/// Use it under one of its three names:
///
/// - [`HasManyDeep<P, N>`](HasManyDeep): every related model of a parent, through any steps.
/// - [`HasOneDeep<P, N>`](HasOneDeep): the first related model of a parent in the relation's
///   order.
/// - [`BelongsToThrough<P, N>`](BelongsToThrough): the model a parent belongs to through models
///   it belongs to, such as a comment's country through its post and the post's author.
///
/// Start with [`new`](Self::new) and add one step for each table, from the parent to the related
/// model. Each step takes the typed columns that `#[model]` generates, so the compiler checks
/// the models and the key types:
///
/// ```no_run
/// # use laravel::model::model;
/// # #[model] pub struct Country { pub id: i64 }
/// # #[model] pub struct User { pub id: i64, pub country_id: i64 }
/// # #[model] pub struct Post { pub id: i64, pub user_id: i64 }
/// # #[model] pub struct Comment { pub id: i64, pub post_id: i64 }
/// use laravel_deep_relations::HasManyDeep;
///
/// impl Country {
///     pub fn comments() -> HasManyDeep<Country, Comment> {
///         HasManyDeep::new("comments")
///             .has_many(User::country_id)
///             .has_many(Post::user_id)
///             .has_many(Comment::post_id)
///     }
/// }
/// ```
///
/// A step's columns must be columns of the two models it joins. Here the foreign key of a
/// `belongs_to` step is a column of `User`, but the step starts at `Country`:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct Country { pub id: i64 }
/// # #[model] pub struct User { pub id: i64, pub country_id: i64 }
/// # use laravel_deep_relations::HasManyDeep;
/// fn users() -> HasManyDeep<Country, User> {
///     HasManyDeep::new("users").belongs_to(User::country_id, Country::id)
/// }
/// ```
///
/// The type checks don't know which column refers to which model, though: `has_many` takes any
/// column of the next model whose type is the current model's key type.
///
/// A [`BelongsToThrough`] takes only `belongs_to` and `morph_to` steps:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct Country { pub id: i64 }
/// # #[model] pub struct User { pub id: i64, pub country_id: i64 }
/// # use laravel_deep_relations::BelongsToThrough;
/// fn users() -> BelongsToThrough<Country, User> {
///     BelongsToThrough::new("users").has_many(User::country_id)
/// }
/// ```
#[must_use]
pub struct DeepRelation<P: Model, N: Model, H: Kind> {
    name: &'static str,
    path: Path,
    marker: Types<P, N, H>,
}

/// The models a deep relation goes between, and its kind, of which it holds no values.
type Types<P, N, H> = PhantomData<fn() -> (P, N, H)>;

/// Every model `N` that a `P` reaches through any number of tables, such as a country's
/// comments through its users and their posts.
///
/// [`DeepRelation`] has its methods.
pub type HasManyDeep<P, N> = DeepRelation<P, N, Many>;

/// The one model `N` that a `P` reaches first, in the relation's order, through any number of
/// tables, such as a country's latest comment.
///
/// [`DeepRelation`] has its methods.
pub type HasOneDeep<P, N> = DeepRelation<P, N, One>;

/// The model `N` that a `P` belongs to through models it belongs to, such as a comment's
/// country through its post and the post's author.
///
/// [`DeepRelation`] has its methods.
pub type BelongsToThrough<P, N> = DeepRelation<P, N, Ancestor>;

impl<P: Model, N: Model, H: Kind> Clone for DeepRelation<P, N, H> {
    fn clone(&self) -> Self {
        Self {
            name: self.name,
            path: self.path.clone(),
            marker: PhantomData,
        }
    }
}

impl<P: Model, N: Model, H: Kind> fmt::Debug for DeepRelation<P, N, H> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        describe::<H, P>(formatter, self.name)?;
        formatter
            .debug_list()
            .entries(self.path.steps.iter().map(|step| match &step.alias {
                Some(alias) => format!("{} as {alias}", step.table),
                None => step.table.clone(),
            }))
            .finish()
    }
}

impl<P: Model, H: Kind> DeepRelation<P, P, H> {
    /// Starts a relation of `P` named `name`, with no steps yet.
    ///
    /// The name is what [`Loaded::nest`](crate::Loaded::nest) puts the related models under, and
    /// what `Debug` shows. Name it as you name the function that returns it.
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            path: Path::new(P::META.table, P::META.key.name()),
            marker: PhantomData,
        }
    }
}

/// The steps that only a [`HasManyDeep`] and a [`HasOneDeep`] take.
impl<P: Model, C: Model, H: AnyStep> DeepRelation<P, C, H> {
    /// Adds the step of a `#[has_many]` relation: `foreign`, a column of the next model, holds
    /// the current model's key.
    ///
    /// `.has_many(Post::user_id)` goes from users to their posts.
    pub fn has_many<N, F>(self, foreign: Column<N, F>) -> DeepRelation<P, N, H>
    where
        N: Model,
        F: Joinable<C::Key>,
    {
        let link = Link::Columns {
            this: foreign.name().to_owned(),
            previous: C::META.key.name().to_owned(),
        };
        self.step(N::META.table, vec![link])
    }

    /// Adds the step of a `#[has_many]` relation whose foreign key holds another column of the
    /// current model than its key: `foreign`, a column of the next model, holds `local`.
    ///
    /// `.has_many_on(Order::customer_email, Customer::email)` goes from customers to the orders
    /// placed with their email address.
    pub fn has_many_on<N, F, L>(
        self,
        foreign: Column<N, F>,
        local: Column<C, L>,
    ) -> DeepRelation<P, N, H>
    where
        N: Model,
        F: Joinable<L>,
    {
        let link = Link::Columns {
            this: foreign.name().to_owned(),
            previous: local.name().to_owned(),
        };
        self.step(N::META.table, vec![link])
    }

    /// Adds the step of a `#[has_one]` relation, which joins as [`has_many`](Self::has_many)
    /// does.
    pub fn has_one<N, F>(self, foreign: Column<N, F>) -> DeepRelation<P, N, H>
    where
        N: Model,
        F: Joinable<C::Key>,
    {
        self.has_many(foreign)
    }

    /// Adds the step of a `#[has_one]` relation with another local column, which joins as
    /// [`has_many_on`](Self::has_many_on) does.
    pub fn has_one_on<N, F, L>(
        self,
        foreign: Column<N, F>,
        local: Column<C, L>,
    ) -> DeepRelation<P, N, H>
    where
        N: Model,
        F: Joinable<L>,
    {
        self.has_many_on(foreign, local)
    }

    /// Adds the two steps of a `#[belongs_to_many]` relation: the join table that `pivot`
    /// describes, then the table of the model `N`.
    ///
    /// `.belongs_to_many::<Role>(Pivot::new())` goes from users to their roles through
    /// `role_user`.
    pub fn belongs_to_many<N: Model>(self, pivot: Pivot) -> DeepRelation<P, N, H> {
        self.pivot_steps(pivot.steps::<C, N>())
    }

    /// Adds the step of a `#[morph_many]` relation: the next model's `type_column` holds the
    /// current model's morph name, and its `id_column` holds the current model's key.
    ///
    /// `.morph_many(Comment::commentable_type, Comment::commentable_id)` goes from posts to their
    /// comments, and only to the comments of posts.
    pub fn morph_many<N, T, F>(
        self,
        type_column: Column<N, T>,
        id_column: Column<N, F>,
    ) -> DeepRelation<P, N, H>
    where
        N: Model,
        F: Joinable<C::Key>,
    {
        let links = vec![
            Link::Value {
                side: Side::This,
                column: type_column.name().to_owned(),
                value: C::META.morph,
            },
            Link::Columns {
                this: id_column.name().to_owned(),
                previous: C::META.key.name().to_owned(),
            },
        ];
        self.step(N::META.table, links)
    }

    /// Adds the step of a `#[morph_one]` relation, which joins as
    /// [`morph_many`](Self::morph_many) does.
    pub fn morph_one<N, T, F>(
        self,
        type_column: Column<N, T>,
        id_column: Column<N, F>,
    ) -> DeepRelation<P, N, H>
    where
        N: Model,
        F: Joinable<C::Key>,
    {
        self.morph_many(type_column, id_column)
    }

    /// Adds the two steps of a `#[morph_to_many]` relation: the join table that `pivot`
    /// describes, which holds the current model's morph name and key, then the table of `N`.
    ///
    /// `.morph_to_many::<Tag>(MorphPivot::new("taggables", "taggable"))` goes from posts to their
    /// tags.
    pub fn morph_to_many<N: Model>(self, pivot: MorphPivot) -> DeepRelation<P, N, H> {
        self.pivot_steps(pivot.steps_to_many::<C, N>())
    }

    /// Adds the two steps of a `#[morphed_by_many]` relation: the join table that `pivot`
    /// describes, which holds the current model's key, then the table of `N`, whose morph name
    /// and key the join table holds.
    ///
    /// `.morphed_by_many::<Post>(MorphPivot::new("taggables", "taggable"))` goes from tags to the
    /// posts tagged with them.
    pub fn morphed_by_many<N: Model>(self, pivot: MorphPivot) -> DeepRelation<P, N, H> {
        self.pivot_steps(pivot.steps_by_many::<C, N>())
    }

    /// Adds the join table's step and the related table's step of a many-to-many step.
    fn pivot_steps<N: Model>(mut self, steps: Steps) -> DeepRelation<P, N, H> {
        self.path.push(steps.table, steps.to_join_table);
        self.path.last_mut().alias = steps.alias;
        self.step(N::META.table, steps.to_related)
    }
}

/// The steps every deep relation takes, and the clauses of its definition.
impl<P: Model, C: Model, H: Kind> DeepRelation<P, C, H> {
    /// Adds the step of a `#[belongs_to]` relation: `foreign`, a column of the current model,
    /// holds `owner`, a column of the next model, usually its key.
    ///
    /// `.belongs_to(Post::user_id, User::id)` goes from posts to their authors.
    pub fn belongs_to<N, F, O>(
        self,
        foreign: Column<C, F>,
        owner: Column<N, O>,
    ) -> DeepRelation<P, N, H>
    where
        N: Model,
        F: Joinable<O>,
    {
        let link = Link::Columns {
            this: owner.name().to_owned(),
            previous: foreign.name().to_owned(),
        };
        self.step(N::META.table, vec![link])
    }

    /// Adds the step of a `#[morph_to]` relation narrowed to the model `N`: the current model's
    /// `type_column` holds `N`'s morph name, and its `id_column` holds `key`, a column of `N`,
    /// usually its key.
    ///
    /// `.morph_to(Comment::commentable_type, Comment::commentable_id, Post::id)` goes from
    /// comments to the posts they're on, and skips comments on other models.
    pub fn morph_to<N, T, F, K>(
        self,
        type_column: Column<C, T>,
        id_column: Column<C, F>,
        key: Column<N, K>,
    ) -> DeepRelation<P, N, H>
    where
        N: Model,
        F: Joinable<K>,
    {
        let links = vec![
            Link::Value {
                side: Side::Previous,
                column: type_column.name().to_owned(),
                value: N::META.morph,
            },
            Link::Columns {
                this: key.name().to_owned(),
                previous: id_column.name().to_owned(),
            },
        ];
        self.step(N::META.table, links)
    }

    /// Reads the table of the last step under `alias`, as a path that reads one table twice
    /// needs.
    ///
    /// Conditions on the table then name the alias, as in `col("parents.body")`, because typed
    /// columns name the table itself. Without an alias, the earlier of two steps that read one
    /// table gets the alias `laravel_deep_<position>`. The related table, the last step's, keeps
    /// its own name: a query with an alias on it panics.
    ///
    /// # Panics
    ///
    /// Panics when the relation has no step yet.
    pub fn alias(mut self, alias: impl Into<String>) -> Self {
        self.path.last_mut().alias = Some(alias.into());
        self
    }

    /// Adds a pair of columns to the last step's join, for a key of more than one column: the
    /// last step's table's `this` column equals the table before it's `previous` column.
    ///
    /// # Panics
    ///
    /// Panics when the relation has no step yet.
    pub fn and_on(mut self, this: &str, previous: &str) -> Self {
        self.path.last_mut().links.push(Link::Columns {
            this: this.to_owned(),
            previous: previous.to_owned(),
        });
        self
    }

    /// Keeps only the related rows that meet `condition`, which may name the columns of any
    /// table on the path, such as `User::active.eq(true)`.
    ///
    /// Each call adds a condition; all of them apply. A `None` adds none.
    pub fn filter(mut self, condition: impl IntoCondition) -> Self {
        if let Some(condition) = condition.into_condition() {
            self.path.filters.push(condition);
        }
        self
    }

    /// Orders the related rows, as a [`HasOneDeep`] needs to pick its first row, such as
    /// `Comment::created_at.desc()` for the latest comment.
    ///
    /// Each call adds an ordering after the earlier ones. Counts and existence checks ignore
    /// it.
    pub fn order_by(mut self, order: impl Into<Order>) -> Self {
        self.path.orders.push(order.into());
        self
    }

    /// Adds a step to the table `table`, whose model is `N`.
    fn step<N: Model>(mut self, table: &'static str, links: Vec<Link>) -> DeepRelation<P, N, H> {
        self.path.push(table, links);
        DeepRelation {
            name: self.name,
            path: self.path,
            marker: PhantomData,
        }
    }
}

/// The queries of a deep relation.
impl<P: Model, N: Model, H: Kind> DeepRelation<P, N, H> {
    /// The relation's name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Returns a scope that narrows a query of the related model to the related rows of `parent`,
    /// for [`Builder::scope`]:
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # #[model] pub struct Country { pub id: i64 }
    /// # #[model] pub struct User { pub id: i64, pub country_id: i64 }
    /// # #[model] pub struct Post { pub id: i64, pub user_id: i64 }
    /// # #[model] pub struct Comment { pub id: i64, pub post_id: i64 }
    /// # use laravel_deep_relations::HasManyDeep;
    /// # impl Country { pub fn comments() -> HasManyDeep<Country, Comment> {
    /// #     HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)
    /// # } }
    /// # async fn example(country: Country) -> laravel::Result<()> {
    /// let latest = Comment::query()
    ///     .scope(Country::comments().of(&country))
    ///     .order_by(Comment::id.desc())
    ///     .paginate(15)
    ///     .await?;
    /// # Ok(()) }
    /// ```
    ///
    /// The query joins the path's tables, so its conditions may name their columns. It's a model
    /// query, so everything a query of the related model does works, such as `with`, `count`,
    /// `exists` and the paginators.
    pub fn of(&self, parent: &P) -> impl FnOnce(Builder<N>) -> Builder<N> + Send + 'static {
        let path = self.path.clone();
        let key = key_of(parent);
        move |query| {
            let (query, through) = path.rows(query);
            path.ordered(query.filter(through.eq(key)))
        }
    }

    /// Returns the condition that a parent has at least one related row, for a query of the
    /// parent model:
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # #[model] pub struct Country { pub id: i64 }
    /// # #[model] pub struct User { pub id: i64, pub country_id: i64 }
    /// # #[model] pub struct Post { pub id: i64, pub user_id: i64 }
    /// # #[model] pub struct Comment { pub id: i64, pub post_id: i64 }
    /// # use laravel_deep_relations::HasManyDeep;
    /// # impl Country { pub fn comments() -> HasManyDeep<Country, Comment> {
    /// #     HasManyDeep::new("comments").has_many(User::country_id).has_many(Post::user_id).has_many(Comment::post_id)
    /// # } }
    /// # async fn example() -> laravel::Result<()> {
    /// let commented = Country::query().filter(Country::comments().exists()).get().await?;
    /// let quiet = Country::query().filter(!Country::comments().exists()).get().await?;
    /// # Ok(()) }
    /// ```
    ///
    /// The condition is the parent's key `in` a subquery of the parent keys the path reaches,
    /// so it combines with `&`, `|` and `!`, and nests in the ORM's own `has_where`.
    #[must_use]
    pub fn exists(&self) -> Condition {
        self.exists_where(None::<Condition>)
    }

    /// Returns the condition that a parent has at least one related row that meets `condition`,
    /// which may name the columns of any table on the path.
    #[must_use]
    pub fn exists_where(&self, condition: impl IntoCondition) -> Condition {
        let (query, through) = self.path.rows(untyped::<N>());
        let keys = query
            .filter(condition)
            .filter(through.clone().is_not_null())
            .select([through]);
        col(format!("{}.{}", P::META.table, P::META.key.name())).is_in(keys)
    }

    /// Returns the number of a parent's related rows, as a subquery for a query of the parent
    /// model. Compare it, as in `Country::comments().count().ge(3)`, or order by it.
    #[must_use]
    pub fn count(&self) -> Expr {
        self.count_where(None::<Condition>)
    }

    /// Returns the number of a parent's related rows that meet `condition`, like
    /// [`count`](Self::count).
    #[must_use]
    pub fn count_where(&self, condition: impl IntoCondition) -> Expr {
        let (query, through) = self.path.rows(untyped::<N>());
        let rows = query.filter(condition).select([through.alias(THROUGH)]);
        let parent_key = col(format!("{}.{}", P::META.table, P::META.key.name()));
        let counting = db::table(db::sub(rows, DEEP))
            .select([col("*").count()])
            .filter(col(format!("{DEEP}.{THROUGH}")).eq(parent_key));
        db::expr(counting)
    }

    /// Counts the related rows of every parent in `parents`, with one grouped query for each
    /// thousand parents.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a count can't be read.
    pub async fn count_for(&self, parents: &[P]) -> laravel::Result<Counts<P>> {
        let keys = distinct_keys(parents);
        let mut counts = HashMap::new();
        if keys.is_empty() {
            return Ok(Counts::new(counts));
        }
        let (query, through) = self.path.rows(untyped::<N>());
        let grouped = query
            .select([
                through.clone().alias(THROUGH),
                col("*").count().alias(COUNT),
            ])
            .group_by([through.clone()]);
        for chunk in keys.chunks(CHUNK) {
            let rows = grouped
                .clone()
                .filter(through.clone().is_in(chunk.iter().cloned()))
                .into_query()
                .select()
                .await?;
            for row in &rows {
                counts.insert(row.try_get::<P::Key>(THROUGH)?, row.try_get::<u64>(COUNT)?);
            }
        }

        Ok(Counts::new(counts))
    }

    /// Starts loading the relation with clauses on its query, which reads the related table
    /// joined to the path's tables, so `clauses` may name any of their columns.
    ///
    /// The query is a plain `db::Builder`: typed conditions and orderings work in it. A `limit`
    /// or an `offset` there would count the rows of every parent together, so use
    /// [`DeepLoad::limit_per_parent`] instead.
    pub fn query(
        &self,
        clauses: impl FnOnce(Builder) -> Builder + Send + 'static,
    ) -> DeepLoad<P, N, H> {
        DeepLoad::new(self.clone()).query(clauses)
    }

    /// Starts loading the relation, and loads `relations`, relations of the related model such as
    /// `Comment::author`, into every related model, with one query for each.
    pub fn with(&self, relations: impl IntoEager<N> + Send + 'static) -> DeepLoad<P, N, H> {
        DeepLoad::new(self.clone()).with(relations)
    }

    /// Starts loading the relation with more columns, which `X` reads from each row, such as a
    /// join table's or an intermediate table's columns. Each item is then a
    /// [`Joined<N, X>`](laravel::model::Joined), whose `join` field holds the `X`.
    ///
    /// Select each column under an alias that the related table doesn't have, and read it under
    /// that name in `X`, which derives `db::FromRow`. A name that the row has twice is an error.
    pub fn with_columns<X>(
        &self,
        selections: impl IntoSelections + Send + 'static,
    ) -> DeepLoad<P, N, H, WithColumns<X>>
    where
        X: FromRow + Send + 'static,
    {
        DeepLoad::new(self.clone()).with_columns(selections)
    }

    /// Loads the relation for every parent in `parents`, with one query for each thousand
    /// parents.
    ///
    /// A [`HasManyDeep`] returns a [`Loaded`](crate::Loaded), the others a
    /// [`LoadedOne`](crate::LoadedOne).
    ///
    /// # Errors
    ///
    /// Returns an error when a query fails or a row can't be read.
    pub async fn load(&self, parents: &[P]) -> laravel::Result<H::Loaded<P, N>> {
        DeepLoad::<P, N, H, NoColumns>::new(self.clone())
            .load(parents)
            .await
    }

    /// Loads the relation for `parent`: a `Vec` of the related models for a [`HasManyDeep`], an
    /// `Option` for the others.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a row can't be read.
    pub async fn get(&self, parent: &P) -> laravel::Result<H::Single<N>> {
        DeepLoad::<P, N, H, NoColumns>::new(self.clone())
            .get(parent)
            .await
    }

    /// Returns the relation the other way, from `N` back to `P`, named `name`: a
    /// [`HasManyDeep`] or a [`HasOneDeep`], as the type you give it says.
    ///
    /// Every step turns around: a `has_many` step becomes a `belongs_to` step, and a
    /// `belongs_to_many` step joins its table the other way. The filters stay, and the ordering
    /// doesn't.
    pub fn reverse<K: AnyStep>(&self, name: &'static str) -> DeepRelation<N, P, K> {
        DeepRelation {
            name,
            path: self.path.reversed(N::META.key.name()),
            marker: PhantomData,
        }
    }

    pub(crate) const fn path(&self) -> &Path {
        &self.path
    }
}

/// The steps a [`HasManyDeep`] takes after loading starts.
impl<P: Model, N: Model> DeepRelation<P, N, Many> {
    /// Starts loading the relation with at most `limit` related models for each parent, the
    /// first ones in the relation's order.
    pub fn limit_per_parent(&self, limit: usize) -> DeepLoad<P, N, Many> {
        DeepLoad::new(self.clone()).limit_per_parent(limit)
    }
}

/// A query of `N`'s table, on `N`'s connection, that returns rows rather than models.
pub(crate) fn untyped<N: Model>() -> Builder {
    let query = db::table(N::META.table);
    match N::META.connection {
        Some(name) => query.connection(name),
        None => query,
    }
}

/// The keys of `parents`, each once, in order.
pub(crate) fn distinct_keys<P: Model>(parents: &[P]) -> Vec<P::Key> {
    let mut seen = HashSet::new();
    parents
        .keys()
        .into_iter()
        .filter(|key| seen.insert(key.clone()))
        .collect()
}
