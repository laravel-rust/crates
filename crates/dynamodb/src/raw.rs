//! Requests as DynamoDB's API reference writes them, for what the models don't cover.

use std::fmt;
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::client::{Connection, DynamoDb};
use crate::error::{Error, marshal};
use crate::value::{marshal_value, value_json};

/// An operation of DynamoDB's API.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Operation {
    /// Read one item by its key.
    GetItem,
    /// Write a whole item.
    PutItem,
    /// Change some attributes of an item.
    UpdateItem,
    /// Delete an item.
    DeleteItem,
    /// Read the items of one partition, of the table or of an index.
    Query,
    /// Read every item of the table or of an index.
    Scan,
    /// Read up to 100 items by their keys.
    BatchGetItem,
    /// Write or delete up to 25 items.
    BatchWriteItem,
    /// Any other operation, by its name.
    Other(String),
}

impl Operation {
    /// The operation's name, as `X-Amz-Target` carries it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::GetItem => "GetItem",
            Self::PutItem => "PutItem",
            Self::UpdateItem => "UpdateItem",
            Self::DeleteItem => "DeleteItem",
            Self::Query => "Query",
            Self::Scan => "Scan",
            Self::BatchGetItem => "BatchGetItem",
            Self::BatchWriteItem => "BatchWriteItem",
            Self::Other(name) => name,
        }
    }
}

