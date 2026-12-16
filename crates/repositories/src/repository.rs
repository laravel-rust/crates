use std::any::type_name;
use std::fmt;
use std::sync::Arc;

use laravel::db::{Builder, Condition, Decode, IntoCondition, IntoExpr, Order};
use laravel::model::{
    Column, ComparableList, ComparableTo, Fill, FoundOrCreated, IntoCount, IntoCreate, IntoEager,
    IntoHas, IntoKeys, JoinItem, ManyToMany, Model, ModelNotFound, Relation, SyncChanges,
};
use laravel::pagination::{Paginator, SimplePaginator};
use laravel::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::cache;
use crate::config::{CacheMethod, RepositoryConfig, allowed};
use crate::criteria::{Criterion, Pushed};
use crate::events::{
    RepositoryEntityCreated, RepositoryEntityCreating, RepositoryEntityDeleted,
    RepositoryEntityDeleting, RepositoryEntityUpdated, RepositoryEntityUpdating,
};
use crate::fields::{Operator, RelationDef, SearchField};
use crate::internals;
use crate::presenter::{self, PresentOptions, Presentable, Presenter};
use crate::request::RequestCriteria;
use crate::validator::{Action, Validator, attributes};

type Clauses<M> = Arc<dyn Fn(Builder<M>) -> Builder<M> + Send + Sync>;

/// A change that the repository's next reads make to their query, such as `with` or
/// `order_by`, with its part of a cached read's key.
struct Clause<M: Model> {
    /// What the clause adds to a cache key, or `None` when it can't be named, which keeps the
    /// read out of the cache.
    key: Option<String>,
    apply: Clauses<M>,
}

impl<M: Model> Clone for Clause<M> {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            apply: Arc::clone(&self.apply),
        }
    }
}

/// Reads a cached list of models back.
type DecodeList<M> = fn(Value) -> serde_json::Result<Vec<M>>;

/// A repository of models: the layer between your handlers and a model, the counterpart of the
/// PHP package's `BaseRepository`.
///
/// A repository holds what the PHP package's repository class declares: the fields a request
/// may search ([`searchable`](Self::searchable)), the relations it may load
/// ([`relation`](Self::relation)), a [`validator`](Self::validator), a
/// [`presenter`](Self::presenter), the cache settings and the criteria every read applies. It
/// reads with [`all`](Self::all), [`paginate`](Self::paginate), [`find`](Self::find),
/// [`find_where`](Self::find_where) and the others, and writes with [`create`](Self::create),
/// [`update`](Self::update) and [`delete`](Self::delete).
///
/// A repository is a value. Each method that changes it, such as
/// [`push_criteria`](Self::push_criteria) or [`with`](Self::with), returns a changed copy and
/// leaves the repository it was called on as it was, so a repository shared between requests,
/// such as one from the container, never sees one request's changes in another:
///
/// ```no_run
/// use laravel::model::model;
/// use laravel_repositories::{Operator, Repository, RequestCriteria};
///
/// #[model]
/// pub struct Post {
///     pub id: i64,
///     pub title: String,
///     pub published: bool,
/// }
///
/// fn posts() -> Repository<Post> {
///     Repository::new()
///         .searchable("id", Post::id, Operator::Equals)
///         .searchable("title", Post::title, Operator::Like)
///         .push_criteria(RequestCriteria::new())
/// }
///
/// # async fn example() -> laravel::Result<()> {
/// let published = posts().find_where(Post::published.eq(true)).await?;
/// let post = posts().find(1).await?;
/// # Ok(()) }
/// ```
pub struct Repository<M: Model> {
    name: Arc<str>,
    fields: Arc<Vec<SearchField<M>>>,
    relations: Arc<Vec<Arc<RelationDef<M>>>>,
    validator: Option<Arc<dyn Validator<M>>>,
    presenter: Option<Arc<dyn Presenter<M>>>,
    decode: Option<DecodeList<M>>,
    cache_minutes: Option<u64>,
    cache_only: Option<Arc<[CacheMethod]>>,
    cache_except: Option<Arc<[CacheMethod]>>,
    criteria: Vec<Pushed<M>>,
    skip_criteria: bool,
    skip_presenter: bool,
    skip_cache: bool,
    scope: Option<(Clauses<M>, &'static str)>,
    clauses: Vec<Clause<M>>,
    visible: Option<Vec<String>>,
    hidden: Vec<String>,
    includes: Vec<String>,
}

impl<M: Model> Clone for Repository<M> {
    fn clone(&self) -> Self {
        Self {
            name: Arc::clone(&self.name),
            fields: Arc::clone(&self.fields),
            relations: Arc::clone(&self.relations),
            validator: self.validator.clone(),
            presenter: self.presenter.clone(),
            decode: self.decode,
            cache_minutes: self.cache_minutes,
            cache_only: self.cache_only.clone(),
            cache_except: self.cache_except.clone(),
            criteria: self.criteria.clone(),
            skip_criteria: self.skip_criteria,
            skip_presenter: self.skip_presenter,
            skip_cache: self.skip_cache,
            scope: self.scope.clone(),
            clauses: self.clauses.clone(),
            visible: self.visible.clone(),
            hidden: self.hidden.clone(),
            includes: self.includes.clone(),
        }
    }
}

impl<M: Model> Default for Repository<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M: Model> fmt::Debug for Repository<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Repository")
            .field("name", &self.name)
            .field("model", &M::META.name)
            .field("searchable", &self.searchable_fields())
            .field(
                "relations",
                &self
                    .relations
                    .iter()
                    .map(|relation| &relation.name)
                    .collect::<Vec<_>>(),
            )
            .field("criteria", &self.criteria)
            .field("cacheable", &self.decode.is_some())
            .field("skip_criteria", &self.skip_criteria)
            .field("skip_presenter", &self.skip_presenter)
            .field("skip_cache", &self.skip_cache)
            .finish_non_exhaustive()
    }
}

/// What [`Repository::first_or_new`] returns: the model it found, or a create of a new one that
/// hasn't run.
pub enum FirstOrNew<M: Model> {
    /// A model met the condition.
    Found(M),
    /// No model met it: the create of the values, which inserts the row when you await it.
    New(M::Create),
}

impl<M: Model + fmt::Debug> fmt::Debug for FirstOrNew<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Found(model) => formatter.debug_tuple("Found").field(model).finish(),
            Self::New(_) => formatter.write_str("New(..)"),
        }
    }
}

