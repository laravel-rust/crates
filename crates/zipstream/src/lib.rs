#![doc = include_str!("../README.md")]

mod config;
mod entry;
mod error;
mod format;
mod zip;

pub use config::{Compression, Conflict, ZipstreamConfig, ZipstreamServiceProvider};
pub use error::Error;
pub use zip::Zip;
