//! How a property's or an argument's value travels, chosen by its type: models by their route
//! key, everything else as JSON.
//!
//! The macros call these methods on `&&&&Kind::<T>::new()`. Method lookup tries the most
//! references first, so a list of models, an optional model and a model each find their own
//! layer before the plain JSON one. This only works where `T` is a concrete type, which it is in
//! the code the macros write.

use std::marker::PhantomData;

use laravel::routing::RouteModel;
use laravel::url::RouteParam;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::BoxFuture;
use crate::component::{Args, InputError, InvalidValue, UrlBinding, UrlProperty};
use crate::config::LivewireConfig;
use crate::errors::refused;
use crate::frame::{Frame, Scope};
use crate::pagination::Paginators;
use crate::value::{self, from_value};
use crate::wireable::Wireable;

/// A type that stays on the server and travels as its route key: every `#[model]`.
pub trait WireModel: RouteModel + RouteParam + Serialize {}

impl<T: RouteModel + RouteParam + Serialize> WireModel for T {}

/// The type whose layer a method call picks.
#[derive(Debug)]
pub struct Kind<T>(PhantomData<fn() -> T>);

impl<T> Kind<T> {
    /// The kind of `T`.
    #[must_use]
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T> Default for Kind<T> {
    fn default() -> Self {
        Self::new()
    }
}

fn model_tuple<T: RouteModel>(key: Option<Value>, keys: Option<Vec<Value>>) -> Value {
    let mut meta = Map::new();
    meta.insert(
        "s".to_owned(),
        Value::String(if keys.is_some() { "mdls" } else { "mdl" }.to_owned()),
    );
    meta.insert("class".to_owned(), Value::String(T::PARAMETER.to_owned()));
    if let Some(key) = key {
        meta.insert("key".to_owned(), key);
    }
    if let Some(keys) = keys {
        meta.insert("keys".to_owned(), Value::Array(keys));
    }
    Value::Array(vec![Value::Null, Value::Object(meta)])
}

/// Counts one more model that an update request reads, whether the database or this request's
/// memory answers.
///
/// # Errors
///
/// Fails with a `413` past `LIVEWIRE_MAX_MODEL_LOOKUPS` models in one update request.
fn count_lookup(scope: Option<&std::sync::Arc<Scope>>) -> laravel::Result<()> {
    let Some(scope) = scope.filter(|scope| scope.update) else {
        return Ok(());
    };
    let max = LivewireConfig::current().max_model_lookups;
    if scope.count_lookup() > max {
        return Err(refused(
            413,
            format!("the request reads more than {max} models"),
        ));
    }
    Ok(())
}

/// A key as the request's memory of models names it: the same for `7` and `"7"`.
fn key_text(key: &Value) -> String {
    match key {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn parse_key<T: RouteModel>(key: Value) -> laravel::Result<T::Key> {
    from_value(key).map_err(|_| refused(404, "the model's key doesn't fit its type"))
}

/// The model a property or an argument names by its key. A request reads a model once, until a
/// component's own code runs, which may change it.
async fn find<T: RouteModel>(key: Value) -> laravel::Result<Option<T>> {
    let scope = Scope::current();
    count_lookup(scope.as_ref())?;
    let text = key_text(&key);
    if let Some(found) = scope.as_ref().and_then(|scope| scope.model::<T>(&text)) {
        return Ok(found);
    }
    let model = T::find(parse_key::<T>(key)?).await?;
    if let Some(scope) = &scope {
        scope.remember_model(text, model.clone());
    }
    Ok(model)
}

pub(crate) async fn find_or_404<T: RouteModel>(key: Value) -> laravel::Result<T> {
    find::<T>(key).await?.ok_or_else(|| laravel::abort(404))
}

/// The model with `key` as the database has it now, for a read that a component's own code asks
/// for, such as [`ModelKey::load`](crate::ModelKey::load).
pub(crate) async fn find_now_or_404<T: RouteModel>(key: Value) -> laravel::Result<T> {
    count_lookup(Scope::current().as_ref())?;
    T::find(parse_key::<T>(key)?)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

/// The page request and its route's name for the parameter, when `value` is what the route has
/// for `name` while a full-page component mounts: such a model is found through the route's
/// binding, which keeps scoped bindings and custom keys such as `{post:slug}`. A route may name
/// a property as Rust does, where the browser has another name for it.
fn route_binding(name: &str, value: &Value) -> Option<RouteBinding> {
    let frame = Frame::current()?;
    let fields = crate::registry::Registry::get()
        .find(frame.name)
        .map_or(&[][..], crate::registry::Registration::fields);
    let param = frame
        .state()
        .route_params
        .iter()
        .find(|(param, raw)| {
            (param == name || crate::component::wire_name(fields, param) == name)
                && value.as_str() == Some(raw.as_str())
        })
        .map(|(param, _)| param.clone())?;
    Some((Scope::current()?.request()?, param))
}

/// The page request, and the name its route has for a parameter.
type RouteBinding = (std::sync::Arc<laravel::http::Request>, String);

/// The model `value` names: through the route's binding for a full page's route parameter, or
/// else by its key.
async fn find_named<T: RouteModel>(
    value: Value,
    name: String,
    route: Option<RouteBinding>,
) -> laravel::Result<T> {
    if let Some((request, param)) = route {
        count_lookup(Scope::current().as_ref())?;
        return request.model::<T>(&param).await;
    }
    find_or_404::<T>(key_of(value, &name)?).await
}

/// A model's key as the browser or a template sends it: text or a number, never a whole model.
fn key_of(value: Value, name: &str) -> laravel::Result<Value> {
    match value {
        Value::String(_) | Value::Number(_) => Ok(value),
        _ => Err(laravel::Error::msg(format!(
            "`{name}` holds a model: pass its route key, such as `post.id`, not the model"
        ))),
    }
}

/// A model that isn't in the database, which can't go to the browser: the browser gets a model as
/// its key, and the next request would look for a record that doesn't exist. The component's
/// code adds the property's name, where it dehydrates the property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnsavedModel {
    /// The model's name in routes, such as `post`.
    pub(crate) model: &'static str,
    /// Its place in a list of models, when it is in one.
    pub(crate) index: Option<usize>,
}

impl UnsavedModel {
    /// What to tell the developer, for the property `property`.
    pub(crate) fn message(&self, property: &str) -> String {
        let model = self.model;
        match self.index {
            None => format!(
                "the `{property}` property holds a `{model}` model that isn't in the database (its key is empty or zero). Livewire sends a model to the browser as its key, so the next request couldn't find it: make the property an `Option`, which comes back as `None`, or keep the record's fields in a form struct until it is saved"
            ),
            Some(index) => format!(
                "item {index} of the `{property}` property is a `{model}` model that isn't in the database (its key is empty or zero). Livewire sends models to the browser as their keys, so the next request couldn't find it: save it before it goes in the list, or keep its fields in a form struct until it is saved"
            ),
        }
    }
}

impl std::fmt::Display for UnsavedModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "a `{}` model that isn't in the database can't go to the browser",
            self.model
        )
    }
}