/// The definition: what the PHP package's repository class declares.
impl<M: Model> Repository<M> {
    /// An empty repository of `M`, named after the model.
    #[must_use]
    pub fn new() -> Self {
        Self {
            name: Arc::from(M::META.name),
            fields: Arc::default(),
            relations: Arc::default(),
            validator: None,
            presenter: None,
            decode: None,
            cache_minutes: None,
            cache_only: None,
            cache_except: None,
            criteria: Vec::new(),
            skip_criteria: false,
            skip_presenter: false,
            skip_cache: false,
            scope: None,
            clauses: Vec::new(),
            visible: None,
            hidden: Vec::new(),
            includes: Vec::new(),
        }
    }

    /// The repository's name, which its events carry and its cache keys start with. It is the
    /// model's name unless [`named`](Self::named) set another.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Names the repository, as the PHP package names a repository by its class.
    #[must_use]
    pub fn named(&self, name: impl Into<String>) -> Self {
        let mut repository = self.clone();
        repository.name = Arc::from(name.into());
        repository
    }

    /// Lets a request search, sort by and filter on `column` under `name`, compared with
    /// `operator`: an entry of the PHP package's `$fieldSearchable`.
    ///
    /// `RequestCriteria` names nothing that the repository doesn't declare: `search` and
    /// `searchFields` take searchable fields, and so does `orderBy`. A searched value is read
    /// into the column's type and bound, so `search=id:abc` on an integer column is a
    /// validation error, not a query.
    ///
    /// ```
    /// # use laravel::model::model;
    /// # use laravel_repositories::{Operator, Repository};
    /// # #[model] pub struct Post { pub id: i64, pub title: String, pub price: i64 }
    /// let posts = Repository::<Post>::new()
    ///     .searchable("id", Post::id, Operator::Equals)
    ///     .searchable("title", Post::title, Operator::Like)
    ///     .searchable("price", Post::price, Operator::Between);
    ///
    /// assert_eq!(posts.searchable_fields(), ["id", "title", "price"]);
    /// ```
    #[must_use]
    pub fn searchable<T>(&self, name: &str, column: Column<M, T>, operator: Operator) -> Self
    where
        T: DeserializeOwned + IntoExpr + 'static,
    {
        let mut repository = self.clone();
        let fields = Arc::make_mut(&mut repository.fields);
        fields.retain(|field| field.name != name);
        fields.push(SearchField::own(name, column, operator));
        repository
    }

    /// Lets a request search a column of a related model, as `'product.name'` in the PHP
    /// package's `$fieldSearchable`. `name` is the relation's name, a dot, and the column's name,
    /// such as `author.name`. A search matches the models with a related row that meets it.
    ///
    /// The relation is declared too, under the part of `name` before the last dot, as
    /// [`relation`](Self::relation) declares it, unless a relation already has that name.
    ///
    /// ```
    /// # use laravel::model::{BelongsTo, model};
    /// # use laravel_repositories::{Operator, Repository};
    /// # #[model] pub struct User { pub id: i64, pub name: String }
    /// # #[model] pub struct Post { pub id: i64, pub user_id: i64, #[belongs_to] pub user: BelongsTo<User> }
    /// let posts = Repository::<Post>::new()
    ///     .searchable_related("author.name", Post::user, User::name, Operator::Like);
    ///
    /// assert_eq!(posts.relation_names(), ["author"]);
    /// ```
    ///
    /// # Panics
    ///
    /// Panics when `name` has no dot.
    #[must_use]
    #[track_caller]
    pub fn searchable_related<R, T>(
        &self,
        name: &str,
        relation: R,
        column: Column<<R as Relation<M>>::Related, T>,
        operator: Operator,
    ) -> Self
    where
        R: Relation<M> + IntoEager<M> + IntoCount<M> + IntoHas<M>,
        T: DeserializeOwned + IntoExpr + 'static,
    {
        let Some((relation_name, _)) = name.rsplit_once('.') else {
            panic!(
                "`{name}` names a related column, so write it as the relation's name, a dot and the column, such as `author.name`"
            );
        };
        let mut repository = match self.find_relation(relation_name) {
            Some(_) => self.clone(),
            None => self.relation(relation_name, relation),
        };
        let definition = repository
            .find_relation(relation_name)
            .cloned()
            .expect("the relation was declared");
        let fields = Arc::make_mut(&mut repository.fields);
        fields.retain(|field| field.name != name);
        fields.push(SearchField::related(name, definition, column, operator));
        repository
    }

    /// Lets a request name `relation` as `name` in `with`, `withCount` and `orderBy`
    /// (`orderBy=author|name`). The PHP package lets a request name any relation; here a request
    /// may only name the relations its repository declares.
    ///
    /// ```
    /// # use laravel::model::{HasMany, model};
    /// # use laravel_repositories::Repository;
    /// # #[model] pub struct Comment { pub id: i64, pub post_id: i64 }
    /// # #[model] pub struct Post { pub id: i64, #[has_many] pub comments: HasMany<Comment> }
    /// let posts = Repository::<Post>::new().relation("comments", Post::comments);
    /// ```
    #[must_use]
    pub fn relation<R>(&self, name: &str, relation: R) -> Self
    where
        R: Relation<M> + IntoEager<M> + IntoCount<M> + IntoHas<M>,
    {
        let mut repository = self.clone();
        let relations = Arc::make_mut(&mut repository.relations);
        relations.retain(|existing| existing.name != name);
        relations.push(Arc::new(RelationDef::new(name, relation)));
        repository
    }

    /// The names of the searchable fields, the PHP package's `getFieldsSearchable`.
    #[must_use]
    pub fn searchable_fields(&self) -> Vec<&str> {
        self.fields
            .iter()
            .map(|field| field.name.as_str())
            .collect()
    }

    /// The names of the declared relations.
    #[must_use]
    pub fn relation_names(&self) -> Vec<&str> {
        self.relations
            .iter()
            .map(|relation| relation.name.as_str())
            .collect()
    }

    pub(crate) fn fields(&self) -> &[SearchField<M>] {
        &self.fields
    }

    pub(crate) fn find_relation(&self, name: &str) -> Option<&Arc<RelationDef<M>>> {
        self.relations.iter().find(|relation| relation.name == name)
    }

    pub(crate) fn relations(&self) -> &[Arc<RelationDef<M>>] {
        &self.relations
    }

