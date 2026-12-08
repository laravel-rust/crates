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

/// The longest query string that `#[url]` properties are read from.
pub(crate) const MAX_QUERY_BYTES: usize = 8 * 1024;

/// The most `name=value` pairs of a query string that are read.
pub(crate) const MAX_QUERY_PAIRS: usize = 256;

/// The most brackets a query string's name may have, as in `filters[status][0]`.
pub(crate) const MAX_QUERY_BRACKETS: usize = 8;

/// A query string as a tree, the way PHP and livewire.js read one: `a=1&b[]=2&b[]=3&c[d]=4` is
/// `{"a": "1", "b": ["2", "3"], "c": {"d": "4"}}`. Every value is text. A query string that is
/// too long reads as empty, and pairs that are malformed, nest too deeply or name a model marker
/// are left out.
pub(crate) fn from_query(query: &str) -> Map<String, Value> {
    let mut tree = Map::new();
    if query.len() > MAX_QUERY_BYTES {
        return tree;
    }
    for pair in query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .take(MAX_QUERY_PAIRS)
    {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let (Some(name), Some(value)) = (percent_decode(name), percent_decode(value)) else {
            continue;
        };
        let Some(path) = query_path(&name) else {
            continue;
        };
        if path.contains(&MODEL_MARKER) {
            continue;
        }
        insert_query(&mut tree, &path, Value::String(value));
    }
    tree.into_iter()
        .map(|(name, value)| (name, lists_of_numbered_keys(value)))
        .collect()
}

/// `%41` as `A` and `+` as a space; `None` for bytes that aren't UTF-8.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => decoded.push(b' '),
            b'%' => {
                let hex = bytes
                    .get(index + 1..index + 3)
                    .and_then(|hex| std::str::from_utf8(hex).ok())
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok());
                match hex {
                    Some(byte) => {
                        decoded.push(byte);
                        index += 2;
                    }
                    None => decoded.push(b'%'),
                }
            }
            byte => decoded.push(byte),
        }
        index += 1;
    }
    String::from_utf8(decoded).ok()
}

/// `filters[status][]` as `["filters", "status", ""]`; `None` for a name that is empty, has
/// too many brackets, or has brackets that don't pair up.
fn query_path(name: &str) -> Option<Vec<&str>> {
    let (root, mut rest) = match name.find('[') {
        Some(open) => (&name[..open], &name[open..]),
        None => (name, ""),
    };
    if root.is_empty() {
        return None;
    }
    let mut path = vec![root];
    while !rest.is_empty() {
        let inner = rest.strip_prefix('[')?;
        let close = inner.find(']')?;
        path.push(&inner[..close]);
        rest = &inner[close + 1..];
        if path.len() > MAX_QUERY_BRACKETS + 1 {
            return None;
        }
    }
    Some(path)
}

fn insert_query(tree: &mut Map<String, Value>, path: &[&str], value: Value) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    // `tags[]=a&tags[]=b`: each one gets the next number, which is one more than the highest
    // number among the keys, as in PHP. So `a[1]=x&a[]=y` keeps both, where counting the keys
    // would give `y` the key of `x`...
    let key = if first.is_empty() {
        let highest = tree.keys().filter_map(|key| position(key)).max();
        match highest {
            Some(highest) => match highest.checked_add(1) {
                Some(next) => next.to_string(),
                // No number follows the highest one: PHP leaves such a value out too...
                None => return,
            },
            None => "0".to_owned(),
        }
    } else {
        (*first).to_owned()
    };
    if rest.is_empty() {
        tree.insert(key, value);
        return;
    }
    let entry = tree.entry(key).or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    if let Value::Object(branch) = entry {
        insert_query(branch, rest, value);
    }
}

