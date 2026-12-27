# Apache Kafka for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-kafka.svg)](https://crates.io/crates/laravel-kafka)
[![Documentation](https://docs.rs/laravel-kafka/badge.svg)](https://docs.rs/laravel-kafka)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Publish messages to [Apache Kafka](https://kafka.apache.org) from a [Laravel Rust](https://laravel.com/rust) application, and consume them with handlers, middlewares and a dead letter queue:

```rust,no_run
use laravel_kafka::{ConsumedMessage, Kafka};

async fn place_order() -> laravel::Result<()> {
    Kafka::publish()
        .on_topic("orders")
        .with_kafka_key("order-1042")
        .with_body_key("id", 1042)
        .with_body_key("total", 2500)
        .send()
        .await?;

    Ok(())
}

async fn handle_order(message: ConsumedMessage) -> laravel::Result<()> {
    tracing::info!(order = %message.body()["id"], "order received");

    Ok(())
}

async fn consume_orders() -> laravel::Result<()> {
    Kafka::consumer()
        .subscribe("orders")
        .with_consumer_group_id("billing")
        .with_dlq()
        .with_handler(handle_order)
        .build()?
        .consume()
        .await?;

    Ok(())
}
```

It is the Laravel Rust counterpart of [mateusjunges/laravel-kafka](https://github.com/mateusjunges/laravel-kafka) for PHP, and reads the same `KAFKA_*` variables. Like the PHP package, which uses the `rdkafka` PHP extension, it is built on [librdkafka](https://github.com/confluentinc/librdkafka), through the [rdkafka](https://crates.io/crates/rdkafka) crate, so librdkafka's options mean the same in both. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what is different.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Publishing messages](#publishing-messages)
    - [Sending without waiting](#sending-without-waiting)
    - [Batches](#batches)
    - [Bodies and serializers](#bodies-and-serializers)
    - [Producer options](#producer-options)
    - [Consuming messages](#consuming-messages)
    - [Handlers](#handlers)
    - [Committing offsets](#committing-offsets)
    - [Failed messages](#failed-messages)
    - [Middlewares](#middlewares)
    - [When a consumer stops](#when-a-consumer-stops)
    - [Partitions and offsets](#partitions-and-offsets)
    - [Running consumers with kafka:consume](#running-consumers-with-kafkaconsume)
    - [A command of your own](#a-command-of-your-own)
    - [SASL and TLS](#sasl-and-tls)
    - [Events](#events)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)
- [Changelog](#changelog)
- [Security vulnerabilities](#security-vulnerabilities)
- [License](#license)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-kafka@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- A C compiler and `make`: the crate builds the copy of librdkafka that comes with it, so nothing is downloaded while it builds
- OpenSSL's headers for the default `ssl` feature, which TLS and SASL SCRAM need: `libssl-dev` on Debian and Ubuntu, `openssl-devel` on Fedora, `brew install openssl` on macOS
- A Kafka broker, or a broker that speaks Kafka's protocol

## Installation

Add the crate to your application, with `serde`, `serde_json` and `tracing`, which the examples below use:

```shell
cargo add laravel-kafka
cargo add serde --features derive
cargo add serde_json tracing
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_kafka::KafkaServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(KafkaServiceProvider::new());
        })
}
```

The provider reads the `KAFKA_*` variables, and then:

- lets the `Kafka` facade publish and consume anywhere in the application
- adds the `kafka:consume` command, which runs the consumers you [name on the provider](#running-consumers-with-kafkaconsume), and `kafka:restart-consumers`
- keeps one producer for each set of settings, so publishing a message doesn't open a connection

The crate has these features:

| Feature | Default | What it does |
| --- | --- | --- |
| `ssl` | yes | TLS and SASL SCRAM, with the system's OpenSSL |
| `ssl-vendored` | no | The same, with an OpenSSL built from source, for machines without its headers |
| `gssapi` | no | SASL GSSAPI (Kerberos), with the system's Cyrus SASL |
| `zstd` | no | The zstd compression codec |
| `dynamic-linking` | no | Link the system's librdkafka instead of building the one that comes with the crate |
| `cmake-build` | no | Build librdkafka with CMake instead of its configure script |

## Configuration

Add your brokers to your `.env` file:

```ini
KAFKA_BROKERS=kafka-1:9092,kafka-2:9092
KAFKA_CONSUMER_GROUP_ID=billing
KAFKA_OFFSET_RESET=earliest
```

### All variables

| Variable | Default | What it sets |
| --- | --- | --- |
| `KAFKA_BROKERS` | `localhost:9092` | The brokers, separated by commas |
| `KAFKA_SECURITY_PROTOCOL` | `PLAINTEXT` | `PLAINTEXT`, `SSL`, `SASL_PLAINTEXT` or `SASL_SSL` |
| `KAFKA_USERNAME` | *none* | The SASL user. Used with `SASL_PLAINTEXT` and `SASL_SSL` |
| `KAFKA_PASSWORD` | *none* | The SASL password |
| `KAFKA_MECHANISMS` | `PLAIN` | The SASL mechanism: `PLAIN`, `SCRAM-SHA-256`, `SCRAM-SHA-512`, `GSSAPI` or `OAUTHBEARER` |
| `KAFKA_SSL_CA_LOCATION` | The system's | The certificates of the authorities that sign the brokers' certificates, used with `SSL` and `SASL_SSL` |
| `KAFKA_SSL_CERTIFICATE_LOCATION` | *none* | The client's certificate, for brokers that ask for one |
| `KAFKA_SSL_KEY_LOCATION` | *none* | The client certificate's private key |
| `KAFKA_SSL_KEY_PASSWORD` | *none* | The private key's password |
| `KAFKA_SSL_VERIFY_HOSTNAME` | `true` | Whether a broker's certificate must be for the host the client connects to |
| `KAFKA_CONSUMER_GROUP_ID` | `group` | The group of consumers that don't name one |
| `KAFKA_CONSUMER_DEFAULT_TIMEOUT` | `2000` | How many milliseconds a consumer waits for a message before it checks whether it should stop |
| `KAFKA_OFFSET_RESET` | `latest` | Where a group starts reading a partition it has no committed offset for: `earliest`, `latest` or `none` |
| `KAFKA_AUTO_COMMIT` | `true` | Whether consumers [commit](#committing-offsets) each message once it is handled |
| `KAFKA_COMPRESSION_TYPE` | `snappy` | How producers compress messages: `none`, `gzip`, `snappy`, `lz4` or `zstd` (with the `zstd` feature) |
| `KAFKA_DEBUG` | `false` | Whether librdkafka logs everything every client does |
| `KAFKA_CACHE_STORE` | `CACHE_STORE` | The cache store `kafka:restart-consumers` leaves its signal in |
| `KAFKA_MESSAGE_ID_KEY` | `laravel-kafka::message-id` | The header every published message carries its id in |

The PHP package's names `KAFKA_CACHE_DRIVER` and `MESSAGE_ID_KEY` are read too.

### Changing the configuration in code

`KafkaConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment. `options` takes any of [librdkafka's options](https://github.com/confluentinc/librdkafka/blob/master/CONFIGURATION.md) for every producer and consumer, which the PHP package has no place for:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_kafka::{KafkaConfig, KafkaServiceProvider, OffsetReset};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(KafkaServiceProvider::new());
        })
        .with_config(|config, _| {
            let kafka = config.section_mut::<KafkaConfig>();

            kafka.offset_reset = OffsetReset::Earliest;
            kafka.options.insert("client.id".to_owned(), "billing".to_owned());
            // Publish messages without an id header.
            kafka.message_id_key = None;
        })
}
```

An option that only producers know, such as `linger.ms`, is given only to producers, and one that only consumers know, such as `session.timeout.ms`, only to consumers. `KafkaConfig` also has `flush_timeout`, `flush_retries` and `flush_retry_sleep`, which decide how long a [synchronous send](#publishing-messages) waits.

## Usage

### Publishing messages

`Kafka::publish()` starts a message. Give it a topic and a body, and `send` it:

```rust,no_run
use laravel_kafka::Kafka;

# async fn example() -> Result<(), laravel_kafka::Error> {
let delivery = Kafka::publish()
    .on_topic("orders")
    .with_kafka_key("customer-77")
    .with_headers([("tenant", "acme"), ("source", "checkout")])
    .with_header("attempt", 1.to_string())
    .with_body_key("id", 1042)
    .with_body_key("total", 2500)
    .send()
    .await?;

println!(
    "stored in partition {} at offset {}",
    delivery.partition().unwrap_or_default(),
    delivery.offset().unwrap_or_default(),
);
# Ok(())
# }
```

`send` waits until the broker has stored the message, and the `Delivery` says where. The key decides the partition: messages with the same key go to the same partition, and stay in the order they were sent. Without a key, Kafka spreads messages over the partitions; `with_partition(2)` picks one yourself.

A send waits for the broker `flush_retries` times `flush_timeout`, with `flush_retry_sleep` in between, which is about 11 seconds by default, and fails with `Error::Timeout` after that. librdkafka may still deliver the message later. `with_flush_retries` and `with_flush_timeout` change the wait for one producer.

The builder can be cloned, and `send` takes it by reference, so a builder set up once can send many messages. You can also build the whole message first:

```rust,no_run
use laravel_kafka::{Kafka, Message};
use serde_json::json;

# async fn example() -> Result<(), laravel_kafka::Error> {
let message = Message::new()
    .with_key("order-1042")
    .with_header("tenant", "acme")
    .with_body(json!({ "id": 1042, "lines": [{ "sku": "A-1", "quantity": 2 }] }));

Kafka::publish().on_topic("orders").with_message(message).send().await?;
# Ok(())
# }
```

Every message gets an id, a UUID in the `laravel-kafka::message-id` header, unless it already has one. `delivery.message_id()` returns it, and a consumer reads it with `message.message_id()`.

### Sending without waiting

Code that publishes many messages, such as a request handler that records every click, shouldn't wait for the broker each time. `Kafka::async_publish()` makes a message whose `send` returns as soon as librdkafka has queued it:

```rust,no_run
use laravel_kafka::Kafka;

# async fn example(clicks: Vec<serde_json::Value>) -> Result<(), laravel_kafka::Error> {
let producer = Kafka::async_publish().on_topic("clicks");

for click in clicks {
    producer.clone().with_body(click).send().await?;
}
# Ok(())
# }
```

The confirmation is awaited in the background. A message the broker refuses is reported to your error handler, and the server and commands wait for queued messages before they exit, up to `SERVER_SHUTDOWN_TIMEOUT`. The `Delivery` has no partition and no offset yet. `Kafka::flush(timeout)` waits until everything queued is sent.

### Batches

`send_batch` publishes several messages with one producer's settings. Every message is queued before the first confirmation is awaited, so they travel together:

```rust,no_run
use laravel_kafka::{Kafka, Message};

# async fn example() -> Result<(), laravel_kafka::Error> {
let deliveries = Kafka::publish()
    .on_topic("invoices")
    .send_batch(
        (1..=100)
            .map(|invoice| Message::new().with_body_key("invoice", invoice))
            .collect::<Vec<_>>(),
    )
    .await?;

assert_eq!(deliveries.len(), 100);
# Ok(())
# }
```

`send_batch` takes a `Vec` or an array of messages. A message of the batch without a topic goes to the builder's topic.

### Bodies and serializers

Bodies are JSON: `with_body` takes anything that implements `serde::Serialize`, and `with_body_key` sets one key of a JSON object. A message without a body has no value at all, which Kafka treats as a tombstone on a compacted topic.

`with_raw_body` sends bytes as they are, such as Protocol Buffers. To send a text body without JSON's quotes, use the `RawSerializer`:

```rust,no_run
use laravel_kafka::{Kafka, RawSerializer};

# async fn example() -> Result<(), laravel_kafka::Error> {
Kafka::publish()
    .on_topic("logs")
    .using_serializer(RawSerializer)
    .with_body("GET /checkout 200")
    .send()
    .await?;
# Ok(())
# }
```

A serializer of your own implements `MessageSerializer`, and a closure with the same signature is one too:

```rust,no_run
use laravel_kafka::{BoxError, Kafka, Message};

# async fn example() -> Result<(), laravel_kafka::Error> {
let shout = |message: &Message| -> Result<Option<Vec<u8>>, BoxError> {
    Ok(message.body().as_str().map(|text| text.to_uppercase().into_bytes()))
};

Kafka::publish().on_topic("logs").using_serializer(shout).with_body("hello").send().await?;
# Ok(())
# }
```

### Producer options

`with_config_option` and `with_config_options` set [librdkafka options](https://github.com/confluentinc/librdkafka/blob/master/CONFIGURATION.md) for one producer, `with_brokers` publishes to other brokers, and `with_debug_enabled(true)` has librdkafka log everything the producer does:

```rust,no_run
use laravel_kafka::Kafka;

# async fn example() -> Result<(), laravel_kafka::Error> {
Kafka::publish()
    .on_topic("metrics")
    .with_brokers("metrics-kafka:9092")
    .with_config_option("acks", "1")
    .with_config_options([("linger.ms", "50"), ("compression.codec", "lz4")])
    .with_body_key("cpu", 0.42)
    .send()
    .await?;
# Ok(())
# }
```

### Consuming messages

`Kafka::consumer()` starts a consumer. Subscribe it to topics, give it a handler, build it, and let it consume:

```rust,no_run
use laravel_kafka::{ConsumedMessage, Kafka};

async fn handle_order(message: ConsumedMessage) -> laravel::Result<()> {
    tracing::info!(
        topic = message.topic(),
        partition = message.partition(),
        offset = message.offset(),
        "order {} received",
        message.body()["id"],
    );

    Ok(())
}

# async fn example() -> Result<(), laravel_kafka::Error> {
let consumer = Kafka::consumer()
    .subscribe(["orders", "returns"])
    .with_consumer_group_id("billing")
    .with_handler(handle_order)
    .build()?;

consumer.consume().await?;
# Ok(())
# }
```

Consumers of the same group share the partitions of their topics: each partition is read by one consumer of the group, and Kafka hands partitions over when a consumer joins or leaves. A topic name that starts with `^` is a regular expression, as in `subscribe("^orders-.*")`, and matches topics as they are created.

A consumer learns about a topic created after it subscribed, or one that a regular expression matches, when librdkafka next reads the cluster's metadata: every `topic.metadata.refresh.interval.ms`, five minutes by default. Create topics before their consumers start, or lower the interval with `with_option`.

`consume` runs until there is a [reason to stop](#when-a-consumer-stops). In production you run consumers in a long-running command: [`kafka:consume`](#running-consumers-with-kafkaconsume), or [one of your own](#a-command-of-your-own).

`ConsumedMessage` has the message's `topic()`, `partition()`, `offset()`, `timestamp()`, `key()`, `headers()` and `header(name)`, the `payload()` as bytes, `text()`, and the `body()` the deserializer read. `json::<T>()` reads the payload into your own type:

```rust,no_run
use laravel_kafka::ConsumedMessage;
use serde::Deserialize;

#[derive(Deserialize)]
struct Order {
    id: i64,
    total: i64,
}

async fn handle_order(message: ConsumedMessage) -> laravel::Result<()> {
    let order: Order = message.json()?;
    tracing::info!(id = order.id, total = order.total, "order received");

    Ok(())
}
```

Bodies are read as JSON, and a payload that isn't JSON fails the message, as a failing handler does. `using_deserializer(RawDeserializer)` leaves the payload alone; the body is then its text. A deserializer of your own implements `MessageDeserializer`.

### Handlers

A handler is an async function or closure that takes the `ConsumedMessage`, and returns `()` or `laravel::Result<()>`. It may take the `MessageConsumer` as its second argument, to commit or to stop, and after that services as `Inject<T>` and config sections as `Section<T>`, like a listener:

```rust,no_run
use laravel::container::Inject;
use laravel_kafka::{ConsumedMessage, MessageConsumer};

# pub struct Ledger;
# impl Ledger { async fn record(&self, _amount: i64) -> laravel::Result<()> { Ok(()) } }
pub async fn record_payment(
    message: ConsumedMessage,
    consumer: MessageConsumer,
    ledger: Inject<Ledger>,
) -> laravel::Result<()> {
    ledger.record(message.json()?).await?;

    if message.header("last") == Some("true") {
        consumer.stop_consuming();
    }

    Ok(())
}
```

An error fails the message: see [failed messages](#failed-messages).

### Committing offsets

A consumer group remembers how far it has read each partition by committing offsets. By default, the consumer commits each message once its handler is done with it, so a consumer that starts later resumes after it. `with_commit_batch_size(100)` commits once every hundred messages instead, which is faster; after a crash, the messages since the last commit are read again.

With `with_manual_commit()`, or `KAFKA_AUTO_COMMIT=false`, nothing is committed for you, and the handler commits what it wants:

```rust,no_run
use laravel_kafka::{ConsumedMessage, Kafka, MessageConsumer};

# async fn process(_message: &ConsumedMessage) -> laravel::Result<()> { Ok(()) }
# async fn example() -> Result<(), laravel_kafka::Error> {
Kafka::consumer()
    .subscribe("orders")
    .with_manual_commit()
    .with_handler(async |message: ConsumedMessage, consumer: MessageConsumer| {
        process(&message).await?;
        consumer.commit(&message).await?;

        laravel::Result::Ok(())
    })
    .build()?
    .consume()
    .await?;
# Ok(())
# }
```

| Method | What it commits |
| --- | --- |
| `commit(&message)` | The message's offset, waiting for the broker |
| `commit_async(&message)` | The same, without waiting |
| `commit_assignment()` | Everything consumed so far in every assigned partition, waiting for the broker |
| `commit_assignment_async()` | The same, without waiting |

Kafka keeps one offset per partition, not a mark per message. Committing a later message of a partition also moves past an earlier one that wasn't committed.

### Failed messages

When a handler returns an error, the error is reported to your error handler, and what happens next depends on the consumer.

Without anything else, the message is skipped: the consumer moves on, and with auto commit its offset is committed, so it isn't read again.

`retry_failed_messages` calls the handler again, a number of times, waiting before each try. `retry_failed_messages_when` retries only the errors a closure accepts, so a validation error isn't retried:

```rust,no_run
use std::time::Duration;

use laravel_kafka::{ConsumedMessage, Kafka};

# async fn handle_order(_message: ConsumedMessage) -> laravel::Result<()> { Ok(()) }
# fn example() -> Result<(), laravel_kafka::Error> {
let consumer = Kafka::consumer()
    .subscribe("orders")
    .retry_failed_messages_when(3, Duration::from_secs(1), |error| error.status().is_server_error())
    .with_handler(handle_order)
    .build()?;
# Ok(())
# }
```

`with_dlq()` sends a message that failed for good to the dead letter queue, the topic `<first topic>-dlq`, or the one you name with `with_dlq_topic`. The message keeps its key, its payload and its headers, and gets two headers more: `kafka_throwable_message`, the error's message, and `kafka_throwable_class_name`, the error's type. Its offset is committed once the dead letter queue has it.

A handler that returns a `ContextAwareError` adds headers of its own, such as the ids a person needs to look into the failure:

```rust
use laravel_kafka::{ConsumedMessage, ContextAwareError};

pub async fn handle_order(message: ConsumedMessage) -> laravel::Result<()> {
    let id = message.body()["id"].to_string();

    Err(ContextAwareError::new("the warehouse refused the order")
        .with_context("x-order-id", id)
        .with_context("x-retry-count", "3"))?
}
```

When a failed message must not be skipped, such as when the database it writes to is down, `stop_on_failure()` stops the consumer instead. `consume` returns `Error::StoppedOnFailure` with the handler's error, nothing is committed for the message, and the next consumer of the group starts with it. A process monitor that restarts the consumer, such as Supervisor, makes this a retry; a message that always fails blocks its partition until you fix the cause. `stop_on_failure_when` stops only for the errors a closure accepts, and skips the others. A dead letter queue wins over stopping.

### Middlewares

A middleware sees every message before the handler. It passes the message on with `next.run(message)`, can change it on the way, or holds it back by not calling `next`, in which case the message counts as handled:

```rust,no_run
use laravel_kafka::{ConsumedMessage, Kafka, Next};

# async fn handle_order(_message: ConsumedMessage) -> laravel::Result<()> { Ok(()) }
# fn example() -> Result<(), laravel_kafka::Error> {
let consumer = Kafka::consumer()
    .subscribe("orders")
    .with_middleware(async |message: ConsumedMessage, next: Next| -> laravel::Result<()> {
        if message.header("tenant") != Some("acme") {
            return Ok(());
        }
        next.run(message).await
    })
    .with_middleware(async |message: ConsumedMessage, next: Next| -> laravel::Result<()> {
        tracing::info!(offset = message.offset(), "handling an order");
        next.run(message.with_header("checked-at", "billing")).await
    })
    .with_handler(handle_order)
    .build()?;
# Ok(())
# }
```

Middlewares run in the order they are added, and again on each retry.

### When a consumer stops

A consumer stops once it has finished the message it is handling, when:

- `with_max_messages(n)` messages have come
- `with_max_time(duration)` has passed
- `stop_after_last_message()` was asked for, and every partition it was given has been read to its end
- a handler or another task calls `stop_consuming()` on the `MessageConsumer`
- `consume_until(signal)` was used, and the signal came
- `kafka:restart-consumers` ran
- a message [stops it](#failed-messages)

`before_consuming` and `after_consuming` run a callback around each wait for a message, and `on_stop_consuming` once the consumer has stopped without an error:

```rust,no_run
use laravel_kafka::{ConsumedMessage, Kafka, MessageConsumer};

# async fn handle_order(_message: ConsumedMessage) -> laravel::Result<()> { Ok(()) }
# fn example() -> Result<(), laravel_kafka::Error> {
let consumer = Kafka::consumer()
    .subscribe("orders")
    .before_consuming(async |consumer: MessageConsumer| {
        tracing::debug!(consumed = consumer.consumed_messages_count(), "waiting for an order");
    })
    .on_stop_consuming(async || {
        tracing::info!("the order consumer stopped");
    })
    .with_handler(handle_order)
    .build()?;
# Ok(())
# }
```

When it stops, the consumer commits what it handled, and leaves its group, so the group hands its partitions to the others right away.

### Partitions and offsets

`assign_partitions` reads partitions you choose, starting where you say, instead of joining the group's share-out:

```rust,no_run
use laravel_kafka::{ConsumedMessage, Kafka, Offset, TopicPartition};

# async fn handle_entry(_message: ConsumedMessage) -> laravel::Result<()> { Ok(()) }
# fn example() -> Result<(), laravel_kafka::Error> {
let consumer = Kafka::consumer()
    .assign_partitions([
        TopicPartition::new("audit", 0).with_offset(Offset::Beginning),
        TopicPartition::new("audit", 1).with_offset(Offset::At(1500)),
    ])
    .with_consumer_group_id("auditor")
    .with_handler(handle_entry)
    .build()?;
# Ok(())
# }
```

Such a consumer doesn't join its group, but it still commits its offsets there, so give it a group of its own. A broker refuses the commits of a consumer outside a group whose members share out partitions, with `UnknownMemberId`, and the consumer stops. Each run starts where the offsets say, so `Offset::Beginning` reads a partition again every time; `Offset::Stored`, which `TopicPartition::new` starts with, resumes after the group's last commit. An offset the partition hasn't got, such as one past its end, is replaced by the start or the end, as `KAFKA_OFFSET_RESET` says.

`with_offset_reset(OffsetReset::Earliest)` sets where the group starts reading a partition it has no committed offset for, `with_rebalance_strategy(RebalanceStrategy::CooperativeSticky)` how the group shares partitions out, and `with_partition_assignment_callback(|partitions| ..)` tells you which partitions the consumer was given each time. `assigned_partitions()` lists them while the consumer runs. `with_option` and `with_options` set any other librdkafka option for the consumer.

### Running consumers with kafka:consume

Name your consumers on the provider. Each one gets a consumer builder and returns it set up:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_kafka::{ConsumedMessage, KafkaServiceProvider};

pub async fn handle_order(message: ConsumedMessage) -> laravel::Result<()> {
    tracing::info!(order = %message.body()["id"], "order received");

    Ok(())
}

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(KafkaServiceProvider::new().consumer("orders", |consumer| {
                consumer
                    .subscribe("orders")
                    .with_consumer_group_id("billing")
                    .with_dlq()
                    .with_handler(handle_order)
            }));
        })
}
```

Then run one:

```shell
laravel kafka:consume --consumer=orders
```

It prints a line for each message, and runs until it is stopped. Ctrl+C, `SIGTERM` and `SIGQUIT` stop it once the message being handled is finished. The options change what the consumer's definition says:

| Option | What it does |
| --- | --- |
| `--consumer=NAME` | The consumer to run. Required |
| `--topics=a,b` | Subscribe to these topics instead |
| `--group-id=GROUP` | Join this group instead |
| `--commit=COUNT` | Commit once every this many messages |
| `--dlq=TOPIC` | Send failed messages to this topic |
| `--max-messages=COUNT` | Stop after this many messages |
| `--max-time=SECONDS` | Stop after this many seconds |
| `--security-protocol=PROTOCOL` | Connect with this protocol instead of `KAFKA_SECURITY_PROTOCOL` |
| `--deserializer=raw` | Read bodies as raw text instead of JSON |
| `--stop-after-last-message` | Stop once every assigned partition has been read to its end |

The PHP package's spellings, such as `--groupId` and `--maxMessage`, work too.

In production, keep consumers running with a process monitor. This Supervisor program runs two consumers of the group, which share the topic's partitions:

```ini
[program:orders-consumer]
process_name=%(program_name)s_%(process_num)02d
command=/srv/app/target/release/app kafka:consume --consumer=orders
directory=/srv/app
numprocs=2
autostart=true
autorestart=true
stopsignal=TERM
stopwaitsecs=60
redirect_stderr=true
stdout_logfile=/var/log/orders-consumer.log
```

After a deploy, `laravel kafka:restart-consumers` stops every running consumer once it has finished its current message, and Supervisor starts them again with the new code. The signal is left in the cache, so every consumer must see the same store: set `KAFKA_CACHE_STORE`, or `CACHE_STORE`, to a shared one such as `database` or `redis`. The default `memory` store only reaches the process that sent the signal. A `database` store needs one of Laravel Rust's database features, as in `cargo add laravel-rust --features database-sqlite`, and the cache table, which a migration that holds `laravel::cache::tables!();` creates, as the [cache guide](https://laravel.com/rust/docs/cache#the-database-store) shows.

### A command of your own

The PHP package's own way to run a consumer is a command, and that works here too. Make it `long_running`, so the command doesn't wrap its whole life in one trace, and stop on Ctrl+C and `SIGTERM` with the console's shutdown signal:

```rust,no_run
use laravel::console::{Console, command};
use laravel_kafka::{ConsumedMessage, Kafka};

# async fn handle_order(_message: ConsumedMessage) -> laravel::Result<()> { Ok(()) }
/// Consume the orders topic.
#[command("orders:consume", long_running)]
pub async fn consume_orders(console: &mut Console) -> laravel::Result<()> {
    let shutdown = console.trap_shutdown()?;

    Kafka::consumer()
        .subscribe("orders")
        .with_consumer_group_id("billing")
        .with_handler(handle_order)
        .build()?
        .consume_until(shutdown.wait())
        .await?;

    Ok(())
}
# fn main() {}
```

### SASL and TLS

Set the protocol and the credentials in your `.env`, and every producer and consumer uses them:

```ini
KAFKA_SECURITY_PROTOCOL=SASL_SSL
KAFKA_MECHANISMS=SCRAM-SHA-512
KAFKA_USERNAME=billing
KAFKA_PASSWORD=secret
KAFKA_SSL_CA_LOCATION=/etc/kafka/ca.pem
```

With `SSL` and no SASL, the client's own certificate goes in `KAFKA_SSL_CERTIFICATE_LOCATION` and `KAFKA_SSL_KEY_LOCATION`, for brokers that ask for one.

`with_sasl` gives one producer or consumer other credentials. A protocol without SASL becomes `SASL_PLAINTEXT`, or `SASL_SSL` over TLS, and `with_security_protocol` picks one yourself:

```rust,no_run
use laravel_kafka::{Kafka, Sasl, SecurityProtocol};

# async fn example() -> Result<(), laravel_kafka::Error> {
Kafka::publish()
    .on_topic("audit")
    .with_sasl(Sasl::new("auditor", "secret", "SCRAM-SHA-256"))
    .with_security_protocol(SecurityProtocol::SaslSsl)
    .with_body_key("event", "login")
    .send()
    .await?;
# Ok(())
# }
```

### Events

Publishing and consuming dispatch events your listeners can hear, from `laravel_kafka::events`:

| Event | When |
| --- | --- |
| `PublishingMessage` | A message is about to be published |
| `MessagePublished` | The broker confirmed a message; in the background for `async_publish` |
| `CouldNotPublishMessage` | A message couldn't be published |
| `StartedConsumingMessage` | A consumer received a message, and its handler is about to run |
| `MessageConsumed` | A message's handler finished without an error |
| `MessageSentToDlq` | A failed message was sent to the dead letter queue |

```rust,no_run
use laravel::Application;
use laravel::event::Event;
use laravel_kafka::events::MessageSentToDlq;

Application::configure().with_events(|events, _| {
    events.listen(async |event: Event<MessageSentToDlq>| {
        tracing::warn!(topic = %event.dlq_topic, error = %event.error, "an order went to the dead letter queue");
    });
});
```

A listener that fails is reported, and doesn't fail the message.

## Testing your application

`Kafka::fake()` keeps what your application publishes instead of sending it, until it is dropped. Take a route that publishes the order it gets, routed with `route.post("/orders", place_order)` in your application's `api` routes:

```rust,no_run
use laravel::http::{Json, Request};
use laravel_kafka::Kafka;
use serde_json::{Value, json};

pub async fn place_order(request: Request) -> laravel::Result<Json<Value>> {
    let order: Value = request.json()?;
    let delivery = Kafka::publish()
        .on_topic("orders")
        .with_kafka_key(format!("order-{}", order["id"]))
        .with_body(&order)
        .send()
        .await?;

    Ok(Json(json!({ "offset": delivery.offset() })))
}
```

This test passes, whatever brokers your `.env` names:

```rust,ignore
use laravel::testing::prelude::*;
use laravel_kafka::Kafka;
use serde_json::json;

#[laravel::test]
async fn placing_an_order_publishes_it(app: Application) {
    let kafka = Kafka::fake();

    app.post("/api/orders")
        .json(json!({ "id": 1042, "total": 2500 }))
        .await
        .assert_ok();

    kafka
        .assert_published_on_times("orders", 1)
        .assert_published_on_where("orders", |message| {
            message.key() == Some("order-1042") && message.body()["total"] == 2500
        });
}
```

| Method | What it does |
| --- | --- |
| `assert_published()` | Passes when a message was published |
| `assert_published_where(\|message\| ..)` | Passes when a message matches |
| `assert_published_times(n)` | Passes when exactly `n` messages were published |
| `assert_published_on("topic")` | Passes when a message was published to the topic |
| `assert_published_on_where("topic", \|message\| ..)` | Passes when a message to the topic matches |
| `assert_published_on_times("topic", n)` | Passes when exactly `n` messages were published to the topic |
| `assert_not_published_where(\|message\| ..)` | Passes when no message matches |
| `assert_nothing_published()` | Passes when nothing was published |
| `published()`, `published_on("topic")` | The messages, as they were given to `send` |

While the fake is active, consumers don't connect: they handle the messages you give the fake with `should_receive_messages`, the ones of the topics they subscribe to, and return. Retries, the dead letter queue and stopping on failure work as they do against a broker, and a message sent to the dead letter queue is kept by the fake. `kafka:consume` runs against the fake too.

Take the `orders` consumer of [Running consumers with kafka:consume](#running-consumers-with-kafkaconsume), with a handler that refuses an order without lines:

```rust,no_run
use laravel_kafka::{ConsumedMessage, ContextAwareError};

pub async fn handle_order(message: ConsumedMessage) -> laravel::Result<()> {
    if message.body()["lines"].as_array().is_none_or(Vec::is_empty) {
        Err(ContextAwareError::new("the order has no lines")
            .with_context("x-order-id", message.body()["id"].to_string()))?;
    }

    Ok(())
}
```

This test checks that such an order goes to the dead letter queue:

```rust,ignore
use laravel::testing::prelude::*;
use laravel_kafka::{ConsumedMessage, Kafka};
use serde_json::json;

#[laravel::test]
async fn an_order_without_lines_goes_to_the_dead_letter_queue(app: Application) {
    let kafka = Kafka::fake();
    kafka.should_receive_messages([
        ConsumedMessage::new("orders").with_body(json!({ "id": 1, "lines": [] })),
    ]);

    app.command("kafka:consume --consumer=orders")
        .await
        .assert_successful();

    kafka.assert_published_on("orders-dlq");
}
```

Both tests run the application of your `src/testing.rs`, as `#[laravel::test]` does.

## Coming from the PHP package

| mateusjunges/laravel-kafka | laravel-kafka |
| --- | --- |
| `LaravelKafkaServiceProvider` | `KafkaServiceProvider::new()` |
| `config/kafka.php` | `KafkaConfig` |
| `Kafka::publish('broker')` | `Kafka::publish().with_brokers("broker")` |
| `Kafka::asyncPublish()`, `Kafka::publishAsync()` | `Kafka::async_publish()` |
| `->onTopic('topic')` | `.on_topic("topic")` |
| `->withKafkaKey('key')` | `.with_kafka_key("key")` |
| `->withHeaders([..])`, `->withBodyKey('k', 'v')`, `->withMessage($message)` | `.with_headers([..])`, `.with_body_key("k", v)`, `.with_message(message)` |
| `->withConfigOption('k', 'v')`, `->withConfigOptions([..])` | `.with_config_option("k", "v")`, `.with_config_options([..])` |
| `->withDebugEnabled()`, `->withDebugDisabled()` | `.with_debug_enabled(true)`, `.with_debug_disabled()` |
| `->withFlushRetries(10)`, `->withFlushTimeout(1000)` | `.with_flush_retries(10)`, `.with_flush_timeout(Duration::from_secs(1))` |
| `->usingSerializer(new JsonSerializer)` | `.using_serializer(JsonSerializer)`; `RawSerializer` for `NullSerializer` |
| `->send()` | `.send().await`, which returns the `Delivery` |
| `->sendBatch($batch)` (version 1) | `.send_batch(messages).await` |
| `new Message(headers: [..], body: [..], key: '..')` | `Message::new().with_headers([..]).with_body(..).with_key("..")` |
| `Kafka::consumer(['topic'], 'group', 'broker')` | `Kafka::consumer().subscribe(["topic"]).with_consumer_group_id("group").with_brokers("broker")` |
| `->withHandler(function ($message, $consumer) { .. })` | `.with_handler(async \|message: ConsumedMessage, consumer: MessageConsumer\| { .. })` |
| `$message->getBody()`, `getKey()`, `getHeaders()`, `getTopicName()`, `getPartition()`, `getOffset()`, `getTimestamp()` | `message.body()`, `key()`, `headers()`, `topic()`, `partition()`, `offset()`, `timestamp()` |
| `->withAutoCommit()`, `->withManualCommit()` | `.with_auto_commit(true)`, `.with_manual_commit()` |
| `$consumer->commit($message)`, `commitAsync($message)` | `consumer.commit(&message).await`, `commit_async(&message)` |
| `$consumer->commit()`, `commitAsync()` | `consumer.commit_assignment().await`, `commit_assignment_async()` |
| `->withCommitBatchSize(100)` | `.with_commit_batch_size(100)` |
| `->withDlq()`, `->withDlq('topic')` | `.with_dlq()`, `.with_dlq_topic("topic")` |
| A `ContextAware` exception | `ContextAwareError::new(..).with_context(..)` |
| `->retryFailedMessages(3, backoffInMs: 1000, when: ..)` | `.retry_failed_messages(3, Duration::from_secs(1))`, `.retry_failed_messages_when(..)` |
| `->stopOnFailure()`, `->stopOnFailure(fn ..)` | `.stop_on_failure()`, `.stop_on_failure_when(\|error\| ..)` |
| `->withMiddleware(function ($message, $next) { .. })` | `.with_middleware(async \|message, next: Next\| { next.run(message).await })` |
| `->withMaxMessages(10)`, `->withMaxTime(3600)` | `.with_max_messages(10)`, `.with_max_time(Duration::from_secs(3600))` |
| `->stopAfterLastMessage()` | `.stop_after_last_message()` |
| `$consumer->stopConsuming()`, `->onStopConsuming(fn ..)` | `consumer.stop_consuming()`, `.on_stop_consuming(async \|\| ..)` |
| `->beforeConsuming(fn ..)`, `->afterConsuming(fn ..)` | `.before_consuming(..)`, `.after_consuming(..)` |
| `->assignPartitions([new TopicPartition('t', 1, 0)])` | `.assign_partitions([TopicPartition::new("t", 1).with_offset(Offset::At(0))])` |
| `->withPartitionAssignmentCallback(fn ..)`, `getAssignedPartitions()` | `.with_partition_assignment_callback(..)`, `assigned_partitions()` |
| `->withRebalanceStrategy(RebalanceStrategy::ROUND_ROBIN)` | `.with_rebalance_strategy(RebalanceStrategy::RoundRobin)` |
| `->withSasl(username, password, mechanisms, securityProtocol)` | `.with_sasl(Sasl::new(username, password, mechanisms))`, `.with_security_protocol(..)` |
| `->withOptions([..])`, `->withOption('k', 'v')` | `.with_options([..])`, `.with_option("k", "v")` |
| `->usingDeserializer(..)` | `.using_deserializer(..)`; `RawDeserializer` for `NullDeserializer` |
| `->build()->consume()` | `.build()?.consume().await` |
| `php artisan kafka:consume --consumer=App\\Handler --topics=t` | `laravel kafka:consume --consumer=name`, with the consumer named on the provider |
| `php artisan kafka:restart-consumers` | `laravel kafka:restart-consumers` |
| `Kafka::fake()`, `assertPublished`, `assertPublishedOn`, `assertPublishedTimes`, `assertPublishedOnTimes`, `assertNothingPublished` | `Kafka::fake()`, `assert_published`, `assert_published_on`, `assert_published_times`, `assert_published_on_times`, `assert_nothing_published`; the `_where` methods take the callback |
| `Kafka::shouldReceiveMessages([..])` | `kafka.should_receive_messages([..])` |
| `KAFKA_*` variables | The same names |

Some things work differently:

- The SASL settings and the security protocol in `.env` apply to every producer and consumer. In the PHP package only `kafka:consume` reads them, and builders need `withSasl`.
- With auto commit, an offset is stored once its message is handled, so a crash in the middle of a handler means the message is read again. The PHP package lets librdkafka store offsets as messages are fetched, unless it retries or stops on failure.
- A message keeps an id it was given in its id header, where the PHP package always makes a new one.
- `stop_after_last_message` turns on librdkafka's `enable.partition.eof` itself.
- The dead letter queue's headers have the error's message and type. Rust errors have no code, so there is no `kafka_throwable_code`.
- A faked consumer only receives the messages of the topics it subscribes to, and runs the dead letter queue, retries and middlewares as a real one does.
- `kafka:consume` takes a consumer named on the provider, since Rust can't look a handler class up by its name.
- Each `Kafka::async_publish()` is a builder of its own, so there is no `Kafka::fresh()`. Producers are kept for you, one for each set of settings.

Not carried over: transactional producers (`transactional()`, `withTransactionalId`), the Avro serializers and schema registry, queueable handlers (dispatch a job from your handler instead), custom committers and loggers, OAUTHBEARER token callbacks, the sticky rebalance strategy (librdkafka only has the cooperative one), and the `partition` and `sleep_on_error` settings, which the PHP package doesn't use either.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run inside a booted Laravel Rust application, with the fake:

```shell
cargo test -p laravel-kafka
cargo clippy -p laravel-kafka --all-targets -- -D warnings
```

`tests/broker.rs` runs against a real broker when `LARAVEL_KAFKA_BROKERS` names one. It produces and consumes over several partitions, shares partitions between two consumers of a group, resumes from committed offsets, sends failures to a dead letter queue, and stops `kafka:consume` with a signal. With `LARAVEL_KAFKA_SASL_BROKERS` and the other variables at the top of the file, it logs in with SASL SCRAM, over TLS too:

```shell
LARAVEL_KAFKA_BROKERS=127.0.0.1:9092 cargo test -p laravel-kafka --test broker
```

These tests were run against [Nisshi](https://crates.io/crates/nisshi) 0.8.2, a broker that implements Kafka's protocol, with plain text, SASL SCRAM-SHA-256, SASL over TLS and TLS listeners, and so was an application that publishes from HTTP routes and runs `kafka:consume` workers. They haven't been run against Apache Kafka itself, and client certificates, GSSAPI and OAUTHBEARER haven't been tried. If something behaves differently on your cluster, please open an issue.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