    /// Checks the input of `create`, `update` and `update_or_create` with `validator`, the PHP
    /// package's `validator()`.
    #[must_use]
    pub fn validator(&self, validator: impl Validator<M>) -> Self {
        let mut repository = self.clone();
        repository.validator = Some(Arc::new(validator));
        repository
    }

    /// Checks the input of writes with the rules `rules` returns for each [`Action`], as the PHP
    /// package's `$rules` property does without a validator class.
    ///
    /// ```
    /// # use laravel::model::model;
    /// use laravel::validation::{Rule, Rules};
    /// use laravel_repositories::{Action, Repository};
    /// # #[model] pub struct Post { pub id: i64, pub title: String }
    ///
    /// let posts = Repository::<Post>::new().rules(|action: Action<'_, Post>| match action {
    ///     Action::Create => Rules::new().field("title", [Rule::required(), Rule::min_length(3)]),
    ///     Action::Update(_) => Rules::new().field("title", [Rule::min_length(3)]),
    /// });
    /// ```
    #[must_use]
    pub fn rules(
        &self,
        rules: impl for<'a> Fn(Action<'a, M>) -> laravel::validation::Rules + Send + Sync + 'static,
    ) -> Self {
        self.validator(rules)
    }

    /// Presents results with `presenter`, the PHP package's `presenter()` and `setPresenter`.
    #[must_use]
    pub fn presenter(&self, presenter: impl Presenter<M>) -> Self {
        let mut repository = self.clone();
        repository.presenter = Some(Arc::new(presenter));
        repository
    }

    /// Caches this repository's reads, as the PHP package's `CacheableRepository` trait does.
    ///
    /// The reads of `all`, `paginate`, `find`, `find_by_field`, `find_where` and
    /// `get_by_criteria` are cached when the configuration enables the cache
    /// (`REPOSITORY_CACHE_ENABLED=true`). The cache holds the models as JSON, so the model derives
    /// `Deserialize` as well as the `Serialize` that `#[model]` derives.
    #[must_use]
    pub fn cacheable(&self) -> Self
    where
        M: DeserializeOwned,
    {
        let mut repository = self.clone();
        repository.decode = Some(serde_json::from_value::<Vec<M>>);
        repository
    }

    /// Keeps this repository's reads cached for `minutes` instead of the configured time, the
    /// PHP package's `$cacheMinutes`.
    #[must_use]
    pub fn cache_minutes(&self, minutes: u64) -> Self {
        let mut repository = self.clone();
        repository.cache_minutes = Some(minutes);
        repository
    }

    /// Caches only `methods` of this repository, the PHP package's `$cacheOnly`.
    #[must_use]
    pub fn cache_only(&self, methods: impl IntoIterator<Item = CacheMethod>) -> Self {
        let mut repository = self.clone();
        repository.cache_only = Some(methods.into_iter().collect());
        repository
    }

    /// Caches every method of this repository but `methods`, the PHP package's `$cacheExcept`.
    #[must_use]
    pub fn cache_except(&self, methods: impl IntoIterator<Item = CacheMethod>) -> Self {
        let mut repository = self.clone();
        repository.cache_except = Some(methods.into_iter().collect());
        repository
    }
}

/// Criteria and the clauses of the next reads.
impl<M: Model> Repository<M> {
    /// Adds a criterion that every read applies, the PHP package's `pushCriteria`.
    #[must_use]
    pub fn push_criteria(&self, criterion: impl Criterion<M>) -> Self {
        let mut repository = self.clone();
        repository.criteria.push(Pushed::new(criterion));
        repository
    }

    /// Removes the criteria of type `C`, the PHP package's `popCriteria`.
    #[must_use]
    pub fn pop_criteria<C: Criterion<M>>(&self) -> Self {
        let mut repository = self.clone();
        repository.criteria.retain(|pushed| !pushed.is::<C>());
        repository
    }

    /// The criteria, in the order reads apply them, the PHP package's `getCriteria`.
    #[must_use]
    pub fn get_criteria(&self) -> &[Pushed<M>] {
        &self.criteria
    }

    /// Removes every criterion, the PHP package's `resetCriteria`.
    #[must_use]
    pub fn reset_criteria(&self) -> Self {
        let mut repository = self.clone();
        repository.criteria.clear();
        repository
    }

    /// Makes reads apply no criteria while `skip` holds, the PHP package's `skipCriteria`.
    #[must_use]
    pub fn skip_criteria(&self, skip: bool) -> Self {
        let mut repository = self.clone();
        repository.skip_criteria = skip;
        repository
    }

    /// Changes the query of the next reads with `scope`, after the criteria, the PHP package's
    /// `scopeQuery`.
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # use laravel_repositories::Repository;
    /// # #[model] pub struct Post { pub id: i64, pub sort_order: i64 }
    /// # async fn example(posts: Repository<Post>) -> laravel::Result<()> {
    /// let posts = posts
    ///     .scope_query(|query| query.order_by(Post::sort_order.asc()))
    ///     .all()
    ///     .await?;
    /// # Ok(()) }
    /// ```
    #[must_use]
    pub fn scope_query<F>(&self, scope: F) -> Self
    where
        F: Fn(Builder<M>) -> Builder<M> + Send + Sync + 'static,
    {
        let mut repository = self.clone();
        repository.scope = Some((Arc::new(scope), type_name::<F>()));
        repository
    }

    /// Removes the scope, the PHP package's `resetScope`.
    #[must_use]
    pub fn reset_scope(&self) -> Self {
        let mut repository = self.clone();
        repository.scope = None;
        repository
    }

    fn clause(
        &self,
        key: Option<String>,
        apply: impl Fn(Builder<M>) -> Builder<M> + Send + Sync + 'static,
    ) -> Self {
        let mut repository = self.clone();
        repository.clauses.push(Clause {
            key,
            apply: Arc::new(apply),
        });
        repository
    }

