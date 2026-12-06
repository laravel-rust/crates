//! Models: serde structs stored as the items of a DynamoDB table.

use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::Arc;

use laravel::time::Timestamp;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::batch;
use crate::client::Connection;
use crate::definition::{Billing, Index, KeySchema};
use crate::error::Error;
use crate::expression::{Action, Condition, Expressions, Node, Path, SetValue, attr};
use crate::query::{
    Query, describe_key, get_item, key_of, model_connection, short_type_name, unmarshal,
};
use crate::raw::{Decorator, Operation, RawDynamoDbQuery, decorate};
use crate::value::{
    AttributeValue, IntoKey, Item, item_from_json, item_json, marshal_item, marshal_value,
};

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A struct stored as the items of a DynamoDB table.
///
/// The struct's fields are the item's attributes, through serde. Implement the trait with the
/// table's name and key, and the model has the PHP package's methods:
///
/// ```
/// use laravel::time::Timestamp;
/// use laravel_dynamodb::{Index, KeySchema, KeyType, Model};
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Debug, Clone, Serialize, Deserialize)]
/// pub struct Order {
///     pub customer_id: String,
///     pub order_id: String,
///     pub status: String,
///     pub total: u32,
///     pub created_at: Option<Timestamp>,
///     pub updated_at: Option<Timestamp>,
/// }
///
/// impl Model for Order {
///     const TABLE: &'static str = "orders";
///     const KEY: KeySchema =
///         KeySchema::hash("customer_id", KeyType::String).range("order_id", KeyType::String);
///     const INDEXES: &'static [Index] = &[Index::global(
///         "status_index",
///         KeySchema::hash("status", KeyType::String).range("total", KeyType::Number),
///     )];
///     const TIMESTAMPS: bool = true;
/// }
/// ```
///
/// Every method works inside the application: in a handler, a job, a command, or a test that
/// takes `app`.
pub trait Model: Serialize + DeserializeOwned + Send + Sync + Sized + 'static {
    /// The table's name, before the connection's table prefix.
    const TABLE: &'static str;

    /// The table's key: its partition key, and its sort key when the key is composite.
    const KEY: KeySchema;

    /// The table's secondary indexes. Queries use them when their conditions fit, trying them
    /// in this order.
    const INDEXES: &'static [Index] = &[];

    /// The connection the table lives on, or `None` for the default connection.
    const CONNECTION: Option<&'static str> = None;

    /// Whether `created_at` and `updated_at` are set when items are written.
    const TIMESTAMPS: bool = false;

    /// The attribute that holds when the item was created.
    const CREATED_AT: &'static str = "created_at";

    /// The attribute that holds when the item was last written.
    const UPDATED_AT: &'static str = "updated_at";

    /// How the table is billed when [`Schema`](crate::Schema) creates it.
    const BILLING: Billing = Billing::PayPerRequest;

    /// Add to every query of the model, as the PHP package's global scopes do. Leave it out
    /// of one query with [`Query::without_global_scope`].
    fn global_scope(query: Query<Self>) -> Query<Self> {
        query
    }

    /// Start a query on the model's table.
    fn query() -> Query<Self> {
        Query::new()
    }

    /// Every item of the table, read with `Scan`.
    fn all() -> impl Future<Output = Result<Vec<Self>, Error>> + Send {
        Self::query().get()
    }

    /// The first item of the table.
    fn first() -> impl Future<Output = Result<Option<Self>, Error>> + Send {
        Self::query().first()
    }

    /// The item with this key, read with strong consistency, as the PHP package's `find`
    /// does. A composite key is a pair: `Order::find(("c-1", "o-1"))`.
    fn find(key: impl IntoKey) -> Find<Self> {
        Find {
            key: key_of::<Self>(key),
            select: Vec::new(),
            consistent: true,
            model: std::marker::PhantomData,
        }
    }

    /// The item with this key, or [`Error::NotFound`], which answers `404`.
    fn find_or_fail(key: impl IntoKey) -> impl Future<Output = Result<Self, Error>> + Send {
        let key = key_of::<Self>(key);

        async move {
            let key = key?;
            match get_item::<Self>(key.clone(), &[], true).await? {
                Some(item) => unmarshal(Self::TABLE, item),
                None => Err(Error::NotFound {
                    model: short_type_name::<Self>(),
                    key: describe_key::<Self>(&key),
                }),
            }
        }
    }

    /// The items with these keys, read with `BatchGetItem`, in the order of the keys. Keys
    /// that find nothing are left out.
    fn find_many<K: IntoKey>(
        keys: impl IntoIterator<Item = K>,
    ) -> impl Future<Output = Result<Vec<Self>, Error>> + Send {
        let keys: Result<Vec<Item>, Error> = keys.into_iter().map(key_of::<Self>).collect();

        async move { batch::find_many::<Self>(keys?).await }
    }

    /// Store a new item, and refuse to replace one that has the same key.
    ///
    /// With [`TIMESTAMPS`](Self::TIMESTAMPS), `created_at` and `updated_at` are set unless
    /// the model has them already. The returned model is the one stored.
    fn create(model: Self) -> Create<Self> {
        Create {
            model,
            conditions: Vec::new(),
            replace: false,
            decorators: Vec::new(),
        }
    }

    /// Store the item, replacing the item with the same key, as the PHP package's `save`
    /// does. With [`TIMESTAMPS`](Self::TIMESTAMPS), `updated_at` is set, and `created_at`
    /// when the model has none, on the model too.
    fn save(&mut self) -> Save<'_, Self> {
        Save {
            model: self,
            conditions: Vec::new(),
            decorators: Vec::new(),
        }
    }

    /// Store these items with `BatchWriteItem`, 25 at a time. Their timestamps are set as
    /// [`save`](Self::save) sets them.
    fn save_many(models: &mut [Self]) -> impl Future<Output = Result<(), Error>> + Send + '_ {
        batch::save_many(models)
    }

    /// Delete the item.
    fn delete(&self) -> Delete<Self> {
        Delete {
            key: self.key(),
            conditions: Vec::new(),
            decorators: Vec::new(),
            model: std::marker::PhantomData,
        }
    }

    /// Delete the item with this key, as Laravel's `destroy` does.
    fn destroy(key: impl IntoKey) -> Delete<Self> {
        Delete {
            key: key_of::<Self>(key),
            conditions: Vec::new(),
            decorators: Vec::new(),
            model: std::marker::PhantomData,
        }
    }

    /// Delete the items with these keys with `BatchWriteItem`, 25 at a time.
    fn destroy_many<K: IntoKey>(
        keys: impl IntoIterator<Item = K>,
    ) -> impl Future<Output = Result<(), Error>> + Send {
        let keys: Result<Vec<Item>, Error> = keys.into_iter().map(key_of::<Self>).collect();

        async move { batch::destroy_many::<Self>(keys?).await }
    }

    /// Change some attributes of the item with `UpdateItem`, and read the result back into
    /// the model.
    fn update(&mut self) -> Update<'_, Self> {
        let key = self.key();
        Update::new(key, Some(self))
    }

    /// Change some attributes of the item with this key, without reading it first.
    fn update_by_key(key: impl IntoKey) -> Update<'static, Self> {
        Update::for_key(key_of::<Self>(key))
    }

    /// Add to a number attribute atomically, and read the result back into the model.
    /// An attribute the item doesn't have counts from 0.
    fn increment(&mut self, path: impl Into<Path>, by: impl Serialize) -> Update<'_, Self> {
        self.update().increment(path, by)
    }

    /// Subtract from a number attribute atomically, and read the result back into the model.
    fn decrement(&mut self, path: impl Into<Path>, by: impl Serialize) -> Update<'_, Self> {
        self.update().decrement(path, by)
    }

    /// Remove attributes from the item, as `removeAttribute` does, and read the result back
    /// into the model. Paths may reach into maps and lists: `nested.foo`, `tags[0]`.
    fn remove_attributes<P: Into<Path>>(
        &mut self,
        paths: impl IntoIterator<Item = P>,
    ) -> Update<'_, Self> {
        paths
            .into_iter()
            .fold(self.update(), |update, path| update.remove(path))
    }

    /// Read the item again, as `refresh` does.
    fn refresh(&mut self) -> impl Future<Output = Result<(), Error>> + Send + '_ {
        let key = self.key();

        async move {
            let key = key?;
            match get_item::<Self>(key.clone(), &[], true).await? {
                Some(item) => {
                    *self = unmarshal(Self::TABLE, item)?;
                    Ok(())
                }
                None => Err(Error::NotFound {
                    model: short_type_name::<Self>(),
                    key: describe_key::<Self>(&key),
                }),
            }
        }
    }

    /// The model's key attributes, as the PHP package's `getKeys` gives them.
    ///
    /// # Errors
    ///
    /// Fails when the model can't be written as an item, or lacks a key attribute.
    fn key(&self) -> Result<Item, Error> {
        marshal_item(self)?.into_key(&Self::KEY, Self::TABLE)
    }
}

