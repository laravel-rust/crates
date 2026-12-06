#![doc = include_str!("../README.md")]

mod command;
mod config;
mod error;
mod filters;
mod layer;
mod printer;
mod provider;
mod record;
mod watch;

pub use command::pail;
pub use config::PailConfig;
pub use error::Error;
pub use provider::PailServiceProvider;
