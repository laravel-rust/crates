#![doc = include_str!("../README.md")]

mod config;
mod consent;
mod error;
mod http;
mod provider;

pub use config::CookieConsentConfig;
pub use consent::{Consent, consent};
pub use error::Error;
pub use http::{ConsentAnswered, answer, share_cookie_consent};
pub use provider::CookieConsentServiceProvider;