/// The time written in `created_at` and `updated_at`: the application's clock, to the
/// microsecond, in UTC. Written this way, times sort as text.
pub(crate) fn timestamp() -> AttributeValue {
    written(laravel::now().timestamp())
}

fn written(time: Timestamp) -> AttributeValue {
    AttributeValue::S(format!(
        "{}.{:06}Z",
        time.strftime("%Y-%m-%dT%H:%M:%S"),
        time.subsec_microsecond()
    ))
}

/// Set the timestamps of an item about to be written.
///
/// A timestamp the model has already is written in the same form, whatever form serde gave
/// it, so that every time of the table sorts as text.
pub(crate) fn stamp<M: Model>(item: &mut Item, refresh_updated: bool) {
    if M::TIMESTAMPS {
        stamp_with(
            item,
            (M::CREATED_AT, M::UPDATED_AT),
            refresh_updated,
            timestamp(),
        );
    }
}

/// [`stamp`] with the names of the two attributes, and the time to write.
pub(crate) fn stamp_with(
    item: &mut Item,
    (created_at, updated_at): (&str, &str),
    refresh_updated: bool,
    now: AttributeValue,
) {
    let missing =
        |item: &Item, name: &str| matches!(item.get(name), None | Some(AttributeValue::Null(_)));

    if missing(item, created_at) {
        item.insert(created_at.to_owned(), now.clone());
    }
    if refresh_updated || missing(item, updated_at) {
        item.insert(updated_at.to_owned(), now);
    }
    for name in [created_at, updated_at] {
        if let Some(AttributeValue::S(text)) = item.get(name)
            && let Ok(time) = text.parse::<Timestamp>()
        {
            item.insert(name.to_owned(), written(time));
        }
    }
}

