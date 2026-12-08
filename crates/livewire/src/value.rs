//! Values on their way between the browser and a component: the snapshot's `[value, meta]`
//! tuples, the lenient reading of what forms send, and updates at dotted paths.

use std::fmt;

use serde::de::{
    self, DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, IntoDeserializer, MapAccess,
    SeqAccess, VariantAccess, Visitor,
};
use serde_json::{Map, Number, Value};

/// The value the browser sends for a removed array item or object key.
pub(crate) const REMOVAL: &str = "__rm__";

/// The most segments a property path may have, as in `form.items.0.name`.
pub(crate) const MAX_PATH_SEGMENTS: usize = 32;

/// The longest property path, in bytes.
pub(crate) const MAX_PATH_BYTES: usize = 512;

/// How deep a value from the browser may nest. A snapshot doubles a value's depth, and JSON is
/// read at most 128 levels deep, so a deeper value would make the next snapshot unreadable.
pub(crate) const MAX_INPUT_DEPTH: usize = 32;

/// How deep a component's state may nest once it is wrapped for the snapshot.
pub(crate) const MAX_SNAPSHOT_DEPTH: usize = 100;

/// The key that marks a [`ModelKey`](crate::ModelKey) in a component's state as JSON:
/// `{"\u{0}livewire:model": "post", "key": "1"}`. The snapshot keeps it as a model tuple, as
/// Livewire's model synthesizer does, and the browser can't send it.
pub(crate) const MODEL_MARKER: &str = "\u{0}livewire:model";

/// The class and key of a model marker, if `value` is one.
pub(crate) fn as_model_marker(value: &Value) -> Option<(&str, &Value)> {
    let entries = value.as_object()?;
    let class = entries.get(MODEL_MARKER)?.as_str()?;
    if entries.len() != 2 {
        return None;
    }
    Some((class, entries.get("key")?))
}

/// Whether a model marker sits anywhere in `value`.
pub(crate) fn contains_model(value: &Value) -> bool {
    match value {
        Value::Object(entries) => {
            entries.contains_key(MODEL_MARKER) || entries.values().any(contains_model)
        }
        Value::Array(items) => items.iter().any(contains_model),
        _ => false,
    }
}

/// Every model marker in `value`, as JSON text, as often as it is there.
pub(crate) fn markers(value: &Value) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![value];
    while let Some(value) = stack.pop() {
        match value {
            Value::Object(entries) if entries.contains_key(MODEL_MARKER) => {
                found.push(value.to_string());
            }
            Value::Object(entries) => stack.extend(entries.values()),
            Value::Array(items) => stack.extend(items),
            _ => {}
        }
    }
    found
}

/// Whether `after` holds a model marker that `before` doesn't: an update may drop a marker with
/// what holds it, or move one as a list closes up, but never make one.
pub(crate) fn makes_marker(before: &Value, after: &Value) -> bool {
    let mut known = markers(before);
    markers(after).into_iter().any(|marker| {
        match known.iter().position(|candidate| *candidate == marker) {
            Some(index) => {
                known.swap_remove(index);
                false
            }
            None => true,
        }
    })
}

/// Whether an update at `path` (the segments after the property's name) of the property `tree`
/// reaches into a model, or replaces something that holds one.
pub(crate) fn touches_model(tree: &Value, path: &[&str]) -> bool {
    let mut node = tree;
    for segment in path {
        if node
            .as_object()
            .is_some_and(|entries| entries.contains_key(MODEL_MARKER))
        {
            return true;
        }
        let next = match node {
            Value::Object(entries) => entries.get(*segment),
            Value::Array(items) => segment
                .parse::<usize>()
                .ok()
                .and_then(|index| items.get(index)),
            _ => None,
        };
        match next {
            Some(next) => node = next,
            // A new key or item holds nothing yet...
            None => return false,
        }
    }
    contains_model(node)
}

/// How many arrays and objects `value` nests, counting itself.
pub(crate) fn depth(value: &Value) -> usize {
    let mut deepest = 0;
    let mut stack = vec![(value, 1)];
    while let Some((value, level)) = stack.pop() {
        match value {
            Value::Array(items) => {
                deepest = deepest.max(level);
                stack.extend(items.iter().map(|item| (item, level + 1)));
            }
            Value::Object(entries) => {
                deepest = deepest.max(level);
                stack.extend(entries.values().map(|item| (item, level + 1)));
            }
            _ => {}
        }
    }
    deepest
}