impl std::error::Error for UnsavedModel {}

/// Whether a model's route key says that it isn't in the database: Laravel Rust models have no
/// `exists`, so the key a new record has stands for it. That is an empty key, `0` for a number,
/// the nil UUID or the nil ULID, as they are written. A key of another column, such as a branch
/// code `000` or a slug `-`, names a record like any other.
fn is_unsaved_key(key: &str) -> bool {
    matches!(
        key,
        "" | "0" | "00000000-0000-0000-0000-000000000000" | "00000000000000000000000000"
    )
}

fn unsaved<T: RouteModel>(index: Option<usize>) -> laravel::Error {
    laravel::Error::new(
        500,
        UnsavedModel {
            model: T::PARAMETER,
            index,
        },
    )
}

fn snapshot_key(raw: &Value, field: &str) -> Option<Value> {
    value::meta(raw).and_then(|meta| meta.get(field)).cloned()
}

fn argument_error(name: &str, error: &value::LenientError) -> laravel::Error {
    laravel::abort_with(400, format!("The `{name}` argument doesn't fit: {error}"))
}

/// What a method takes for a model is the model's route key, text or a number. Anything else
/// doesn't fit, a `400`, like any other argument that doesn't fit its type.
fn key_argument(value: &Value, name: &str) -> laravel::Result<()> {
    match value {
        Value::String(_) | Value::Number(_) => Ok(()),
        _ => Err(laravel::abort_with(
            400,
            format!(
                "The `{name}` argument doesn't fit: it holds a model, so pass the model's route key, such as `post.id`"
            ),
        )),
    }
}