/// The item a model is written as: its attributes without the `None`s, so an attribute that
/// is a key of an index is left out rather than written as `NULL`.
pub(crate) fn item_of<M: Model>(model: &M) -> Result<Item, Error> {
    let mut item = marshal_item(model)?;
    item.retain(|_, value| !matches!(value, AttributeValue::Null(_)));
    Ok(item)
}

/// A condition every write may carry, combined with `and`.
fn conditions_node(conditions: &[Node]) -> Option<Node> {
    match conditions {
        [] => None,
        [single] => Some(single.clone()),
        nodes => Some(Node::And(nodes.to_vec())),
    }
}

/// Send a write, with its condition and decorators.
async fn write(
    connection: &Connection,
    op: Operation,
    mut body: Map<String, Value>,
    condition: Option<Node>,
    decorators: &[Decorator],
    mut expressions: Expressions,
) -> Result<Value, Error> {
    if let Some(condition) = condition {
        body.insert(
            "ConditionExpression".to_owned(),
            Value::String(expressions.condition(&condition)?),
        );
    }
    expressions.apply(&mut body)?;

    let mut raw = RawDynamoDbQuery {
        op,
        query: Value::Object(body),
    };
    decorate(&mut raw, decorators);
    connection.call(raw.op.as_str(), raw.query).await
}