/// Objects whose keys are `0`, `1`, `2`, and so on, in that order, as lists.
fn lists_of_numbered_keys(value: Value) -> Value {
    match value {
        Value::Object(entries) => {
            let entries: Map<String, Value> = entries
                .into_iter()
                .map(|(key, value)| (key, lists_of_numbered_keys(value)))
                .collect();
            let numbered = !entries.is_empty()
                && entries
                    .keys()
                    .enumerate()
                    .all(|(index, key)| *key == index.to_string());
            if numbered {
                Value::Array(entries.into_iter().map(|(_, value)| value).collect())
            } else {
                Value::Object(entries)
            }
        }
        other => other,
    }
}

/// `changes` laid over `base`: maps are merged key by key, anything else replaces what was
/// there, as a `#[url]` property takes its first value from the query string.
pub(crate) fn merge(base: Value, changes: Value) -> Value {
    match (base, changes) {
        (Value::Object(mut base), Value::Object(changes)) => {
            for (key, change) in changes {
                let merged = match base.remove(&key) {
                    Some(existing) => merge(existing, change),
                    None => change,
                };
                base.insert(key, merged);
            }
            Value::Object(base)
        }
        (_, changes) => changes,
    }
}

/// The paths that [`merge`] gives a value when it lays `changes` over `base` at `path`: the
/// keys of a map one by one, and whatever else replaces what was there as a whole. They are
/// what the query string changes of a `#[url]` property, spelled as an update would spell them.
pub(crate) fn merged_paths(base: &Value, changes: &Value, path: &str, paths: &mut Vec<String>) {
    match (base, changes) {
        (Value::Object(base), Value::Object(changes)) => {
            for (key, change) in changes {
                let path = format!("{path}.{key}");
                match base.get(key) {
                    Some(existing) => merged_paths(existing, change, &path, paths),
                    None => paths.push(path),
                }
            }
        }
        _ => paths.push(path.to_owned()),
    }
}