/// What a method takes for a list of models is a list of their route keys, or nothing.
fn keys_argument(value: &Value, name: &str) -> laravel::Result<()> {
    match value {
        Value::Null => Ok(()),
        Value::Array(keys) => keys.iter().try_for_each(|key| key_argument(key, name)),
        _ => Err(laravel::abort_with(
            400,
            format!(
                "The `{name}` argument doesn't fit: it holds models, so pass a list of their route keys"
            ),
        )),
    }
}

/// Whether `value` is what the page's route has as the parameter `name` while a full-page
/// component mounts. Such a parameter that doesn't fit its type is no page, a `404`, as a
/// parameter that doesn't parse is for the framework's own handlers.
fn is_route_parameter(name: &str, value: &Value) -> bool {
    Frame::current().is_some_and(|frame| {
        frame
            .state()
            .route_params
            .iter()
            .any(|(param, raw)| param == name && value.as_str() == Some(raw.as_str()))
    })
}

/// Values that travel as JSON.
pub trait PlainKind<T> {
    /// Whether the type is a model.
    fn is_model(&self) -> bool;
    /// The value as the snapshot stores it.
    fn dehydrate(&self, value: &T) -> laravel::Result<Value>;
    /// The value as the template sees it.
    fn template(&self, value: &T) -> laravel::Result<Value>;
    /// The value as JSON, to change part of it.
    fn plain(&self, value: &T) -> laravel::Result<Value>;
    /// The value from the snapshot.
    fn hydrate<'a>(&self, raw: &'a Value) -> BoxFuture<'a, laravel::Result<T>>;
    /// The value from the browser or a template.
    fn read_input(&self, value: Value, name: &str) -> BoxFuture<'static, Result<T, InputError>>;
    /// An argument of a call.
    fn read_arg<'a>(
        &self,
        args: &Args<'a>,
        position: usize,
        name: &str,
    ) -> BoxFuture<'static, laravel::Result<T>>;
}

impl<T: Serialize + DeserializeOwned + Send + 'static> PlainKind<T> for Kind<T> {
    fn is_model(&self) -> bool {
        false
    }

    fn dehydrate(&self, value: &T) -> laravel::Result<Value> {
        Ok(value::dehydrate(serde_json::to_value(value)?))
    }

    fn template(&self, value: &T) -> laravel::Result<Value> {
        Ok(serde_json::to_value(value)?)
    }

    fn plain(&self, value: &T) -> laravel::Result<Value> {
        Ok(serde_json::to_value(value)?)
    }

    fn hydrate<'a>(&self, raw: &'a Value) -> BoxFuture<'a, laravel::Result<T>> {
        let result = from_value(value::extract(raw)).map_err(|_| {
            refused(
                419,
                "the snapshot no longer fits the component's properties",
            )
        });
        Box::pin(std::future::ready(result))
    }

    fn read_input(&self, value: Value, _name: &str) -> BoxFuture<'static, Result<T, InputError>> {
        let result =
            from_value(value).map_err(|error| InputError::Invalid(InvalidValue::new(error)));
        Box::pin(std::future::ready(result))
    }

    fn read_arg<'a>(
        &self,
        args: &Args<'a>,
        position: usize,
        name: &str,
    ) -> BoxFuture<'static, laravel::Result<T>> {
        let value = args.get(position, name).cloned().unwrap_or(Value::Null);
        let from_route = matches!(args, Args::Named(_)) && is_route_parameter(name, &value);
        let result = from_value(value).map_err(|error| {
            if from_route {
                laravel::abort(404)
            } else {
                argument_error(name, &error)
            }
        });
        Box::pin(std::future::ready(result))
    }
}

