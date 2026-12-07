//! Publishing messages.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

use crate::client::{Client, Outgoing, Queued};
use crate::config::{Connection, Sasl, SecurityProtocol};
use crate::error::Error;
use crate::message::{Delivery, Headers, Message};
use crate::serializer::{JsonSerializer, MessageSerializer};

/// Builds a message and publishes it. [`Kafka::publish`](crate::Kafka::publish) and
/// [`Kafka::async_publish`](crate::Kafka::async_publish) make one.
///
/// ```no_run
/// use laravel_kafka::Kafka;
///
/// # async fn example() -> Result<(), laravel_kafka::Error> {
/// let delivery = Kafka::publish()
///     .on_topic("orders")
///     .with_kafka_key("order-1042")
///     .with_header("tenant", "acme")
///     .with_body_key("id", 1042)
///     .with_body_key("total", 2500)
///     .send()
///     .await?;
///
/// println!("stored in partition {:?} at offset {:?}", delivery.partition(), delivery.offset());
/// # Ok(())
/// # }
/// ```
///
/// The builder can be cloned, and `send` doesn't use it up, so one builder can send the same
/// message again or be the start of several.
#[derive(Clone)]
#[must_use = "a message is only published when you call `send`"]
pub struct ProducerBuilder {
    client: Option<Client>,
    outgoing: Outgoing,
    message: Message,
}

impl fmt::Debug for ProducerBuilder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProducerBuilder")
            .field("message", &self.message)
            .field("asynchronous", &self.outgoing.asynchronous)
            .field("options", &self.outgoing.options)
            .finish_non_exhaustive()
    }
}

impl ProducerBuilder {
    pub(crate) fn new(client: Option<Client>, asynchronous: bool) -> Self {
        Self {
            client,
            outgoing: Outgoing {
                connection: Connection::default(),
                options: BTreeMap::new(),
                serializer: Arc::new(JsonSerializer),
                asynchronous,
                flush_retries: None,
                flush_timeout: None,
            },
            message: Message::new(),
        }
    }

    /// The topic to publish to.
    pub fn on_topic(mut self, topic: impl Into<String>) -> Self {
        self.message = self.message.on_topic(topic);
        self
    }

    /// Publish to other brokers than `KAFKA_BROKERS`, separated by commas.
    pub fn with_brokers(mut self, brokers: impl Into<String>) -> Self {
        self.outgoing.connection.brokers = Some(brokers.into());
        self
    }

    /// The partition to publish to. Left unset, Kafka picks one from the key.
    pub fn with_partition(mut self, partition: i32) -> Self {
        self.message = self.message.on_partition(partition);
        self
    }

    /// The message's key, which decides its partition: messages with the same key stay in
    /// order.
    pub fn with_kafka_key(mut self, key: impl Into<Vec<u8>>) -> Self {
        self.message = self.message.with_key(key);
        self
    }

    /// Replace the message's headers.
    pub fn with_headers(mut self, headers: impl Into<Headers>) -> Self {
        self.message = self.message.with_headers(headers);
        self
    }

