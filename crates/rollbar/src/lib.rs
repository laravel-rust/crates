#![doc = include_str!("../README.md")]

mod client;
mod command;
mod config;
mod delivery;
mod error;
mod item;
mod layer;
mod level;
mod middleware;
mod provider;
mod scope;
mod scrub;
mod stacktrace;
mod testing;
mod time;

pub use client::{
    Rollbar, add_custom, critical, debug, error, flush, info, log, log_with, remove_custom, report,
    report_with, set_context, set_person, warning,
};
pub use command::deploy;
pub use config::{CaptureIp, RollbarConfig, UnknownCaptureIp};
pub use delivery::{Deploy, DeployStatus, UnknownDeployStatus};
pub use error::Error;
pub use item::{
    Body, CodeContext, Exception, Frame, Item, Message, Person, RequestInfo, Server,
    TelemetryEvent, TelemetryKind, Trace,
};
pub use layer::RollbarLayer;
pub use level::{Level, UnknownLevel};
pub use middleware::CaptureRequest;
pub use provider::RollbarServiceProvider;
pub use testing::{RollbarFake, fake};
