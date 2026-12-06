//! Items and attribute values, and the keys that find items.

use std::collections::HashMap;

use serde::Serialize;
use serde::de::DeserializeOwned;
pub use serde_dynamo::{AttributeValue, Item};
use serde_json::Value;

use crate::definition::{KeySchema, KeyType};
use crate::error::{Error, marshal};

/// Turn a value into a DynamoDB item, as the PHP package's `DynamoDb::marshalItem` does.
///
/// Struct fields and map entries become attributes. Strings are `S`, numbers `N`, booleans
/// `BOOL`, `None` `NULL`, lists `L` and maps `M`. Bytes marked with
/// `#[serde(with = "serde_bytes")]` are `B`, and the [`serde_dynamo`] helpers give sets:
///
/// ```
/// use serde::Serialize;
/// use laravel_dynamodb::{AttributeValue, marshal_item};
///
/// #[derive(Serialize)]
/// struct Article {
///     id: String,
///     views: u32,
///     #[serde(with = "laravel_dynamodb::serde_dynamo::string_set")]
///     tags: Vec<String>,
/// }
///
/// let item = marshal_item(&Article { id: "a-1".into(), views: 3, tags: vec!["rust".into()] })?;
///
/// assert_eq!(item["views"], AttributeValue::N("3".into()));
/// assert_eq!(item["tags"], AttributeValue::Ss(vec!["rust".into()]));
/// # Ok::<(), laravel_dynamodb::Error>(())
/// ```
///
/// # Errors
///
/// Fails when the value isn't a struct or a map, or holds something DynamoDB can't store.
pub fn marshal_item<T: Serialize + ?Sized>(value: &T) -> Result<Item, Error> {
    serde_dynamo::to_item(value).map_err(marshal)
}

/// Turn a value into one DynamoDB attribute value, as `DynamoDb::marshalValue` does.
///
/// # Errors
///
/// Fails when the value holds something DynamoDB can't store.
pub fn marshal_value<T: Serialize + ?Sized>(value: &T) -> Result<AttributeValue, Error> {
    serde_dynamo::to_attribute_value(value).map_err(marshal)
}

/// Read an item into a type, as `DynamoDb::unmarshalItem` does.
///
/// # Errors
///
/// Fails when the item doesn't fit the type.
pub fn unmarshal_item<T: DeserializeOwned>(item: Item) -> Result<T, Error> {
    serde_dynamo::from_item(item).map_err(|error| Error::Unmarshal {
        table: String::new(),
        target: std::any::type_name::<T>().to_owned(),
        reason: error.to_string(),
    })
}

/// Read one attribute value into a type, as `DynamoDb::unmarshalValue` does.
///
/// # Errors
///
/// Fails when the value doesn't fit the type.
pub fn unmarshal_value<T: DeserializeOwned>(value: AttributeValue) -> Result<T, Error> {
    serde_dynamo::from_attribute_value(value).map_err(|error| Error::Unmarshal {
        table: String::new(),
        target: std::any::type_name::<T>().to_owned(),
        reason: error.to_string(),
    })
}

/// An item as DynamoDB's JSON writes it: `{"id": {"S": "a-1"}}`.
pub(crate) fn item_json(item: &Item) -> Value {
    serde_json::to_value(item).unwrap_or(Value::Null)
}

pub(crate) fn value_json(value: &AttributeValue) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// Read an item from DynamoDB's JSON.
pub(crate) fn item_from_json(json: &Value) -> Result<Item, String> {
    serde_json::from_value(json.clone()).map_err(|error| error.to_string())
}

/// One part of a key: a string, a number or binary data.
///
/// Strings, integers and [`AttributeValue`]s are key parts. A key with a partition key and a
/// sort key is a pair of them.
pub trait KeyPart {
    /// The part as an attribute value.
    fn into_attribute(self) -> AttributeValue;
}

impl KeyPart for AttributeValue {
    fn into_attribute(self) -> AttributeValue {
        self
    }
}

impl KeyPart for &str {
    fn into_attribute(self) -> AttributeValue {
        AttributeValue::S(self.to_owned())
    }
}

impl KeyPart for String {
    fn into_attribute(self) -> AttributeValue {
        AttributeValue::S(self)
    }
}

impl KeyPart for &String {
    fn into_attribute(self) -> AttributeValue {
        AttributeValue::S(self.clone())
    }
}