/// Models, which travel as their route key.
pub trait ModelKind<T> {
    /// Whether the type is a model.
    fn is_model(&self) -> bool;
    /// The model's key as the snapshot stores it.
    fn dehydrate(&self, value: &T) -> laravel::Result<Value>;
    /// The model as the template sees it.
    fn template(&self, value: &T) -> laravel::Result<Value>;
    /// Refused: the browser can't change a model.
    fn plain(&self, value: &T) -> laravel::Result<Value>;
    /// The model, found again by its key.
    fn hydrate<'a>(&self, raw: &'a Value) -> BoxFuture<'a, laravel::Result<T>>;
    /// The model whose key a template passes.
    fn read_input(&self, value: Value, name: &str) -> BoxFuture<'static, Result<T, InputError>>;
    /// The model whose key the browser passes as an argument.
    fn read_arg<'a>(
        &self,
        args: &Args<'a>,
        position: usize,
        name: &str,
    ) -> BoxFuture<'static, laravel::Result<T>>;
}

impl<T: WireModel> ModelKind<T> for &Kind<T> {
    fn is_model(&self) -> bool {
        true
    }

    fn dehydrate(&self, value: &T) -> laravel::Result<Value> {
        let key = value.to_route_param();
        if is_unsaved_key(&key) {
            return Err(unsaved::<T>(None));
        }
        Ok(model_tuple::<T>(Some(Value::String(key)), None))
    }

    fn template(&self, value: &T) -> laravel::Result<Value> {
        Ok(serde_json::to_value(value)?)
    }

    fn plain(&self, _value: &T) -> laravel::Result<Value> {
        Err(refused(
            419,
            "the browser can't change a model's attributes",
        ))
    }

    fn hydrate<'a>(&self, raw: &'a Value) -> BoxFuture<'a, laravel::Result<T>> {
        Box::pin(async move {
            let key = snapshot_key(raw, "key")
                .ok_or_else(|| refused(419, "the snapshot holds no model key"))?;
            find_or_404::<T>(key).await
        })
    }

    fn read_input(&self, value: Value, name: &str) -> BoxFuture<'static, Result<T, InputError>> {
        let route = route_binding(name, &value);
        let name = name.to_owned();
        Box::pin(async move { Ok(find_named::<T>(value, name, route).await?) })
    }

    fn read_arg<'a>(
        &self,
        args: &Args<'a>,
        position: usize,
        name: &str,
    ) -> BoxFuture<'static, laravel::Result<T>> {
        let value = args.get(position, name).cloned().unwrap_or(Value::Null);
        let route = route_binding(name, &value);
        let fits = key_argument(&value, name);
        let name = name.to_owned();
        Box::pin(async move {
            fits?;
            find_named::<T>(value, name, route).await
        })
    }
}

