//! Tests that boot a Laravel Rust application with the provider, and use the fake: they need
//! no broker.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use laravel::config::Section;
use laravel::container::Inject;
use laravel::event::{self, Event};
use laravel::foundation::{ApplicationBuilder, StartupError};
use laravel::http::{Json, Request};
use laravel::testing::prelude::*;
use laravel_kafka::events::{
    MessageConsumed, MessageSentToDlq, PublishingMessage, StartedConsumingMessage,
};
use laravel_kafka::{
    Compression, ConsumedMessage, ContextAwareError, Error, Kafka, KafkaConfig,
    KafkaServiceProvider, Message, MessageConsumer, Next, Offset, OffsetReset, RawDeserializer,
    SecurityProtocol, TopicPartition,
};
use serde_json::{Value, json};

fn configure() -> ApplicationBuilder {
    configure_with(KafkaServiceProvider::new())
}

fn configure_with(provider: KafkaServiceProvider) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(move |providers| {
            providers.add(provider.clone());
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.post("/orders", place_order);
                route.post("/clicks", record_clicks);
            });
        })
}

fn create() -> Application {
    configure().create()
}

/// `POST /api/orders`: publish the order and say where it went.
pub async fn place_order(request: Request) -> laravel::Result<Json<Value>> {
    let order: Value = request.json()?;
    let delivery = Kafka::publish()
        .on_topic("orders")
        .with_kafka_key(format!("order-{}", order["id"]))
        .with_header("tenant", "acme")
        .with_body(&order)
        .send()
        .await?;

    Ok(Json(json!({
        "partition": delivery.partition(),
        "offset": delivery.offset(),
        "id": delivery.message_id(),
    })))
}

/// `POST /api/clicks`: queue one message per click without waiting.
pub async fn record_clicks(request: Request) -> laravel::Result<String> {
    let clicks: Vec<Value> = request.json()?;
    let producer = Kafka::async_publish().on_topic("clicks");
    for click in clicks {
        producer.clone().with_body(click).send().await?;
    }
    Ok("queued".to_owned())
}

#[laravel::test]
async fn the_provider_reads_the_kafka_variables() {
    configure()
        .with_envs([
            ("KAFKA_BROKERS", "kafka-1:9092,kafka-2:9092"),
            ("KAFKA_SECURITY_PROTOCOL", "SASL_SSL"),
            ("KAFKA_USERNAME", "billing"),
            ("KAFKA_PASSWORD", "secret"),
            ("KAFKA_MECHANISMS", "SCRAM-SHA-512"),
            ("KAFKA_CONSUMER_GROUP_ID", "billing"),
            ("KAFKA_OFFSET_RESET", "earliest"),
            ("KAFKA_COMPRESSION_TYPE", "gzip"),
        ])
        .create()
        .scope(async || {
            let config = laravel::config();
            let kafka = config.section::<KafkaConfig>();

            assert_eq!(kafka.brokers, "kafka-1:9092,kafka-2:9092");
            assert_eq!(kafka.security_protocol, SecurityProtocol::SaslSsl);
            assert_eq!(kafka.sasl.as_ref().unwrap().username, "billing");
            assert_eq!(kafka.sasl.as_ref().unwrap().mechanisms, "SCRAM-SHA-512");
            assert_eq!(kafka.consumer_group_id, "billing");
            assert_eq!(kafka.offset_reset, OffsetReset::Earliest);
            assert_eq!(kafka.compression, Compression::Gzip);
        })
        .await;
}

#[test]
fn an_invalid_variable_stops_the_application() {
    let Err(error) = configure()
        .with_env("KAFKA_OFFSET_RESET", "yesterday")
        .try_create()
    else {
        panic!("the application should refuse to start");
    };

    assert!(matches!(error, StartupError::Env(_)), "{error}");
    assert!(
        error
            .to_string()
            .contains("`KAFKA_OFFSET_RESET` is set to `yesterday`, which is invalid: use earliest, latest or none"),
        "{error}"
    );
}

#[laravel::test]
async fn with_config_wins_over_the_environment() {
    configure()
        .with_env("KAFKA_BROKERS", "from-env:9092")
        .with_config(|config, _| {
            let kafka = config.section_mut::<KafkaConfig>();
            kafka.brokers = "from-code:9092".to_owned();
            kafka
                .options
                .insert("client.id".to_owned(), "billing".to_owned());
        })
        .create()
        .scope(async || {
            let config = laravel::config();
            let kafka = config.section::<KafkaConfig>();
            assert_eq!(kafka.brokers, "from-code:9092");
            assert_eq!(kafka.options["client.id"], "billing");
        })
        .await;
}