macro_rules! numeric_key_parts {
    ($($type:ty),*) => {$(
        impl KeyPart for $type {
            fn into_attribute(self) -> AttributeValue {
                AttributeValue::N(self.to_string())
            }
        }
    )*};
}

numeric_key_parts!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize
);

/// A key that finds one item: one [`KeyPart`] for a table with only a partition key, a pair
/// `(partition, sort)` for a composite key, or an [`Item`] holding the key attributes, such
/// as [`Page::last_key`](crate::Page::last_key) gives.
pub trait IntoKey {
    /// The key as an item of key attributes, checked against the table's key.
    ///
    /// # Errors
    ///
    /// Fails when the key doesn't have the parts the table's key has.
    fn into_key(self, schema: &KeySchema, table: &str) -> Result<Item, Error>;
}

impl<T: KeyPart> IntoKey for T {
    fn into_key(self, schema: &KeySchema, table: &str) -> Result<Item, Error> {
        if let Some(range) = schema.range {
            return Err(Error::InvalidKey {
                table: table.to_owned(),
                reason: format!(
                    "the key has a sort key, `{}`, so pass a pair: (partition, sort)",
                    range.name
                ),
            });
        }

        key_item(schema, table, [self.into_attribute()].into_iter())
    }
}

impl<A: KeyPart, B: KeyPart> IntoKey for (A, B) {
    fn into_key(self, schema: &KeySchema, table: &str) -> Result<Item, Error> {
        if schema.range.is_none() {
            return Err(Error::InvalidKey {
                table: table.to_owned(),
                reason: format!(
                    "the key is only the partition key `{}`, so pass one value",
                    schema.hash.name
                ),
            });
        }

        key_item(
            schema,
            table,
            [self.0.into_attribute(), self.1.into_attribute()].into_iter(),
        )
    }
}

