//! Models read through common table expressions.

use std::pin::Pin;

use laravel::db::{self, AnyQuery, Builder};
use laravel::model::Model;
use laravel::pagination::Paginator;
use laravel::stream::BoxStream;

use crate::internals;
use crate::query::WithExpressions;

/// Read a model's rows from a common table expression instead of its table.
///
/// `Category::from_expression("tree")` is a query of `Category` that reads the expression `tree`
/// under the name of the model's table, `from "tree" as "categories"`, so the model's typed
/// columns, such as `Category::name`, still name its columns. The expression needs every column
/// of the model.
///
/// ```no_run
/// # use laravel::model::model;
/// # #[model] pub struct Category { pub id: i64, pub parent_id: Option<i64>, pub name: String }
/// # async fn example() -> laravel::Result<()> {
/// use laravel::db::{self, col};
/// use laravel_query_cte::prelude::*;
///
/// let tree = db::union_all([
///     db::table("categories").filter(col("id").eq(1)),
///     db::table("categories")
///         .select(["categories.*"])
///         .join("tree", col("tree.id").eq(col("categories.parent_id"))),
/// ]);
///
/// let categories: Vec<Category> = Category::from_expression("tree")
///     .order_by(Category::name)
///     .with_recursive_expression("tree", tree)
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
pub trait FromExpression: Model {
    /// A query of this model that reads the expression named `name`.
    fn from_expression(name: &str) -> Builder<Self>;
}

impl<M: Model> FromExpression for M {
    fn from_expression(name: &str) -> Builder<Self> {
        let connection = match M::META.connection {
            Some(connection) => db::table(M::META.table).connection(connection),
            None => db::table(M::META.table),
        };
        internals::model_query(&connection, format!("{name} as {}", M::META.table))
    }
}

/// A future that owns everything it needs, so the query that made it may go away first.
type Owned<T> = Pin<Box<dyn Future<Output = laravel::Result<T>> + Send + 'static>>;

/// The methods that run a model query with common table expressions and return its models.
///
/// They select the model's columns as the query builder does, but load no relations: a `with` on
/// the model query doesn't reach them. Load relations into the models afterwards with `load`, as in
/// `categories.load(Category::posts).await?`.
///
/// [`prelude`](crate::prelude) brings the trait into scope.
pub trait ReturnsModels<M> {
    /// Run the query and return every model.
    ///
    /// # Errors
    ///
    /// Fails when the statement can't be written, the query fails, or a row can't be read into
    /// the model.
    fn get(&self) -> Pin<Box<dyn Future<Output = laravel::Result<Vec<M>>> + Send + 'static>>;

    /// Run the query and return the first model, or `None` when there's none.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    fn first(&self) -> Pin<Box<dyn Future<Output = laravel::Result<Option<M>>> + Send + 'static>>;

    /// Stream the models from one query, without loading them all into memory.
    fn cursor(&self) -> BoxStream<'static, laravel::Result<M>>;

    /// Count the models, then fetch the page of `per_page` models that the current request's
    /// `page` query parameter asks for.
    ///
    /// # Errors
    ///
    /// Fails as [`WithExpressions::count`] and [`get`](Self::get) do.
    fn paginate(
        &self,
        per_page: u64,
    ) -> Pin<Box<dyn Future<Output = laravel::Result<Paginator<M>>> + Send + 'static>>;
}

impl<M: Model> ReturnsModels<M> for WithExpressions<M> {
    #[track_caller]
    fn get(&self) -> Owned<Vec<M>> {
        let query = self.select_models(self.query());
        Box::pin(async move { query?.select_as::<M>().await })
    }

    #[track_caller]
    fn first(&self) -> Owned<Option<M>> {
        let query = self.select_models(&self.query().clone().limit(1));
        Box::pin(async move { query?.select_one_as::<M>().await })
    }

    #[track_caller]
    fn cursor(&self) -> BoxStream<'static, laravel::Result<M>> {
        match self.select_models(self.query()) {
            Ok(query) => query.cursor_as::<M>(),
            Err(error) => Box::pin(laravel::stream::once(async move { Err(error) })),
        }
    }

    #[track_caller]
    fn paginate(&self, per_page: u64) -> Owned<Paginator<M>> {
        let per_page = per_page.max(1);
        let page = laravel::pagination::current_page();
        let offset = page.saturating_sub(1).saturating_mul(per_page);
        let total = self.count();
        let items = self.select_models(&self.query().clone().offset(offset).limit(per_page));
        Box::pin(async move {
            let total = total.await?;
            let items = if offset < total {
                items?.select_as::<M>().await?
            } else {
                Vec::new()
            };
            Ok(Paginator::new(items, total, per_page, page))
        })
    }
}

impl<M: Model> WithExpressions<M> {
    /// The raw query that reads `main`, a version of this query, with the model's columns first.
    #[track_caller]
    fn select_models(&self, main: &Builder<M>) -> laravel::Result<AnyQuery<'static>> {
        self.statement(self.select_statement(main, Some(M::META.table)), true)
    }
}
