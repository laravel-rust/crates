//! The events publishing and consuming dispatch, for listeners of your own.
//!
//! Listen to them like to any event:
//!
//! ```no_run
//! use laravel::Application;
//! use laravel::event::Event;
//! use laravel_kafka::events::MessageSentToDlq;
//!
//! Application::configure().with_events(|events, _| {
//!     events.listen(async |event: Event<MessageSentToDlq>| {
//!         tracing::warn!(topic = %event.dlq_topic, error = %event.error, "a message went to the dead letter queue");
//!     });
//! });
//! ```
//!
//! A listener that fails is reported, and doesn't stop the message.

use laravel::context::Context;

use crate::error::Error;
use crate::message::{ConsumedMessage, Delivery, Message};

/// A message is about to be published. It has its id header by now.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PublishingMessage {
    /// The message.
    pub message: Message,
}

/// The broker confirmed a message. For a message sent with
/// [`Kafka::async_publish`](crate::Kafka::async_publish), this happens in the background.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MessagePublished {
    /// The message.
    pub message: Message,
    /// Where it went.
    pub delivery: Delivery,
}

/// A message couldn't be published.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct CouldNotPublishMessage {
    /// The message.
    pub message: Message,
    /// What went wrong.
    pub error: String,
}

/// A consumer received a message, and its handler is about to run.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct StartedConsumingMessage {
    /// The message.
    pub message: ConsumedMessage,
}

/// A message's handler finished without an error.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MessageConsumed {
    /// The message, with the body its deserializer read.
    pub message: ConsumedMessage,
}

/// A message failed, and was sent to the dead letter queue.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MessageSentToDlq {
    /// The message as it was consumed.
    pub message: ConsumedMessage,
    /// The dead letter queue's topic.
    pub dlq_topic: String,
    /// The error the message failed with.
    pub error: String,
}

/// Dispatch an event when there is an application to dispatch it in.
async fn dispatch<E: Send + Sync + 'static>(event: impl FnOnce() -> E) {
    if Context::current().is_none() {
        return;
    }
    if let Err(error) = laravel::event::dispatch(event()).await {
        laravel::report(error);
    }
}

pub(crate) async fn publishing(message: &Message) {
    dispatch(|| PublishingMessage {
        message: message.clone(),
    })
    .await;
}

pub(crate) async fn published(message: &Message, delivery: &Delivery) {
    dispatch(|| MessagePublished {
        message: message.clone(),
        delivery: delivery.clone(),
    })
    .await;
}

pub(crate) async fn could_not_publish(message: &Message, error: &Error) {
    dispatch(|| CouldNotPublishMessage {
        message: message.clone(),
        error: error.to_string(),
    })
    .await;
}

pub(crate) async fn started_consuming(message: &ConsumedMessage) {
    dispatch(|| StartedConsumingMessage {
        message: message.clone(),
    })
    .await;
}

pub(crate) async fn consumed(message: &ConsumedMessage) {
    dispatch(|| MessageConsumed {
        message: message.clone(),
    })
    .await;
}

pub(crate) async fn sent_to_dlq(
    message: &ConsumedMessage,
    dlq_topic: &str,
    error: &laravel::Error,
) {
    dispatch(|| MessageSentToDlq {
        message: message.clone(),
        dlq_topic: dlq_topic.to_owned(),
        error: error.to_string(),
    })
    .await;
}