/// An optional model, which travels as its route key when there is one.
pub trait OptionalModelKind<T> {
    /// Whether the type is a model.
    fn is_model(&self) -> bool;
    /// The model's key, if any, as the snapshot stores it.
    fn dehydrate(&self, value: &T) -> laravel::Result<Value>;
    /// The model as the template sees it.
    fn template(&self, value: &T) -> laravel::Result<Value>;
    /// Refused: the browser can't change a model.
    fn plain(&self, value: &T) -> laravel::Result<Value>;
    /// The model, found again by its key.
    fn hydrate<'a>(&self, raw: &'a Value) -> BoxFuture<'a, laravel::Result<T>>;
    /// The model whose key a template passes, or none for `null` or an empty string.
    fn read_input(&self, value: Value, name: &str) -> BoxFuture<'static, Result<T, InputError>>;
    /// The model whose key the browser passes as an argument, or none.
    fn read_arg<'a>(
        &self,
        args: &Args<'a>,
        position: usize,
        name: &str,
    ) -> BoxFuture<'static, laravel::Result<T>>;
}

fn is_empty_key(value: &Value) -> bool {
    value.is_null() || value.as_str() == Some("")
}

impl<T: WireModel> OptionalModelKind<Option<T>> for &&Kind<Option<T>> {
    fn is_model(&self) -> bool {
        true
    }

    fn dehydrate(&self, value: &Option<T>) -> laravel::Result<Value> {
        // A model that isn't in the database travels without a key, as Livewire's ModelSynth
        // sends none for a model that doesn't exist, and the next request has `None` there.
        // (Livewire's has a new, empty model; Laravel Rust models have no `exists` to tell one.)
        Ok(model_tuple::<T>(
            value
                .as_ref()
                .map(|model| model.to_route_param())
                .filter(|key| !is_unsaved_key(key))
                .map(Value::String),
            None,
        ))
    }

    fn template(&self, value: &Option<T>) -> laravel::Result<Value> {
        Ok(serde_json::to_value(value)?)
    }

    fn plain(&self, _value: &Option<T>) -> laravel::Result<Value> {
        Err(refused(
            419,
            "the browser can't change a model's attributes",
        ))
    }

    fn hydrate<'a>(&self, raw: &'a Value) -> BoxFuture<'a, laravel::Result<Option<T>>> {
        Box::pin(async move {
            match snapshot_key(raw, "key") {
                Some(key) => find_or_404::<T>(key).await.map(Some),
                None => Ok(None),
            }
        })
    }

    fn read_input(
        &self,
        value: Value,
        name: &str,
    ) -> BoxFuture<'static, Result<Option<T>, InputError>> {
        let route = route_binding(name, &value);
        let name = name.to_owned();
        Box::pin(async move {
            if is_empty_key(&value) {
                return Ok(None);
            }
            Ok(Some(find_named::<T>(value, name, route).await?))
        })
    }

    fn read_arg<'a>(
        &self,
        args: &Args<'a>,
        position: usize,
        name: &str,
    ) -> BoxFuture<'static, laravel::Result<Option<T>>> {
        let value = args.get(position, name).cloned().unwrap_or(Value::Null);
        let route = route_binding(name, &value);
        let name = name.to_owned();
        Box::pin(async move {
            if is_empty_key(&value) {
                return Ok(None);
            }
            key_argument(&value, &name)?;
            find_named::<T>(value, name, route).await.map(Some)
        })
    }
}

/// A list of models, which travels as their route keys.
pub trait ModelListKind<T> {
    /// Whether the type is a model.
    fn is_model(&self) -> bool;
    /// The models' keys as the snapshot stores them.
    fn dehydrate(&self, value: &T) -> laravel::Result<Value>;
    /// The models as the template sees them.
    fn template(&self, value: &T) -> laravel::Result<Value>;
    /// Refused: the browser can't change a model.
    fn plain(&self, value: &T) -> laravel::Result<Value>;
    /// The models found again by their keys; models that are gone are left out.
    fn hydrate<'a>(&self, raw: &'a Value) -> BoxFuture<'a, laravel::Result<T>>;
    /// The models whose keys a template passes.
    fn read_input(&self, value: Value, name: &str) -> BoxFuture<'static, Result<T, InputError>>;
    /// The models whose keys the browser passes as an argument.
    fn read_arg<'a>(
        &self,
        args: &Args<'a>,
        position: usize,
        name: &str,
    ) -> BoxFuture<'static, laravel::Result<T>>;
}