/// A field's path as words, for a message: `form.first_name` and `form.firstName` are both
/// `form first name`.
pub(crate) fn words(path: &str) -> String {
    let mut words = String::with_capacity(path.len() + 4);
    let mut previous_lower = false;
    for character in path.chars() {
        if character == '_' || character == '.' {
            words.push(' ');
            previous_lower = false;
        } else if character.is_uppercase() {
            if previous_lower {
                words.push(' ');
            }
            words.extend(character.to_lowercase());
            previous_lower = false;
        } else {
            words.push(character);
            previous_lower = character.is_lowercase() || character.is_ascii_digit();
        }
    }
    words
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

/// Whether `after` holds the model markers of `before`, each as often, and no other: what a
/// query string may leave of a property, which neither makes a marker nor drops one.
pub(crate) fn same_markers(before: &Value, after: &Value) -> bool {
    let (mut before, mut after) = (markers(before), markers(after));
    before.sort_unstable();
    after.sort_unstable();
    before == after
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
            Value::Array(items) => position(segment).and_then(|index| items.get(index)),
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

/// The place in a list that a path's segment names: a number as it is written, without a sign
/// and without zeros in front. Each item then has one path: `items.00` and `items.+0` aren't
/// other names of `items.0`, which a check of the paths a request changes would have to know.
pub(crate) fn position(segment: &str) -> Option<usize> {
    let written_out = segment == "0"
        || (!segment.starts_with('0') && segment.bytes().all(|byte| byte.is_ascii_digit()));
    if written_out {
        segment.parse().ok()
    } else {
        None
    }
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
                let place = position(segment)
                    .filter(|place| *place < items.len())
                    .ok_or_else(|| PathError::Missing(walked()))?;
                &mut items[place]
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
            let place = position(last).ok_or_else(|| PathError::Missing(path.join(".")))?;
            if place < items.len() {
                items[place] = if removal { tombstone.clone() } else { value };
                Ok(())
            } else if place == items.len() && !removal {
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
        let attribute = words(field);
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
                seed.deserialize(Key(key)).map(Some)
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

/// A map's key, read as [`Lenient`] reads text, except that a number or a boolean is read only
/// as it is written: `2`, and not `02`, `+2` or ` 2`; `true`, and not `1` or `on`. A key of a map
/// with numbers for keys then has one spelling, as a place in a list has, so that a check on
/// `scores.2` hears every change of entry 2. Keys that are text stay as they are.
struct Key(String);

/// Whether `text` is a whole number as it is written: digits without zeros in front, with a `-`
/// in front of any number but 0.
fn written_out(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && ((digits == "0" && digits.len() == text.len()) || !digits.starts_with('0'))
}

macro_rules! key_integers {
    ($($method:ident),*) => {
        $(
            fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
                if !written_out(&self.0) {
                    return Err(mismatch(
                        &Value::String(self.0),
                        Expected::Integer,
                        "a number as it is written",
                    ));
                }
                Lenient(Value::String(self.0)).$method(visitor)
            }
        )*
    };
}

macro_rules! key_as_text {
    ($($method:ident),*) => {
        $(
            fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
                Lenient(Value::String(self.0)).$method(visitor)
            }
        )*
    };
}

impl<'de> Deserializer<'de> for Key {
    type Error = LenientError;

    key_integers!(
        deserialize_i8,
        deserialize_i16,
        deserialize_i32,
        deserialize_i64,
        deserialize_i128,
        deserialize_u8,
        deserialize_u16,
        deserialize_u32,
        deserialize_u64,
        deserialize_u128
    );

    key_as_text!(
        deserialize_any,
        deserialize_f32,
        deserialize_f64,
        deserialize_char,
        deserialize_str,
        deserialize_string,
        deserialize_bytes,
        deserialize_byte_buf,
        deserialize_option,
        deserialize_unit,
        deserialize_seq,
        deserialize_map,
        deserialize_identifier,
        deserialize_ignored_any
    );

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, LenientError> {
        match self.0.as_str() {
            "true" => visitor.visit_bool(true),
            "false" => visitor.visit_bool(false),
            _ => Err(mismatch(
                &Value::String(self.0),
                Expected::Boolean,
                "`true` or `false`",
            )),
        }
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        Lenient(Value::String(self.0)).deserialize_unit_struct(name, visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        // A key such as `struct ProductId(u32)` is read as what it wraps is, as written...
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        Lenient(Value::String(self.0)).deserialize_tuple(len, visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        Lenient(Value::String(self.0)).deserialize_tuple_struct(name, len, visitor)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        Lenient(Value::String(self.0)).deserialize_struct(name, fields, visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, LenientError> {
        Lenient(Value::String(self.0)).deserialize_enum(name, variants, visitor)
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
    fn a_path_reads_as_words_in_a_message() {
        assert_eq!(words("form.first_name"), "form first name");
        assert_eq!(words("form.firstName"), "form first name");
        assert_eq!(words("tableSearch"), "table search");
        assert_eq!(words("items.0.sku"), "items 0 sku");
        assert_eq!(words("URL"), "url");
        assert_eq!(words("age"), "age");
    }

    #[test]
    fn a_query_string_is_read_as_a_tree_of_text() {
        let tree = from_query(
            "search=red+shoes&tags[]=a&tags[]=b&filters[status]=open&filters[ids][0]=7&page=2&empty=&flag",
        );
        assert_eq!(
            Value::Object(tree),
            json!({
                "search": "red shoes",
                "tags": ["a", "b"],
                "filters": { "status": "open", "ids": ["7"] },
                "page": "2",
                "empty": "",
                "flag": "",
            })
        );
        // Percent-encoding, in names too; what isn't UTF-8 is left out.
        let tree = from_query("caf%C3%A9=ol%C3%A9&bad=%ff&half=50%&q=a%26b%3Dc");
        assert_eq!(
            Value::Object(tree),
            json!({ "café": "olé", "half": "50%", "q": "a&b=c" })
        );
        // The last one wins, and text gives way to a map of the same name.
        assert_eq!(
            Value::Object(from_query("a=1&a=2&b=1&b[c]=2")),
            json!({ "a": "2", "b": { "c": "2" } })
        );
    }

    #[test]
    fn a_hostile_query_string_reads_as_less_not_as_more() {
        // Too long: nothing is read.
        assert!(from_query(&format!("a={}", "x".repeat(MAX_QUERY_BYTES))).is_empty());
        // Too many pairs: the first ones are read.
        let many: String = (0..1000).map(|index| format!("k{index}=1&")).collect();
        assert_eq!(
            from_query(&many[..many.len().min(MAX_QUERY_BYTES)]).len(),
            MAX_QUERY_PAIRS
        );
        // Too deep, unpaired brackets, no name: left out.
        assert!(from_query(&format!("a{}=1", "[b]".repeat(MAX_QUERY_BRACKETS + 1))).is_empty());
        assert_eq!(
            from_query(&format!("a{}=1", "[b]".repeat(MAX_QUERY_BRACKETS))).len(),
            1
        );
        assert!(
            from_query("a[b=1&[x]=2&=3&a]b[=4")
                .keys()
                .all(|key| key == "a]b[")
        );
        // A model marker can't be named, at any level.
        assert!(
            from_query("form[%00livewire:model]=note&form[key]=2")["form"]
                .get(MODEL_MARKER)
                .is_none()
        );
        assert!(from_query("%00livewire:model=note").is_empty());
        // Numbered keys are a list only when they count up from 0.
        assert_eq!(
            Value::Object(from_query("a[1]=x&a[0]=y")),
            json!({ "a": { "1": "x", "0": "y" } })
        );
        assert_eq!(
            Value::Object(from_query("0=a&1=b")),
            json!({ "0": "a", "1": "b" })
        );
    }

    #[test]
    fn an_empty_bracket_takes_the_number_after_the_highest_one() {
        let read = |query: &str| Value::Object(from_query(query));
        let keys = |query: &str| -> Vec<String> {
            from_query(query)["a"]
                .as_object()
                .map(|entries| entries.keys().cloned().collect())
                .unwrap_or_default()
        };
        // As in PHP, `[]` never takes a key that is there.
        assert_eq!(read("a[1]=x&a[]=y"), json!({ "a": { "1": "x", "2": "y" } }));
        assert_eq!(
            read("a[]=x&a[k]=y&a[]=z"),
            json!({ "a": { "0": "x", "k": "y", "1": "z" } })
        );
        assert_eq!(keys("a[5]=x&a[]=y&a[2]=z&a[]=w"), ["5", "6", "2", "7"]);
        assert_eq!(
            read("f[tags][3]=x&f[tags][]=y")["f"]["tags"],
            json!({ "3": "x", "4": "y" })
        );
        // A key counts as a number when it is written as one.
        assert_eq!(
            keys("a[07]=x&a[-3]=y&a[+9]=z&a[]=w"),
            ["07", "-3", " 9", "0"]
        );
        // Numbers that count up from 0 are a list, as before.
        assert_eq!(read("a[0]=x&a[]=y&a[]=z"), json!({ "a": ["x", "y", "z"] }));
        assert_eq!(read("a[]=x&a[1]=y&a[]=z"), json!({ "a": ["x", "y", "z"] }));
        // Where no number follows the highest one, the value is left out.
        let highest = usize::MAX.to_string();
        assert_eq!(keys(&format!("a[{highest}]=x&a[]=y")), [highest]);
    }

    #[test]
    fn a_map_keeps_the_order_its_keys_came_in() {
        // What serde_json's `preserve_order` gives. A query string's list is told by the order
        // of its keys, so the crate asks for the feature itself, whoever else does.
        let mut map = Map::new();
        for key in ["b", "a", "10", "9"] {
            map.insert(key.to_owned(), Value::Null);
        }
        assert_eq!(map.keys().collect::<Vec<_>>(), ["b", "a", "10", "9"]);
        assert_eq!(
            lists_of_numbered_keys(json!({ "0": "a", "1": "b" })),
            json!(["a", "b"])
        );
        let backwards = from_query("a[1]=x&a[0]=y");
        assert!(backwards["a"].is_object());
        assert!(include_str!("../Cargo.toml").contains("\"preserve_order\""));
    }

    #[test]
    fn a_numbered_key_is_read_as_it_is_written_by_the_crates_reader() {
        // The crate's own reader, which properties, input and state go through.
        for other in ["02", "+2", " 2", "2 ", "002", "-0", "2.0", ""] {
            let mut raw = Map::new();
            raw.insert(other.to_owned(), json!("b"));
            let raw = Value::Object(raw);
            assert!(
                from_value::<BTreeMap<u32, String>>(raw.clone()).is_err(),
                "{other:?}"
            );
            assert!(
                from_value::<BTreeMap<i64, String>>(raw).is_err(),
                "{other:?}"
            );
        }
        for (written, key) in [("0", 0_i64), ("2", 2), ("-3", -3), ("10", 10)] {
            let read = from_value::<BTreeMap<i64, String>>(json!({ written: "a" })).unwrap();
            assert_eq!(read.keys().collect::<Vec<_>>(), [&key], "{written:?}");
        }
        // A key that is text stays as it came; a boolean is `true` or `false`.
        let text = from_value::<BTreeMap<String, u8>>(json!({ "02": 1, "+2": 2, " 2": 3 }));
        assert_eq!(text.unwrap().len(), 3);
        assert!(from_value::<BTreeMap<bool, u8>>(json!({ "true": 1, "false": 0 })).is_ok());
        for other in ["1", "on", "TRUE", " true"] {
            let mut raw = Map::new();
            raw.insert(other.to_owned(), json!(1));
            assert!(
                from_value::<BTreeMap<bool, u8>>(Value::Object(raw)).is_err(),
                "{other:?}"
            );
        }
        // Values are read as before: `"02"` still fills a number.
        assert_eq!(from_value::<u32>(json!("02")).unwrap(), 2);
    }

    #[test]
    fn a_key_in_another_shape_is_read_as_it_is_written_too() {
        #[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
        struct ProductId(u32);

        #[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
        #[serde(rename_all = "snake_case")]
        enum Stage {
            Draft,
            Published,
        }

        // A key that wraps a number is read as the number is.
        let read = from_value::<BTreeMap<ProductId, String>>(json!({ "7": "a" })).unwrap();
        assert_eq!(read.keys().collect::<Vec<_>>(), [&ProductId(7)]);
        for other in ["07", "+7", " 7"] {
            let mut raw = Map::new();
            raw.insert(other.to_owned(), json!("a"));
            let read = from_value::<BTreeMap<ProductId, String>>(Value::Object(raw));
            assert!(read.is_err(), "{other:?}");
        }
        // A key that names a variant names it as serde does, and nothing else does.
        let read = from_value::<BTreeMap<Stage, u8>>(json!({ "draft": 1, "published": 2 }));
        assert_eq!(read.unwrap().len(), 2);
        for other in ["Draft", " draft", "draft ", "DRAFT", "0"] {
            let mut raw = Map::new();
            raw.insert(other.to_owned(), json!(1));
            let read = from_value::<BTreeMap<Stage, u8>>(Value::Object(raw));
            assert!(read.is_err(), "{other:?}");
        }
        // The widest numbers, as the server writes them.
        let edges = json!({ "-9223372036854775808": 1, "9223372036854775807": 2 });
        assert_eq!(from_value::<BTreeMap<i64, u8>>(edges).unwrap().len(), 2);
        let widest = json!({ "18446744073709551615": 1 });
        assert_eq!(
            from_value::<BTreeMap<u64, u8>>(widest).unwrap()[&u64::MAX],
            1
        );
        assert!(from_value::<BTreeMap<u8, u8>>(json!({ "256": 1 })).is_err());
        assert!(from_value::<BTreeMap<u8, u8>>(json!({ "-1": 1 })).is_err());
    }

    #[test]
    fn a_place_in_a_list_is_spelled_one_way() {
        for (segment, place) in [("0", Some(0)), ("7", Some(7)), ("10", Some(10))] {
            assert_eq!(position(segment), place, "{segment}");
        }
        for segment in [
            "00", "07", "+7", "-0", " 7", "7 ", "", "x", "1e1", "0x1", "\u{663}",
        ] {
            assert_eq!(position(segment), None, "{segment:?}");
        }
        assert_eq!(position(&format!("{}0", usize::MAX)), None);
    }

    #[test]
    fn a_url_value_is_laid_over_the_default() {
        let base = json!({ "status": "any", "range": { "from": 1, "to": 9 }, "tags": ["a", "b"] });
        let merged = merge(base, json!({ "range": { "to": "5" }, "tags": ["c"] }));
        assert_eq!(
            merged,
            json!({ "status": "any", "range": { "from": 1, "to": "5" }, "tags": ["c"] })
        );
        assert_eq!(merge(json!("old"), json!("new")), json!("new"));
    }

    #[test]
    fn what_a_url_value_changes_is_named_path_by_path() {
        let paths = |base: Value, changes: Value| {
            let mut paths = Vec::new();
            merged_paths(&base, &changes, "filters", &mut paths);
            paths
        };
        let base = json!({ "status": "any", "range": { "from": 1, "to": 9 }, "tags": ["a", "b"] });
        // A map is changed key by key, a list as a whole, and a new key as a whole.
        assert_eq!(
            paths(
                base.clone(),
                json!({ "range": { "to": "5" }, "tags": ["c"], "more": { "x": "1" } })
            ),
            ["filters.range.to", "filters.tags", "filters.more"]
        );
        // What isn't a map over a map replaces everything there.
        assert_eq!(paths(base.clone(), json!("text")), ["filters"]);
        assert_eq!(
            paths(base.clone(), json!({ "range": "all" })),
            ["filters.range"]
        );
        assert_eq!(paths(json!("text"), json!({ "a": "1" })), ["filters"]);
        assert_eq!(paths(json!(["a"]), json!({ "0": "b" })), ["filters"]);
        // Each path is one that `merge` gives a value, and no other value changes.
        let changes = json!({ "range": { "to": "5" }, "status": "open" });
        let merged = merge(base.clone(), changes.clone());
        assert_eq!(
            paths(base.clone(), changes),
            ["filters.range.to", "filters.status"]
        );
        assert_eq!(merged["range"]["from"], base["range"]["from"]);
        assert_eq!(merged["tags"], base["tags"]);
    }

    #[test]
    fn a_query_string_leaves_every_model_marker_as_it_is() {
        let marker = |key: &str| json!({ MODEL_MARKER: "note", "key": key });
        let before = json!({ "note": marker("7"), "others": [marker("8")], "comment": "" });
        let beside = json!({ "note": marker("7"), "others": [marker("8")], "comment": "hi" });
        assert!(same_markers(&before, &beside));
        for after in [
            json!({ "note": marker("9"), "others": [marker("8")], "comment": "" }),
            json!({ "note": null, "others": [marker("8")], "comment": "" }),
            json!({ "note": marker("7"), "others": [], "comment": "" }),
            json!({ "note": marker("7"), "others": [marker("8"), marker("8")], "comment": "" }),
            json!({ "note": { MODEL_MARKER: "note", "key": "7", "more": 1 }, "others": [marker("8")] }),
            json!("gone"),
        ] {
            assert!(!same_markers(&before, &after), "{after}");
        }
        assert!(same_markers(
            &json!({ "a": 1 }),
            &json!("anything without one")
        ));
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