/// Wraps every array and object in a snapshot tuple, `[value, {"s": "arr"}]`, as Livewire's
/// array synthesizer does. The browser unwraps any array of two whose second item is an object
/// with an `s` key, so a list such as `["a", {"s": 1}]` must never reach it bare. A model marker
/// becomes a model tuple, `[null, {"s": "mdl", "class": "post", "key": "1"}]`.
pub(crate) fn dehydrate(value: Value) -> Value {
    if let Some((class, key)) = as_model_marker(&value) {
        let mut meta = Map::new();
        meta.insert("s".to_owned(), Value::String("mdl".to_owned()));
        meta.insert("class".to_owned(), Value::String(class.to_owned()));
        meta.insert("key".to_owned(), key.clone());
        return Value::Array(vec![Value::Null, Value::Object(meta)]);
    }
    match value {
        Value::Array(items) => tuple(
            Value::Array(items.into_iter().map(dehydrate).collect()),
            "arr",
        ),
        Value::Object(entries) => tuple(
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, dehydrate(value)))
                    .collect(),
            ),
            "arr",
        ),
        primitive => primitive,
    }
}

/// `[value, {"s": synth}]`.
pub(crate) fn tuple(value: Value, synth: &str) -> Value {
    let mut meta = Map::new();
    meta.insert("s".to_owned(), Value::String(synth.to_owned()));
    Value::Array(vec![value, Value::Object(meta)])
}

/// Whether the value is a `[value, meta]` tuple, as the browser decides it.
pub(crate) fn is_synthetic(value: &Value) -> bool {
    matches!(value, Value::Array(items) if items.len() == 2
        && items[1].as_object().is_some_and(|meta| meta.contains_key("s")))
}

/// The tuple's metadata, or `None` for a plain value.
pub(crate) fn meta(value: &Value) -> Option<&Map<String, Value>> {
    if is_synthetic(value) {
        value.get(1).and_then(Value::as_object)
    } else {
        None
    }
}

/// The plain value of a snapshot value, with every tuple unwrapped, and every model tuple a
/// model marker again.
pub(crate) fn extract(value: &Value) -> Value {
    if let Some(meta) = meta(value)
        && meta.get("s").and_then(Value::as_str) == Some("mdl")
        && let (Some(Value::String(class)), Some(key)) = (meta.get("class"), meta.get("key"))
    {
        let mut marker = Map::new();
        marker.insert(MODEL_MARKER.to_owned(), Value::String(class.clone()));
        marker.insert("key".to_owned(), key.clone());
        return Value::Object(marker);
    }
    let inner = if is_synthetic(value) {
        &value[0]
    } else {
        value
    };
    match inner {
        Value::Array(items) => Value::Array(items.iter().map(extract).collect()),
        Value::Object(entries) => Value::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), extract(value)))
                .collect(),
        ),
        primitive => primitive.clone(),
    }
}

/// The segments of a property path, or `None` when the path is empty, too long or has an empty
/// segment.
pub(crate) fn segments(path: &str) -> Option<Vec<&str>> {
    if path.is_empty() || path.len() > MAX_PATH_BYTES {
        return None;
    }
    let segments: Vec<&str> = path.split('.').collect();
    if segments.len() > MAX_PATH_SEGMENTS || segments.iter().any(|segment| segment.is_empty()) {
        return None;
    }
    Some(segments)
}

/// Why an update couldn't be applied at its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PathError {
    /// A segment steps into a value that has no such item, such as `items.5` of a list of 2.
    Missing(String),
    /// A segment steps into a string, number or boolean.
    NotAContainer(String),
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(path) => write!(f, "`{path}` doesn't exist"),
            Self::NotAContainer(path) => write!(f, "`{path}` holds no items"),
        }
    }
}