impl fmt::Display for Operation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl From<&str> for Operation {
    fn from(name: &str) -> Self {
        match name {
            "GetItem" => Self::GetItem,
            "PutItem" => Self::PutItem,
            "UpdateItem" => Self::UpdateItem,
            "DeleteItem" => Self::DeleteItem,
            "Query" => Self::Query,
            "Scan" => Self::Scan,
            "BatchGetItem" => Self::BatchGetItem,
            "BatchWriteItem" => Self::BatchWriteItem,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// A request as it will be sent: the operation and its body, as the PHP package's
/// `RawDynamoDbQuery` has them.
///
/// [`Query::to_dynamodb_query`](crate::Query::to_dynamodb_query) shows the request a query
/// sends, and `decorate` lets you change it before it goes:
///
/// ```
/// use laravel_dynamodb::{Operation, RawDynamoDbQuery};
///
/// let decorate = |raw: &mut RawDynamoDbQuery| {
///     raw.query["ScanIndexForward"] = false.into();
///     if raw.op == Operation::Scan {
///         raw.query["Segment"] = 0.into();
///         raw.query["TotalSegments"] = 4.into();
///     }
/// };
/// # let _ = decorate;
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct RawDynamoDbQuery {
    /// The operation: `Query`, `Scan`, `GetItem`, ...
    pub op: Operation,
    /// The request body, with values in DynamoDB's JSON (`{"S": "text"}`).
    pub query: Value,
}

/// A change to the raw request, made just before it is sent.
pub(crate) type Decorator = Arc<dyn Fn(&mut RawDynamoDbQuery) + Send + Sync>;

pub(crate) fn decorate(raw: &mut RawDynamoDbQuery, decorators: &[Decorator]) {
    for decorator in decorators {
        decorator(raw);
    }
}

/// The connection with this name, or the default connection for `None`, as the PHP package's
/// `DynamoDb::client()` gives it.
///
/// # Errors
///
/// Fails outside an application that registered
/// [`DynamoDbServiceProvider`](crate::DynamoDbServiceProvider), or when there is no such
/// connection.
pub fn connection(name: Option<&str>) -> Result<Connection, Error> {
    DynamoDb::require()?.connection(name)
}

/// Start a raw request on a table, as the PHP package's `DynamoDb::table('articles')` does.
/// The connection's table prefix is put before the name.
///
/// ```no_run
/// use laravel_dynamodb::marshal_value;
///
/// # async fn example() -> Result<(), laravel_dynamodb::Error> {
/// let answer = laravel_dynamodb::table("articles")
///     .set("FilterExpression", "#name = :name")
///     .set_expression_attribute_name("#name", "author_name")
///     .set_expression_attribute_value(":name", "Bao")
///     .scan()
///     .await?;
///
/// println!("{} articles", answer["Count"]);
/// # Ok(()) }
/// ```
pub fn table(name: impl Into<String>) -> RawQuery {
    RawQuery {
        table: Some(name.into()),
        ..RawQuery::default()
    }
}

/// Start a raw request without a table, as `DynamoDb::newQuery()` does.
pub fn new_query() -> RawQuery {
    RawQuery::default()
}

/// A raw request being written. Its `set` methods set the request's fields by the names
/// DynamoDB's API reference gives them, and its operation methods send it.
#[derive(Debug, Clone, Default)]
#[must_use = "a raw request does nothing until one of its operations is awaited"]
pub struct RawQuery {
    table: Option<String>,
    connection: Option<String>,
    body: Map<String, Value>,
    error: Option<String>,
}

impl RawQuery {
    /// Send it on this connection instead of the default one.
    pub fn on(mut self, connection: impl Into<String>) -> Self {
        self.connection = Some(connection.into());
        self
    }

    /// Set a field of the request, such as `IndexName` or `KeyConditionExpression`. Values
    /// inside it, such as a `Key`, are in DynamoDB's JSON: an [`Item`](crate::Item) from
    /// [`marshal_item`](crate::marshal_item) serializes that way.
    pub fn set(mut self, field: impl Into<String>, value: impl Serialize) -> Self {
        match serde_json::to_value(value) {
            Ok(value) => {
                self.body.insert(field.into(), value);
            }
            Err(error) => {
                self.error.get_or_insert(error.to_string());
            }
        }
        self
    }

    /// Set the table, as `setTableName` does. The table prefix isn't put before this name.
    pub fn set_table_name(mut self, name: impl Into<String>) -> Self {
        self.table = None;
        self.body
            .insert("TableName".to_owned(), Value::String(name.into()));
        self
    }

    /// Name one placeholder of `ExpressionAttributeNames`.
    pub fn set_expression_attribute_name(
        mut self,
        placeholder: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        let names = self
            .body
            .entry("ExpressionAttributeNames")
            .or_insert_with(|| json!({}));
        names[placeholder.into()] = Value::String(name.into());
        self
    }

    /// Give one placeholder of `ExpressionAttributeValues` a value, which is marshalled for
    /// you.
    pub fn set_expression_attribute_value(
        mut self,
        placeholder: impl Into<String>,
        value: impl Serialize,
    ) -> Self {
        match marshal_value(&value) {
            Ok(value) => {
                let values = self
                    .body
                    .entry("ExpressionAttributeValues")
                    .or_insert_with(|| json!({}));
                values[placeholder.into()] = value_json(&value);
            }
            Err(error) => {
                self.error.get_or_insert(error.to_string());
            }
        }
        self
    }

    /// Replace the whole body, as `hydrate` does.
    pub fn hydrate(mut self, body: Value) -> Self {
        match body {
            Value::Object(body) => self.body = body,
            _ => {
                self.error
                    .get_or_insert_with(|| "a request body is a JSON object".to_owned());
            }
        }
        self
    }

    /// The body as it would be sent on this connection.
    ///
    /// # Errors
    ///
    /// Fails when a value couldn't be turned into JSON, or outside the application.
    pub fn prepare(&self) -> Result<(Connection, Value), Error> {
        if let Some(error) = &self.error {
            return Err(marshal(error));
        }
        let connection = connection(self.connection.as_deref())?;
        let mut body = self.body.clone();
        if let Some(table) = &self.table {
            body.insert(
                "TableName".to_owned(),
                Value::String(connection.table_name(table)),
            );
        }

        Ok((connection, Value::Object(body)))
    }

    /// Send the request as this operation, such as `TransactWriteItems`, and return
    /// DynamoDB's answer.
    ///
    /// # Errors
    ///
    /// Fails as [`Connection::call`] does.
    pub async fn call(self, operation: &str) -> Result<Value, Error> {
        let (connection, body) = self.prepare()?;
        connection.call(operation, body).await
    }
}

macro_rules! operations {
    ($($method:ident => $name:literal),* $(,)?) => {
        impl RawQuery {
            $(
                #[doc = concat!("Send the request as `", $name, "`.")]
                ///
                /// # Errors
                ///
                /// Fails as [`Connection::call`] does.
                pub async fn $method(self) -> Result<Value, Error> {
                    self.call($name).await
                }
            )*
        }
    };
}

operations! {
    get_item => "GetItem",
    put_item => "PutItem",
    update_item => "UpdateItem",
    delete_item => "DeleteItem",
    query => "Query",
    scan => "Scan",
    batch_get_item => "BatchGetItem",
    batch_write_item => "BatchWriteItem",
    transact_get_items => "TransactGetItems",
    transact_write_items => "TransactWriteItems",
    create_table => "CreateTable",
    update_table => "UpdateTable",
    describe_table => "DescribeTable",
    delete_table => "DeleteTable",
    list_tables => "ListTables",
}