    /// Loads `relations` into the models of the next reads, the PHP package's `with`: a relation
    /// such as `Post::author`, or a tuple of them.
    #[must_use]
    pub fn with<R: IntoEager<M> + Clone + Send + Sync + 'static>(&self, relations: R) -> Self {
        let key = format!("with:{}", type_name::<R>());
        self.clause(Some(key), move |query| query.with(relations.clone()))
    }

    /// Loads the relations that `eager` returns into the models of the next reads: an eager load
    /// with clauses or nested relations, such as `Post::comments.with(Comment::user)`, which a
    /// read builds again each time it runs.
    ///
    /// ```
    /// # use laravel::model::{BelongsTo, HasMany, Relation, model};
    /// # use laravel_repositories::Repository;
    /// # #[model] pub struct User { pub id: i64 }
    /// # #[model] pub struct Comment { pub id: i64, pub post_id: i64, pub user_id: i64, #[belongs_to] pub user: BelongsTo<User> }
    /// # #[model] pub struct Post { pub id: i64, #[has_many] pub comments: HasMany<Comment> }
    /// let posts = Repository::<Post>::new().with_eager(|| {
    ///     Post::comments
    ///         .with(Comment::user)
    ///         .query(|comments| comments.order_by(Comment::id.desc()).limit(3))
    /// });
    /// ```
    ///
    /// A cached read names the closure by where it is written, as the PHP package names a
    /// closure criterion by its code. When the load depends on a value the closure captures,
    /// [`skip_cache`](Self::skip_cache) for that read.
    #[must_use]
    pub fn with_eager<F, E>(&self, eager: F) -> Self
    where
        F: Fn() -> E + Send + Sync + 'static,
        E: IntoEager<M>,
    {
        let key = format!("with_eager:{}", type_name::<F>());
        self.clause(Some(key), move |query| query.with(eager()))
    }

    /// Counts `relations` of the models of the next reads, the PHP package's `withCount`.
    #[must_use]
    pub fn with_count<R: IntoCount<M> + Clone + Send + Sync + 'static>(
        &self,
        relations: R,
    ) -> Self {
        let key = format!("with_count:{}", type_name::<R>());
        self.clause(Some(key), move |query| query.with_count(relations.clone()))
    }

    /// Keeps the models that have a related row, the PHP package's `has`.
    #[must_use]
    pub fn has<R: IntoHas<M> + Copy + Send + Sync + 'static>(&self, relation: R) -> Self {
        self.clause(Some(String::new()), move |query| query.has(relation))
    }

    /// Keeps the models that have a related row that meets `condition`, the PHP package's
    /// `whereHas`.
    #[must_use]
    pub fn where_has<R>(&self, relation: R, condition: impl IntoCondition) -> Self
    where
        R: IntoHas<M, Related: Model> + Copy + Send + Sync + 'static,
    {
        let condition = condition.into_condition();
        self.clause(Some(String::new()), move |query| {
            query.has_where(relation, condition.clone())
        })
    }

    /// Orders the next reads, the PHP package's `orderBy`: `Post::title`, `Post::title.desc()`
    /// or any other ordering.
    #[must_use]
    pub fn order_by(&self, order: impl Into<Order>) -> Self {
        let order = order.into();
        self.clause(Some(String::new()), move |query| {
            query.order_by(order.clone())
        })
    }

    /// Limits the next reads to `limit` models, the PHP package's `take`.
    #[must_use]
    pub fn take(&self, limit: u64) -> Self {
        self.clause(Some(String::new()), move |query| query.limit(limit))
    }

    /// Leaves `fields` out of what [`present`](Self::present) returns, the PHP package's
    /// `hidden`.
    #[must_use]
    pub fn hidden<S: Into<String>>(&self, fields: impl IntoIterator<Item = S>) -> Self {
        let mut repository = self.clone();
        repository.hidden = fields.into_iter().map(Into::into).collect();
        repository
    }

    /// Keeps only `fields` in what [`present`](Self::present) returns, the PHP package's
    /// `visible`.
    #[must_use]
    pub fn visible<S: Into<String>>(&self, fields: impl IntoIterator<Item = S>) -> Self {
        let mut repository = self.clone();
        repository.visible = Some(fields.into_iter().map(Into::into).collect());
        repository
    }

    /// Asks the presenter for `includes`, beside the ones a request asks for with `include`.
    #[must_use]
    pub fn includes<S: Into<String>>(&self, includes: impl IntoIterator<Item = S>) -> Self {
        let mut repository = self.clone();
        repository.includes = includes.into_iter().map(Into::into).collect();
        repository
    }

    /// Makes [`present`](Self::present) skip the presenter while `skip` holds, the PHP package's
    /// `skipPresenter`.
    #[must_use]
    pub fn skip_presenter(&self, skip: bool) -> Self {
        let mut repository = self.clone();
        repository.skip_presenter = skip;
        repository
    }

    /// Makes the next reads skip the cache while `skip` holds, the PHP package's `skipCache`.
    #[must_use]
    pub fn skip_cache(&self, skip: bool) -> Self {
        let mut repository = self.clone();
        repository.skip_cache = skip;
        repository
    }
}

/// The query a read runs.
impl<M: Model> Repository<M> {
    /// The query of a read: the clauses, then the criteria, then the scope.
    fn query(&self) -> laravel::Result<Builder<M>> {
        let mut query = internals::query::<M>();
        for clause in &self.clauses {
            query = (clause.apply)(query);
        }
        if !self.skip_criteria {
            for pushed in &self.criteria {
                query = pushed.criterion().apply(query, self)?;
            }
        }
        if let Some((scope, _)) = &self.scope {
            query = scope(query);
        }
        Ok(query)
    }

    /// The query with the clauses and the scope, without the criteria.
    fn scoped(&self) -> Builder<M> {
        let mut query = internals::query::<M>();
        for clause in &self.clauses {
            query = (clause.apply)(query);
        }
        if let Some((scope, _)) = &self.scope {
            query = scope(query);
        }
        query
    }

    /// The model with `key`, through `query`, or a `ModelNotFound` error, which answers `404`.
    async fn find_in(query: Builder<M>, key: &M::Key) -> laravel::Result<M> {
        query
            .filter(M::META.key.eq(key.clone()))
            .first()
            .await?
            .ok_or_else(|| {
                ModelNotFound {
                    model: M::META.name,
                    key: Some(key.to_string()),
                }
                .into()
            })
    }
}

/// Reads.
impl<M: Model + Serialize> Repository<M> {
    /// Every model the query matches, the PHP package's `all`.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion, such as a validation error from `RequestCriteria`, or
    /// of the query.
    pub async fn all(&self) -> laravel::Result<Vec<M>> {
        let query = self.query()?;
        self.cached_list(CacheMethod::All, &query, query.get())
            .await
    }