/// Sets `value` at `path` (the segments after the property's own name) inside `target`, or
/// removes the item there when `value` is the removal marker. A removed list item becomes
/// `tombstone` so that the indexes of the updates after it still mean what the browser meant;
/// [`compact`] drops tombstones once the updates are applied.
///
/// Missing object keys are created, as Livewire does. A list grows by one item at most, so a
/// path such as `items.4000000000` can't make the server allocate.
pub(crate) fn set_path(
    target: &mut Value,
    path: &[&str],
    value: Value,
    tombstone: &Value,
) -> Result<(), PathError> {
    let Some((last, parents)) = path.split_last() else {
        *target = value;
        return Ok(());
    };
    let mut current = target;
    for (index, segment) in parents.iter().enumerate() {
        let walked = || path[..=index].join(".");
        if current.is_null() {
            *current = Value::Object(Map::new());
        }
        current = match current {
            Value::Object(entries) => entries
                .entry((*segment).to_owned())
                .or_insert_with(|| Value::Object(Map::new())),
            Value::Array(items) => {
                let position = segment
                    .parse::<usize>()
                    .ok()
                    .filter(|position| *position < items.len())
                    .ok_or_else(|| PathError::Missing(walked()))?;
                &mut items[position]
            }
            _ => return Err(PathError::NotAContainer(walked())),
        };
    }

    let removal = value.as_str() == Some(REMOVAL);
    if current.is_null() {
        if removal {
            return Ok(());
        }
        *current = Value::Object(Map::new());
    }
    match current {
        Value::Object(entries) => {
            if removal {
                entries.remove(*last);
            } else {
                entries.insert((*last).to_owned(), value);
            }
            Ok(())
        }
        Value::Array(items) => {
            let position = last
                .parse::<usize>()
                .map_err(|_| PathError::Missing(path.join(".")))?;
            if position < items.len() {
                items[position] = if removal { tombstone.clone() } else { value };
                Ok(())
            } else if position == items.len() && !removal {
                items.push(value);
                Ok(())
            } else if removal {
                // Removing what isn't there leaves the list as it is...
                Ok(())
            } else {
                Err(PathError::Missing(path.join(".")))
            }
        }
        _ => Err(PathError::NotAContainer(path[..path.len() - 1].join("."))),
    }
}

/// A copy of `value` without the list items that [`set_path`] marked removed.
pub(crate) fn compact(value: &Value, tombstone: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .filter(|item| *item != tombstone)
                .map(|item| compact(item, tombstone))
                .collect(),
        ),
        Value::Object(entries) => Value::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), compact(value, tombstone)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// What a value from the browser should have been, for the message in the error bag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Expected {
    Integer,
    Number,
    Boolean,
    Text,
    List,
    Object,
    Choice,
    Other,
}

/// A value that doesn't fit the type it is read into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LenientError {
    pub message: String,
    pub expected: Expected,
}

impl LenientError {
    fn expecting(expected: Expected, message: impl fmt::Display) -> Self {
        Self {
            message: message.to_string(),
            expected,
        }
    }

    /// Laravel's wording for a field that doesn't fit its type.
    pub(crate) fn field_message(&self, field: &str) -> String {
        let attribute = field.replace(['_', '.'], " ");
        match self.expected {
            Expected::Integer => format!("The {attribute} field must be an integer."),
            Expected::Number => format!("The {attribute} field must be a number."),
            Expected::Boolean => format!("The {attribute} field must be true or false."),
            Expected::Text => format!("The {attribute} field must be a string."),
            Expected::List => format!("The {attribute} field must be a list."),
            Expected::Object => format!("The {attribute} field must be an object."),
            Expected::Choice => format!("The selected {attribute} is invalid."),
            Expected::Other => format!("The {attribute} field is invalid."),
        }
    }
}

impl fmt::Display for LenientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LenientError {}

impl de::Error for LenientError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self::expecting(Expected::Other, message)
    }
}

/// Reads a value into `T` the way a form means it: numbers and booleans that arrive as text are
/// parsed, an empty string is `None` for an `Option`, and numbers fill text fields.
pub(crate) fn from_value<T: DeserializeOwned>(value: Value) -> Result<T, LenientError> {
    T::deserialize(Lenient(value))
}

