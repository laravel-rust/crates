//! Presenters and transformers, the counterpart of the PHP package's Fractal presenters.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use laravel::model::Model;
use laravel::pagination::{Paginator, SimplePaginator};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::Error;

/// How many levels of nested includes a request may ask for, as in Fractal.
const RECURSION_LIMIT: usize = 10;

/// How presented results are wrapped, the counterpart of Fractal's serializers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Serializer {
    /// Fractal's `DataArraySerializer`, the PHP package's default: an item is `{"data": {..}}`,
    /// a list `{"data": [..]}`, and an include is wrapped the same way.
    #[default]
    DataArray,
    /// Fractal's `ArraySerializer`: an item is the object itself, a list `{"data": [..]}`.
    Array,
}

impl FromStr for Serializer {
    type Err = Error;

    /// Reads `data_array` or `array`, or Fractal's class names `DataArraySerializer` and
    /// `ArraySerializer`.
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let wanted = name
            .trim()
            .rsplit('\\')
            .next()
            .unwrap_or("")
            .replace('_', "")
            .to_ascii_lowercase();
        match wanted.trim_end_matches("serializer") {
            "dataarray" => Ok(Self::DataArray),
            "array" => Ok(Self::Array),
            _ => Err(Error::InvalidSetting {
                setting: "REPOSITORY_FRACTAL_SERIALIZER",
                problem: format!("`{name}` isn't a serializer; use data_array or array"),
            }),
        }
    }
}

impl Serializer {
    fn item(self, data: Value) -> Value {
        match self {
            Self::DataArray => json!({ "data": data }),
            Self::Array => data,
        }
    }

    fn collection(self, data: Vec<Value>) -> Value {
        json!({ "data": data })
    }

    fn null(self) -> Value {
        match self {
            Self::DataArray => json!({ "data": [] }),
            Self::Array => json!([]),
        }
    }
}

/// What a presenter presents: one model, a list, or a page of models, the counterpart of
/// Fractal's resources.
#[derive(Debug)]
#[non_exhaustive]
pub enum Resource<'a, M> {
    /// One model.
    Item(&'a M),
    /// A list of models.
    Collection(&'a [M]),
    /// A page from `paginate`, with the totals.
    Paginated(&'a Paginator<M>),
    /// A page from `simple_paginate`.
    SimplePaginated(&'a SimplePaginator<M>),
}

impl<M> Clone for Resource<'_, M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M> Copy for Resource<'_, M> {}

/// A value a repository can present: a model, a `Vec` or slice of models, or a page of them.
pub trait Presentable<M> {
    /// The value as a resource.
    fn resource(&self) -> Resource<'_, M>;
}

impl<M: Model> Presentable<M> for M {
    fn resource(&self) -> Resource<'_, M> {
        Resource::Item(self)
    }
}

impl<M: Model> Presentable<M> for Vec<M> {
    fn resource(&self) -> Resource<'_, M> {
        Resource::Collection(self)
    }
}

impl<M: Model> Presentable<M> for [M] {
    fn resource(&self) -> Resource<'_, M> {
        Resource::Collection(self)
    }
}

impl<M: Model> Presentable<M> for Paginator<M> {
    fn resource(&self) -> Resource<'_, M> {
        Resource::Paginated(self)
    }
}

impl<M: Model> Presentable<M> for SimplePaginator<M> {
    fn resource(&self) -> Resource<'_, M> {
        Resource::SimplePaginated(self)
    }
}

/// What a presentation shows besides the data: the includes a client asked for and the fields
/// the results keep.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresentOptions {
    /// The includes asked for, such as `["author", "comments.author"]`.
    pub includes: Vec<String>,
    /// The only fields each result keeps, when set: `filter` and `visible`.
    pub visible: Option<Vec<String>>,
    /// The fields each result leaves out: `hidden`.
    pub hidden: Vec<String>,
    /// How the results are wrapped.
    pub serializer: Serializer,
}

