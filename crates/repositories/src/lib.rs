#![doc = include_str!("../README.md")]

mod cache;
mod config;
mod criteria;
mod error;
pub mod events;
mod fields;
mod generators;
mod internals;
mod presenter;
mod provider;
mod query;
mod repository;
mod request;
pub mod sometimes;
mod validator;

pub use config::{
    CacheConfig, CacheMethod, CleanConfig, CriteriaConfig, CriteriaParams, FractalConfig,
    GeneratorConfig, GeneratorPaths, RepositoryConfig,
};
pub use criteria::{Criterion, Pushed};
pub use error::Error;
pub use fields::{Operator, UnknownOperator};
pub use presenter::{
    FractalPresenter, ModelPresenter, ModelTransformer, PresentOptions, Presentable, Presenter,
    Resource, Scope, Serializer, Transformable, Transformer,
};
pub use provider::RepositoryServiceProvider;
pub use repository::{FirstOrNew, Repository};
pub use request::{MAX_ENTRIES, MAX_VALUES, RequestCriteria};
pub use validator::{Action, Validator, validate};