/// The models of `keys`, in their order, without those that are gone. A key that comes again is
/// looked up once.
async fn find_all<T: RouteModel>(keys: Vec<Value>) -> laravel::Result<Vec<T>> {
    let mut found: std::collections::HashMap<String, Option<T>> = std::collections::HashMap::new();
    let mut models = Vec::with_capacity(keys.len());
    for key in keys {
        let text = key.to_string();
        if !found.contains_key(&text) {
            let model = find::<T>(key).await?;
            found.insert(text.clone(), model);
        }
        if let Some(Some(model)) = found.get(&text) {
            models.push(model.clone());
        }
    }
    Ok(models)
}

/// The keys of a list of models that the browser sends, at most `LIVEWIRE_MAX_MODELS` of them,
/// each once.
fn browser_keys(value: Value, name: &str) -> laravel::Result<Vec<Value>> {
    let keys = keys_of(value, name)?;
    let max = LivewireConfig::current().max_models;
    if keys.len() > max {
        return Err(refused(
            413,
            format!("`{name}` names more than {max} models"),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    Ok(keys
        .into_iter()
        .filter(|key| seen.insert(key.to_string()))
        .collect())
}

fn keys_of(value: Value, name: &str) -> laravel::Result<Vec<Value>> {
    match value {
        Value::Null => Ok(Vec::new()),
        Value::Array(keys) => keys.into_iter().map(|key| key_of(key, name)).collect(),
        _ => Err(laravel::Error::msg(format!(
            "`{name}` holds models: pass a list of their route keys"
        ))),
    }
}

impl<T: WireModel> ModelListKind<Vec<T>> for &&&Kind<Vec<T>> {
    fn is_model(&self) -> bool {
        true
    }

    fn dehydrate(&self, value: &Vec<T>) -> laravel::Result<Value> {
        let mut keys = Vec::with_capacity(value.len());
        for (index, model) in value.iter().enumerate() {
            let key = model.to_route_param();
            if is_unsaved_key(&key) {
                return Err(unsaved::<T>(Some(index)));
            }
            keys.push(Value::String(key));
        }
        Ok(model_tuple::<T>(None, Some(keys)))
    }

    fn template(&self, value: &Vec<T>) -> laravel::Result<Value> {
        Ok(serde_json::to_value(value)?)
    }

    fn plain(&self, _value: &Vec<T>) -> laravel::Result<Value> {
        Err(refused(
            419,
            "the browser can't change a model's attributes",
        ))
    }

    fn hydrate<'a>(&self, raw: &'a Value) -> BoxFuture<'a, laravel::Result<Vec<T>>> {
        Box::pin(async move {
            let keys = match snapshot_key(raw, "keys") {
                Some(Value::Array(keys)) => keys,
                _ => return Err(refused(419, "the snapshot holds no model keys")),
            };
            find_all::<T>(keys).await
        })
    }

    fn read_input(
        &self,
        value: Value,
        name: &str,
    ) -> BoxFuture<'static, Result<Vec<T>, InputError>> {
        let keys = keys_of(value, name);
        Box::pin(async move { Ok(find_all::<T>(keys?).await?) })
    }

    fn read_arg<'a>(
        &self,
        args: &Args<'a>,
        position: usize,
        name: &str,
    ) -> BoxFuture<'static, laravel::Result<Vec<T>>> {
        let value = args.get(position, name).cloned().unwrap_or(Value::Null);
        let keys = keys_argument(&value, name).and_then(|()| browser_keys(value, name));
        Box::pin(async move {
            // The browser can spell one key in several ways (`1`, `"1"`, `"01"`): a list that it
            // sends holds each record once.
            let mut seen = std::collections::HashSet::new();
            let mut models = find_all::<T>(keys?).await?;
            models.retain(|model| seen.insert(model.to_route_param()));
            Ok(models)
        })
    }
}

