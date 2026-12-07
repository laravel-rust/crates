//! What can go wrong.

use std::time::Duration;

use rdkafka::error::KafkaError;

/// Something that went wrong while publishing or consuming.
///
/// It converts into `laravel::Error` with `?`, so a handler or a command can pass it on.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The application doesn't register [`KafkaServiceProvider`](crate::KafkaServiceProvider).
    #[error("Kafka isn't set up: add `KafkaServiceProvider` to the application's `with_providers`")]
    NotRegistered,

    /// librdkafka refused the settings of a producer or a consumer.
    #[error("the Kafka client couldn't be created: {0}")]
    Client(#[source] KafkaError),

    /// A message was sent without a topic.
    #[error("the message has no topic: call `on_topic` before sending it")]
    NoTopic,

    /// A message's body couldn't be turned into bytes.
    #[error("the message to `{topic}` couldn't be serialized: {message}")]
    Serialize {
        /// The topic the message was for.
        topic: String,
        /// What the serializer said.
        message: String,
    },

    /// The broker didn't take a message.
    #[error("the message couldn't be published to `{topic}`: {source}")]
    Publish {
        /// The topic the message was for.
        topic: String,
        /// What librdkafka said.
        #[source]
        source: KafkaError,
    },

    /// The broker didn't confirm a message in time. librdkafka keeps trying to deliver it.
    #[error("the broker didn't confirm the message to `{topic}` within {waited:?}")]
    Timeout {
        /// The topic the message was for.
        topic: String,
        /// How long the send waited.
        waited: Duration,
    },

    /// Messages were still queued when [`Kafka::flush`](crate::Kafka::flush) stopped waiting.
    #[error("not every queued Kafka message was sent: {0}")]
    Flush(#[source] KafkaError),

    /// A consumer was built without a topic to subscribe to and without partitions.
    #[error("the consumer has no topics: subscribe to one, or assign partitions")]
    NoTopics,

    /// A consumer was built without a handler.
    #[error("the consumer has no handler: call `with_handler`")]
    NoHandler,

    /// A dead letter queue was asked for before any topic, so it has no name to take.
    #[error("a dead letter queue needs a topic: subscribe before `with_dlq`, or name it")]
    NoDlqTopic,

    /// A consumer couldn't go on.
    #[error("consuming failed: {0}")]
    Consume(#[source] KafkaError),

    /// Offsets couldn't be committed.
    #[error("committing offsets failed: {0}")]
    Commit(#[source] KafkaError),

    /// A message's payload couldn't be read by the consumer's deserializer.
    #[error(
        "the message at offset {offset} of `{topic}` partition {partition} couldn't be deserialized: {message}"
    )]
    Deserialize {
        /// The topic.
        topic: String,
        /// The partition.
        partition: i32,
        /// The message's offset.
        offset: i64,
        /// What the deserializer said.
        message: String,
    },

    /// A consumer built with `stop_on_failure` stopped, because a message failed and had
    /// nowhere else to go. Its offset isn't committed, so it is read again on the next start.
    #[error(
        "the consumer stopped, because the message at offset {offset} of `{topic}` partition {partition} failed: {source}"
    )]
    StoppedOnFailure {
        /// The topic.
        topic: String,
        /// The partition.
        partition: i32,
        /// The offset of the message that failed.
        offset: i64,
        /// The handler's error.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },

    /// `consume` was called while the same consumer was already consuming.
    #[error("the consumer is already consuming")]
    AlreadyConsuming,

    /// A commit was asked for while the consumer wasn't consuming.
    #[error("the consumer isn't consuming: commit from a handler, or while `consume` runs")]
    NotConsuming,

    /// `kafka:consume` was given a consumer the application doesn't define.
    #[error("no consumer is named `{name}`; {}", known_consumers(.known))]
    UnknownConsumer {
        /// The name that was given.
        name: String,
        /// The names the application defines.
        known: Vec<String>,
    },
}

fn known_consumers(known: &[String]) -> String {
    if known.is_empty() {
        "define one with `KafkaServiceProvider::new().consumer(..)`".to_owned()
    } else {
        format!(
            "the application defines {}",
            known
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_consumer_names_the_known_ones() {
        let error = Error::UnknownConsumer {
            name: "invoices".to_owned(),
            known: vec!["orders".to_owned(), "refunds".to_owned()],
        };
        assert_eq!(
            error.to_string(),
            "no consumer is named `invoices`; the application defines `orders`, `refunds`"
        );

        let none = Error::UnknownConsumer {
            name: "invoices".to_owned(),
            known: Vec::new(),
        };
        assert!(
            none.to_string()
                .contains("KafkaServiceProvider::new().consumer")
        );
    }

    #[test]
    fn a_stop_keeps_the_handlers_error() {
        let failure = laravel::Error::msg("the warehouse is down");
        let error = Error::StoppedOnFailure {
            topic: "orders".to_owned(),
            partition: 1,
            offset: 7,
            source: failure.into(),
        };

        assert!(error.to_string().ends_with("failed: the warehouse is down"));
        let laravel = laravel::Error::from(error);
        assert!(
            laravel
                .to_string()
                .contains("offset 7 of `orders` partition 1")
        );
    }
}
