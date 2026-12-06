//! Reading and writing many items at once: `BatchGetItem` and `BatchWriteItem`.

use std::collections::HashMap;
use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::client::Connection;
use crate::error::Error;
use crate::model::{Model, item_of, stamp, stamp_with, timestamp};
use crate::query::{key_of, model_connection, unmarshal};
use crate::value::{IntoKey, Item, item_from_json, item_json};

/// DynamoDB reads at most this many keys in one `BatchGetItem`.
const GET_LIMIT: usize = 100;

/// DynamoDB writes at most this many items in one `BatchWriteItem`.
const WRITE_LIMIT: usize = 25;

/// How many times keys or items DynamoDB left unprocessed are sent again.
const ROUNDS: u32 = 8;

/// The items with these keys, in the order of the keys.
pub(crate) async fn find_many<M: Model>(keys: Vec<Item>) -> Result<Vec<M>, Error> {
    let connection = model_connection::<M>()?;
    let table = connection.table_name(M::TABLE);
    let names = M::KEY.names();
    let mut found: HashMap<String, Item> = HashMap::new();

    let mut unique: Vec<Item> = Vec::new();
    for key in &keys {
        if !unique.contains(key) {
            unique.push(key.clone());
        }
    }

    for chunk in unique.chunks(GET_LIMIT) {
        let mut request = json!({
            table.clone(): {
                "Keys": chunk.iter().map(item_json).collect::<Vec<_>>(),
                "ConsistentRead": true,
            }
        });
        let mut round = 0;
        loop {
            let answer = connection
                .call("BatchGetItem", json!({ "RequestItems": request }))
                .await?;
            if let Some(items) = answer["Responses"][&table].as_array() {
                for item in items {
                    let item = read(item, "BatchGetItem")?;
                    found.insert(fingerprint(&item, &names), item);
                }
            }

            let unprocessed = answer
                .get("UnprocessedKeys")
                .filter(|keys| keys.as_object().is_some_and(|keys| !keys.is_empty()));
            match unprocessed {
                Some(unprocessed) => {
                    round += 1;
                    if round > ROUNDS {
                        return Err(Error::Service {
                            operation: "BatchGetItem".to_owned(),
                            status: 400,
                            code: "ProvisionedThroughputExceededException".to_owned(),
                            message: format!("keys were still unprocessed after {ROUNDS} rounds"),
                        });
                    }
                    request = unprocessed.clone();
                    pause(round).await;
                }
                None => break,
            }
        }
    }

    keys.iter()
        .filter_map(|key| found.get(&fingerprint(key, &names)).cloned())
        .map(|item| unmarshal(M::TABLE, item))
        .collect()
}

/// Put these models, setting their timestamps.
pub(crate) async fn save_many<M: Model>(models: &mut [M]) -> Result<(), Error> {
    let connection = model_connection::<M>()?;
    let table = connection.table_name(M::TABLE);
    let mut items = Vec::with_capacity(models.len());
    for model in models.iter() {
        let mut item = item_of(model)?;
        stamp::<M>(&mut item, true);
        item.clone().into_key(&M::KEY, M::TABLE)?;
        items.push(item);
    }

    let requests: Vec<(String, Value)> = items
        .iter()
        .map(|item| {
            (
                table.clone(),
                json!({ "PutRequest": { "Item": item_json(item) } }),
            )
        })
        .collect();
    write_all(&connection, requests).await?;

    if M::TIMESTAMPS {
        for (model, item) in models.iter_mut().zip(items) {
            *model = unmarshal(M::TABLE, item)?;
        }
    }
    Ok(())
}

/// Delete the items with these keys.
pub(crate) async fn destroy_many<M: Model>(keys: Vec<Item>) -> Result<(), Error> {
    let connection = model_connection::<M>()?;
    let table = connection.table_name(M::TABLE);
    let requests = keys
        .iter()
        .map(|key| {
            (
                table.clone(),
                json!({ "DeleteRequest": { "Key": item_json(key) } }),
            )
        })
        .collect();

    write_all(&connection, requests).await
}

/// Send write requests 25 at a time, sending again what DynamoDB left unprocessed.
async fn write_all(connection: &Connection, requests: Vec<(String, Value)>) -> Result<(), Error> {
    for chunk in requests.chunks(WRITE_LIMIT) {
        let mut items = Map::new();
        for (table, request) in chunk {
            let entry = items
                .entry(table.clone())
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(list) = entry {
                list.push(request.clone());
            }
        }

        let mut request = Value::Object(items);
        let mut round = 0;
        loop {
            let answer = connection
                .call("BatchWriteItem", json!({ "RequestItems": request }))
                .await?;
            let unprocessed = answer
                .get("UnprocessedItems")
                .filter(|items| items.as_object().is_some_and(|items| !items.is_empty()));
            match unprocessed {
                Some(unprocessed) => {
                    round += 1;
                    if round > ROUNDS {
                        return Err(Error::Service {
                            operation: "BatchWriteItem".to_owned(),
                            status: 400,
                            code: "ProvisionedThroughputExceededException".to_owned(),
                            message: format!("items were still unprocessed after {ROUNDS} rounds"),
                        });
                    }
                    request = unprocessed.clone();
                    pause(round).await;
                }
                None => break,
            }
        }
    }

    Ok(())
}