/// Turns results into JSON, the counterpart of the PHP package's `PresenterInterface`.
///
/// Implement [`FractalPresenter`] instead to present with a [`Transformer`], which is what the
/// PHP package's presenters do.
pub trait Presenter<M>: Send + Sync + 'static {
    /// Presents `data`.
    ///
    /// # Errors
    ///
    /// Returns an error when a model or an include can't be turned into JSON.
    fn present(&self, data: Resource<'_, M>, options: &PresentOptions) -> laravel::Result<Value>;
}

/// A presenter that turns each model into JSON with a [`Transformer`], the counterpart of the
/// PHP package's `FractalPresenter`, which presenters extend.
///
/// ```
/// use laravel::model::model;
/// use laravel_repositories::{FractalPresenter, Transformer};
/// use serde_json::{Value, json};
///
/// #[model]
/// pub struct Post {
///     pub id: i64,
///     pub title: String,
/// }
///
/// pub struct PostTransformer;
///
/// impl Transformer<Post> for PostTransformer {
///     fn transform(&self, post: &Post) -> Value {
///         json!({ "id": post.id, "title": post.title })
///     }
/// }
///
/// pub struct PostPresenter;
///
/// impl FractalPresenter<Post> for PostPresenter {
///     type Transformer = PostTransformer;
///
///     fn transformer(&self) -> PostTransformer {
///         PostTransformer
///     }
/// }
/// ```
pub trait FractalPresenter<M>: Send + Sync + 'static {
    /// The transformer, the PHP presenter's `getTransformer()`.
    type Transformer: Transformer<M>;

    /// Returns the transformer.
    fn transformer(&self) -> Self::Transformer;

    /// The serializer to use instead of the configured one, the PHP presenter's `serializer()`.
    fn serializer(&self) -> Option<Serializer> {
        None
    }
}

impl<M, P> Presenter<M> for P
where
    M: 'static,
    P: FractalPresenter<M>,
{
    fn present(&self, data: Resource<'_, M>, options: &PresentOptions) -> laravel::Result<Value> {
        let transformer = self.transformer();
        let serializer = self.serializer().unwrap_or(options.serializer);
        let requested = requested(&options.includes);
        let scope = Scope {
            serializer,
            requested: &requested,
            path: String::new(),
            depth: 0,
            fields: Some(Fields {
                visible: options.visible.as_deref(),
                hidden: &options.hidden,
            }),
        };

        match data {
            Resource::Item(model) => Ok(serializer.item(scope.transform(model, &transformer)?)),
            Resource::Collection(models) => {
                Ok(serializer.collection(scope.transform_all(models, &transformer)?))
            }
            Resource::Paginated(page) => {
                let mut presented =
                    serializer.collection(scope.transform_all(page.items(), &transformer)?);
                presented["meta"] = json!({ "pagination": pagination(page) });
                Ok(presented)
            }
            Resource::SimplePaginated(page) => {
                let mut presented =
                    serializer.collection(scope.transform_all(page.items(), &transformer)?);
                presented["meta"] = json!({ "pagination": simple_pagination(page) });
                Ok(presented)
            }
        }
    }
}

/// Fractal's pagination block: `total`, `count`, `per_page`, `current_page`, `total_pages` and
/// `links` with `previous` and `next` when there are such pages.
fn pagination<M>(page: &Paginator<M>) -> Value {
    let mut links = Map::new();
    if let Some(previous) = page.previous_page_url() {
        links.insert("previous".to_owned(), Value::String(previous));
    }
    if let Some(next) = page.next_page_url() {
        links.insert("next".to_owned(), Value::String(next));
    }

    json!({
        "total": page.total(),
        "count": page.items().len(),
        "per_page": page.per_page(),
        "current_page": page.current_page(),
        "total_pages": page.last_page(),
        "links": links,
    })
}

