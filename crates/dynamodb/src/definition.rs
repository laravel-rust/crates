//! How a table is laid out: its key, its indexes, and what DynamoDB is asked to create.

use serde_json::{Value, json};

use crate::model::Model;

/// The type of a key attribute. DynamoDB keys are strings, numbers or binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyType {
    /// A string, `S`.
    String,
    /// A number, `N`.
    Number,
    /// Binary data, `B`.
    Binary,
}

impl KeyType {
    /// The letter DynamoDB writes for the type.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::String => "S",
            Self::Number => "N",
            Self::Binary => "B",
        }
    }
}

/// One attribute of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyAttribute {
    /// The attribute's name.
    pub name: &'static str,
    /// Its type.
    pub kind: KeyType,
}

/// The key of a table or an index: a partition key, and a sort key when the key is composite.
///
/// ```
/// use laravel_dynamodb::{KeySchema, KeyType};
///
/// const SIMPLE: KeySchema = KeySchema::hash("id", KeyType::String);
/// const COMPOSITE: KeySchema =
///     KeySchema::hash("customer_id", KeyType::String).range("placed_at", KeyType::Number);
///
/// assert_eq!(COMPOSITE.names(), ["customer_id", "placed_at"]);
/// # let _ = SIMPLE;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeySchema {
    /// The partition key, which DynamoDB calls the hash key.
    pub hash: KeyAttribute,
    /// The sort key, which DynamoDB calls the range key.
    pub range: Option<KeyAttribute>,
}

impl KeySchema {
    /// A key with only a partition key.
    #[must_use]
    pub const fn hash(name: &'static str, kind: KeyType) -> Self {
        Self {
            hash: KeyAttribute { name, kind },
            range: None,
        }
    }

    /// Add a sort key, which makes the key composite.
    #[must_use]
    pub const fn range(self, name: &'static str, kind: KeyType) -> Self {
        Self {
            hash: self.hash,
            range: Some(KeyAttribute { name, kind }),
        }
    }

    /// The partition key's name.
    #[must_use]
    pub const fn hash_name(&self) -> &'static str {
        self.hash.name
    }

    /// The sort key's name, for a composite key.
    #[must_use]
    pub fn range_name(&self) -> Option<&'static str> {
        self.range.map(|range| range.name)
    }

    /// The names of the key's attributes: the partition key, then the sort key.
    #[must_use]
    pub fn names(&self) -> Vec<&'static str> {
        std::iter::once(self.hash.name)
            .chain(self.range.map(|range| range.name))
            .collect()
    }

    /// Whether the key has a sort key.
    #[must_use]
    pub const fn is_composite(&self) -> bool {
        self.range.is_some()
    }

    pub(crate) fn schema_json(&self) -> Value {
        let mut schema = vec![json!({ "AttributeName": self.hash.name, "KeyType": "HASH" })];
        if let Some(range) = self.range {
            schema.push(json!({ "AttributeName": range.name, "KeyType": "RANGE" }));
        }
        Value::Array(schema)
    }

    fn attributes(&self) -> impl Iterator<Item = KeyAttribute> {
        std::iter::once(self.hash).chain(self.range)
    }
}

/// Whether an index is global, with a partition key of its own, or local, sharing the
/// table's partition key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IndexKind {
    /// A global secondary index (GSI).
    Global,
    /// A local secondary index (LSI). It must be created with the table.
    Local,
}

/// Which attributes an index copies from the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Projection {
    /// Every attribute. The default.
    All,
    /// The table's and the index's key attributes only.
    KeysOnly,
    /// The key attributes and these.
    Include(&'static [&'static str]),
}

