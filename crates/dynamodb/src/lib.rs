#![doc = include_str!("../README.md")]

mod batch;
mod client;
mod command;
mod config;
mod credentials;
mod definition;
mod error;
mod expression;
mod fake;
mod model;
mod provider;
mod query;
mod raw;
mod schema;
mod sigv4;
mod value;

pub use batch::{BatchWrite, batch_write};
pub use client::{Connection, DynamoDb};
pub use config::{ConnectionConfig, DynamoDbConfig};
pub use credentials::{
    CredentialSource, Credentials, CredentialsFuture, DefaultChain, ProvideCredentials,
};
pub use definition::{
    Billing, Index, IndexKind, KeyAttribute, KeySchema, KeyType, Projection, TableDefinition,
};
pub use error::Error;
pub use expression::{Attr, AttributeType, Condition, Path, Size, attr};
pub use fake::{DynamoDbFake, Request, fake};
pub use model::{Create, Delete, Find, Model, Save, Update};
pub use provider::DynamoDbServiceProvider;
pub use query::{Page, Query};
pub use raw::{Operation, RawDynamoDbQuery, RawQuery, connection, new_query, table};
pub use schema::Schema;
pub use serde_dynamo;
pub use value::{
    AttributeValue, IntoKey, Item, KeyPart, marshal_item, marshal_value, unmarshal_item,
    unmarshal_value,
};