#[laravel::test(app = create)]
async fn the_fake_keeps_what_a_request_publishes(app: Application) {
    let kafka = Kafka::fake();

    app.post("/api/orders")
        .json(json!({ "id": 1042, "total": 2500 }))
        .await
        .assert_ok()
        .assert_json(json!({ "partition": 0, "offset": 0, "id": null }));

    kafka
        .assert_published()
        .assert_published_times(1)
        .assert_published_on("orders")
        .assert_published_on_times("orders", 1)
        .assert_published_on_where("orders", |message| {
            message.body()["total"] == 2500
                && message.key() == Some("order-1042")
                && message.header("tenant") == Some("acme")
        })
        .assert_not_published_where(|message| message.topic() == Some("refunds"));

    let published = kafka.published_on("orders");
    assert_eq!(published.len(), 1);
    assert_eq!(
        published[0],
        Message::new()
            .on_topic("orders")
            .with_key("order-1042")
            .with_header("tenant", "acme")
            .with_body(json!({ "id": 1042, "total": 2500 }))
    );
}

#[laravel::test(app = create)]
async fn the_fake_keeps_asynchronous_sends_and_batches(app: Application) {
    let kafka = Kafka::fake();

    app.post("/api/clicks")
        .json(json!([{ "x": 1 }, { "x": 2 }, { "x": 3 }]))
        .await
        .assert_ok();

    let deliveries = Kafka::publish()
        .on_topic("invoices")
        .send_batch([
            Message::new().with_body_key("invoice", 1),
            Message::new().with_body_key("invoice", 2),
            Message::new()
                .on_topic("refunds")
                .with_body_key("refund", 1),
        ])
        .await
        .unwrap();

    assert_eq!(
        deliveries
            .iter()
            .map(|delivery| (delivery.topic().to_owned(), delivery.offset()))
            .collect::<Vec<_>>(),
        [
            ("invoices".to_owned(), Some(0)),
            ("invoices".to_owned(), Some(1)),
            ("refunds".to_owned(), Some(0)),
        ]
    );
    kafka
        .assert_published_on_times("clicks", 3)
        .assert_published_on_times("invoices", 2)
        .assert_published_on_times("refunds", 1)
        .assert_published_times(6);
}

#[laravel::test(app = create)]
async fn nothing_published_is_nothing_published(_app: Application) {
    let kafka = Kafka::fake();
    kafka.assert_nothing_published();

    let message = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        kafka.assert_published_on("orders");
    }))
    .expect_err("the assertion fails");
    let message = message.downcast_ref::<String>().unwrap();
    assert!(
        message.contains("no message was published to `orders`"),
        "{message}"
    );
}

#[laravel::test(app = create)]
async fn a_message_needs_a_topic_and_a_body_that_is_json(_app: Application) {
    let _kafka = Kafka::fake();

    let error = Kafka::publish()
        .with_body_key("a", 1)
        .send()
        .await
        .unwrap_err();
    assert!(matches!(error, Error::NoTopic));

    let mut map = std::collections::HashMap::new();
    map.insert((1, 2), "pairs aren't JSON keys");
    let error = Kafka::publish()
        .on_topic("orders")
        .with_body(map)
        .send()
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Serialize { .. }), "{error}");
}

#[laravel::test]
async fn without_the_provider_nothing_can_be_published() {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create()
        .scope(async || {
            let error = Kafka::publish()
                .on_topic("orders")
                .send()
                .await
                .unwrap_err();
            assert!(matches!(error, Error::NotRegistered));

            let error = Kafka::consumer()
                .subscribe("orders")
                .with_handler(async |_message: ConsumedMessage| {})
                .build()
                .unwrap_err();
            assert!(matches!(error, Error::NotRegistered));
        })
        .await;
}

