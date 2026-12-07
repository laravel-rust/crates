# Changelog

All notable changes to `laravel-kafka` are documented here.

## 0.1.0

- `KafkaServiceProvider`, which reads the PHP package's `KAFKA_*` variables, and TLS settings in `KAFKA_SSL_*`, into `KafkaConfig`. The SASL and TLS settings apply to every producer and consumer, and `KafkaConfig::options` takes librdkafka options for all of them.
- `Kafka::publish()`, a builder for a message: topic, partition, key, headers, a JSON or raw body, librdkafka options, SASL, and a serializer. `send` waits for the broker and returns where the message went. `Kafka::async_publish()` only queues it, and awaits the confirmation in the background, where the server and commands wait for it before they exit. `send_batch` queues several messages before it waits for any, and `Kafka::flush` waits for everything queued.
- An id header on every published message, as in the PHP package.
- `Kafka::consumer()`, a builder for a consumer: topics or assigned partitions, group, offset reset, rebalance strategy, a handler that may take the consumer and injected services, middlewares, a deserializer, auto or manual commit with a batch size, retries, a dead letter queue with `ContextAwareError` headers, stopping on failure, the maximum number of messages or time, stopping after the last message, and callbacks before and after each message, on stop and on assignment.
- Graceful stops: a consumer finishes the message it is handling, commits, and leaves its group. `consume_until` stops on a signal of your choosing.
- The `kafka:consume` command, which runs consumers named on the provider and stops on Ctrl+C, `SIGTERM` and `SIGQUIT`, and `kafka:restart-consumers`, which stops every running consumer through the cache.
- Events for listeners: `PublishingMessage`, `MessagePublished`, `CouldNotPublishMessage`, `StartedConsumingMessage`, `MessageConsumed` and `MessageSentToDlq`.
- `Kafka::fake()` for tests, with `assert_published` and the PHP package's other assertions, and `should_receive_messages` for consumers.