fn table_body(connection: &Connection, table: &str) -> Map<String, Value> {
    let mut body = Map::new();
    body.insert(
        "TableName".to_owned(),
        Value::String(connection.table_name(table)),
    );
    body
}

/// Reading one item by its key, from [`Model::find`].
#[must_use = "a find does nothing until it is awaited"]
pub struct Find<M> {
    key: Result<Item, Error>,
    select: Vec<Path>,
    consistent: bool,
    model: std::marker::PhantomData<fn() -> M>,
}

impl<M> fmt::Debug for Find<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Find")
            .field("key", &self.key)
            .field("consistent", &self.consistent)
            .finish_non_exhaustive()
    }
}

impl<M: Model> Find<M> {
    /// Read with eventual consistency, which costs half as much.
    pub fn eventually_consistent(mut self) -> Self {
        self.consistent = false;
        self
    }

    /// Read only these attributes, into another type, as `find($id, $columns)` does.
    pub async fn select_as<T: DeserializeOwned, P: Into<Path>>(
        mut self,
        paths: impl IntoIterator<Item = P>,
    ) -> Result<Option<T>, Error> {
        self.select = paths.into_iter().map(Into::into).collect();
        let item = get_item::<M>(self.key?, &self.select, self.consistent).await?;
        item.map(|item| unmarshal(M::TABLE, item)).transpose()
    }
}

impl<M: Model> IntoFuture for Find<M> {
    type Output = Result<Option<M>, Error>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let item = get_item::<M>(self.key?, &self.select, self.consistent).await?;
            item.map(|item| unmarshal(M::TABLE, item)).transpose()
        })
    }
}

/// Storing a new item, from [`Model::create`].
#[must_use = "a create does nothing until it is awaited"]
pub struct Create<M> {
    model: M,
    conditions: Vec<Node>,
    replace: bool,
    decorators: Vec<Decorator>,
}

impl<M> fmt::Debug for Create<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Create")
            .field("conditions", &self.conditions)
            .field("replace", &self.replace)
            .finish_non_exhaustive()
    }
}

impl<M: Model> Create<M> {
    /// Store the item only when the condition holds as well.
    pub fn when(mut self, condition: Condition) -> Self {
        self.conditions.push(condition.0);
        self
    }

    /// Replace an item with the same key, as the PHP package's `create` does.
    pub fn or_replace(mut self) -> Self {
        self.replace = true;
        self
    }

    /// Change the `PutItem` request before it is sent.
    pub fn decorate(
        mut self,
        decorator: impl Fn(&mut RawDynamoDbQuery) + Send + Sync + 'static,
    ) -> Self {
        self.decorators.push(Arc::new(decorator));
        self
    }
}

impl<M: Model> IntoFuture for Create<M> {
    type Output = Result<M, Error>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let connection = model_connection::<M>()?;
            let mut item = item_of(&self.model)?;
            stamp::<M>(&mut item, false);
            item.clone().into_key(&M::KEY, M::TABLE)?;

            let mut conditions = self.conditions;
            if !self.replace {
                conditions.insert(0, attr(Path::attribute(M::KEY.hash.name)).not_exists().0);
            }
            let mut body = table_body(&connection, M::TABLE);
            body.insert("Item".to_owned(), item_json(&item));
            write(
                &connection,
                Operation::PutItem,
                body,
                conditions_node(&conditions),
                &self.decorators,
                Expressions::default(),
            )
            .await?;

            unmarshal(M::TABLE, item)
        })
    }
}

/// Storing a model, from [`Model::save`].
#[must_use = "a save does nothing until it is awaited"]
pub struct Save<'a, M> {
    model: &'a mut M,
    conditions: Vec<Node>,
    decorators: Vec<Decorator>,
}

impl<M> fmt::Debug for Save<'_, M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Save")
            .field("conditions", &self.conditions)
            .finish_non_exhaustive()
    }
}

