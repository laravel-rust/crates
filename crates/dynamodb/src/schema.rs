//! Creating and dropping tables from what models say about them.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::client::{Connection, DynamoDb};
use crate::definition::TableDefinition;
use crate::error::Error;
use crate::model::Model;

/// How long to wait for a table to become active or to go away.
const WAIT: Duration = Duration::from_secs(300);

/// Tables, created and dropped from what models say about them: their name, key and indexes.
///
/// ```no_run
/// use laravel_dynamodb::Schema;
/// # use laravel_dynamodb::{Model, KeySchema, KeyType};
/// # #[derive(serde::Serialize, serde::Deserialize)]
/// # struct Order { customer_id: String, order_id: String }
/// # impl Model for Order {
/// #     const TABLE: &'static str = "orders";
/// #     const KEY: KeySchema = KeySchema::hash("customer_id", KeyType::String).range("order_id", KeyType::String);
/// # }
///
/// # async fn example() -> Result<(), laravel_dynamodb::Error> {
/// Schema::create_if_missing::<Order>().await?;
/// # Ok(()) }
/// ```
///
/// Each call waits until DynamoDB has finished: until a new table is active, or a dropped
/// table is gone.
#[derive(Debug, Clone, Copy)]
pub struct Schema;

impl Schema {
    /// Create the model's table, with its indexes.
    ///
    /// # Errors
    ///
    /// Fails when the table exists already, or DynamoDB refuses it.
    pub async fn create<M: Model>() -> Result<(), Error> {
        Self::create_table(&TableDefinition::of::<M>()).await
    }

    /// Create the model's table unless it exists. Returns whether it was created.
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the table.
    pub async fn create_if_missing<M: Model>() -> Result<bool, Error> {
        Self::create_table_if_missing(&TableDefinition::of::<M>()).await
    }

    /// Drop the model's table and every item in it.
    ///
    /// # Errors
    ///
    /// Fails when the table doesn't exist.
    pub async fn drop<M: Model>() -> Result<(), Error> {
        Self::drop_table(&TableDefinition::of::<M>()).await
    }

    /// Drop the model's table if it exists. Returns whether it existed.
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the request.
    pub async fn drop_if_exists<M: Model>() -> Result<bool, Error> {
        let definition = TableDefinition::of::<M>();
        if Self::has_table(&definition).await? {
            Self::drop_table(&definition).await?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Whether the model's table exists.
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the request.
    pub async fn has<M: Model>() -> Result<bool, Error> {
        Self::has_table(&TableDefinition::of::<M>()).await
    }

    /// The names of the tables on a connection, or on the default one for `None`, with
    /// their prefix.
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the request.
    pub async fn tables(connection: Option<&str>) -> Result<Vec<String>, Error> {
        let connection = DynamoDb::require()?.connection(connection)?;
        let mut names = Vec::new();
        let mut start: Option<Value> = None;

        loop {
            let mut body = json!({});
            if let Some(start) = start.take() {
                body["ExclusiveStartTableName"] = start;
            }
            let answer = connection.call("ListTables", body).await?;
            if let Some(tables) = answer["TableNames"].as_array() {
                names.extend(tables.iter().filter_map(Value::as_str).map(str::to_owned));
            }
            match answer.get("LastEvaluatedTableName") {
                Some(last) if !last.is_null() => start = Some(last.clone()),
                _ => break,
            }
        }

        Ok(names)
    }

    /// Create a table from its definition.
    ///
    /// # Errors
    ///
    /// Fails when the table exists already, or DynamoDB refuses it.
    pub async fn create_table(definition: &TableDefinition) -> Result<(), Error> {
        let connection = connection(definition)?;
        let table = connection.table_name(definition.name);
        connection
            .call("CreateTable", definition.create_request(&table))
            .await?;

        wait(&connection, &table, true).await
    }

    /// Create a table from its definition unless it exists. Returns whether it was created.
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the table.
    pub async fn create_table_if_missing(definition: &TableDefinition) -> Result<bool, Error> {
        if Self::has_table(definition).await? {
            return Ok(false);
        }
        match Self::create_table(definition).await {
            Ok(()) => Ok(true),
            // Created at the same moment by someone else.
            Err(error) if error.code() == Some("ResourceInUseException") => {
                let connection = connection(definition)?;
                wait(&connection, &connection.table_name(definition.name), true).await?;
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// Drop a table.
    ///
    /// # Errors
    ///
    /// Fails when the table doesn't exist.
    pub async fn drop_table(definition: &TableDefinition) -> Result<(), Error> {
        let connection = connection(definition)?;
        let table = connection.table_name(definition.name);
        connection
            .call("DeleteTable", json!({ "TableName": table }))
            .await?;

        wait(&connection, &table, false).await
    }

    /// Whether a table exists.
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the request.
    pub async fn has_table(definition: &TableDefinition) -> Result<bool, Error> {
        let connection = connection(definition)?;
        Ok(status(&connection, &connection.table_name(definition.name))
            .await?
            .is_some())
    }

    /// What `DescribeTable` says about the model's table, or `None` when it doesn't exist.
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the request.
    pub async fn describe<M: Model>() -> Result<Option<Value>, Error> {
        let definition = TableDefinition::of::<M>();
        let connection = connection(&definition)?;
        describe(&connection, &connection.table_name(definition.name)).await
    }
}

fn connection(definition: &TableDefinition) -> Result<Connection, Error> {
    DynamoDb::require()?.connection(definition.connection)
}

async fn describe(connection: &Connection, table: &str) -> Result<Option<Value>, Error> {
    match connection
        .call("DescribeTable", json!({ "TableName": table }))
        .await
    {
        Ok(answer) => Ok(Some(answer["Table"].clone())),
        Err(error) if error.is_missing_table() => Ok(None),
        Err(error) => Err(error),
    }
}

/// The table's status, such as `ACTIVE`, or `None` when it doesn't exist.
async fn status(connection: &Connection, table: &str) -> Result<Option<String>, Error> {
    Ok(describe(connection, table)
        .await?
        .map(|table| table["TableStatus"].as_str().unwrap_or("ACTIVE").to_owned()))
}

/// Wait until the table is active, with its indexes, or until it is gone.
async fn wait(connection: &Connection, table: &str, active: bool) -> Result<(), Error> {
    let started = Instant::now();
    let mut pause = Duration::from_millis(50);

    loop {
        let done = if active {
            match describe(connection, table).await? {
                Some(description) => {
                    description["TableStatus"] == "ACTIVE"
                        && description["GlobalSecondaryIndexes"]
                            .as_array()
                            .is_none_or(|indexes| {
                                indexes.iter().all(|index| {
                                    index["IndexStatus"]
                                        .as_str()
                                        .is_none_or(|status| status == "ACTIVE")
                                })
                            })
                }
                None => false,
            }
        } else {
            status(connection, table).await?.is_none()
        };
        if done {
            return Ok(());
        }
        if started.elapsed() > WAIT {
            return Err(Error::Timeout {
                table: table.to_owned(),
                what: if active {
                    "didn't become active"
                } else {
                    "wasn't deleted"
                }
                .to_owned(),
                seconds: WAIT.as_secs(),
            });
        }

        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(Duration::from_secs(2));
    }
}