/// The pagination block of a simple page, which knows no totals: Fractal's block without
/// `total` and `total_pages`.
fn simple_pagination<M>(page: &SimplePaginator<M>) -> Value {
    let mut links = Map::new();
    if let Some(previous) = page.previous_page_url() {
        links.insert("previous".to_owned(), Value::String(previous));
    }
    if let Some(next) = page.next_page_url() {
        links.insert("next".to_owned(), Value::String(next));
    }

    json!({
        "count": page.items().len(),
        "per_page": page.per_page(),
        "current_page": page.current_page(),
        "links": links,
    })
}

/// The includes asked for, with the parents of nested ones (`comments.author` asks for
/// `comments` too), each cut to the recursion limit, as Fractal's `parseIncludes` does.
fn requested(includes: &[String]) -> BTreeSet<String> {
    let mut requested = BTreeSet::new();
    for include in includes {
        // Fractal reads `comments:limit(5|1)` as the include `comments` with parameters, which
        // this package doesn't pass on.
        let name = include.split(':').next().unwrap_or_default().trim();
        let segments: Vec<&str> = name
            .split('.')
            .map(str::trim)
            .take(RECURSION_LIMIT)
            .collect();
        if segments.iter().any(|segment| segment.is_empty()) {
            continue;
        }
        for end in 1..=segments.len() {
            requested.insert(segments[..end].join("."));
        }
    }
    requested
}

/// Turns models into JSON for a presentation, the counterpart of the PHP package's Fractal
/// transformers (`TransformerAbstract`).
///
/// `transform` returns a model's JSON. A transformer may also offer includes: related data that
/// a client asks for with `?include=author,comments.author`, which `include` builds.
/// `available_includes` lists the includes a client may ask for, and `default_includes` the ones
/// every presentation gets:
///
/// ```
/// use laravel::model::{BelongsTo, model};
/// use laravel_repositories::{Scope, Transformer};
/// use serde_json::{Value, json};
///
/// #[model]
/// pub struct User {
///     pub id: i64,
///     pub name: String,
/// }
///
/// #[model]
/// pub struct Post {
///     pub id: i64,
///     pub user_id: i64,
///     pub title: String,
///
///     #[belongs_to]
///     pub user: BelongsTo<User>,
/// }
///
/// pub struct UserTransformer;
///
/// impl Transformer<User> for UserTransformer {
///     fn transform(&self, user: &User) -> Value {
///         json!({ "id": user.id, "name": user.name })
///     }
/// }
///
/// pub struct PostTransformer;
///
/// impl Transformer<Post> for PostTransformer {
///     fn transform(&self, post: &Post) -> Value {
///         json!({ "id": post.id, "title": post.title })
///     }
///
///     fn available_includes(&self) -> &[&'static str] {
///         &["author"]
///     }
///
///     fn include(&self, name: &str, post: &Post, scope: &Scope<'_>) -> laravel::Result<Option<Value>> {
///         match (name, post.user.try_loaded()) {
///             ("author", Some(user)) => Ok(Some(scope.item(user, &UserTransformer)?)),
///             _ => Ok(None),
///         }
///     }
/// }
/// ```
///
/// Relations are never loaded behind your back in Laravel Rust, so `include` reads relations that
/// the query loaded (with `with`, or `?with=` through `RequestCriteria`), and leaves an include
/// out, by returning `None`, when its relation isn't loaded.
pub trait Transformer<M>: Send + Sync + 'static {
    /// Turns `model` into JSON.
    fn transform(&self, model: &M) -> Value;

    /// The includes a client may ask for, Fractal's `$availableIncludes`.
    fn available_includes(&self) -> &[&'static str] {
        &[]
    }

    /// The includes every presentation gets, Fractal's `$defaultIncludes`.
    fn default_includes(&self) -> &[&'static str] {
        &[]
    }

    /// Builds the include `name` of `model`, Fractal's `include{Name}` methods. Build the value
    /// with `scope`'s [`item`](Scope::item), [`collection`](Scope::collection) or
    /// [`null`](Scope::null), so that it is wrapped like the rest of the presentation and gets
    /// its own nested includes. Return `None` to leave the include out.
    ///
    /// # Errors
    ///
    /// Returns an error when the include can't be built.
    fn include(&self, name: &str, model: &M, scope: &Scope<'_>) -> laravel::Result<Option<Value>> {
        let _ = (name, model, scope);
        Ok(None)
    }
}

