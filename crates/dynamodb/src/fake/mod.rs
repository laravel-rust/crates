//! An in-memory DynamoDB for your application's tests.

mod eval;
mod expr;
mod number;
mod reserved;
mod table;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Map, Value, json};

use self::table::{Table, not_found, validation};
use crate::client::DynamoDb;
use crate::definition::TableDefinition;
use crate::model::Model;
use crate::query::unmarshal;
use crate::value::{IntoKey, Item, item_json};

/// An error the fake answers with, as DynamoDB would.
#[derive(Debug, Clone)]
pub(crate) struct Failure {
    pub status: u16,
    pub code: String,
    pub message: String,
}

/// A request the application sent while the fake was active.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    /// The connection it was sent on.
    pub connection: String,
    /// The operation, such as `PutItem`.
    pub operation: String,
    /// The request body, in DynamoDB's JSON.
    pub body: Value,
}

impl Request {
    /// The table the request names, if it names one.
    #[must_use]
    pub fn table(&self) -> Option<&str> {
        self.body.get("TableName").and_then(Value::as_str)
    }
}

#[derive(Debug, Default)]
struct State {
    /// Tables by connection, then by name.
    tables: BTreeMap<String, BTreeMap<String, Table>>,
    requests: Vec<Request>,
    failures: HashMap<String, VecDeque<Failure>>,
}

/// The tables of a faked application.
#[derive(Debug, Default)]
pub(crate) struct Store {
    state: Mutex<State>,
}

impl Store {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn handle(
        &self,
        connection: &str,
        operation: &str,
        body: &Value,
    ) -> Result<Value, Failure> {
        let mut state = self.lock();
        state.requests.push(Request {
            connection: connection.to_owned(),
            operation: operation.to_owned(),
            body: body.clone(),
        });
        if let Some(failure) = state
            .failures
            .get_mut(operation)
            .and_then(VecDeque::pop_front)
        {
            return Err(failure);
        }

        let tables = state.tables.entry(connection.to_owned()).or_default();
        run(tables, operation, body)
    }

    fn create(&self, connection: &str, request: &Value) -> Result<(), Failure> {
        let mut state = self.lock();
        let tables = state.tables.entry(connection.to_owned()).or_default();
        let table = Table::create(request)?;
        tables.entry(table.name().to_owned()).or_insert(table);
        Ok(())
    }

    fn items(&self, connection: &str, table: &str) -> Option<Vec<Item>> {
        self.lock()
            .tables
            .get(connection)
            .and_then(|tables| tables.get(table))
            .map(Table::items)
    }
}

