#![doc = include_str!("../README.md")]

mod channel;
mod config;
mod error;
mod message;
mod provider;
mod webhook;

pub use channel::{Teams, send};
pub use config::TeamsConfig;
pub use error::Error;
pub use message::{DEFAULT_CARD_VERSION, TeamsMessage, Tone};
pub use provider::TeamsServiceProvider;
pub use webhook::Webhook;
