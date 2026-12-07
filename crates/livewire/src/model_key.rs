//! Models inside your own types: [`ModelKey`].

use std::fmt;
use std::marker::PhantomData;

use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::ser::{SerializeMap, Serializer};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::kind::{WireModel, find_or_404};
use crate::value::MODEL_MARKER;

/// A model kept by its route key, for a model inside a type of your own, such as a form object.
///
/// A component's own model properties, `T`, `Option<T>` and `Vec<T>`, travel as their keys. A
/// model inside another type would travel as JSON with every field it serializes, and the
/// browser could change it, so the derive refuses models inside the standard types it can see,
/// such as `Option<Vec<T>>` or a map. Inside a struct of your own, keep the model as a
/// `ModelKey<T>`: the browser gets the key, which it can't change, and the model is read again
/// when you ask for it.
///
/// ```no_run
/// # use laravel::model::model;
/// # #[model] pub struct Note { pub id: i64, pub title: String }
/// use laravel_livewire::ModelKey;
/// use laravel_livewire::prelude::*;
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Clone, Default, Serialize, Deserialize)]
/// pub struct ReplyForm {
///     pub note: Option<ModelKey<Note>>,
///     pub body: String,
/// }
///
/// #[derive(Default, Component)]
/// pub struct Reply {
///     pub form: ReplyForm,
/// }
///
/// #[component]
/// impl Reply {
///     fn mount(&mut self, note: Note) {
///         self.form.note = Some(ModelKey::new(&note));
///     }
///
///     #[action]
///     async fn send(&mut self) -> laravel::Result<String> {
///         let Some(note) = &mut self.form.note else {
///             return Err(laravel::abort(404));
///         };
///         let title = note.load().await?.title.clone();
///         // Store the reply...
///         Ok(format!("Replied to {title}"))
///     }
/// }
/// ```
///
/// A model inside a standard type that the derive can see, such as `Option<Vec<T>>`, fails to
/// compile:
///
/// ```compile_fail,E0308
/// # use laravel::model::model;
/// # #[model] pub struct Note { pub id: i64, pub title: String }
/// use laravel_livewire::prelude::*;
///
/// #[derive(Default, Component)]
/// pub struct Pinned {
///     pub notes: Option<Vec<Note>>,
/// }
///
/// #[component]
/// impl Pinned {}
/// ```
pub struct ModelKey<T> {
    key: String,
    model: Option<T>,
    kind: PhantomData<fn() -> T>,
}

impl<T: WireModel> ModelKey<T> {
    /// The key of `model`, which also keeps `model` for the rest of the request.
    #[must_use]
    pub fn new(model: &T) -> Self {
        Self {
            key: model.to_route_param(),
            model: Some(model.clone()),
            kind: PhantomData,
        }
    }

    /// The model's route key.
    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The model, when this request has it: after [`new`](Self::new) or [`load`](Self::load).
    /// A request from the browser starts with only the key.
    #[must_use]
    pub const fn get(&self) -> Option<&T> {
        self.model.as_ref()
    }

    /// The model, read from the database by its key unless this request already has it.
    ///
    /// # Errors
    ///
    /// Fails with a `404` when no record has the key any more, and as the lookup fails.
    pub async fn load(&mut self) -> laravel::Result<&T> {
        if self.model.is_none() {
            self.model = Some(find_or_404::<T>(Value::String(self.key.clone())).await?);
        }
        Ok(self.model.as_ref().expect("the model was just loaded"))
    }
}

impl<T: WireModel> From<&T> for ModelKey<T> {
    fn from(model: &T) -> Self {
        Self::new(model)
    }
}

impl<T: WireModel> From<T> for ModelKey<T> {
    fn from(model: T) -> Self {
        Self {
            key: model.to_route_param(),
            model: Some(model),
            kind: PhantomData,
        }
    }
}

impl<T> Clone for ModelKey<T>
where
    T: Clone,
{
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            model: self.model.clone(),
            kind: PhantomData,
        }
    }
}

impl<T> fmt::Debug for ModelKey<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelKey")
            .field("model", &std::any::type_name::<T>())
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl<T> PartialEq for ModelKey<T> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl<T> Eq for ModelKey<T> {}

impl<T: WireModel> Serialize for ModelKey<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry(MODEL_MARKER, T::PARAMETER)?;
        map.serialize_entry("key", &self.key)?;
        map.end()
    }
}

impl<'de, T: WireModel> Deserialize<'de> for ModelKey<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Marker<T>(PhantomData<fn() -> T>);

        impl<'de, T: WireModel> Visitor<'de> for Marker<T> {
            type Value = ModelKey<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(
                    formatter,
                    "a `{}` that the server kept by its key",
                    T::PARAMETER
                )
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut class: Option<String> = None;
                let mut key: Option<Value> = None;
                while let Some(name) = map.next_key::<String>()? {
                    match name.as_str() {
                        MODEL_MARKER => class = Some(map.next_value()?),
                        "key" => key = Some(map.next_value()?),
                        _ => {
                            return Err(de::Error::custom(
                                "a model key holds only the model's key",
                            ));
                        }
                    }
                }
                if class.as_deref() != Some(T::PARAMETER) {
                    return Err(de::Error::custom(format!(
                        "expected a `{}` kept by its key",
                        T::PARAMETER
                    )));
                }
                let key = match key {
                    Some(Value::String(key)) => key,
                    Some(Value::Number(key)) => key.to_string(),
                    _ => return Err(de::Error::custom("a model key needs the model's key")),
                };
                Ok(ModelKey {
                    key,
                    model: None,
                    kind: PhantomData,
                })
            }
        }

        deserializer.deserialize_map(Marker(PhantomData))
    }
}
