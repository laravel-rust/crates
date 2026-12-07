#![doc = include_str!("../README.md")]

mod client;
mod command;
mod config;
mod consumer;
mod dlq;
mod error;
pub mod events;
mod facade;
mod message;
mod producer;
mod provider;
mod serializer;
mod testing;

pub use command::{consume, restart_consumers};
pub use config::{
    Compression, KafkaConfig, OffsetReset, RebalanceStrategy, Sasl, SecurityProtocol, Tls,
    UnknownCompression, UnknownOffsetReset, UnknownRebalanceStrategy, UnknownSecurityProtocol,
};
pub use consumer::{
    ConsumerBuilder, Handler, IntoTopics, MessageConsumer, Middleware, Next, WithConsumer,
};
pub use dlq::ContextAwareError;
pub use error::Error;
pub use facade::Kafka;
pub use message::{ConsumedMessage, Delivery, Headers, Message, Offset, TopicPartition};
pub use producer::ProducerBuilder;
pub use provider::KafkaServiceProvider;
pub use rdkafka;
pub use serializer::{
    BoxError, JsonDeserializer, JsonSerializer, MessageDeserializer, MessageSerializer,
    RawDeserializer, RawSerializer,
};
pub use testing::KafkaFake;