/// How a type that isn't a model, an optional model or a list of models travels. Unlike
/// [`PlainKind`], this asks nothing of the type, so that a type which can't travel is told so,
/// whatever else it lacks.
pub trait TravelsPlain<T> {
    /// As JSON, so the type must be [`Wireable`].
    fn travels(&self) -> TravelsAsJson<T> {
        TravelsAsJson(PhantomData)
    }
}

impl<T> TravelsPlain<T> for Kind<T> {}

/// How a model, an optional model and a list of models travel.
pub trait TravelsModel {
    /// By route key.
    fn travels(&self) -> TravelsByKey {
        TravelsByKey
    }
}

impl<T: WireModel> TravelsModel for &Kind<T> {}

impl<T: WireModel> TravelsModel for &&Kind<Option<T>> {}

impl<T: WireModel> TravelsModel for &&&Kind<Vec<T>> {}

/// What the query string holds of a `#[url]` property: the property itself.
pub trait UrlPlain<T> {
    /// Adds the property's own binding.
    fn url_bindings(&self, _value: &T, property: &UrlProperty, bindings: &mut Vec<UrlBinding>) {
        bindings.push(UrlBinding::of(property));
    }
}

impl<T> UrlPlain<T> for Kind<T> {}

/// What the query string holds of a `#[url]` [`Paginators`]: each paginator's page, under the
/// paginator's name, with an entry in the browser's history for each change unless the
/// attribute says `history = false`.
pub trait UrlPaginators {
    /// Adds one binding for each paginator.
    fn url_bindings(
        &self,
        value: &Paginators,
        property: &UrlProperty,
        bindings: &mut Vec<UrlBinding>,
    ) {
        for name in value.names() {
            bindings.push(
                UrlBinding::new(format!("{}.{name}", property.name), name)
                    .history(property.history.unwrap_or(true))
                    .keep(property.keep),
            );
        }
    }
}

impl UrlPaginators for &Kind<Paginators> {}

/// What `#[url]` on a model, an optional model or a list of models comes to: a type that doesn't
/// fit where the derive puts it, so the component doesn't compile. A query string holds values.
/// A record that the page names belongs in a route's parameter, which the route binds.
#[derive(Debug)]
pub struct AModelHasNoPlaceInAQueryString;

/// `#[url]` on a property that holds models.
pub trait UrlModel<T> {
    /// Adds nothing, and returns what the derive can't take.
    fn url_bindings(
        &self,
        _value: &T,
        _property: &UrlProperty,
        _bindings: &mut Vec<UrlBinding>,
    ) -> AModelHasNoPlaceInAQueryString {
        AModelHasNoPlaceInAQueryString
    }
}

impl<T: WireModel> UrlModel<T> for &Kind<T> {}

impl<T: WireModel> UrlModel<Option<T>> for &&Kind<Option<T>> {}

impl<T: WireModel> UrlModel<Vec<T>> for &&&Kind<Vec<T>> {}

/// Takes what a `#[url]` property's kind returned for its bindings: nothing, unless the property
/// holds models.
pub const fn bound_to_url((): ()) {}

/// What a property takes from outside, beyond what its type reads: anything that fits.
pub trait AdmitsPlain<T> {
    /// Whether `next` may take the place of `current`.
    ///
    /// # Errors
    ///
    /// Never fails.
    fn admit(&self, _current: &T, _next: &T) -> Result<(), InputError> {
        Ok(())
    }
}

impl<T> AdmitsPlain<T> for Kind<T> {}