impl<M: Model> Save<'_, M> {
    /// Store the item only when the condition holds, such as a version that hasn't changed.
    pub fn when(mut self, condition: Condition) -> Self {
        self.conditions.push(condition.0);
        self
    }

    /// Store the item only when an item with its key exists already.
    pub fn if_exists(self) -> Self {
        self.when(attr(Path::attribute(M::KEY.hash.name)).exists())
    }

    /// Store the item only when no item has its key yet.
    pub fn unless_exists(self) -> Self {
        self.when(attr(Path::attribute(M::KEY.hash.name)).not_exists())
    }

    /// Change the `PutItem` request before it is sent.
    pub fn decorate(
        mut self,
        decorator: impl Fn(&mut RawDynamoDbQuery) + Send + Sync + 'static,
    ) -> Self {
        self.decorators.push(Arc::new(decorator));
        self
    }
}

impl<'a, M: Model> IntoFuture for Save<'a, M> {
    type Output = Result<(), Error>;
    type IntoFuture = BoxFuture<'a, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let connection = model_connection::<M>()?;
            let mut item = item_of(&*self.model)?;
            stamp::<M>(&mut item, true);
            item.clone().into_key(&M::KEY, M::TABLE)?;

            let mut body = table_body(&connection, M::TABLE);
            body.insert("Item".to_owned(), item_json(&item));
            write(
                &connection,
                Operation::PutItem,
                body,
                conditions_node(&self.conditions),
                &self.decorators,
                Expressions::default(),
            )
            .await?;

            if M::TIMESTAMPS {
                *self.model = unmarshal(M::TABLE, item)?;
            }
            Ok(())
        })
    }
}

/// Deleting an item, from [`Model::delete`] and [`Model::destroy`].
#[must_use = "a delete does nothing until it is awaited"]
pub struct Delete<M> {
    key: Result<Item, Error>,
    conditions: Vec<Node>,
    decorators: Vec<Decorator>,
    model: std::marker::PhantomData<fn() -> M>,
}

impl<M> fmt::Debug for Delete<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Delete")
            .field("key", &self.key)
            .field("conditions", &self.conditions)
            .finish_non_exhaustive()
    }
}

impl<M: Model> Delete<M> {
    /// Delete the item only when the condition holds.
    pub fn when(mut self, condition: Condition) -> Self {
        self.conditions.push(condition.0);
        self
    }

    /// Delete only an item that exists, and fail with [`Error::ConditionFailed`] otherwise.
    pub fn if_exists(self) -> Self {
        self.when(attr(Path::attribute(M::KEY.hash.name)).exists())
    }

    /// Change the `DeleteItem` request before it is sent.
    pub fn decorate(
        mut self,
        decorator: impl Fn(&mut RawDynamoDbQuery) + Send + Sync + 'static,
    ) -> Self {
        self.decorators.push(Arc::new(decorator));
        self
    }
}

impl<M: Model> IntoFuture for Delete<M> {
    type Output = Result<(), Error>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let connection = model_connection::<M>()?;
            let mut body = table_body(&connection, M::TABLE);
            body.insert("Key".to_owned(), item_json(&self.key?));
            write(
                &connection,
                Operation::DeleteItem,
                body,
                conditions_node(&self.conditions),
                &self.decorators,
                Expressions::default(),
            )
            .await?;

            Ok(())
        })
    }
}

/// Changing some attributes of an item with `UpdateItem`, from [`Model::update`],
/// [`Model::update_by_key`], [`Model::increment`] and the others.
///
/// It changes only an item that exists, unless [`upsert`](Self::upsert) says otherwise, and
/// returns the item as it is afterwards. Started from a model, it reads the result back into
/// the model as well.
#[must_use = "an update does nothing until it is awaited"]
pub struct Update<'a, M> {
    key: Result<Item, Error>,
    model: Option<&'a mut M>,
    actions: Vec<Action>,
    conditions: Vec<Node>,
    upsert: bool,
    touch: bool,
    decorators: Vec<Decorator>,
}

impl<M> fmt::Debug for Update<'_, M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Update")
            .field("key", &self.key)
            .field("actions", &self.actions)
            .field("conditions", &self.conditions)
            .field("upsert", &self.upsert)
            .finish_non_exhaustive()
    }
}

fn value(value: impl Serialize) -> Result<AttributeValue, String> {
    marshal_value(&value).map_err(|error| error.to_string())
}