    /// The same as [`all`](Self::all), the PHP package's `get`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`all`](Self::all).
    pub async fn get(&self) -> laravel::Result<Vec<M>> {
        self.all().await
    }

    /// The first model, or `None`, the PHP package's `first`.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion or of the query.
    pub async fn first(&self) -> laravel::Result<Option<M>> {
        self.query()?.first().await
    }

    /// The first `limit` models, the PHP package's `limit`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`all`](Self::all).
    pub async fn limit(&self, limit: u64) -> laravel::Result<Vec<M>> {
        self.take(limit).all().await
    }

    /// The page of models that the request's `page` parameter asks for, `per_page` to a page, or
    /// the configured number (`REPOSITORY_PAGINATION_LIMIT`, 15) for `None`, the PHP package's
    /// `paginate`. The page links keep the request's other query parameters.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion or of the queries.
    pub async fn paginate(
        &self,
        per_page: impl Into<Option<u64>>,
    ) -> laravel::Result<Paginator<M>> {
        let config = cache::config();
        let per_page = per_page.into().unwrap_or(config.pagination_limit).max(1);
        let query = self.query()?;
        let page = laravel::pagination::current_page();
        let key = self
            .cache_key(
                &config,
                CacheMethod::Paginate,
                &query,
                &format!("{per_page}:{page}"),
            )
            .await?;

        if let Some((store, key)) = &key
            && let Some(cached) = store.get::<Value>(key).await?
            && let Some(decode) = self.decode
        {
            let total = cached.get("total").and_then(Value::as_u64);
            let items = cached.get("items").cloned().map(decode);
            if let (Some(total), Some(Ok(items))) = (total, items) {
                return Ok(Paginator::new(items, total, per_page, page).with_query_string());
            }
        }

        let paginator = query.paginate(per_page).await?.with_query_string();

        if let Some((store, key)) = key {
            let cached =
                serde_json::json!({ "items": paginator.items(), "total": paginator.total() });
            store.put(&key, cached, self.cache_ttl(&config)).await?;
        }

        Ok(paginator)
    }

    /// The page of models that the request asks for, without counting every model, the PHP
    /// package's `simplePaginate`. These reads aren't cached: the framework offers no way to
    /// rebuild a simple page from the cache.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion or of the query.
    pub async fn simple_paginate(
        &self,
        per_page: impl Into<Option<u64>>,
    ) -> laravel::Result<SimplePaginator<M>> {
        let per_page = per_page
            .into()
            .unwrap_or_else(|| cache::config().pagination_limit)
            .max(1);
        Ok(self
            .query()?
            .simple_paginate(per_page)
            .await?
            .with_query_string())
    }

    /// The model with the key `id`, or a `ModelNotFound` error, which answers `404`, the PHP
    /// package's `find` (which is `findOrFail`).
    ///
    /// # Errors
    ///
    /// Returns `ModelNotFound` when no model matches, or the error of a criterion or the query.
    pub async fn find(&self, id: impl Into<M::Key>) -> laravel::Result<M> {
        let id = id.into();
        let query = self.query()?.filter(M::META.key.eq(id.clone()));
        let config = cache::config();
        let key = self
            .cache_key(&config, CacheMethod::Find, &query, "")
            .await?;

        if let Some((store, key)) = &key
            && let Some(cached) = store.get::<Value>(key).await?
            && let Some(decode) = self.decode
            && let Ok(mut models) = decode(cached)
            && let Some(model) = models.pop()
        {
            return Ok(model);
        }

        let model = Self::find_in(query, &id).await?;

        if let Some((store, key)) = key {
            store.put(&key, [&model], self.cache_ttl(&config)).await?;
        }

        Ok(model)
    }

    /// The models whose `column` equals `value`, the PHP package's `findByField`.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion or of the query.
    pub async fn find_by_field<T>(
        &self,
        column: Column<M, T>,
        value: impl ComparableTo<T>,
    ) -> laravel::Result<Vec<M>>
    where
        T: Send + Sync + 'static,
    {
        let query = self.query()?.filter(column.eq(value));
        self.cached_list(CacheMethod::FindByField, &query, query.get())
            .await
    }

    /// The models that meet `condition`, the PHP package's `findWhere`.
    ///
    /// The PHP package takes an array of conditions. Here a condition is the framework's typed
    /// condition, and `&` joins several:
    ///
    /// ```no_run
    /// # use laravel::db;
    /// # use laravel::model::model;
    /// # use laravel_repositories::Repository;
    /// # #[model] pub struct Post { pub id: i64, pub state_id: i64, pub country_id: i64, pub votes: i64, pub published_on: laravel::time::civil::Date }
    /// # async fn example(posts: Repository<Post>) -> laravel::Result<()> {
    /// use laravel::time::civil::date;
    ///
    /// let posts = posts
    ///     .find_where(
    ///         Post::state_id.eq(10)
    ///             & Post::country_id.eq(15)
    ///             & Post::votes.gt(10)
    ///             & Post::published_on.ge(date(2021, 7, 2))
    ///             & Post::id.is_in([1, 2, 3]),
    ///     )
    ///     .await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion or of the query.
    pub async fn find_where(&self, condition: impl IntoCondition) -> laravel::Result<Vec<M>> {
        let query = self.query()?.filter(condition);
        self.cached_list(CacheMethod::FindWhere, &query, query.get())
            .await
    }

    /// The models whose `column` is one of `values`, the PHP package's `findWhereIn`.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion or of the query.
    pub async fn find_where_in<T>(
        &self,
        column: Column<M, T>,
        values: impl ComparableList<T>,
    ) -> laravel::Result<Vec<M>> {
        self.query()?.filter(column.is_in(values)).get().await
    }

    /// The models whose `column` is none of `values`, the PHP package's `findWhereNotIn`.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion or of the query.
    pub async fn find_where_not_in<T>(
        &self,
        column: Column<M, T>,
        values: impl ComparableList<T>,
    ) -> laravel::Result<Vec<M>> {
        self.query()?.filter(column.is_not_in(values)).get().await
    }

    /// The models whose `column` is between `low` and `high`, both included, the PHP package's
    /// `findWhereBetween`.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion or of the query.
    pub async fn find_where_between<T>(
        &self,
        column: Column<M, T>,
        low: impl ComparableTo<T>,
        high: impl ComparableTo<T>,
    ) -> laravel::Result<Vec<M>> {
        self.query()?.filter(column.between(low, high)).get().await
    }