/// A secondary index of a table.
///
/// ```
/// use laravel_dynamodb::{Index, KeySchema, KeyType};
///
/// const INDEXES: &[Index] = &[
///     Index::global("status_index", KeySchema::hash("status", KeyType::String).range("total", KeyType::Number)),
///     Index::local("customer_total_index", KeySchema::hash("customer_id", KeyType::String).range("total", KeyType::Number))
///         .keys_only(),
/// ];
/// # let _ = INDEXES;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Index {
    /// The index's name.
    pub name: &'static str,
    /// Global or local.
    pub kind: IndexKind,
    /// The index's key. A local index has the table's partition key.
    pub key: KeySchema,
    /// The attributes the index holds.
    pub projection: Projection,
}

impl Index {
    /// A global secondary index, holding every attribute.
    #[must_use]
    pub const fn global(name: &'static str, key: KeySchema) -> Self {
        Self {
            name,
            kind: IndexKind::Global,
            key,
            projection: Projection::All,
        }
    }

    /// A local secondary index, holding every attribute. Its key is the table's partition key
    /// and another sort key.
    #[must_use]
    pub const fn local(name: &'static str, key: KeySchema) -> Self {
        Self {
            name,
            kind: IndexKind::Local,
            key,
            projection: Projection::All,
        }
    }

    /// Hold only the key attributes.
    #[must_use]
    pub const fn keys_only(mut self) -> Self {
        self.projection = Projection::KeysOnly;
        self
    }

    /// Hold the key attributes and these.
    #[must_use]
    pub const fn include(mut self, attributes: &'static [&'static str]) -> Self {
        self.projection = Projection::Include(attributes);
        self
    }

    fn json(&self) -> Value {
        let projection = match self.projection {
            Projection::All => json!({ "ProjectionType": "ALL" }),
            Projection::KeysOnly => json!({ "ProjectionType": "KEYS_ONLY" }),
            Projection::Include(attributes) => {
                json!({ "ProjectionType": "INCLUDE", "NonKeyAttributes": attributes })
            }
        };

        json!({
            "IndexName": self.name,
            "KeySchema": self.key.schema_json(),
            "Projection": projection,
        })
    }
}

/// How a table is billed when it is created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Billing {
    /// Pay per request (on-demand). The default.
    #[default]
    PayPerRequest,
    /// Provisioned capacity, for the table and each of its global indexes.
    Provisioned {
        /// Read capacity units.
        read: u64,
        /// Write capacity units.
        write: u64,
    },
}

/// A table as a model describes it: its name, key and indexes.
///
/// [`TableDefinition::of`] reads it from a model. [`Schema`](crate::Schema) creates tables from
/// it, and the `dynamodb:migrate` command creates the tables registered with
/// [`DynamoDbConfig::table`](crate::DynamoDbConfig::table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TableDefinition {
    /// The table's name, before the connection's table prefix.
    pub name: &'static str,
    /// The table's key.
    pub key: KeySchema,
    /// The table's indexes.
    pub indexes: &'static [Index],
    /// The connection the table lives on, or `None` for the default one.
    pub connection: Option<&'static str>,
    /// How the table is billed.
    pub billing: Billing,
}

impl TableDefinition {
    /// The table a model is stored in.
    #[must_use]
    pub fn of<M: Model>() -> Self {
        Self {
            name: M::TABLE,
            key: M::KEY,
            indexes: M::INDEXES,
            connection: M::CONNECTION,
            billing: M::BILLING,
        }
    }