/// Run one operation on a connection's tables.
fn run(
    tables: &mut BTreeMap<String, Table>,
    operation: &str,
    body: &Value,
) -> Result<Value, Failure> {
    let name = body["TableName"].as_str().unwrap_or_default().to_owned();
    let table = |tables: &BTreeMap<String, Table>| {
        tables.get(&name).cloned().ok_or_else(|| not_found(&name))
    };

    match operation {
        "CreateTable" => {
            let created = Table::create(body)?;
            if tables.contains_key(created.name()) {
                return Err(Failure {
                    status: 400,
                    code: "ResourceInUseException".to_owned(),
                    message: format!("Table already exists: {}", created.name()),
                });
            }
            let description = created.describe("ACTIVE");
            tables.insert(created.name().to_owned(), created);
            Ok(json!({ "TableDescription": description }))
        }
        "DescribeTable" => Ok(json!({ "Table": table(tables)?.describe("ACTIVE") })),
        "DeleteTable" => {
            let removed = tables.remove(&name).ok_or_else(|| not_found(&name))?;
            Ok(json!({ "TableDescription": removed.describe("DELETING") }))
        }
        "ListTables" => {
            let limit = body["Limit"].as_u64().unwrap_or(100).clamp(1, 100) as usize;
            let start = body["ExclusiveStartTableName"].as_str();
            let names: Vec<&String> = tables
                .keys()
                .filter(|table| start.is_none_or(|start| table.as_str() > start))
                .collect();
            let mut answer = json!({ "TableNames": names.iter().take(limit).collect::<Vec<_>>() });
            if names.len() > limit {
                answer["LastEvaluatedTableName"] = json!(names[limit - 1]);
            }
            Ok(answer)
        }
        "GetItem" => tables
            .get(&name)
            .ok_or_else(|| not_found(&name))?
            .get_item(body),
        "PutItem" => tables
            .get_mut(&name)
            .ok_or_else(|| not_found(&name))?
            .put_item(body),
        "UpdateItem" => tables
            .get_mut(&name)
            .ok_or_else(|| not_found(&name))?
            .update_item(body),
        "DeleteItem" => tables
            .get_mut(&name)
            .ok_or_else(|| not_found(&name))?
            .delete_item(body),
        "Query" => tables
            .get(&name)
            .ok_or_else(|| not_found(&name))?
            .read(body, false),
        "Scan" => tables
            .get(&name)
            .ok_or_else(|| not_found(&name))?
            .read(body, true),
        "BatchGetItem" => {
            let requests = body["RequestItems"]
                .as_object()
                .ok_or_else(|| validation("RequestItems is required"))?;
            let keys: usize = requests
                .values()
                .map(|request| request["Keys"].as_array().map_or(0, Vec::len))
                .sum();
            if requests.is_empty() || keys == 0 {
                return Err(validation(
                    "1 validation error detected: Value at 'requestItems' failed to satisfy constraint: Member must have length greater than or equal to 1",
                ));
            }
            if keys > 100 {
                return Err(validation(
                    "Too many items requested for the BatchGetItem call",
                ));
            }
            let mut responses = Map::new();
            for (table_name, request) in requests {
                let table = tables
                    .get(table_name)
                    .ok_or_else(|| not_found(table_name))?;
                responses.insert(table_name.clone(), Value::Array(table.get_many(request)?));
            }
            Ok(json!({ "Responses": responses, "UnprocessedKeys": {} }))
        }
        "BatchWriteItem" => {
            let requests = body["RequestItems"]
                .as_object()
                .ok_or_else(|| validation("RequestItems is required"))?;
            let count: usize = requests
                .values()
                .map(|list| list.as_array().map_or(0, Vec::len))
                .sum();
            if requests.is_empty() || count == 0 {
                return Err(validation(
                    "1 validation error detected: Value at 'requestItems' failed to satisfy constraint: Member must have length greater than or equal to 1",
                ));
            }
            if count > 25 {
                return Err(validation(
                    "Too many items requested for the BatchWriteItem call",
                ));
            }
            // Every request is checked before any is written, as DynamoDB does.
            for (table_name, list) in requests {
                let table = tables
                    .get(table_name)
                    .ok_or_else(|| not_found(table_name))?;
                let mut keys = Vec::new();
                for request in list.as_array().into_iter().flatten() {
                    let key = table.check_write(request)?;
                    if keys.contains(&key) {
                        return Err(validation("Provided list of item keys contains duplicates"));
                    }
                    keys.push(key);
                }
            }
            for (table_name, list) in requests {
                let table = tables
                    .get_mut(table_name)
                    .ok_or_else(|| not_found(table_name))?;
                for request in list.as_array().into_iter().flatten() {
                    table.write(request)?;
                }
            }
            Ok(json!({ "UnprocessedItems": {} }))
        }
        other => Err(Failure {
            status: 400,
            code: "UnknownOperationException".to_owned(),
            message: format!("laravel-dynamodb's fake doesn't run {other}"),
        }),
    }
}