    /// How many models the query matches, the PHP package's `count`.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion or of the query.
    pub async fn count(&self) -> laravel::Result<u64> {
        self.query()?.count().await
    }

    /// How many models meet `condition`, the PHP package's `count($where)`.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion or of the query.
    pub async fn count_where(&self, condition: impl IntoCondition) -> laravel::Result<u64> {
        self.query()?.filter(condition).count().await
    }

    /// The values of `column` of the models, the PHP package's `pluck`.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion or of the query.
    pub async fn pluck<T: Decode + Send + 'static>(
        &self,
        column: Column<M, T>,
    ) -> laravel::Result<Vec<T>> {
        self.query()?.pluck(column).await
    }

    /// The models that `criterion` alone selects, the PHP package's `getByCriteria`: the pushed
    /// criteria and the scope don't apply.
    ///
    /// # Errors
    ///
    /// Returns the error of the criterion or of the query.
    pub async fn get_by_criteria(&self, criterion: impl Criterion<M>) -> laravel::Result<Vec<M>> {
        let mut query = internals::query::<M>();
        for clause in &self.clauses {
            query = (clause.apply)(query);
        }
        let key = criterion.cache_key();
        let query = criterion.apply(query, self)?;
        // The cache key names the given criterion instead of the pushed ones...
        let repository = Self {
            criteria: vec![Pushed::new(Named(key))],
            skip_criteria: false,
            ..self.clone()
        };
        repository
            .cached_list(CacheMethod::GetByCriteria, &query, query.get())
            .await
    }

    /// The first model that meets `condition`, or a new model of `values` and the condition's
    /// `column = value` comparisons, the PHP package's `firstOrCreate`. The lookup applies the
    /// criteria and the scope.
    ///
    /// The lookup needs a condition, as a model's own `first_or_create` does, so an optional
    /// one, such as `Post::slug.eq_if_some(slug)`, doesn't compile here.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion, of the queries or of the insert.
    pub async fn first_or_create(
        &self,
        condition: impl Into<Condition>,
        values: impl IntoCreate<M>,
    ) -> laravel::Result<M> {
        let condition = condition.into();
        if let Some(model) = self.query()?.filter(condition.clone()).first().await? {
            return Ok(model);
        }
        match internals::first_or_create(condition, values).await? {
            FoundOrCreated::Found(model) => Ok(model),
            FoundOrCreated::Created(model) => {
                self.clean(Write::Create).await?;
                Ok(model)
            }
        }
    }

    /// The first model that meets `condition`, or the create of a new model of `values`, which
    /// hasn't run, the PHP package's `firstOrNew`. Await the create to insert the row; you may
    /// set more columns on it first. Unlike `first_or_create`, it doesn't copy the condition's
    /// comparisons into the create, so `values` sets every column the row needs.
    ///
    /// The lookup needs a condition, as `first_or_create` does.
    ///
    /// # Errors
    ///
    /// Returns the error of a criterion or of the query.
    pub async fn first_or_new(
        &self,
        condition: impl Into<Condition>,
        values: impl Fill<M>,
    ) -> laravel::Result<FirstOrNew<M>> {
        match self.query()?.filter(condition.into()).first().await? {
            Some(model) => Ok(FirstOrNew::Found(model)),
            None => Ok(FirstOrNew::New(internals::create_builder(values))),
        }
    }

    /// Runs a read of a list through the cache.
    async fn cached_list(
        &self,
        method: CacheMethod,
        query: &Builder<M>,
        read: impl Future<Output = laravel::Result<Vec<M>>>,
    ) -> laravel::Result<Vec<M>> {
        let config = cache::config();
        let key = self.cache_key(&config, method, query, "").await?;

        if let Some((store, key)) = &key
            && let Some(cached) = store.get::<Value>(key).await?
            && let Some(decode) = self.decode
            && let Ok(models) = decode(cached)
        {
            return Ok(models);
        }

        let models = read.await?;

        if let Some((store, key)) = key {
            store.put(&key, &models, self.cache_ttl(&config)).await?;
        }

        Ok(models)
    }

    /// The store and key of a read of `method`, or `None` when the read isn't cached.
    async fn cache_key(
        &self,
        config: &RepositoryConfig,
        method: CacheMethod,
        query: &Builder<M>,
        extra: &str,
    ) -> laravel::Result<Option<(laravel::cache::Repository, String)>> {
        if !self.caches(config, method) {
            return Ok(None);
        }
        let Some(material) = self.cache_material(query, extra)? else {
            return Ok(None);
        };
        let store = cache::store(&config.cache)?;
        let generation = cache::generation(&store, M::META.name).await?;
        let key = cache::key(&self.name, method.name(), &generation, &material);

        Ok(Some((store, key)))
    }

    /// Whether a read of `method` goes through the cache.
    fn caches(&self, config: &RepositoryConfig, method: CacheMethod) -> bool {
        if self.decode.is_none() || self.skip_cache || !config.cache.enabled {
            return false;
        }
        let only = self.cache_only.as_deref().or(config.cache.only.as_deref());
        let except = self
            .cache_except
            .as_deref()
            .or(config.cache.except.as_deref());
        if !allowed(method, only, except) {
            return false;
        }
        // `?skipCache=true` skips the cache, as in the PHP package...
        !crate::query::truthy(&crate::query::current(), &config.cache.skip_param)
    }

    /// What decides a read's models: the SQL and its bindings, the relations it loads, and the
    /// criteria's keys. `None` when a clause can't be named.
    fn cache_material(&self, query: &Builder<M>, extra: &str) -> laravel::Result<Option<String>> {
        let sql = query.to_sql()?;
        let mut material = format!("{}\n{:?}\n{extra}", sql.text(), sql.bindings());
        for clause in &self.clauses {
            match &clause.key {
                Some(key) => {
                    material.push('\n');
                    material.push_str(key);
                }
                None => return Ok(None),
            }
        }
        if !self.skip_criteria {
            for pushed in &self.criteria {
                material.push('\n');
                material.push_str(&pushed.criterion().cache_key());
            }
        }
        if let Some((_, name)) = &self.scope {
            material.push_str("\nscope:");
            material.push_str(name);
        }
        Ok(Some(material))
    }

    fn cache_ttl(&self, config: &RepositoryConfig) -> laravel::time::Span {
        let minutes = self.cache_minutes.unwrap_or(config.cache.minutes).max(1);
        i64::try_from(minutes).unwrap_or(i64::MAX / 60).minutes()
    }

    /// Clears the cached reads of the repository's model, as a write through the repository does.
    ///
    /// # Errors
    ///
    /// Returns the error of the cache store.
    pub async fn clear_cache(&self) -> laravel::Result<()> {
        let config = cache::config();
        cache::clear(&cache::store(&config.cache)?, M::META.name).await
    }

    /// Clears the cache after a write, as the configuration's `clean` settings say.
    async fn clean(&self, write: Write) -> laravel::Result<()> {
        let config = cache::config();
        let clean = config.cache.clean;
        let wanted = match write {
            Write::Create => clean.on_create,
            Write::Update => clean.on_update,
            Write::Delete => clean.on_delete,
        };
        if config.cache.enabled && clean.enabled && wanted {
            cache::clear(&cache::store(&config.cache)?, M::META.name).await?;
        }
        Ok(())
    }
}

