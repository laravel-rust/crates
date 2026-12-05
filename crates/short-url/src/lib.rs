#![doc = include_str!("../README.md")]

mod agent;
mod builder;
mod config;
mod error;
mod key;
mod models;
mod provider;
mod visit;

pub use agent::DeviceType;
pub use builder::{Builder, shorten};
pub use config::{ShortUrlConfig, Tracking};
pub use error::Error;
pub use models::{ShortUrl, ShortUrlVisit};
pub use provider::ShortUrlServiceProvider;
pub use visit::{ShortUrlVisited, redirect};