/// Keeps your application's DynamoDB tables in memory, from [`fake`].
///
/// While it lives, every connection's requests are answered from memory, as DynamoDB answers
/// them: conditions, key conditions, filters, updates and projections are read and applied,
/// queries and scans page with `Limit` and `LastEvaluatedKey`, and errors have DynamoDB's names
/// and messages. Dropping it puts the connections back.
#[must_use = "the fake stops as soon as it is dropped"]
pub struct DynamoDbFake {
    dynamodb: DynamoDb,
    store: Arc<Store>,
}

impl fmt::Debug for DynamoDbFake {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DynamoDbFake")
            .field("requests", &self.store.lock().requests.len())
            .finish_non_exhaustive()
    }
}

impl DynamoDbFake {
    /// Create a table, from a model, that isn't registered with
    /// [`DynamoDbConfig::table`](crate::DynamoDbConfig::table).
    ///
    /// # Panics
    ///
    /// Panics when the model's connection doesn't exist.
    pub fn create_table<M: Model>(&self) -> &Self {
        self.create(&TableDefinition::of::<M>());
        self
    }

    fn create(&self, definition: &TableDefinition) {
        let connection = self
            .dynamodb
            .connection(definition.connection)
            .unwrap_or_else(|error| panic!("{error}"));
        let name = connection.table_name(definition.name);
        if let Err(failure) = self
            .store
            .create(connection.name(), &definition.create_request(&name))
        {
            panic!(
                "the table `{name}` couldn't be created: {}",
                failure.message
            );
        }
    }

    /// Every request sent so far, oldest first.
    #[must_use]
    pub fn requests(&self) -> Vec<Request> {
        self.store.lock().requests.clone()
    }

    /// Every item of a model's table, in key order.
    ///
    /// # Panics
    ///
    /// Panics when the table doesn't exist, or an item doesn't fit the model.
    #[must_use]
    pub fn items<M: Model>(&self) -> Vec<M> {
        self.raw_items::<M>()
            .into_iter()
            .map(|item| unmarshal::<M>(M::TABLE, item).unwrap_or_else(|error| panic!("{error}")))
            .collect()
    }

    /// Every item of a model's table as it is stored, in key order.
    ///
    /// # Panics
    ///
    /// Panics when the table doesn't exist.
    #[must_use]
    pub fn raw_items<M: Model>(&self) -> Vec<Item> {
        let connection = self
            .dynamodb
            .connection(M::CONNECTION)
            .unwrap_or_else(|error| panic!("{error}"));
        let name = connection.table_name(M::TABLE);
        self.store
            .items(connection.name(), &name)
            .unwrap_or_else(|| panic!("the fake has no table `{name}`"))
    }

    /// The item with this key, if it exists.
    ///
    /// # Panics
    ///
    /// Panics when the key doesn't fit the table, or the item doesn't fit the model.
    #[must_use]
    pub fn item<M: Model>(&self, key: impl IntoKey) -> Option<M> {
        let key = key
            .into_key(&M::KEY, M::TABLE)
            .unwrap_or_else(|error| panic!("{error}"));
        let names = M::KEY.names();
        self.raw_items::<M>()
            .into_iter()
            .find(|item| names.iter().all(|name| item.get(*name) == key.get(*name)))
            .map(|item| unmarshal::<M>(M::TABLE, item).unwrap_or_else(|error| panic!("{error}")))
    }

    /// Make the next request of this operation fail with this DynamoDB error, such as
    /// `ProvisionedThroughputExceededException`. Call it again to fail more requests.
    pub fn fail_next(&self, operation: &str, code: &str) -> &Self {
        self.store
            .lock()
            .failures
            .entry(operation.to_owned())
            .or_default()
            .push_back(Failure {
                status: if code == "InternalServerError" {
                    500
                } else {
                    400
                },
                code: code.to_owned(),
                message: format!("{code} (from the fake)"),
            });
        self
    }