#[laravel::test(app = create)]
async fn a_consumer_needs_a_handler_and_topics(_app: Application) {
    let error = Kafka::consumer().subscribe("orders").build().unwrap_err();
    assert!(matches!(error, Error::NoHandler));

    let error = Kafka::consumer()
        .with_handler(async |_message: ConsumedMessage| {})
        .build()
        .unwrap_err();
    assert!(matches!(error, Error::NoTopics));

    let consumer = Kafka::consumer()
        .subscribe(["orders", "refunds"])
        .with_dlq()
        .with_handler(async |_message: ConsumedMessage| {})
        .build()
        .unwrap();
    assert_eq!(consumer.dlq_topic(), Some("orders-dlq"));
    assert_eq!(consumer.group_id(), "group");
    assert_eq!(consumer.topics(), ["orders", "refunds"]);
}

fn recorder() -> (
    Arc<Mutex<Vec<ConsumedMessage>>>,
    impl Fn(ConsumedMessage) -> std::future::Ready<()> + Send + Sync + 'static,
) {
    let received = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&received);
    (received, move |message: ConsumedMessage| {
        kept.lock().unwrap().push(message);
        std::future::ready(())
    })
}

#[laravel::test(app = create)]
async fn a_faked_consumer_handles_the_messages_of_its_topics(_app: Application) {
    let kafka = Kafka::fake();
    kafka.should_receive_messages([
        ConsumedMessage::new("orders").with_body(json!({ "id": 1 })),
        ConsumedMessage::new("refunds").with_body(json!({ "id": 2 })),
        ConsumedMessage::new("orders")
            .with_offset(1)
            .with_key("order-3")
            .with_body(json!({ "id": 3 })),
    ]);

    let (received, handler) = recorder();
    let consumer = Kafka::consumer()
        .subscribe("orders")
        .with_handler(handler)
        .build()
        .unwrap();
    consumer.consume().await.unwrap();

    let received = received.lock().unwrap();
    assert_eq!(received.len(), 2);
    assert_eq!(received[0].body(), &json!({ "id": 1 }));
    assert_eq!(received[1].key(), Some("order-3"));
    assert!(received[1].message_id().is_some());
    assert_eq!(consumer.consumed_messages_count(), 2);
}

#[laravel::test(app = create)]
async fn max_messages_and_stopping_from_the_handler_end_consuming(_app: Application) {
    let kafka = Kafka::fake();
    kafka.should_receive_messages(
        (0..5).map(|n| ConsumedMessage::new("orders").with_offset(n).with_body(n)),
    );

    let (received, handler) = recorder();
    Kafka::consumer()
        .subscribe("orders")
        .with_max_messages(2)
        .with_handler(handler)
        .build()
        .unwrap()
        .consume()
        .await
        .unwrap();
    assert_eq!(received.lock().unwrap().len(), 2);

    let stopped = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&stopped);
    let stops = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&stops);
    Kafka::consumer()
        .subscribe("orders")
        .with_handler(move |message: ConsumedMessage, consumer: MessageConsumer| {
            let kept = Arc::clone(&kept);
            async move {
                if message.offset() == 2 {
                    consumer.stop_consuming();
                }
                // Committing works while faked, and does nothing.
                consumer.commit(&message).await?;
                kept.lock().unwrap().push(message.offset());
                laravel::Result::Ok(())
            }
        })
        .on_stop_consuming(move || {
            let counted = Arc::clone(&counted);
            async move {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        })
        .build()
        .unwrap()
        .consume()
        .await
        .unwrap();
    assert_eq!(*stopped.lock().unwrap(), [0, 1, 2]);
    assert_eq!(stops.load(Ordering::SeqCst), 1);
}

#[laravel::test(app = create)]
async fn middlewares_run_in_order_and_can_hold_a_message_back(_app: Application) {
    let kafka = Kafka::fake();
    kafka.should_receive_messages([
        ConsumedMessage::new("orders")
            .with_header("tenant", "acme")
            .with_body(1),
        ConsumedMessage::new("orders")
            .with_header("tenant", "globex")
            .with_body(2),
    ]);

    let seen = Arc::new(Mutex::new(Vec::new()));
    let first = Arc::clone(&seen);
    let (received, handler) = recorder();
    Kafka::consumer()
        .subscribe("orders")
        .with_middleware(move |message: ConsumedMessage, next: Next| {
            first.lock().unwrap().push(message.body().clone());
            next.run(message.with_header("checked", "yes"))
        })
        .with_middleware(
            async |message: ConsumedMessage, next: Next| -> laravel::Result<()> {
                if message.header("tenant") != Some("acme") {
                    return Ok(());
                }
                next.run(message).await
            },
        )
        .with_handler(handler)
        .build()
        .unwrap()
        .consume()
        .await
        .unwrap();

    assert_eq!(*seen.lock().unwrap(), [json!(1), json!(2)]);
    let received = received.lock().unwrap();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].header("checked"), Some("yes"));
}