/// A [`Deserializer`] over a JSON value that reads it the way [`from_value`] describes.
pub(crate) struct Lenient(pub(crate) Value);

fn unexpected(value: &Value) -> de::Unexpected<'_> {
    match value {
        Value::Null => de::Unexpected::Unit,
        Value::Bool(boolean) => de::Unexpected::Bool(*boolean),
        Value::Number(number) => number.as_i64().map_or_else(
            || {
                number.as_u64().map_or_else(
                    || de::Unexpected::Float(number.as_f64().unwrap_or_default()),
                    de::Unexpected::Unsigned,
                )
            },
            de::Unexpected::Signed,
        ),
        Value::String(text) => de::Unexpected::Str(text),
        Value::Array(_) => de::Unexpected::Seq,
        Value::Object(_) => de::Unexpected::Map,
    }
}

fn mismatch(value: &Value, expected: Expected, what: &str) -> LenientError {
    LenientError::expecting(
        expected,
        format!("invalid type: {}, expected {what}", unexpected(value)),
    )
}

/// The value as a whole number, when it is one or is text that holds one.
fn integer(value: &Value) -> Option<Number> {
    match value {
        Value::Number(number) if number.is_i64() || number.is_u64() => Some(number.clone()),
        Value::Number(number) => number
            .as_f64()
            .filter(|float| float.fract() == 0.0 && float.abs() < 9.0e15)
            .map(|float| Number::from(float as i64)),
        Value::String(text) => {
            let text = text.trim();
            text.parse::<i64>()
                .map(Number::from)
                .or_else(|_| text.parse::<u64>().map(Number::from))
                .ok()
        }
        _ => None,
    }
}

/// The value as a number, when it is one or is text that holds a finite one.
fn float(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|float| float.is_finite()),
        _ => None,
    }
}

macro_rules! integers {
    ($($method:ident => $visit:ident, $ty:ty;)*) => {
        $(
            fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
                let number = integer(&self.0)
                    .ok_or_else(|| mismatch(&self.0, Expected::Integer, stringify!($ty)))?;
                let converted = number
                    .as_i64()
                    .and_then(|integer| <$ty>::try_from(integer).ok())
                    .or_else(|| number.as_u64().and_then(|integer| <$ty>::try_from(integer).ok()))
                    .ok_or_else(|| LenientError::expecting(
                        Expected::Integer,
                        format!("{number} doesn't fit {}", stringify!($ty)),
                    ))?;
                visitor.$visit(converted)
            }
        )*
    };
}