    /// Assert that a request was sent for which `matches` returns `true`.
    ///
    /// # Panics
    ///
    /// Panics when no such request was sent.
    #[track_caller]
    pub fn assert_sent(&self, matches: impl Fn(&Request) -> bool) -> &Self {
        let requests = self.requests();
        assert!(
            requests.iter().any(matches),
            "no DynamoDB request that matches was sent. Sent: {}",
            summary(&requests)
        );
        self
    }

    /// Assert that no request was sent for which `matches` returns `true`.
    ///
    /// # Panics
    ///
    /// Panics when such a request was sent.
    #[track_caller]
    pub fn assert_not_sent(&self, matches: impl Fn(&Request) -> bool) -> &Self {
        let requests = self.requests();
        assert!(
            !requests.iter().any(matches),
            "a DynamoDB request that matches was sent. Sent: {}",
            summary(&requests)
        );
        self
    }

    /// Assert that exactly this many requests were sent.
    ///
    /// # Panics
    ///
    /// Panics when another number of requests was sent.
    #[track_caller]
    pub fn assert_sent_count(&self, count: usize) -> &Self {
        let requests = self.requests();
        assert_eq!(
            requests.len(),
            count,
            "expected {count} DynamoDB requests. Sent: {}",
            summary(&requests)
        );
        self
    }

    /// Assert that the model's table holds an item with this key.
    ///
    /// # Panics
    ///
    /// Panics when it doesn't.
    #[track_caller]
    pub fn assert_exists<M: Model>(&self, key: impl IntoKey) -> &Self {
        let key = key
            .into_key(&M::KEY, M::TABLE)
            .unwrap_or_else(|error| panic!("{error}"));
        let names = M::KEY.names();
        assert!(
            self.raw_items::<M>()
                .iter()
                .any(|item| names.iter().all(|name| item.get(*name) == key.get(*name))),
            "`{}` has no item with the key {}",
            M::TABLE,
            item_json(&key)
        );
        self
    }

    /// Assert that the model's table holds no item with this key.
    ///
    /// # Panics
    ///
    /// Panics when it does.
    #[track_caller]
    pub fn assert_missing<M: Model>(&self, key: impl IntoKey) -> &Self {
        let key = key
            .into_key(&M::KEY, M::TABLE)
            .unwrap_or_else(|error| panic!("{error}"));
        let names = M::KEY.names();
        assert!(
            !self
                .raw_items::<M>()
                .iter()
                .any(|item| names.iter().all(|name| item.get(*name) == key.get(*name))),
            "`{}` has an item with the key {}",
            M::TABLE,
            item_json(&key)
        );
        self
    }
}

fn summary(requests: &[Request]) -> String {
    if requests.is_empty() {
        return "nothing".to_owned();
    }
    requests
        .iter()
        .map(|request| match request.table() {
            Some(table) => format!("{} on {table}", request.operation),
            None => request.operation.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

impl Drop for DynamoDbFake {
    fn drop(&mut self) {
        self.dynamodb.set_fake(None);
    }
}

/// Swap every DynamoDB connection of the application for tables kept in memory, until the
/// returned fake is dropped.
///
/// The tables registered with [`DynamoDbConfig::table`](crate::DynamoDbConfig::table) exist
/// from the start, empty. Create others with [`DynamoDbFake::create_table`] or
/// [`Schema`](crate::Schema).
///
/// # Panics
///
/// Panics when [`DynamoDbServiceProvider`](crate::DynamoDbServiceProvider) isn't registered in
/// the application the test runs in.
#[track_caller]
pub fn fake() -> DynamoDbFake {
    let dynamodb = DynamoDb::current().expect(
        "`laravel_dynamodb::fake()` needs `DynamoDbServiceProvider` in the application's `with_providers`",
    );
    let store = Arc::new(Store::default());
    dynamodb.set_fake(Some(Arc::clone(&store)));

    let fake = DynamoDbFake { dynamodb, store };
    for definition in fake.dynamodb.config().tables().to_vec() {
        fake.create(&definition);
    }
    fake
}