/// A criterion that only names another one in cache keys, for `get_by_criteria`.
struct Named(String);

impl<M: Model> Criterion<M> for Named {
    fn apply(&self, query: Builder<M>, _: &Repository<M>) -> laravel::Result<Builder<M>> {
        Ok(query)
    }

    fn cache_key(&self) -> String {
        self.0.clone()
    }
}

#[derive(Clone, Copy)]
enum Write {
    Create,
    Update,
    Delete,
}

/// Writes.
impl<M: Model + Serialize> Repository<M> {
    /// Inserts a model from `input`, the PHP package's `create`.
    ///
    /// The validator checks the input first, as JSON, so `input` is a fill struct that also
    /// derives `Serialize`. The repository dispatches `RepositoryEntityCreating` with the input,
    /// creates the model (which runs the model's `creating` hook and dispatches its `Created`
    /// event), dispatches `RepositoryEntityCreated` and clears the model's cached reads.
    ///
    /// # Errors
    ///
    /// Returns the validation error, which answers `422`, or the error of a listener or of the
    /// insert.
    pub async fn create<I: Fill<M> + Serialize>(&self, input: I) -> laravel::Result<M> {
        let attributes = attributes(&input)?;
        if let Some(validator) = &self.validator {
            validator
                .rules(Action::Create)
                .validate(&attributes)
                .await?;
        }
        laravel::event::dispatch(RepositoryEntityCreating::<M>::new(
            self.name.to_string(),
            attributes,
        ))
        .await?;

        let model = internals::create(input).await?;

        laravel::event::dispatch(RepositoryEntityCreated {
            repository: self.name.to_string(),
            model: model.clone(),
        })
        .await?;
        self.clean(Write::Create).await?;

        Ok(model)
    }

    /// Updates the model with the key `id` from `input`, the PHP package's `update`.
    ///
    /// The validator checks the input with the update rules, which get the key. The lookup
    /// applies the scope but not the criteria, as in the PHP package, and answers `404` when no
    /// model has the key. The repository dispatches `RepositoryEntityUpdating` with the model as
    /// it was, updates it (which runs the model's `updating` hook and dispatches its `Updated`
    /// event), dispatches `RepositoryEntityUpdated` and clears the model's cached reads.
    ///
    /// # Errors
    ///
    /// Returns the validation error, `ModelNotFound`, or the error of a listener or of the
    /// update.
    pub async fn update<I: Fill<M> + Serialize>(
        &self,
        input: I,
        id: impl Into<M::Key>,
    ) -> laravel::Result<M> {
        let id = id.into();
        let attributes = attributes(&input)?;
        if let Some(validator) = &self.validator {
            validator
                .rules(Action::Update(&id))
                .validate(&attributes)
                .await?;
        }

        let mut model = Self::find_in(self.scoped(), &id).await?;
        laravel::event::dispatch(RepositoryEntityUpdating {
            repository: self.name.to_string(),
            model: model.clone(),
        })
        .await?;

        internals::update(&mut model, input).await?;

        laravel::event::dispatch(RepositoryEntityUpdated {
            repository: self.name.to_string(),
            model: model.clone(),
        })
        .await?;
        self.clean(Write::Update).await?;

        Ok(model)
    }

    /// Updates the first model that meets `condition` with `values`, or creates one from them
    /// and the condition's `column = value` comparisons, the PHP package's `updateOrCreate`.
    ///
    /// The validator checks `values` with the create rules, as in the PHP package. The
    /// repository dispatches `RepositoryEntityCreating` first, then `RepositoryEntityCreated` when
    /// it created the model or `RepositoryEntityUpdated` when it updated one. (The PHP package
    /// dispatches `RepositoryEntityUpdated` either way.)
    ///
    /// The lookup needs a condition, as a model's own `update_or_create` does, so an optional
    /// one doesn't compile here.
    ///
    /// # Errors
    ///
    /// Returns the validation error, or the error of a listener or of the write.
    pub async fn update_or_create<I: Fill<M> + Serialize>(
        &self,
        condition: impl Into<Condition>,
        values: I,
    ) -> laravel::Result<M> {
        let attributes = attributes(&values)?;
        if let Some(validator) = &self.validator {
            validator
                .rules(Action::Create)
                .validate(&attributes)
                .await?;
        }
        laravel::event::dispatch(RepositoryEntityCreating::<M>::new(
            self.name.to_string(),
            attributes,
        ))
        .await?;

        match internals::update_or_create(condition.into(), values).await? {
            FoundOrCreated::Created(model) => {
                laravel::event::dispatch(RepositoryEntityCreated {
                    repository: self.name.to_string(),
                    model: model.clone(),
                })
                .await?;
                self.clean(Write::Create).await?;
                Ok(model)
            }
            FoundOrCreated::Found(model) => {
                laravel::event::dispatch(RepositoryEntityUpdated {
                    repository: self.name.to_string(),
                    model: model.clone(),
                })
                .await?;
                self.clean(Write::Update).await?;
                Ok(model)
            }
        }
    }