/// Wait a little longer each round before sending unprocessed requests again.
async fn pause(round: u32) {
    let millis = 50_u64.saturating_mul(1 << round.min(6));
    tokio::time::sleep(Duration::from_millis(millis)).await;
}

/// The key attributes of an item, as text that is the same for the same key.
fn fingerprint(item: &Item, names: &[&str]) -> String {
    names
        .iter()
        .map(|name| {
            item.get(*name)
                .map(|value| json!(value).to_string())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

fn read(json: &Value, operation: &str) -> Result<Item, Error> {
    item_from_json(json).map_err(|reason| Error::InvalidResponse {
        operation: operation.to_owned(),
        reason,
    })
}

/// Writes and deletes on several tables, sent together with `BatchWriteItem`, from
/// [`batch_write`].
///
/// ```no_run
/// # use laravel_dynamodb::{Model, KeySchema, KeyType};
/// # #[derive(serde::Serialize, serde::Deserialize)]
/// # struct Order { customer_id: String, order_id: String }
/// # impl Model for Order {
/// #     const TABLE: &'static str = "orders";
/// #     const KEY: KeySchema = KeySchema::hash("customer_id", KeyType::String).range("order_id", KeyType::String);
/// # }
/// # #[derive(serde::Serialize, serde::Deserialize)]
/// # struct Cart { id: String }
/// # impl Model for Cart {
/// #     const TABLE: &'static str = "carts";
/// #     const KEY: KeySchema = KeySchema::hash("id", KeyType::String);
/// # }
/// # async fn example(order: Order) -> Result<(), laravel_dynamodb::Error> {
/// laravel_dynamodb::batch_write()
///     .put(&order)
///     .delete::<Cart>("cart-7")
///     .await?;
/// # Ok(()) }
/// ```
#[derive(Default)]
#[must_use = "a batch does nothing until it is awaited"]
pub struct BatchWrite {
    requests: Vec<Result<Pending, Error>>,
}

/// Write requests, each with the full name of its table.
type Requests = Vec<(String, Value)>;

/// One write of a batch, before it is sent.
struct Pending {
    connection: Option<&'static str>,
    table: &'static str,
    write: Write,
}

enum Write {
    /// An item, with the names of its timestamps when the model has them.
    Put(Item, Option<(&'static str, &'static str)>),
    Delete(Item),
}

/// Start a batch of writes and deletes.
pub fn batch_write() -> BatchWrite {
    BatchWrite::default()
}

impl fmt::Debug for BatchWrite {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BatchWrite")
            .field("requests", &self.requests.len())
            .finish()
    }
}

impl BatchWrite {
    /// Put a model's item, replacing the item with the same key. Its timestamps are set in
    /// the item, not in the model.
    pub fn put<M: Model>(mut self, model: &M) -> Self {
        self.requests.push(item_of(model).and_then(|item| {
            item.clone().into_key(&M::KEY, M::TABLE)?;
            let timestamps = M::TIMESTAMPS.then_some((M::CREATED_AT, M::UPDATED_AT));
            Ok(Pending {
                connection: M::CONNECTION,
                table: M::TABLE,
                write: Write::Put(item, timestamps),
            })
        }));
        self
    }

    /// Delete the item with this key.
    pub fn delete<M: Model>(mut self, key: impl IntoKey) -> Self {
        self.requests.push(key_of::<M>(key).map(|key| Pending {
            connection: M::CONNECTION,
            table: M::TABLE,
            write: Write::Delete(key),
        }));
        self
    }
}

impl IntoFuture for BatchWrite {
    type Output = Result<(), Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let dynamodb = crate::client::DynamoDb::require()?;
            let mut by_connection: Vec<(Option<&'static str>, Requests)> = Vec::new();
            for pending in self.requests {
                let Pending {
                    connection: connection_name,
                    table,
                    write,
                } = pending?;
                let request = match write {
                    Write::Put(mut item, timestamps) => {
                        if let Some(names) = timestamps {
                            stamp_with(&mut item, names, true, timestamp());
                        }
                        json!({ "PutRequest": { "Item": item_json(&item) } })
                    }
                    Write::Delete(key) => json!({ "DeleteRequest": { "Key": item_json(&key) } }),
                };
                let connection = dynamodb.connection(connection_name)?;
                let entry = match by_connection
                    .iter_mut()
                    .find(|(name, _)| *name == connection_name)
                {
                    Some(entry) => entry,
                    None => {
                        by_connection.push((connection_name, Vec::new()));
                        by_connection.last_mut().expect("just pushed")
                    }
                };
                entry.1.push((connection.table_name(table), request));
            }

            for (connection_name, requests) in by_connection {
                let connection = dynamodb.connection(connection_name)?;
                write_all(&connection, requests).await?;
            }
            Ok(())
        })
    }
}
