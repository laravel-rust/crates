#![doc = include_str!("../README.md")]

mod api;
mod command;
mod config;
mod engine;
mod error;
mod fake;
mod filters;
mod key;
mod plan;
mod provider;
mod records;
mod settings;
mod sync;

pub use config::{AlgoliaConfig, Replicas};
pub use engine::AlgoliaEngine;
pub use error::Error;
pub use fake::{AlgoliaFake, FakeRequest, FakeSearch, fake};
pub use key::{DEFAULT_LIFETIME, SearchKey, SearchKeyBuilder, search_key};
pub use provider::AlgoliaServiceProvider;
pub use settings::IndexSettings;
