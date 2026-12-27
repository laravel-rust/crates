# Changelog

All notable changes to `laravel-kafka` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-kafka@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-kafka@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-kafka@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-kafka@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-kafka@0.1`.

Nothing changes in how the package is used.

## 0.1.1

- `stop_after_last_message` stops a consumer once every partition it was given has reported its end, and nothing else. Before, a wait of `KAFKA_CONSUMER_DEFAULT_TIMEOUT` without a message also stopped a consumer that had partitions, so one that joined a busy group could stop before its first fetch came back, after 0 messages. The ends it has seen are forgotten when the group hands out partitions again.
- `kafka:consume` names the partitions of a consumer that reads assigned partitions, where it printed an empty list of topics. `MessageConsumer::assignment` returns them.
- The README's Installation adds `serde`, `serde_json` and `tracing`, which its examples use.
- The README says that a `database` cache store for `kafka:restart-consumers` needs one of Laravel Rust's database features and the cache table.
- The README's example of assigned partitions gives the consumer a group of its own, and says why: a broker refuses the commits of a consumer outside a group whose members share out partitions, with `UnknownMemberId`. It also says what an offset past a partition's end does.
- Testing your application shows the route and the handler its tests use. The tests run with `#[laravel::test]`, which builds the application of `src/testing.rs`, where they named a `create` function the reader didn't have, and the second one runs `kafka:consume` instead of a handler the README didn't show.

## 0.1.0

- `KafkaServiceProvider`, which reads the PHP package's `KAFKA_*` variables, and TLS settings in `KAFKA_SSL_*`, into `KafkaConfig`. The SASL and TLS settings apply to every producer and consumer, and `KafkaConfig::options` takes librdkafka options for all of them.
- `Kafka::publish()`, a builder for a message: topic, partition, key, headers, a JSON or raw body, librdkafka options, SASL, and a serializer. `send` waits for the broker and returns where the message went. `Kafka::async_publish()` only queues it, and awaits the confirmation in the background, where the server and commands wait for it before they exit. `send_batch` queues several messages before it waits for any, and `Kafka::flush` waits for everything queued.
- An id header on every published message, as in the PHP package.
- `Kafka::consumer()`, a builder for a consumer: topics or assigned partitions, group, offset reset, rebalance strategy, a handler that may take the consumer and injected services, middlewares, a deserializer, auto or manual commit with a batch size, retries, a dead letter queue with `ContextAwareError` headers, stopping on failure, the maximum number of messages or time, stopping after the last message, and callbacks before and after each message, on stop and on assignment.
- Graceful stops: a consumer finishes the message it is handling, commits, and leaves its group. `consume_until` stops on a signal of your choosing.
- The `kafka:consume` command, which runs consumers named on the provider and stops on Ctrl+C, `SIGTERM` and `SIGQUIT`, and `kafka:restart-consumers`, which stops every running consumer through the cache.
- Events for listeners: `PublishingMessage`, `MessagePublished`, `CouldNotPublishMessage`, `StartedConsumingMessage`, `MessageConsumed` and `MessageSentToDlq`.
- `Kafka::fake()` for tests, with `assert_published` and the PHP package's other assertions, and `should_receive_messages` for consumers.