impl<'a, M: Model> Update<'a, M> {
    fn new(key: Result<Item, Error>, model: Option<&'a mut M>) -> Self {
        Self {
            key,
            model,
            actions: Vec::new(),
            conditions: Vec::new(),
            upsert: false,
            touch: true,
            decorators: Vec::new(),
        }
    }

    pub(crate) fn for_key(key: Result<Item, Error>) -> Update<'static, M> {
        Update::new(key, None)
    }

    /// Set an attribute to a value. Paths may reach into maps and lists.
    pub fn set(mut self, path: impl Into<Path>, to: impl Serialize) -> Self {
        self.actions
            .push(Action::Set(path.into(), SetValue::Value(value(to))));
        self
    }

    /// Set an attribute only when the item doesn't have it yet.
    pub fn set_if_missing(mut self, path: impl Into<Path>, to: impl Serialize) -> Self {
        self.actions
            .push(Action::Set(path.into(), SetValue::IfNotExists(value(to))));
        self
    }

    /// Remove an attribute.
    pub fn remove(mut self, path: impl Into<Path>) -> Self {
        self.actions.push(Action::Remove(path.into()));
        self
    }

    /// Add to a number atomically. An attribute the item doesn't have counts from 0.
    pub fn increment(mut self, path: impl Into<Path>, by: impl Serialize) -> Self {
        self.actions
            .push(Action::Set(path.into(), SetValue::Increment(value(by))));
        self
    }

    /// Subtract from a number atomically. An attribute the item doesn't have counts from 0.
    pub fn decrement(mut self, path: impl Into<Path>, by: impl Serialize) -> Self {
        self.actions
            .push(Action::Set(path.into(), SetValue::Decrement(value(by))));
        self
    }

    /// DynamoDB's `ADD`: add to a number, or add elements to a set. Give a set with the
    /// [`serde_dynamo`](crate::serde_dynamo) set types, such as `StringSet`.
    pub fn add(mut self, path: impl Into<Path>, amount: impl Serialize) -> Self {
        self.actions.push(Action::Add(path.into(), value(amount)));
        self
    }

    /// DynamoDB's `DELETE`: remove elements from a set.
    pub fn delete_from_set(mut self, path: impl Into<Path>, elements: impl Serialize) -> Self {
        self.actions
            .push(Action::Delete(path.into(), value(elements)));
        self
    }

    /// Add elements at the end of a list. A list the item doesn't have starts empty.
    pub fn append<V: Serialize>(
        mut self,
        path: impl Into<Path>,
        elements: impl IntoIterator<Item = V>,
    ) -> Self {
        let elements: Vec<V> = elements.into_iter().collect();
        self.actions
            .push(Action::Set(path.into(), SetValue::Append(value(elements))));
        self
    }

    /// Add elements at the start of a list.
    pub fn prepend<V: Serialize>(
        mut self,
        path: impl Into<Path>,
        elements: impl IntoIterator<Item = V>,
    ) -> Self {
        let elements: Vec<V> = elements.into_iter().collect();
        self.actions
            .push(Action::Set(path.into(), SetValue::Prepend(value(elements))));
        self
    }

    /// Change the item only when the condition holds as well.
    pub fn when(mut self, condition: Condition) -> Self {
        self.conditions.push(condition.0);
        self
    }

    /// Create the item when it doesn't exist, with its key and what the update sets.
    pub fn upsert(mut self) -> Self {
        self.upsert = true;
        self
    }

    /// Leave `updated_at` as it is.
    pub fn without_touching(mut self) -> Self {
        self.touch = false;
        self
    }

    /// Change the `UpdateItem` request before it is sent.
    pub fn decorate(
        mut self,
        decorator: impl Fn(&mut RawDynamoDbQuery) + Send + Sync + 'static,
    ) -> Self {
        self.decorators.push(Arc::new(decorator));
        self
    }
}

