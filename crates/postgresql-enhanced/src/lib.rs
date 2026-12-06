#![doc = include_str!("../README.md")]

mod command;
mod config;
mod error;
mod native;
mod on;
mod provider;
mod query;
mod raw;
mod render;
mod schema;
mod sql;
mod zero_downtime;

pub use config::PostgresConfig;
pub use error::Error;
pub use native::Native;
pub use provider::PostgresServiceProvider;
pub use query::{
    Explain, FullTextSearch, IntoCteQuery, QueryExt, With, WithQuery, all_values, any_value,
    between_symmetric, cast, full_text_search, integer_array_matches, lateral, nulls_first,
    nulls_last, uuid7, uuid7_native, with_query,
};
pub use schema::{
    ChangeDomainConstraint, Column, ConnectionExt, CreateDomain, CreateExtension, CreateFunction,
    CreateMaterializedView, CreateView, DropDomains, DropExtensions, DropFunction, DropIndex,
    DropViews, Grant, IndexDefinition, IndexName, IntoIndexName, IntoViewQuery, Parallel,
    PolicyDefinition, Postgres, RefreshMaterializedView, Security, StorageValue, Table,
    TableChange, TransactionExt, TriggerDefinition, Volatility,
};
pub use zero_downtime::{ZeroDowntime, zero_downtime};

/// The traits that add `postgres()` to transactions and connections, and lateral joins and
/// `explain` to queries.
///
/// ```
/// use laravel_postgresql_enhanced::prelude::*;
/// ```
pub mod prelude {
    pub use crate::{ConnectionExt as _, QueryExt as _, TransactionExt as _};
}
