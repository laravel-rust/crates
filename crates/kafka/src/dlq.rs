//! What a failed message carries to the dead letter queue.

use std::fmt;

use crate::message::Headers;

/// The header with the error's message.
pub(crate) const MESSAGE_HEADER: &str = "kafka_throwable_message";

/// The header with the error's type.
pub(crate) const TYPE_HEADER: &str = "kafka_throwable_class_name";

/// An error that adds headers to the message it sends to the dead letter queue, such as the
/// ids a person needs to look into the failure.
///
/// Return it from a handler, directly or wrapped in `laravel::Error`:
///
/// ```
/// use laravel_kafka::{ConsumedMessage, ContextAwareError};
///
/// async fn handle_order(message: ConsumedMessage) -> laravel::Result<()> {
///     let id = message.body()["id"].to_string();
///
///     Err(ContextAwareError::new("the warehouse refused the order")
///         .with_context("x-order-id", id)
///         .with_context("x-retry-count", "3"))?
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextAwareError {
    message: String,
    context: Vec<(String, String)>,
}

impl ContextAwareError {
    /// An error with this message.
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            context: Vec::new(),
        }
    }

    /// Add a header for the dead letter queue. Empty names are left out.
    #[must_use]
    pub fn with_context(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.context.push((name.into(), value.into()));
        self
    }

    /// The headers it adds.
    #[must_use]
    pub fn context(&self) -> &[(String, String)] {
        &self.context
    }
}

impl fmt::Display for ContextAwareError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ContextAwareError {}

/// The headers of a failed message in the dead letter queue: its own, then the error's message
/// and type, then the error's context.
pub(crate) fn headers(
    original: &Headers,
    error: &laravel::Error,
    context: Option<&ContextAwareError>,
) -> Headers {
    let mut headers = original.clone();
    headers.insert(MESSAGE_HEADER, error.to_string());
    headers.insert(TYPE_HEADER, error.type_name());
    for (name, value) in context.map(ContextAwareError::context).unwrap_or_default() {
        if !name.is_empty() {
            headers.insert(name.clone(), value.clone());
        }
    }
    headers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_headers_say_what_failed() {
        let original = Headers::from([("tenant", "acme"), ("x-order-id", "old")]);
        let failure = ContextAwareError::new("the warehouse refused the order")
            .with_context("x-order-id", "42")
            .with_context("", "ignored");
        let error = laravel::Error::from(failure.clone());

        let headers = headers(&original, &error, Some(&failure));

        assert_eq!(headers.get("tenant"), Some("acme"));
        assert_eq!(headers.get("x-order-id"), Some("42"));
        assert_eq!(
            headers.get(MESSAGE_HEADER),
            Some("the warehouse refused the order")
        );
        assert!(
            headers
                .get(TYPE_HEADER)
                .unwrap()
                .ends_with("ContextAwareError")
        );
        assert!(!headers.contains(""));
    }

    #[test]
    fn a_wrapped_error_is_found_again() {
        let error = laravel::Error::from(ContextAwareError::new("failed").with_context("a", "b"));

        let found = error.downcast_ref::<ContextAwareError>().unwrap();
        assert_eq!(found.context(), [("a".to_owned(), "b".to_owned())]);
    }
}