/// The transformer of models that implement [`Transformable`], the counterpart of the PHP
/// package's `ModelTransformer`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModelTransformer;

impl<M: Transformable + Send + Sync + 'static> Transformer<M> for ModelTransformer {
    fn transform(&self, model: &M) -> Value {
        model.transform()
    }
}

/// The presenter of models that implement [`Transformable`], the counterpart of the PHP
/// package's `ModelFractalPresenter`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModelPresenter;

impl<M: Transformable + Send + Sync + 'static> FractalPresenter<M> for ModelPresenter {
    type Transformer = ModelTransformer;

    fn transformer(&self) -> ModelTransformer {
        ModelTransformer
    }
}

/// A model that turns itself into JSON for [`ModelPresenter`], the counterpart of the PHP
/// package's `Transformable` interface. The default serializes the model, as the PHP package's
/// `TransformableTrait` returns `toArray()`.
///
/// ```
/// use laravel::model::model;
/// use laravel_repositories::Transformable;
///
/// #[model]
/// pub struct Post {
///     pub id: i64,
///     pub title: String,
/// }
///
/// impl Transformable for Post {}
/// ```
pub trait Transformable: Serialize {
    /// The model as JSON.
    fn transform(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// The fields the top level of a presentation keeps.
#[derive(Clone, Copy)]
struct Fields<'a> {
    visible: Option<&'a [String]>,
    hidden: &'a [String],
}

impl Fields<'_> {
    fn apply(self, data: &mut Value) {
        let Value::Object(object) = data else {
            return;
        };
        object.retain(|key, _| {
            let visible = self
                .visible
                .is_none_or(|visible| visible.iter().any(|name| name == key));
            visible && !self.hidden.iter().any(|name| name == key)
        });
    }
}

/// Where a transformer is in a presentation: which includes were asked for below this point and
/// how values are wrapped. A [`Transformer::include`] builds its value with it.
pub struct Scope<'a> {
    serializer: Serializer,
    requested: &'a BTreeSet<String>,
    /// The include this scope is for, such as `comments.author`, or empty at the top.
    path: String,
    depth: usize,
    /// The fields the top level keeps, which nested includes don't apply.
    fields: Option<Fields<'a>>,
}

impl fmt::Debug for Scope<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Scope")
            .field("serializer", &self.serializer)
            .field("path", &self.path)
            .field("requested", &self.requested)
            .finish()
    }
}

impl<'a> Scope<'a> {
    /// The include this scope is for, such as `comments.author`, or `""` at the top.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Whether the client asked for the include `name` below this scope.
    #[must_use]
    pub fn is_requested(&self, name: &str) -> bool {
        self.requested.contains(&self.identifier(name))
    }

    /// Presents one value as an include, with `transformer` and its own includes.
    ///
    /// # Errors
    ///
    /// Returns an error when one of the value's includes fails.
    pub fn item<N, T: Transformer<N>>(&self, value: &N, transformer: &T) -> laravel::Result<Value> {
        Ok(self.serializer.item(self.transform(value, transformer)?))
    }