/// A service a handler asks for.
#[derive(Debug, Default)]
pub struct Ledger {
    entries: Mutex<Vec<i64>>,
}

/// A handler that asks for a service and a config section.
pub async fn record_payment(
    message: ConsumedMessage,
    ledger: Inject<Ledger>,
    kafka: Section<KafkaConfig>,
) -> laravel::Result<()> {
    assert_eq!(kafka.consumer_group_id, "group");
    let amount: i64 = message.json()?;
    ledger.entries.lock().unwrap().push(amount);
    Ok(())
}

#[laravel::test]
async fn handlers_take_services_and_config_sections() {
    let app = configure()
        .with_services(|app| {
            app.instance(Ledger::default());
        })
        .create();

    app.scope(async || {
        let kafka = Kafka::fake();
        kafka.should_receive_messages([
            ConsumedMessage::new("payments").with_body(250),
            ConsumedMessage::new("payments").with_body(400),
        ]);

        Kafka::consumer()
            .subscribe("payments")
            .with_handler(record_payment)
            .build()
            .unwrap()
            .consume()
            .await
            .unwrap();

        let ledger = laravel::resolve::<Ledger>().await.unwrap();
        assert_eq!(*ledger.entries.lock().unwrap(), [250, 400]);
    })
    .await;
}

/// A handler that fails for shipment 2, with headers for the dead letter queue.
pub async fn ship(message: ConsumedMessage) -> laravel::Result<()> {
    if message.body()["shipment"] == 2 {
        return Err(ContextAwareError::new("the carrier refused the parcel")
            .with_context("x-shipment", "2")
            .into());
    }
    Ok(())
}

#[laravel::test(app = create)]
async fn a_failed_message_goes_to_the_dead_letter_queue(_app: Application) {
    let kafka = Kafka::fake();
    let events = event::fake();
    kafka.should_receive_messages([
        ConsumedMessage::new("shipments").with_body(json!({ "shipment": 1 })),
        ConsumedMessage::new("shipments")
            .with_offset(1)
            .with_key("shipment-2")
            .with_header("tenant", "acme")
            .with_body(json!({ "shipment": 2 })),
        ConsumedMessage::new("shipments")
            .with_offset(2)
            .with_payload("not json"),
    ]);

    let consumer = Kafka::consumer()
        .subscribe("shipments")
        .with_dlq()
        .with_handler(ship)
        .build()
        .unwrap();
    consumer.consume().await.unwrap();

    kafka.assert_published_on_times("shipments-dlq", 2);
    let dead = kafka.published_on("shipments-dlq");
    assert_eq!(dead[0].key(), Some("shipment-2"));
    assert_eq!(dead[0].header("tenant"), Some("acme"));
    assert_eq!(dead[0].header("x-shipment"), Some("2"));
    assert_eq!(
        dead[0].header("kafka_throwable_message"),
        Some("the carrier refused the parcel")
    );
    assert_eq!(dead[0].raw_body(), Some(br#"{"shipment":2}"#.as_slice()));
    assert!(
        dead[1]
            .header("kafka_throwable_message")
            .unwrap()
            .contains("couldn't be deserialized")
    );
    assert_eq!(dead[1].raw_body(), Some(b"not json".as_slice()));

    events.assert_dispatched_times::<StartedConsumingMessage>(3);
    events.assert_dispatched_times::<MessageConsumed>(1);
    events.assert_dispatched_where::<MessageSentToDlq>(|event| {
        event.dlq_topic == "shipments-dlq" && event.error == "the carrier refused the parcel"
    });
    // The fake keeps messages before they are sent, so nothing is published for real.
    events.assert_not_dispatched::<PublishingMessage>();
}

#[laravel::test(app = create)]
async fn without_a_dead_letter_queue_failed_messages_are_skipped_or_stop_the_consumer(
    _app: Application,
) {
    let kafka = Kafka::fake();
    kafka.should_receive_messages((1..=3).map(|shipment| {
        ConsumedMessage::new("shipments")
            .with_offset(shipment)
            .with_body(json!({ "shipment": shipment }))
    }));

    let consumer = Kafka::consumer()
        .subscribe("shipments")
        .with_handler(ship)
        .build()
        .unwrap();
    consumer.consume().await.unwrap();
    assert_eq!(consumer.consumed_messages_count(), 3);
    kafka.assert_nothing_published();

    let error = Kafka::consumer()
        .subscribe("shipments")
        .stop_on_failure()
        .with_handler(ship)
        .build()
        .unwrap()
        .consume()
        .await
        .unwrap_err();
    assert!(
        matches!(error, Error::StoppedOnFailure { offset: 2, .. }),
        "{error}"
    );
    assert!(
        error
            .to_string()
            .ends_with("the carrier refused the parcel")
    );

    // A condition decides which failures stop it.
    Kafka::consumer()
        .subscribe("shipments")
        .stop_on_failure_when(|error| error.to_string().contains("database"))
        .with_handler(ship)
        .build()
        .unwrap()
        .consume()
        .await
        .unwrap();
}

#[laravel::test(app = create)]
async fn failed_messages_are_retried(_app: Application) {
    let kafka = Kafka::fake();
    kafka.should_receive_messages([ConsumedMessage::new("emails").with_body("hello")]);

    let attempts = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&attempts);
    Kafka::consumer()
        .subscribe("emails")
        .retry_failed_messages(3, Duration::from_millis(1))
        .stop_on_failure()
        .with_handler(move |_message: ConsumedMessage| {
            let counted = Arc::clone(&counted);
            async move {
                if counted.fetch_add(1, Ordering::SeqCst) < 2 {
                    return Err(laravel::Error::msg("the mail server is busy"));
                }
                Ok(())
            }
        })
        .build()
        .unwrap()
        .consume()
        .await
        .unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 3);

    // Errors the condition turns down aren't retried.
    let attempts = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&attempts);
    Kafka::consumer()
        .subscribe("emails")
        .retry_failed_messages_when(3, Duration::from_millis(1), |error| {
            !error.to_string().contains("invalid")
        })
        .with_handler(move |_message: ConsumedMessage| {
            counted.fetch_add(1, Ordering::SeqCst);
            async move { Err::<(), _>(laravel::Error::msg("invalid address")) }
        })
        .build()
        .unwrap()
        .consume()
        .await
        .unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
}