impl IntoKey for Item {
    fn into_key(self, schema: &KeySchema, table: &str) -> Result<Item, Error> {
        let mut item = self;
        let values = schema
            .names()
            .into_iter()
            .map(|name| {
                item.remove(name).ok_or_else(|| Error::InvalidKey {
                    table: table.to_owned(),
                    reason: format!("the key has no `{name}`"),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;

        key_item(schema, table, values.into_iter())
    }
}

impl IntoKey for &Item {
    fn into_key(self, schema: &KeySchema, table: &str) -> Result<Item, Error> {
        self.clone().into_key(schema, table)
    }
}

impl IntoKey for HashMap<String, AttributeValue> {
    fn into_key(self, schema: &KeySchema, table: &str) -> Result<Item, Error> {
        Item::from(self).into_key(schema, table)
    }
}

fn key_item(
    schema: &KeySchema,
    table: &str,
    values: impl Iterator<Item = AttributeValue>,
) -> Result<Item, Error> {
    let mut item = Item::default();
    for (attribute, value) in std::iter::once(schema.hash).chain(schema.range).zip(values) {
        let fits = matches!(
            (attribute.kind, &value),
            (KeyType::String, AttributeValue::S(text)) if !text.is_empty()
        ) || matches!(
            (attribute.kind, &value),
            (KeyType::Number, AttributeValue::N(_))
        ) || matches!((attribute.kind, &value), (KeyType::Binary, AttributeValue::B(bytes)) if !bytes.is_empty());
        if !fits {
            return Err(Error::InvalidKey {
                table: table.to_owned(),
                reason: format!(
                    "`{}` is a {} key, and {} isn't one",
                    attribute.name,
                    match attribute.kind {
                        KeyType::String => "non-empty string",
                        KeyType::Number => "number",
                        KeyType::Binary => "non-empty binary",
                    },
                    describe(&value)
                ),
            });
        }
        item.insert(attribute.name.to_owned(), value);
    }

    Ok(item)
}

/// A short description of a value, for error messages.
pub(crate) fn describe(value: &AttributeValue) -> String {
    match value {
        AttributeValue::S(text) => format!("the string {text:?}"),
        AttributeValue::N(number) => format!("the number {number}"),
        AttributeValue::B(_) => "binary data".to_owned(),
        AttributeValue::Bool(flag) => format!("the boolean {flag}"),
        AttributeValue::Null(_) => "null".to_owned(),
        AttributeValue::M(_) => "a map".to_owned(),
        AttributeValue::L(_) => "a list".to_owned(),
        AttributeValue::Ss(_) => "a string set".to_owned(),
        AttributeValue::Ns(_) => "a number set".to_owned(),
        AttributeValue::Bs(_) => "a binary set".to_owned(),
    }
}

/// A key as text, for error messages: `customer_id = "c-1", order_id = "o-9"`.
pub(crate) fn key_text(schema: &KeySchema, key: &Item) -> String {
    schema
        .names()
        .into_iter()
        .map(|name| {
            let value = key.get(name).map_or_else(
                || "?".to_owned(),
                |value| match value {
                    AttributeValue::S(text) => format!("{text:?}"),
                    AttributeValue::N(number) => number.clone(),
                    other => describe(other),
                },
            );
            format!("{name} = {value}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The attributes of an item that make up a key.
pub(crate) fn pick(item: &Item, names: &[&str]) -> Item {
    let mut picked = Item::default();
    for name in names {
        if let Some(value) = item.get(*name) {
            picked.insert((*name).to_owned(), value.clone());
        }
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIMPLE: KeySchema = KeySchema::hash("id", KeyType::String);
    const COMPOSITE: KeySchema =
        KeySchema::hash("customer_id", KeyType::String).range("placed_at", KeyType::Number);

    #[test]
    fn a_single_value_is_a_simple_key() {
        let key = "a-1".into_key(&SIMPLE, "articles").unwrap();

        assert_eq!(key.len(), 1);
        assert_eq!(key["id"], AttributeValue::S("a-1".into()));
    }

    #[test]
    fn a_pair_is_a_composite_key() {
        let key = ("c-1", 1_765_000_000_u64)
            .into_key(&COMPOSITE, "orders")
            .unwrap();

        assert_eq!(key["customer_id"], AttributeValue::S("c-1".into()));
        assert_eq!(key["placed_at"], AttributeValue::N("1765000000".into()));
    }

    #[test]
    fn a_key_must_have_the_tables_parts_and_types() {
        assert!(matches!(
            "c-1".into_key(&COMPOSITE, "orders"),
            Err(Error::InvalidKey { .. })
        ));
        assert!(matches!(
            ("a", "b").into_key(&SIMPLE, "articles"),
            Err(Error::InvalidKey { .. })
        ));
        let wrong = ("c-1", "yesterday")
            .into_key(&COMPOSITE, "orders")
            .unwrap_err();
        assert_eq!(
            wrong.to_string(),
            "Invalid key for `orders`: `placed_at` is a number key, and the string \"yesterday\" isn't one"
        );
        assert!("".into_key(&SIMPLE, "articles").is_err());
    }

    #[test]
    fn an_item_keeps_only_its_key_attributes() {
        let mut item = Item::default();
        item.insert("customer_id".into(), AttributeValue::S("c-1".into()));
        item.insert("placed_at".into(), AttributeValue::N("5".into()));
        item.insert("total".into(), AttributeValue::N("10".into()));

        let key = item.into_key(&COMPOSITE, "orders").unwrap();

        assert_eq!(key.len(), 2);
        assert_eq!(
            key_text(&COMPOSITE, &key),
            "customer_id = \"c-1\", placed_at = 5"
        );
    }

    #[test]
    fn values_and_items_go_both_ways() {
        #[derive(Serialize, serde::Deserialize, Debug, PartialEq)]
        struct Article {
            id: String,
            views: u32,
            draft: bool,
            note: Option<String>,
        }

        let article = Article {
            id: "a-1".into(),
            views: 3,
            draft: false,
            note: None,
        };
        let item = marshal_item(&article).unwrap();

        assert_eq!(item["views"], AttributeValue::N("3".into()));
        assert_eq!(item["draft"], AttributeValue::Bool(false));
        assert_eq!(item["note"], AttributeValue::Null(true));
        assert_eq!(item_json(&item)["id"], serde_json::json!({ "S": "a-1" }));
        assert_eq!(unmarshal_item::<Article>(item).unwrap(), article);
        assert_eq!(
            marshal_value(&[1, 2]).unwrap(),
            AttributeValue::L(vec![
                AttributeValue::N("1".into()),
                AttributeValue::N("2".into())
            ])
        );
        assert_eq!(
            unmarshal_value::<u8>(AttributeValue::N("7".into())).unwrap(),
            7
        );
    }
}
