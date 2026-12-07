//! The `Kafka` facade.

use std::time::Duration;

use crate::client::Client;
use crate::consumer::ConsumerBuilder;
use crate::error::Error;
use crate::producer::ProducerBuilder;
use crate::testing::KafkaFake;

/// The way in: publish messages, build consumers, and fake both in tests.
///
/// It finds the Kafka connection of the application the code runs in, which
/// [`KafkaServiceProvider`](crate::KafkaServiceProvider) sets up.
///
/// ```no_run
/// use laravel_kafka::Kafka;
///
/// # async fn example() -> Result<(), laravel_kafka::Error> {
/// Kafka::publish()
///     .on_topic("orders")
///     .with_body_key("id", 1042)
///     .send()
///     .await?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct Kafka(());

impl Kafka {
    /// Start a message that [`send`](ProducerBuilder::send) publishes and waits for: when
    /// `send` returns, the broker has stored the message.
    pub fn publish() -> ProducerBuilder {
        ProducerBuilder::new(Client::current().ok(), false)
    }

    /// Start a message that [`send`](ProducerBuilder::send) only queues, for code that sends
    /// many messages and shouldn't wait for each. The confirmation is awaited in the
    /// background, where a failure is reported, and the server and commands wait for queued
    /// messages before they exit.
    pub fn async_publish() -> ProducerBuilder {
        ProducerBuilder::new(Client::current().ok(), true)
    }

    /// Start a consumer, of the brokers in `KAFKA_BROKERS`, in the group in
    /// `KAFKA_CONSUMER_GROUP_ID`.
    pub fn consumer() -> ConsumerBuilder {
        ConsumerBuilder::new(Client::current().ok())
    }

    /// Keep what the application publishes instead of sending it, and give consumers the
    /// messages you choose, until the fake is dropped. See [`KafkaFake`].
    ///
    /// # Panics
    ///
    /// Panics when the application doesn't register
    /// [`KafkaServiceProvider`](crate::KafkaServiceProvider).
    #[track_caller]
    pub fn fake() -> KafkaFake {
        crate::testing::fake()
    }

    /// Wait until every message the application's producers have queued is sent, or until
    /// `timeout`.
    ///
    /// # Errors
    ///
    /// Fails without the provider, and when messages are still queued at the end.
    pub async fn flush(timeout: Duration) -> Result<(), Error> {
        Client::current()?.flush(timeout).await
    }
}