    /// The index with this name.
    #[must_use]
    pub fn index(&self, name: &str) -> Option<&'static Index> {
        self.indexes.iter().find(|index| index.name == name)
    }

    /// The `CreateTable` request for this table, under the given full name.
    #[must_use]
    pub fn create_request(&self, table: &str) -> Value {
        let mut attributes: Vec<KeyAttribute> = Vec::new();
        for attribute in self
            .key
            .attributes()
            .chain(self.indexes.iter().flat_map(|index| index.key.attributes()))
        {
            if !attributes.iter().any(|known| known.name == attribute.name) {
                attributes.push(attribute);
            }
        }

        let mut request = json!({
            "TableName": table,
            "AttributeDefinitions": attributes
                .iter()
                .map(|attribute| json!({ "AttributeName": attribute.name, "AttributeType": attribute.kind.as_str() }))
                .collect::<Vec<_>>(),
            "KeySchema": self.key.schema_json(),
        });

        let throughput = match self.billing {
            Billing::PayPerRequest => {
                request["BillingMode"] = json!("PAY_PER_REQUEST");
                None
            }
            Billing::Provisioned { read, write } => {
                let throughput = json!({ "ReadCapacityUnits": read, "WriteCapacityUnits": write });
                request["BillingMode"] = json!("PROVISIONED");
                request["ProvisionedThroughput"] = throughput.clone();
                Some(throughput)
            }
        };

        let global: Vec<Value> = self
            .indexes
            .iter()
            .filter(|index| index.kind == IndexKind::Global)
            .map(|index| {
                let mut json = index.json();
                if let Some(throughput) = &throughput {
                    json["ProvisionedThroughput"] = throughput.clone();
                }
                json
            })
            .collect();
        let local: Vec<Value> = self
            .indexes
            .iter()
            .filter(|index| index.kind == IndexKind::Local)
            .map(Index::json)
            .collect();
        if !global.is_empty() {
            request["GlobalSecondaryIndexes"] = Value::Array(global);
        }
        if !local.is_empty() {
            request["LocalSecondaryIndexes"] = Value::Array(local);
        }

        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDERS: TableDefinition = TableDefinition {
        name: "orders",
        key: KeySchema::hash("customer_id", KeyType::String).range("order_id", KeyType::String),
        indexes: &[
            Index::global(
                "status_index",
                KeySchema::hash("status", KeyType::String).range("total", KeyType::Number),
            ),
            Index::local(
                "customer_total_index",
                KeySchema::hash("customer_id", KeyType::String).range("total", KeyType::Number),
            )
            .include(&["status"]),
        ],
        connection: None,
        billing: Billing::PayPerRequest,
    };

    #[test]
    fn a_table_is_created_with_every_key_attribute_defined_once() {
        let request = ORDERS.create_request("test_orders");

        assert_eq!(request["TableName"], "test_orders");
        assert_eq!(request["BillingMode"], "PAY_PER_REQUEST");
        assert_eq!(
            request["AttributeDefinitions"],
            json!([
                { "AttributeName": "customer_id", "AttributeType": "S" },
                { "AttributeName": "order_id", "AttributeType": "S" },
                { "AttributeName": "status", "AttributeType": "S" },
                { "AttributeName": "total", "AttributeType": "N" },
            ])
        );
        assert_eq!(
            request["KeySchema"],
            json!([
                { "AttributeName": "customer_id", "KeyType": "HASH" },
                { "AttributeName": "order_id", "KeyType": "RANGE" },
            ])
        );
        assert_eq!(
            request["GlobalSecondaryIndexes"][0]["IndexName"],
            "status_index"
        );
        assert_eq!(
            request["GlobalSecondaryIndexes"][0]["Projection"],
            json!({ "ProjectionType": "ALL" })
        );
        assert_eq!(
            request["LocalSecondaryIndexes"][0]["Projection"],
            json!({ "ProjectionType": "INCLUDE", "NonKeyAttributes": ["status"] })
        );
        assert!(request.get("ProvisionedThroughput").is_none());
    }

    #[test]
    fn provisioned_tables_give_their_global_indexes_the_same_capacity() {
        let table = TableDefinition {
            billing: Billing::Provisioned { read: 5, write: 2 },
            ..ORDERS
        };
        let request = table.create_request("orders");

        assert_eq!(request["BillingMode"], "PROVISIONED");
        assert_eq!(
            request["ProvisionedThroughput"],
            json!({ "ReadCapacityUnits": 5, "WriteCapacityUnits": 2 })
        );
        assert_eq!(
            request["GlobalSecondaryIndexes"][0]["ProvisionedThroughput"],
            request["ProvisionedThroughput"]
        );
        assert!(
            request["LocalSecondaryIndexes"][0]
                .get("ProvisionedThroughput")
                .is_none()
        );
    }
}