#[laravel::test(app = create)]
async fn the_raw_deserializer_reads_text(_app: Application) {
    let kafka = Kafka::fake();
    kafka.should_receive_messages([ConsumedMessage::new("logs").with_payload("plain text")]);

    let (received, handler) = recorder();
    Kafka::consumer()
        .subscribe("logs")
        .using_deserializer(RawDeserializer)
        .with_handler(handler)
        .build()
        .unwrap()
        .consume()
        .await
        .unwrap();

    let received = received.lock().unwrap();
    assert_eq!(received[0].body(), &json!("plain text"));
    assert_eq!(received[0].text(), Some("plain text"));
}

#[laravel::test(app = create)]
async fn before_and_after_callbacks_run_around_each_message(_app: Application) {
    let kafka = Kafka::fake();
    kafka.should_receive_messages([
        ConsumedMessage::new("orders").with_body(1),
        ConsumedMessage::new("orders").with_body(2),
    ]);

    let log = Arc::new(Mutex::new(Vec::new()));
    let (before, after, handled) = (Arc::clone(&log), Arc::clone(&log), Arc::clone(&log));
    Kafka::consumer()
        .subscribe("orders")
        .before_consuming(move |_consumer: MessageConsumer| {
            before.lock().unwrap().push("before".to_owned());
            std::future::ready(())
        })
        .after_consuming(move |consumer: MessageConsumer| {
            after
                .lock()
                .unwrap()
                .push(format!("after {}", consumer.consumed_messages_count()));
            std::future::ready(())
        })
        .with_handler(move |message: ConsumedMessage| {
            handled
                .lock()
                .unwrap()
                .push(format!("handle {}", message.body()));
            std::future::ready(())
        })
        .build()
        .unwrap()
        .consume()
        .await
        .unwrap();

    assert_eq!(
        *log.lock().unwrap(),
        [
            "before", "handle 1", "after 1", "before", "handle 2", "after 2"
        ]
    );
}

