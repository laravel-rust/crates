#![doc = include_str!("../README.md")]

mod actions;
mod assertions;
mod auth;
mod browser;
mod capture;
mod chrome;
mod command;
mod config;
mod console;
mod cookies;
#[cfg(feature = "database")]
mod database;
mod devtools;
mod error;
mod js;
mod keys;
mod page;
mod provider;
mod run;
mod scope;
mod server;
mod steps;
mod testing;
mod window;

pub use browser::{Browser, Query};
pub use chrome::chrome_binary;
pub use command::{chrome_check, purge};
pub use config::{DuskConfig, InvalidPorts, InvalidWindowSize, Ports, WindowSize};
pub use console::{ConsoleMessage, Level};
#[cfg(feature = "database")]
pub use database::truncate_database;
pub use error::Error;
pub use page::{Component, Elements, Page};
pub use provider::DuskServiceProvider;
pub use steps::{Keyboard, Steps};
pub use testing::ProvidesBrowser;

/// The types a browser test needs, to import with `use laravel_dusk::prelude::*;`.
pub mod prelude {
    pub use crate::{
        Browser, Component, DuskServiceProvider, Elements, Page, ProvidesBrowser, Steps,
    };
}