    /// Deletes the model with the key `id`, the PHP package's `delete`.
    ///
    /// The lookup applies the criteria and the scope, as the PHP package's `find` does, and
    /// answers `404` when no model matches. The repository dispatches `RepositoryEntityDeleting`,
    /// deletes the model (which runs the model's `deleting` hook and dispatches its `Deleted`
    /// event), dispatches `RepositoryEntityDeleted` and clears the model's cached reads.
    ///
    /// # Errors
    ///
    /// Returns `ModelNotFound`, or the error of a criterion, a listener or the delete.
    pub async fn delete(&self, id: impl Into<M::Key>) -> laravel::Result<()> {
        let id = id.into();
        let model = Self::find_in(self.query()?, &id).await?;
        laravel::event::dispatch(RepositoryEntityDeleting {
            repository: self.name.to_string(),
            model: Some(model.clone()),
        })
        .await?;

        internals::delete(model.clone()).await?;

        laravel::event::dispatch(RepositoryEntityDeleted {
            repository: self.name.to_string(),
            model: Some(model),
            deleted: 1,
        })
        .await?;
        self.clean(Write::Delete).await
    }

    /// Deletes the models that meet `condition` with one statement, the PHP package's
    /// `deleteWhere`, and returns how many it deleted.
    ///
    /// The statement applies the scope but not the criteria, as in the PHP package. It runs no
    /// model hooks and dispatches no model events, as a query's `delete` doesn't; the repository
    /// still dispatches `RepositoryEntityDeleting` and `RepositoryEntityDeleted`, without a model.
    ///
    /// A condition that isn't there, such as `Post::user_id.eq_if_some(None::<i64>)`, leaves the
    /// statement without a filter, as it leaves a query: every model in the scope is deleted.
    ///
    /// # Errors
    ///
    /// Returns the error of a listener or of the delete.
    pub async fn delete_where(&self, condition: impl IntoCondition) -> laravel::Result<u64> {
        let query = self.scoped().filter(condition);
        laravel::event::dispatch(RepositoryEntityDeleting::<M> {
            repository: self.name.to_string(),
            model: None,
        })
        .await?;

        let deleted = query.delete().await?;

        laravel::event::dispatch(RepositoryEntityDeleted::<M> {
            repository: self.name.to_string(),
            model: None,
            deleted,
        })
        .await?;
        self.clean(Write::Delete).await?;

        Ok(deleted)
    }

    /// Makes the related models of the model with the key `id` through the many-to-many
    /// `relation` exactly `related`, the PHP package's `sync`: it attaches the missing ones and
    /// detaches the others.
    ///
    /// ```no_run
    /// # use laravel::model::{BelongsToMany, model};
    /// # use laravel_repositories::Repository;
    /// # #[model] pub struct Tag { pub id: i64 }
    /// # #[model] pub struct Post { pub id: i64, #[belongs_to_many] pub tags: BelongsToMany<Tag> }
    /// # async fn example(posts: Repository<Post>) -> laravel::Result<()> {
    /// let changes = posts.sync(1, Post::tags, [2, 3]).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns `ModelNotFound`, or the error of a criterion or of the writes.
    pub async fn sync<N, J, K>(
        &self,
        id: impl Into<M::Key>,
        relation: impl Fn(&M) -> ManyToMany<M, N, J>,
        related: K,
    ) -> laravel::Result<SyncChanges<N::Key>>
    where
        N: Model,
        J: JoinItem<N>,
        K: IntoKeys<N, J::Values>,
    {
        let model = Self::find_in(self.query()?, &id.into()).await?;
        let changes = relation(&model).sync(related).await?;
        self.clean(Write::Update).await?;
        Ok(changes)
    }

    /// Attaches the models with the keys `related` through `relation` that aren't attached yet,
    /// and detaches none, the PHP package's `syncWithoutDetaching`.
    ///
    /// # Errors
    ///
    /// Returns `ModelNotFound`, or the error of a criterion or of the writes.
    pub async fn sync_without_detaching<N, J>(
        &self,
        id: impl Into<M::Key>,
        relation: impl Fn(&M) -> ManyToMany<M, N, J>,
        related: impl IntoIterator<Item = N::Key>,
    ) -> laravel::Result<SyncChanges<N::Key>>
    where
        N: Model,
        J: JoinItem<N>,
        N::Key: IntoKeys<N, J::Values>,
    {
        let model = Self::find_in(self.query()?, &id.into()).await?;
        let relation = relation(&model);
        let linked = relation.clone().query().pluck(N::META.key).await?;
        let mut attached = Vec::new();
        for key in related {
            if !linked.contains(&key) && !attached.contains(&key) {
                attached.push(key);
            }
        }
        for key in &attached {
            relation.attach(key.clone()).await?;
        }
        self.clean(Write::Update).await?;
        Ok(SyncChanges {
            attached,
            detached: Vec::new(),
            updated: Vec::new(),
        })
    }
}

/// Presenting.
impl<M: Model + Serialize> Repository<M> {
    /// Turns `data` into JSON: a model, a `Vec` or slice of models, or a page of them.
    ///
    /// With a [`presenter`](Self::presenter), and unless
    /// [`skip_presenter`](Self::skip_presenter) holds, the presenter's transformer turns each
    /// model into JSON, wrapped as the PHP package's Fractal presenter wraps it: `{"data": ..}`,
    /// and `"meta": {"pagination": ..}` for a page. Without one, each model is its own JSON, and
    /// a page is the framework's paginator JSON.
    ///
    /// `RequestCriteria`'s `filter` parameter and [`visible`](Self::visible) keep only the fields
    /// they name, and [`hidden`](Self::hidden) leaves out the ones it names. The `include`
    /// parameter and [`includes`](Self::includes) ask the presenter for includes.
    ///
    /// The PHP package's reads return the presenter's output. Here reads return models, which
    /// you may still change, and `present` makes the JSON when you're ready.
    ///
    /// # Errors
    ///
    /// Returns the error of `RequestCriteria`'s parameters, or of turning a model into JSON.
    pub fn present<P: Presentable<M> + ?Sized>(&self, data: &P) -> laravel::Result<Value> {
        let config = cache::config();
        let mut options = PresentOptions {
            includes: self.includes.clone(),
            visible: self.visible.clone(),
            hidden: self.hidden.clone(),
            serializer: config.fractal.serializer,
        };
        if !self.skip_criteria {
            for pushed in &self.criteria {
                if let Some(request) = pushed.downcast_ref::<RequestCriteria>() {
                    request.presentation(self, &config, &mut options)?;
                }
            }
        }

        match &self.presenter {
            Some(presenter) if !self.skip_presenter => presenter.present(data.resource(), &options),
            _ => presenter::plain(data.resource(), &options),
        }
    }
}