    /// Presents a list of values as an include, with `transformer` and their own includes.
    ///
    /// # Errors
    ///
    /// Returns an error when one of the values' includes fails.
    pub fn collection<'v, N: 'v, T: Transformer<N>>(
        &self,
        values: impl IntoIterator<Item = &'v N>,
        transformer: &T,
    ) -> laravel::Result<Value> {
        let values = values
            .into_iter()
            .map(|value| self.transform(value, transformer))
            .collect::<laravel::Result<Vec<_>>>()?;
        Ok(self.serializer.collection(values))
    }

    /// An include without a value, such as a post without an author, Fractal's `null()`.
    #[must_use]
    pub fn null(&self) -> Value {
        self.serializer.null()
    }

    fn identifier(&self, name: &str) -> String {
        if self.path.is_empty() {
            name.to_owned()
        } else {
            format!("{}.{name}", self.path)
        }
    }

    fn child(&self, name: &str) -> Scope<'a> {
        Scope {
            serializer: self.serializer,
            requested: self.requested,
            path: self.identifier(name),
            depth: self.depth + 1,
            fields: None,
        }
    }

    fn transform_all<N, T: Transformer<N>>(
        &self,
        values: &[N],
        transformer: &T,
    ) -> laravel::Result<Vec<Value>> {
        values
            .iter()
            .map(|value| self.transform(value, transformer))
            .collect()
    }

    /// Transforms `value` and adds its default includes and the requested ones it offers.
    fn transform<N, T: Transformer<N>>(
        &self,
        value: &N,
        transformer: &T,
    ) -> laravel::Result<Value> {
        let mut data = transformer.transform(value);
        if let Some(fields) = self.fields {
            fields.apply(&mut data);
        }
        if self.depth >= RECURSION_LIMIT || !data.is_object() {
            return Ok(data);
        }

        let mut names: Vec<&str> = transformer.default_includes().to_vec();
        for name in transformer.available_includes() {
            if self.is_requested(name) && !names.contains(name) {
                names.push(name);
            }
        }

        for name in names {
            if let Some(included) = transformer.include(name, value, &self.child(name))?
                && let Value::Object(object) = &mut data
            {
                object.insert(name.to_owned(), included);
            }
        }

        Ok(data)
    }
}

/// Presents `data` without a presenter: each model as it serializes, keeping its relations and
/// counts, with `visible` and `hidden` applied to its columns. A page keeps the framework's
/// paginator JSON.
pub(crate) fn plain<M: Model + Serialize>(
    data: Resource<'_, M>,
    options: &PresentOptions,
) -> laravel::Result<Value> {
    let columns: Vec<&str> = M::META
        .columns
        .iter()
        .flat_map(|column| [column.name, column.field])
        .collect();
    let model = |model: &M| -> laravel::Result<Value> {
        let mut value = serde_json::to_value(model)?;
        if let Value::Object(object) = &mut value {
            object.retain(|key, _| {
                if !columns.contains(&key.as_str()) {
                    return true;
                }
                let visible = options
                    .visible
                    .as_ref()
                    .is_none_or(|visible| visible.iter().any(|name| name == key));
                visible && !options.hidden.iter().any(|name| name == key)
            });
        }
        Ok(value)
    };

    match data {
        Resource::Item(item) => model(item),
        Resource::Collection(items) => Ok(Value::Array(
            items.iter().map(model).collect::<laravel::Result<_>>()?,
        )),
        Resource::Paginated(page) => page_with(serde_json::to_value(page)?, page.items(), model),
        Resource::SimplePaginated(page) => {
            page_with(serde_json::to_value(page)?, page.items(), model)
        }
    }
}

