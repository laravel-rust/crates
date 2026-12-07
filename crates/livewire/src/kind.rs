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
use crate::component::{Args, InputError, InvalidValue};
use crate::errors::refused;
use crate::value::{self, from_value};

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

async fn find<T: RouteModel>(key: Value) -> laravel::Result<Option<T>> {
    let key: T::Key =
        from_value(key).map_err(|_| refused(404, "the model's key doesn't fit its type"))?;
    T::find(key).await
}

async fn find_or_404<T: RouteModel>(key: Value) -> laravel::Result<T> {
    find::<T>(key).await?.ok_or_else(|| laravel::abort(404))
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

fn snapshot_key(raw: &Value, field: &str) -> Option<Value> {
    value::meta(raw).and_then(|meta| meta.get(field)).cloned()
}

fn argument_error(name: &str, error: &value::LenientError) -> laravel::Error {
    laravel::abort_with(400, format!("The `{name}` argument doesn't fit: {error}"))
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
    fn read_input(&self, value: Value) -> BoxFuture<'static, Result<T, InputError>>;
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

    fn read_input(&self, value: Value) -> BoxFuture<'static, Result<T, InputError>> {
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
        let result = from_value(value).map_err(|error| argument_error(name, &error));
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
    fn read_input(&self, value: Value) -> BoxFuture<'static, Result<T, InputError>>;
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
        Ok(model_tuple::<T>(
            Some(Value::String(value.to_route_param())),
            None,
        ))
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

    fn read_input(&self, value: Value) -> BoxFuture<'static, Result<T, InputError>> {
        Box::pin(async move {
            let key = key_of(value, T::PARAMETER)?;
            Ok(find_or_404::<T>(key).await?)
        })
    }

    fn read_arg<'a>(
        &self,
        args: &Args<'a>,
        position: usize,
        name: &str,
    ) -> BoxFuture<'static, laravel::Result<T>> {
        let value = args.get(position, name).cloned().unwrap_or(Value::Null);
        let name = name.to_owned();
        Box::pin(async move { find_or_404::<T>(key_of(value, &name)?).await })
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
    fn read_input(&self, value: Value) -> BoxFuture<'static, Result<T, InputError>>;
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
        Ok(model_tuple::<T>(
            value
                .as_ref()
                .map(|model| Value::String(model.to_route_param())),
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

    fn read_input(&self, value: Value) -> BoxFuture<'static, Result<Option<T>, InputError>> {
        Box::pin(async move {
            if is_empty_key(&value) {
                return Ok(None);
            }
            let key = key_of(value, T::PARAMETER)?;
            Ok(Some(find_or_404::<T>(key).await?))
        })
    }

    fn read_arg<'a>(
        &self,
        args: &Args<'a>,
        position: usize,
        name: &str,
    ) -> BoxFuture<'static, laravel::Result<Option<T>>> {
        let value = args.get(position, name).cloned().unwrap_or(Value::Null);
        let name = name.to_owned();
        Box::pin(async move {
            if is_empty_key(&value) {
                return Ok(None);
            }
            find_or_404::<T>(key_of(value, &name)?).await.map(Some)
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
    fn read_input(&self, value: Value) -> BoxFuture<'static, Result<T, InputError>>;
    /// The models whose keys the browser passes as an argument.
    fn read_arg<'a>(
        &self,
        args: &Args<'a>,
        position: usize,
        name: &str,
    ) -> BoxFuture<'static, laravel::Result<T>>;
}

async fn find_all<T: RouteModel>(keys: Vec<Value>) -> laravel::Result<Vec<T>> {
    let mut models = Vec::with_capacity(keys.len());
    for key in keys {
        if let Some(model) = find::<T>(key).await? {
            models.push(model);
        }
    }
    Ok(models)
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
        let keys = value
            .iter()
            .map(|model| Value::String(model.to_route_param()))
            .collect();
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

    fn read_input(&self, value: Value) -> BoxFuture<'static, Result<Vec<T>, InputError>> {
        Box::pin(async move { Ok(find_all::<T>(keys_of(value, T::PARAMETER)?).await?) })
    }

    fn read_arg<'a>(
        &self,
        args: &Args<'a>,
        position: usize,
        name: &str,
    ) -> BoxFuture<'static, laravel::Result<Vec<T>>> {
        let value = args.get(position, name).cloned().unwrap_or(Value::Null);
        let name = name.to_owned();
        Box::pin(async move { find_all::<T>(keys_of(value, &name)?).await })
    }
}