impl<'a, M: Model> IntoFuture for Update<'a, M> {
    type Output = Result<M, Error>;
    type IntoFuture = BoxFuture<'a, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let key = self.key?;
            let connection = model_connection::<M>()?;
            let mut actions = self.actions;
            if M::TIMESTAMPS && self.touch {
                let touched =
                    |name: &str| actions.iter().any(|action| action.path().root() == name);
                let (updated, created) = (touched(M::UPDATED_AT), touched(M::CREATED_AT));
                if !updated {
                    actions.push(Action::Set(
                        Path::attribute(M::UPDATED_AT),
                        SetValue::Value(Ok(timestamp())),
                    ));
                }
                if self.upsert && !created {
                    actions.push(Action::Set(
                        Path::attribute(M::CREATED_AT),
                        SetValue::IfNotExists(Ok(timestamp())),
                    ));
                }
            }

            let mut expressions = Expressions::default();
            let mut body = table_body(&connection, M::TABLE);
            body.insert("Key".to_owned(), item_json(&key));
            body.insert(
                "UpdateExpression".to_owned(),
                Value::String(expressions.update(&actions)?),
            );
            body.insert(
                "ReturnValues".to_owned(),
                Value::String("ALL_NEW".to_owned()),
            );

            let mut conditions = self.conditions;
            if !self.upsert {
                conditions.insert(0, attr(Path::attribute(M::KEY.hash.name)).exists().0);
            }
            let answer = write(
                &connection,
                Operation::UpdateItem,
                body,
                conditions_node(&conditions),
                &self.decorators,
                expressions,
            )
            .await?;

            let item = match answer.get("Attributes") {
                Some(attributes) => {
                    item_from_json(attributes).map_err(|reason| Error::InvalidResponse {
                        operation: "UpdateItem".to_owned(),
                        reason,
                    })?
                }
                None => key,
            };
            if let Some(model) = self.model {
                *model = unmarshal(M::TABLE, item.clone())?;
            }
            unmarshal(M::TABLE, item)
        })
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;
    use crate::definition::KeyType;

    #[test]
    fn timestamps_a_model_has_are_written_in_one_sortable_form() {
        let now = written("2026-12-07T12:30:00.5Z".parse().unwrap());
        assert_eq!(now, AttributeValue::S("2026-12-07T12:30:00.500000Z".into()));

        // serde writes a `Timestamp` with as few digits as it needs.
        let mut item = Item::default();
        item.insert("id".into(), AttributeValue::S("a".into()));
        item.insert(
            "created_at".into(),
            AttributeValue::S("2026-12-07T12:00:00.12Z".into()),
        );
        item.insert(
            "updated_at".into(),
            AttributeValue::S("2026-12-07T12:00:00Z".into()),
        );

        let mut kept = item.clone();
        stamp_with(&mut kept, ("created_at", "updated_at"), false, now.clone());
        assert_eq!(
            kept["created_at"],
            AttributeValue::S("2026-12-07T12:00:00.120000Z".into())
        );
        assert_eq!(
            kept["updated_at"],
            AttributeValue::S("2026-12-07T12:00:00.000000Z".into())
        );

        let mut saved = item.clone();
        stamp_with(&mut saved, ("created_at", "updated_at"), true, now.clone());
        assert_eq!(
            saved["created_at"],
            AttributeValue::S("2026-12-07T12:00:00.120000Z".into())
        );
        assert_eq!(saved["updated_at"], now);

        let mut fresh = Item::default();
        fresh.insert("created_at".into(), AttributeValue::Null(true));
        stamp_with(&mut fresh, ("created_at", "updated_at"), false, now.clone());
        assert_eq!((&fresh["created_at"], &fresh["updated_at"]), (&now, &now));
    }

    #[test]
    fn none_attributes_are_left_out_of_the_item() {
        #[derive(Serialize, Deserialize)]
        struct Sparse {
            id: String,
            status: Option<String>,
        }
        impl Model for Sparse {
            const TABLE: &'static str = "sparse";
            const KEY: KeySchema = KeySchema::hash("id", KeyType::String);
        }

        let item = item_of(&Sparse {
            id: "a".into(),
            status: None,
        })
        .unwrap();

        assert_eq!(item.len(), 1);
    }
}