/// A paginator's JSON with each item of its `data` replaced by `model` of the item.
fn page_with<M>(
    mut presented: Value,
    items: &[M],
    model: impl Fn(&M) -> laravel::Result<Value>,
) -> laravel::Result<Value> {
    if let Some(Value::Array(data)) = presented.get_mut("data") {
        for (item, original) in data.iter_mut().zip(items) {
            *item = model(original)?;
        }
    }
    Ok(presented)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializers_read_php_class_names() {
        assert_eq!(
            "data_array".parse::<Serializer>().unwrap(),
            Serializer::DataArray
        );
        assert_eq!(
            "League\\Fractal\\Serializer\\DataArraySerializer"
                .parse::<Serializer>()
                .unwrap(),
            Serializer::DataArray
        );
        assert_eq!(
            "ArraySerializer".parse::<Serializer>().unwrap(),
            Serializer::Array
        );
        assert!("JsonApiSerializer".parse::<Serializer>().is_err());
    }

    #[test]
    fn nested_includes_ask_for_their_parents() {
        let requested = requested(&[
            "comments.author".to_owned(),
            " tags ".to_owned(),
            "comments:limit(5|1)".to_owned(),
            "..".to_owned(),
        ]);
        assert_eq!(
            requested.into_iter().collect::<Vec<_>>(),
            ["comments", "comments.author", "tags"]
        );
    }

    #[test]
    fn includes_stop_at_the_recursion_limit() {
        let deep = vec!["a"; 40].join(".");
        let requested = requested(&[deep]);
        assert_eq!(requested.len(), RECURSION_LIMIT);
    }

    struct Number;

    impl Transformer<i64> for Number {
        fn transform(&self, value: &i64) -> Value {
            json!({ "value": value })
        }

        fn available_includes(&self) -> &[&'static str] {
            &["double", "self"]
        }

        fn default_includes(&self) -> &[&'static str] {
            &["sign"]
        }

        fn include(
            &self,
            name: &str,
            value: &i64,
            scope: &Scope<'_>,
        ) -> laravel::Result<Option<Value>> {
            Ok(match name {
                "double" => Some(scope.item(&(value * 2), &Number)?),
                "self" => Some(scope.collection([value, value], &Number)?),
                "sign" => Some(json!(value.signum())),
                _ => None,
            })
        }
    }

    fn scope<'a>(serializer: Serializer, requested: &'a BTreeSet<String>) -> Scope<'a> {
        Scope {
            serializer,
            requested,
            path: String::new(),
            depth: 0,
            fields: None,
        }
    }

    #[test]
    fn includes_nest_and_wrap_like_fractal() {
        let requested = requested(&["double.double".to_owned(), "nothing".to_owned()]);
        let data = scope(Serializer::DataArray, &requested)
            .transform(&3, &Number)
            .unwrap();
        assert_eq!(
            data,
            json!({
                "value": 3,
                "sign": 1,
                "double": { "data": { "value": 6, "sign": 1, "double": { "data": { "value": 12, "sign": 1 } } } },
            })
        );

        let data = scope(Serializer::Array, &requested)
            .transform(&3, &Number)
            .unwrap();
        assert_eq!(data["double"]["double"], json!({ "value": 12, "sign": 1 }));
    }

    #[test]
    fn collections_are_wrapped_in_data_by_both_serializers() {
        let requested = requested(&["self".to_owned()]);
        for serializer in [Serializer::DataArray, Serializer::Array] {
            let data = scope(serializer, &requested)
                .transform(&1, &Number)
                .unwrap();
            assert_eq!(data["self"]["data"].as_array().unwrap().len(), 2);
        }
        assert_eq!(Serializer::DataArray.null(), json!({ "data": [] }));
        assert_eq!(Serializer::Array.null(), json!([]));
    }

    #[test]
    fn top_level_fields_are_filtered_before_includes() {
        let requested = requested(&["double".to_owned()]);
        let visible = vec!["sign".to_owned()];
        let scope = Scope {
            fields: Some(Fields {
                visible: Some(&visible),
                hidden: &[],
            }),
            ..scope(Serializer::DataArray, &requested)
        };
        let data = scope.transform(&5, &Number).unwrap();
        assert_eq!(data["value"], Value::Null);
        assert_eq!(data["sign"], json!(1));
        assert_eq!(data["double"]["data"]["value"], json!(10));
    }
}
