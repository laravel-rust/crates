#![doc = include_str!("../README.md")]

mod breadcrumb;
mod client;
mod command;
mod config;
mod delivery;
mod error;
mod event;
mod layer;
mod middleware;
mod pending;
mod provider;
mod redact;
mod scope;
mod session;
mod stacktrace;
mod testing;
mod time;

pub use breadcrumb::{Breadcrumb, BreadcrumbType};
pub use client::{
    Bugsnag, BuildInfo, add_feature_flag, add_metadata, clear_feature_flag, clear_feature_flags,
    clear_metadata, flush, leave_breadcrumb, leave_breadcrumb_with, notify, notify_error,
    notify_error_with, notify_with, set_context, set_user, start_session,
};
pub use command::deploy;
pub use config::{BugsnagConfig, NotifyLevel, UnknownLevel};
pub use error::Error;
pub use event::{
    App, Device, Event, Exception, FeatureFlag, RequestInfo, Session, SessionEvents, Severity,
    SeverityReason, Stackframe, User,
};
pub use layer::BugsnagLayer;
pub use middleware::capture_request;
pub use provider::BugsnagServiceProvider;
pub use testing::{BugsnagFake, fake};