impl<'de> Deserializer<'de> for Lenient {
    type Error = LenientError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        match self.0 {
            Value::Null => visitor.visit_unit(),
            Value::Bool(boolean) => visitor.visit_bool(boolean),
            Value::Number(number) => {
                if let Some(integer) = number.as_u64() {
                    visitor.visit_u64(integer)
                } else if let Some(integer) = number.as_i64() {
                    visitor.visit_i64(integer)
                } else {
                    visitor.visit_f64(number.as_f64().unwrap_or_default())
                }
            }
            Value::String(text) => visitor.visit_string(text),
            Value::Array(items) => visitor.visit_seq(Items(items.into_iter())),
            Value::Object(entries) => visitor.visit_map(Entries {
                entries: entries.into_iter(),
                value: None,
            }),
        }
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        let boolean = match &self.0 {
            Value::Bool(boolean) => Some(*boolean),
            Value::Number(number) => match number.as_i64() {
                Some(0) => Some(false),
                Some(1) => Some(true),
                _ => None,
            },
            Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "on" | "yes" => Some(true),
                "false" | "0" | "off" | "no" | "" => Some(false),
                _ => None,
            },
            Value::Null => Some(false),
            _ => None,
        };
        match boolean {
            Some(boolean) => visitor.visit_bool(boolean),
            None => Err(mismatch(&self.0, Expected::Boolean, "a boolean")),
        }
    }

    integers! {
        deserialize_i8 => visit_i8, i8;
        deserialize_i16 => visit_i16, i16;
        deserialize_i32 => visit_i32, i32;
        deserialize_i64 => visit_i64, i64;
        deserialize_u8 => visit_u8, u8;
        deserialize_u16 => visit_u16, u16;
        deserialize_u32 => visit_u32, u32;
        deserialize_u64 => visit_u64, u64;
    }

    fn deserialize_i128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        self.deserialize_i64(visitor)
    }

    fn deserialize_u128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        self.deserialize_u64(visitor)
    }

    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        match float(&self.0) {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "an `f32` field takes the nearest `f32`"
            )]
            Some(float) => visitor.visit_f32(float as f32),
            None => Err(mismatch(&self.0, Expected::Number, "a number")),
        }
    }

    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        match float(&self.0) {
            Some(float) => visitor.visit_f64(float),
            None => Err(mismatch(&self.0, Expected::Number, "a number")),
        }
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        match &self.0 {
            Value::String(text) if text.chars().count() == 1 => {
                visitor.visit_char(text.chars().next().unwrap_or_default())
            }
            _ => Err(mismatch(&self.0, Expected::Text, "a single character")),
        }
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        self.deserialize_string(visitor)
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        match self.0 {
            Value::String(text) => visitor.visit_string(text),
            Value::Number(number) => visitor.visit_string(number.to_string()),
            Value::Bool(boolean) => visitor.visit_string(boolean.to_string()),
            other => Err(mismatch(&other, Expected::Text, "a string")),
        }
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        match self.0 {
            Value::String(text) => visitor.visit_byte_buf(text.into_bytes()),
            Value::Array(items) => visitor.visit_seq(Items(items.into_iter())),
            other => Err(mismatch(&other, Expected::Text, "bytes")),
        }
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        self.deserialize_bytes(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        match &self.0 {
            Value::Null => visitor.visit_none(),
            Value::String(text) if text.is_empty() => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        match &self.0 {
            Value::Null => visitor.visit_unit(),
            Value::String(text) if text.is_empty() => visitor.visit_unit(),
            other => Err(mismatch(other, Expected::Other, "nothing")),
        }
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        self.deserialize_unit(visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        match self.0 {
            Value::Array(items) => visitor.visit_seq(Items(items.into_iter())),
            other => Err(mismatch(&other, Expected::List, "a list")),
        }
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        // A tuple or an array has as many items as its type says: a list that is read past its
        // end could be shifted under the type, and a kept model with it...
        match &self.0 {
            Value::Array(items) if items.len() != len => Err(LenientError::expecting(
                Expected::List,
                format!("invalid length {}, expected a list of {len}", items.len()),
            )),
            _ => self.deserialize_seq(visitor),
        }
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        self.deserialize_tuple(len, visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        match self.0 {
            Value::Object(entries) => visitor.visit_map(Entries {
                entries: entries.into_iter(),
                value: None,
            }),
            other => Err(mismatch(&other, Expected::Object, "an object")),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        match self.0 {
            Value::Object(entries) => visitor.visit_map(Entries {
                entries: entries.into_iter(),
                value: None,
            }),
            Value::Array(items) => visitor.visit_seq(Items(items.into_iter())),
            other => Err(mismatch(&other, Expected::Object, "an object")),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        match self.0 {
            Value::String(variant) => visitor.visit_enum(Variant {
                variant,
                value: None,
            }),
            Value::Number(number) => visitor.visit_enum(Variant {
                variant: number.to_string(),
                value: None,
            }),
            Value::Object(entries) if entries.len() == 1 => {
                let (variant, value) = entries.into_iter().next().unwrap_or_default();
                visitor.visit_enum(Variant {
                    variant,
                    value: Some(value),
                })
            }
            other => Err(mismatch(&other, Expected::Choice, "one of the choices")),
        }
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        self.deserialize_string(visitor)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(
        self,
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        visitor.visit_unit()
    }
}

struct Items(std::vec::IntoIter<Value>);

impl<'de> SeqAccess<'de> for Items {
    type Error = LenientError;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, LenientError> {
        self.0
            .next()
            .map(|value| seed.deserialize(Lenient(value)))
            .transpose()
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.0.len())
    }
}

struct Entries {
    entries: serde_json::map::IntoIter,
    value: Option<Value>,
}

impl<'de> MapAccess<'de> for Entries {
    type Error = LenientError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, LenientError> {
        match self.entries.next() {
            Some((key, value)) => {
                self.value = Some(value);
                seed.deserialize(Lenient(Value::String(key))).map(Some)
            }
            None => Ok(None),
        }
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, LenientError> {
        seed.deserialize(Lenient(self.value.take().unwrap_or(Value::Null)))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.entries.len())
    }
}

struct Variant {
    variant: String,
    value: Option<Value>,
}

impl<'de> EnumAccess<'de> for Variant {
    type Error = LenientError;
    type Variant = VariantValue;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, VariantValue), LenientError> {
        let variant = seed
            .deserialize(self.variant.clone().into_deserializer())
            .map_err(|error: LenientError| {
                LenientError::expecting(Expected::Choice, error.message)
            })?;
        Ok((variant, VariantValue(self.value)))
    }
}

struct VariantValue(Option<Value>);

impl<'de> VariantAccess<'de> for VariantValue {
    type Error = LenientError;

    fn unit_variant(self) -> Result<(), LenientError> {
        match self.0 {
            None | Some(Value::Null) => Ok(()),
            Some(other) => Err(mismatch(&other, Expected::Choice, "a choice without data")),
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, LenientError> {
        seed.deserialize(Lenient(self.0.unwrap_or(Value::Null)))
    }

    fn tuple_variant<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        Lenient(self.0.unwrap_or(Value::Null)).deserialize_tuple(len, visitor)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        Lenient(self.0.unwrap_or(Value::Null)).deserialize_map(visitor)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Serialize};
    use serde_json::json;

    use super::*;

    #[derive(Debug, Deserialize, PartialEq)]
    struct Form {
        age: i64,
        score: f64,
        nickname: Option<String>,
        limit: Option<u32>,
        terms: bool,
        tags: Vec<String>,
    }

    #[derive(Debug, Serialize, Deserialize, PartialEq, Clone, Copy)]
    #[serde(rename_all = "snake_case")]
    enum Status {
        Draft,
        Published,
    }

    #[test]
    fn an_update_may_drop_or_move_a_model_marker_but_not_make_one() {
        let marker = |key: &str| json!({ MODEL_MARKER: "note", "key": key });
        let before = json!({ "notes": [marker("1"), marker("2")], "other": { "key": "3" } });

        // Dropped with what holds it, or moved as the list closes up...
        assert!(!makes_marker(
            &before,
            &json!({ "notes": [marker("2")], "other": {} })
        ));
        assert!(!makes_marker(&before, &before));
        // ...but never a new one, another key, or one more of the same.
        let made = json!({ "notes": [marker("1"), marker("2")], "other": marker("3") });
        assert!(makes_marker(&before, &made));
        assert!(makes_marker(&before, &json!({ "notes": [marker("9")] })));
        assert!(makes_marker(
            &before,
            &json!({ "notes": [marker("1"), marker("1")] })
        ));
        // Half a marker counts: its other half may come with the next update.
        assert!(makes_marker(
            &json!({}),
            &json!({ "a": { MODEL_MARKER: "note" } })
        ));
        assert_eq!(markers(&before).len(), 2);
    }

    #[test]
    fn what_forms_send_is_read_into_typed_fields() {
        let form: Form = from_value(json!({
            "age": "42",
            "score": " 9.5 ",
            "nickname": "",
            "limit": "",
            "terms": "on",
            "tags": ["rust", 7],
        }))
        .unwrap();

        assert_eq!(
            form,
            Form {
                age: 42,
                score: 9.5,
                nickname: None,
                limit: None,
                terms: true,
                tags: vec!["rust".to_owned(), "7".to_owned()],
            }
        );
    }

    #[test]
    fn values_that_dont_fit_say_what_was_expected() {
        let error = from_value::<i64>(json!("abc")).unwrap_err();
        assert_eq!(error.expected, Expected::Integer);
        assert_eq!(
            error.field_message("age"),
            "The age field must be an integer."
        );

        let error = from_value::<i64>(json!("")).unwrap_err();
        assert_eq!(error.expected, Expected::Integer);

        let error = from_value::<u8>(json!(300)).unwrap_err();
        assert_eq!(error.expected, Expected::Integer);

        let error = from_value::<f64>(json!("NaN")).unwrap_err();
        assert_eq!(error.expected, Expected::Number);

        let error = from_value::<bool>(json!("maybe")).unwrap_err();
        assert_eq!(
            error.field_message("terms"),
            "The terms field must be true or false."
        );

        let error = from_value::<Vec<i64>>(json!({"$gt": 1})).unwrap_err();
        assert_eq!(error.expected, Expected::List);

        let error = from_value::<Status>(json!("archived")).unwrap_err();
        assert_eq!(
            error.field_message("status"),
            "The selected status is invalid."
        );

        let error = from_value::<String>(json!({"$ne": ""})).unwrap_err();
        assert_eq!(error.expected, Expected::Text);
    }

    #[test]
    fn enums_maps_and_floats_round_trip() {
        assert_eq!(
            from_value::<Status>(json!("published")).unwrap(),
            Status::Published
        );
        assert_eq!(from_value::<i64>(json!(3.0)).unwrap(), 3);
        assert!(from_value::<i64>(json!(3.5)).is_err());
        let map: BTreeMap<String, i64> = from_value(json!({"a": "1", "b": 2})).unwrap();
        assert_eq!(map["a"], 1);
        let any: Value = from_value(json!({"a": [1, "x"]})).unwrap();
        assert_eq!(any, json!({"a": [1, "x"]}));
    }

    #[test]
    fn arrays_and_objects_are_wrapped_in_tuples() {
        let data = dehydrate(json!({"a": 1, "list": ["x", {"s": 1}]}));
        assert_eq!(
            data,
            json!([{"a": 1, "list": [["x", [{"s": 1}, {"s": "arr"}]], {"s": "arr"}]}, {"s": "arr"}])
        );
        assert_eq!(extract(&data), json!({"a": 1, "list": ["x", {"s": 1}]}));
        assert_eq!(dehydrate(json!("plain")), json!("plain"));
    }

    #[test]
    fn updates_set_and_remove_at_paths() {
        let tombstone = json!("removed-marker");
        let mut items = json!({"items": ["a", "b", "c", "d"], "form": {"email": "x"}});

        set_path(&mut items, &["items", "0"], json!("c"), &tombstone).unwrap();
        set_path(&mut items, &["items", "1"], json!("d"), &tombstone).unwrap();
        set_path(&mut items, &["items", "2"], json!(REMOVAL), &tombstone).unwrap();
        set_path(&mut items, &["items", "3"], json!(REMOVAL), &tombstone).unwrap();
        set_path(&mut items, &["form", "email"], json!("y"), &tombstone).unwrap();
        set_path(&mut items, &["form", "name"], json!("n"), &tombstone).unwrap();
        set_path(&mut items, &["form", "email"], json!(REMOVAL), &tombstone).unwrap();
        set_path(&mut items, &["deep", "new", "key"], json!(1), &tombstone).unwrap();

        assert_eq!(
            compact(&items, &tombstone),
            json!({"items": ["c", "d"], "form": {"name": "n"}, "deep": {"new": {"key": 1}}})
        );
    }

    #[test]
    fn paths_cant_grow_lists_or_reach_through_text() {
        let tombstone = json!("removed-marker");
        let mut items = json!({"items": ["a"], "title": "x"});

        set_path(&mut items, &["items", "1"], json!("b"), &tombstone).unwrap();
        assert_eq!(
            set_path(&mut items, &["items", "4000000000"], json!("z"), &tombstone),
            Err(PathError::Missing("items.4000000000".to_owned()))
        );
        assert_eq!(
            set_path(&mut items, &["title", "length"], json!(1), &tombstone),
            Err(PathError::NotAContainer("title".to_owned()))
        );
        assert_eq!(items, json!({"items": ["a", "b"], "title": "x"}));
    }

    #[test]
    fn paths_are_checked() {
        assert_eq!(segments("form.items.0"), Some(vec!["form", "items", "0"]));
        assert_eq!(segments(""), None);
        assert_eq!(segments("a..b"), None);
        assert_eq!(segments(&"a.".repeat(40)), None);
        assert_eq!(segments(&"a".repeat(600)), None);
    }
}