    /// Set one header.
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<Vec<u8>>) -> Self {
        self.message = self.message.with_header(name, value);
        self
    }

    /// The body, as JSON.
    pub fn with_body(mut self, body: impl Serialize) -> Self {
        self.message = self.message.with_body(body);
        self
    }

    /// Set one key of a JSON object body.
    pub fn with_body_key(mut self, key: impl Into<String>, value: impl Serialize) -> Self {
        self.message = self.message.with_body_key(key, value);
        self
    }

    /// A body sent byte for byte.
    pub fn with_raw_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.message = self.message.with_raw_body(body);
        self
    }

    /// Replace the whole message. A topic set on the builder is kept when the message has
    /// none.
    pub fn with_message(mut self, message: Message) -> Self {
        let topic = self.message.topic().map(str::to_owned);
        self.message = message;
        if self.message.topic().is_none()
            && let Some(topic) = topic
        {
            self.message.set_topic(&topic);
        }
        self
    }

    /// Set a librdkafka option for this producer, such as `linger.ms` or `acks`.
    pub fn with_config_option(mut self, name: impl Into<String>, value: impl ToString) -> Self {
        self.outgoing.options.insert(name.into(), value.to_string());
        self
    }

    /// Set several librdkafka options.
    pub fn with_config_options<K: Into<String>, V: ToString>(
        mut self,
        options: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        for (name, value) in options {
            self = self.with_config_option(name, value);
        }
        self
    }

    /// Log in with these credentials instead of `KAFKA_USERNAME` and `KAFKA_PASSWORD`. A
    /// protocol without SASL becomes `SASL_PLAINTEXT`, or `SASL_SSL` over TLS.
    pub fn with_sasl(mut self, sasl: Sasl) -> Self {
        if let Some(client) = &self.client {
            self.outgoing.connection.sasl(sasl, client.config());
        } else {
            self.outgoing.connection.sasl = Some(sasl);
        }
        self
    }

    /// Use this security protocol instead of `KAFKA_SECURITY_PROTOCOL`.
    pub fn with_security_protocol(mut self, protocol: SecurityProtocol) -> Self {
        self.outgoing.connection.security_protocol = Some(protocol);
        self
    }

    /// Have librdkafka log everything this producer does, or nothing more than usual.
    pub fn with_debug_enabled(mut self, enabled: bool) -> Self {
        self.outgoing.connection.debug = Some(enabled);
        self
    }

    /// Have librdkafka log nothing more than usual for this producer.
    pub fn with_debug_disabled(self) -> Self {
        self.with_debug_enabled(false)
    }

    /// Turn bodies into bytes with another serializer than [`JsonSerializer`].
    pub fn using_serializer(mut self, serializer: impl MessageSerializer) -> Self {
        self.outgoing.serializer = Arc::new(serializer);
        self
    }

    /// How many times a synchronous send looks for the broker's confirmation before it gives
    /// up. The default is 10.
    pub fn with_flush_retries(mut self, retries: u32) -> Self {
        self.outgoing.flush_retries = Some(retries);
        self
    }

    /// How long a synchronous send waits for the broker each time it looks. The default is a
    /// second.
    pub fn with_flush_timeout(mut self, timeout: Duration) -> Self {
        self.outgoing.flush_timeout = Some(timeout);
        self
    }

    /// The message as it stands.
    pub fn message(&self) -> &Message {
        &self.message
    }

    /// Publish the message.
    ///
    /// From [`Kafka::publish`](crate::Kafka::publish), this waits until the broker has
    /// stored the message, and the [`Delivery`] says where. From
    /// [`Kafka::async_publish`](crate::Kafka::async_publish), it returns as soon as the
    /// message is queued; the server and commands wait for queued messages before they exit.
    ///
    /// # Errors
    ///
    /// Fails without a topic, when the body can't be serialized, when librdkafka refuses the
    /// producer's settings, and, for a synchronous send, when the broker refuses the message
    /// or doesn't confirm it in time.
    pub async fn send(&self) -> Result<Delivery, Error> {
        let client = self.client.as_ref().ok_or(Error::NotRegistered)?;
        client.publish(&self.outgoing, self.message.clone()).await
    }

    /// Publish several messages with this producer's settings, and wait for all of them. It
    /// takes a `Vec` or an array; collect an iterator first.
    ///
    /// Every message is queued before the first confirmation is awaited, so they travel
    /// together. A message without a topic goes to the builder's topic; one without a key or
    /// headers doesn't get the builder's.
    ///
    /// # Errors
    ///
    /// Returns the first message's error. The messages before it are published; with
    /// [`Kafka::publish`](crate::Kafka::publish), the ones after it may be too.
    pub async fn send_batch(
        &self,
        messages: impl Into<Vec<Message>>,
    ) -> Result<Vec<Delivery>, Error> {
        let messages: Vec<Message> = messages.into();
        let client = self.client.as_ref().ok_or(Error::NotRegistered)?;
        let topic = self.message.topic().map(str::to_owned);

        // Every message is handed over before any confirmation is awaited.
        let mut queued = Vec::new();
        let mut first_error = None;
        for mut message in messages {
            if message.topic().is_none()
                && let Some(topic) = &topic
            {
                message.set_topic(topic);
            }
            if message.partition().is_none()
                && let Some(partition) = self.message.partition()
            {
                message.set_partition(partition);
            }
            match client.queue(&self.outgoing, message).await {
                Ok(message) => queued.push(message),
                Err(error) => {
                    first_error = Some(error);
                    break;
                }
            }
        }

        let mut deliveries = Vec::with_capacity(queued.len());
        for message in queued {
            match message {
                Queued::Recorded(delivery) => deliveries.push(delivery),
                Queued::Pending(pending) if self.outgoing.asynchronous => {
                    deliveries.push(pending.confirm_later());
                }
                Queued::Pending(pending) => match pending.confirm().await {
                    Ok(delivery) => deliveries.push(delivery),
                    Err(error) => {
                        first_error.get_or_insert(error);
                    }
                },
            }
        }

        match first_error {
            Some(error) => Err(error),
            None => Ok(deliveries),
        }
    }
}