/// What a [`Paginators`] takes from outside: other pages for the paginators it has. The names
/// are the component's own, so neither the page nor a query string adds or drops one.
pub trait AdmitsPaginators {
    /// Whether `next` may take the place of `current`.
    ///
    /// # Errors
    ///
    /// Fails when `next` names other paginators than `current`.
    fn admit(&self, current: &Paginators, next: &Paginators) -> Result<(), InputError> {
        if current.names().eq(next.names()) {
            Ok(())
        } else {
            Err(InputError::Invalid(InvalidValue::new(
                <value::LenientError as serde::de::Error>::custom(
                    "the component has other paginators",
                ),
            )))
        }
    }
}

impl AdmitsPaginators for &Kind<Paginators> {}

/// How a model, an optional model and a list of models travel: by route key, whatever the model
/// holds.
#[derive(Debug)]
pub struct TravelsByKey;

impl TravelsByKey {
    /// Passes: a key is all that travels.
    pub const fn wireable(self) {}
}

/// How every other type travels: as JSON, with all it serializes, which the browser sends back.
pub struct TravelsAsJson<T: ?Sized>(PhantomData<fn() -> T>);

impl<T: ?Sized> std::fmt::Debug for TravelsAsJson<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TravelsAsJson")
    }
}

impl<T: ?Sized> TravelsAsJson<T> {
    /// Fails to compile unless the type is [`Wireable`]: the macros call this for every property
    /// and for every argument of `mount`, an action or a listener.
    pub const fn wireable(self)
    where
        T: Wireable,
    {
    }
}

/// What a type that isn't a model answers `#[derive(Wireable)]`.
#[derive(Debug)]
pub struct NotAModel;

/// What a model answers `#[derive(Wireable)]`, which expects a [`NotAModel`], so deriving
/// `Wireable` for a model fails to compile: a model travels as its route key, as a property of
/// its own or as a [`ModelKey`](crate::ModelKey).
#[derive(Debug)]
pub struct AModelIsNeverWireable;

/// The type whose model check a call picks, as [`Kind`] does.
#[derive(Debug)]
pub struct ModelProbe<T: ?Sized>(PhantomData<fn(&T)>);

impl<T: ?Sized> ModelProbe<T> {
    /// The probe of `T`.
    #[must_use]
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T: ?Sized> Default for ModelProbe<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// The check of a type that isn't a model.
pub trait ModelCheckPlain {
    /// Passes.
    fn livewire_model_check(&self) -> NotAModel {
        NotAModel
    }
}

impl<T: ?Sized> ModelCheckPlain for ModelProbe<T> {}

/// The check of a model.
pub trait ModelCheckModel {
    /// Fails, as a type the derive doesn't expect.
    fn livewire_model_check(&self) -> AModelIsNeverWireable {
        AModelIsNeverWireable
    }
}

impl<T: RouteModel> ModelCheckModel for &ModelProbe<T> {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_of_nothing_or_zeros_is_a_model_that_isnt_saved() {
        for key in [
            "",
            "0",
            "00000000-0000-0000-0000-000000000000",
            "00000000000000000000000000",
        ] {
            assert!(is_unsaved_key(key), "{key:?}");
        }
        // A number is written `0` and nothing else; text keys of other columns are records.
        for key in [
            "1",
            "10",
            "01",
            "abc",
            "00000000-0000-0000-0000-000000000001",
            "00",
            "000",
            "-",
            "--",
            "0-0",
            "-0",
        ] {
            assert!(!is_unsaved_key(key), "{key:?}");
        }
    }

    #[test]
    fn the_message_names_the_property_and_what_to_do() {
        let single = UnsavedModel {
            model: "post",
            index: None,
        };
        assert!(
            single
                .message("draft")
                .starts_with("the `draft` property holds a `post` model")
        );
        assert!(single.message("draft").contains("an `Option`"));
        let item = UnsavedModel {
            model: "post",
            index: Some(3),
        };
        assert!(
            item.message("posts")
                .starts_with("item 3 of the `posts` property")
        );
    }
}