#[laravel::test]
async fn kafka_consume_runs_a_named_consumer() {
    let handled = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&handled);
    let provider = KafkaServiceProvider::new().consumer("orders", move |consumer| {
        let kept = Arc::clone(&kept);
        consumer
            .subscribe("orders")
            .with_dlq()
            .with_handler(move |message: ConsumedMessage| {
                let kept = Arc::clone(&kept);
                async move {
                    if message.body()["id"] == 2 {
                        return Err(laravel::Error::msg("order 2 is broken"));
                    }
                    kept.lock()
                        .unwrap()
                        .push(message.body()["id"].as_i64().unwrap());
                    Ok(())
                }
            })
    });
    let app = configure_with(provider).create();

    let kafka = app
        .scope(async || {
            let kafka = Kafka::fake();
            kafka.should_receive_messages([
                ConsumedMessage::new("orders").with_body(json!({ "id": 1 })),
                ConsumedMessage::new("orders")
                    .with_offset(1)
                    .with_body(json!({ "id": 2 })),
                ConsumedMessage::new("returns")
                    .with_offset(5)
                    .with_body(json!({ "id": 3 })),
            ]);
            kafka
        })
        .await;

    app.command("kafka:consume --consumer=orders")
        .await
        .assert_successful()
        .assert_error_output_contains("Consuming `orders` as group `group`")
        .assert_error_output_contains("orders [0] @0")
        .assert_error_output_contains("orders [0] @1 failed and went to `orders-dlq`")
        .assert_error_output_contains("order 2 is broken")
        .assert_error_output_contains("Stopped after 2 messages.");
    assert_eq!(*handled.lock().unwrap(), [1]);

    // The options change what the definition says: topics, group and dead letter queue.
    app.command("kafka:consume --consumer=orders --topics=orders,returns --groupId=support --dlq=broken --maxMessage=3")
        .await
        .assert_successful()
        .assert_error_output_contains("Consuming `orders`, `returns` as group `support`")
        .assert_error_output_contains("went to `broken`")
        .assert_error_output_contains("returns [0] @5");
    assert_eq!(*handled.lock().unwrap(), [1, 1, 3]);

    app.scope(async || {
        kafka
            .assert_published_on_times("orders-dlq", 1)
            .assert_published_on_times("broken", 1);
    })
    .await;

    app.command("kafka:consume --consumer=invoices")
        .await
        .assert_failed()
        .assert_error_output_contains(
            "no consumer is named `invoices`; the application defines `orders`",
        );
    app.command("kafka:consume --consumer=orders --deserializer=avro")
        .await
        .assert_failed()
        .assert_error_output_contains("`avro` is neither json nor raw");
    app.command("kafka:consume --consumer=orders --security-protocol=TLS")
        .await
        .assert_failed()
        .assert_error_output_contains("use PLAINTEXT, SSL, SASL_PLAINTEXT or SASL_SSL");
}

#[laravel::test(app = create)]
async fn kafka_restart_consumers_leaves_a_signal_in_the_cache(app: Application) {
    assert_eq!(
        laravel::cache::get::<String>("laravel-kafka:consumer:restart")
            .await
            .unwrap(),
        None
    );

    app.command("kafka:restart-consumers")
        .await
        .assert_successful()
        .assert_error_output_contains("Kafka consumers restart signal sent.")
        .assert_error_output_contains("only reaches this process");

    let first = laravel::cache::get::<String>("laravel-kafka:consumer:restart")
        .await
        .unwrap();
    assert!(first.is_some());

    app.command("kafka:restart-consumers")
        .await
        .assert_successful();
    let second = laravel::cache::get::<String>("laravel-kafka:consumer:restart")
        .await
        .unwrap();
    assert_ne!(first, second);
}

#[laravel::test(app = create)]
async fn listeners_hear_what_consumers_do(_app: Application) {
    let kafka = Kafka::fake();
    let events = event::fake();
    kafka.should_receive_messages([ConsumedMessage::new("orders").with_body(json!({ "id": 7 }))]);

    Kafka::consumer()
        .subscribe("orders")
        .with_handler(async |_message: ConsumedMessage| {})
        .build()
        .unwrap()
        .consume()
        .await
        .unwrap();

    events.assert_dispatched_where::<StartedConsumingMessage>(|event| {
        event.message.body()["id"] == 7
    });
    events.assert_dispatched_where::<MessageConsumed>(|event| event.message.body()["id"] == 7);
}

#[laravel::test]
async fn a_listener_runs_for_every_message_consumed() {
    let heard = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&heard);
    let app = configure()
        .with_events(move |events, _| {
            let counted = Arc::clone(&counted);
            events.listen(move |_event: Event<MessageConsumed>| {
                counted.fetch_add(1, Ordering::SeqCst);
                std::future::ready(())
            });
        })
        .create();

    app.scope(async || {
        let kafka = Kafka::fake();
        kafka.should_receive_messages([
            ConsumedMessage::new("orders").with_body(1),
            ConsumedMessage::new("orders").with_body(2),
        ]);
        Kafka::consumer()
            .subscribe("orders")
            .with_handler(async |_message: ConsumedMessage| {})
            .build()
            .unwrap()
            .consume()
            .await
            .unwrap();
    })
    .await;

    assert_eq!(heard.load(Ordering::SeqCst), 2);
}

#[laravel::test(app = create)]
async fn a_consumer_consumes_once_at_a_time(_app: Application) {
    let kafka = Kafka::fake();
    kafka.should_receive_messages([ConsumedMessage::new("orders").with_body(1)]);

    let consumer = Kafka::consumer()
        .subscribe("orders")
        .with_handler(
            move |_message: ConsumedMessage, consumer: MessageConsumer| async move {
                assert!(matches!(
                    consumer.consume().await,
                    Err(Error::AlreadyConsuming)
                ));
            },
        )
        .build()
        .unwrap();
    consumer.consume().await.unwrap();
    assert_eq!(consumer.consumed_messages_count(), 1);
    // Without a fake and outside `consume`, there is nothing to commit to.
    drop(kafka);
    let message = ConsumedMessage::new("orders");
    assert!(matches!(
        consumer.commit(&message).await,
        Err(Error::NotConsuming)
    ));
}

/// The README's route, from "Testing your application".
pub async fn readme_place_order(request: Request) -> laravel::Result<Json<Value>> {
    let order: Value = request.json()?;
    let delivery = Kafka::publish()
        .on_topic("orders")
        .with_kafka_key(format!("order-{}", order["id"]))
        .with_body(&order)
        .send()
        .await?;

    Ok(Json(json!({ "offset": delivery.offset() })))
}

/// The README's handler, from "Testing your application".
pub async fn readme_handle_order(message: ConsumedMessage) -> laravel::Result<()> {
    if message.body()["lines"].as_array().is_none_or(Vec::is_empty) {
        Err(ContextAwareError::new("the order has no lines")
            .with_context("x-order-id", message.body()["id"].to_string()))?;
    }

    Ok(())
}

/// An application set up as the README says: the `orders` consumer of "Running consumers with
/// kafka:consume", with the handler and the route of "Testing your application".
fn readme_app() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(KafkaServiceProvider::new().consumer("orders", |consumer| {
                consumer
                    .subscribe("orders")
                    .with_consumer_group_id("billing")
                    .with_dlq()
                    .with_handler(readme_handle_order)
            }));
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.post("/orders", readme_place_order);
            });
        })
        .create()
}

#[laravel::test(app = readme_app)]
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

#[laravel::test(app = readme_app)]
async fn an_order_without_lines_goes_to_the_dead_letter_queue(app: Application) {
    let kafka = Kafka::fake();
    kafka.should_receive_messages([
        ConsumedMessage::new("orders").with_body(json!({ "id": 1, "lines": [] }))
    ]);

    app.command("kafka:consume --consumer=orders")
        .await
        .assert_successful();

    kafka.assert_published_on("orders-dlq");
}

#[laravel::test]
async fn kafka_consume_names_the_partitions_of_an_assigned_consumer() {
    let provider = KafkaServiceProvider::new().consumer("audit", |consumer| {
        consumer
            .assign_partitions([
                TopicPartition::new("audit", 0).with_offset(Offset::Beginning),
                TopicPartition::new("audit", 1).with_offset(Offset::At(1500)),
            ])
            .with_consumer_group_id("auditor")
            .with_handler(async |_message: ConsumedMessage| {})
    });
    let app = configure_with(provider).create();
    let _kafka = app.scope(async || Kafka::fake()).await;

    app.command("kafka:consume --consumer=audit")
        .await
        .assert_successful()
        .assert_error_output_contains("Consuming `audit` [0], `audit` [1] as group `auditor`");
}
