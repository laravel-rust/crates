//! Tests against a real Kafka broker.
//!
//! They run when `LARAVEL_KAFKA_BROKERS` names one, such as `127.0.0.1:9092`, and pass without
//! doing anything otherwise. The SASL and TLS tests also need:
//!
//! - `LARAVEL_KAFKA_SASL_BROKERS`, `LARAVEL_KAFKA_SASL_USERNAME`, `LARAVEL_KAFKA_SASL_PASSWORD`
//!   and `LARAVEL_KAFKA_SASL_MECHANISM`, for a `SASL_PLAINTEXT` listener;
//! - `LARAVEL_KAFKA_SASL_SSL_BROKERS` and `LARAVEL_KAFKA_TLS_CA`, for a `SASL_SSL` listener
//!   with the same user;
//! - `LARAVEL_KAFKA_SSL_BROKERS`, for an `SSL` listener signed by the same CA, and
//!   `LARAVEL_KAFKA_OTHER_CA`, a CA that didn't sign it.
//!
//! Every test uses topics of its own, so they can run against a broker that keeps its data.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use laravel::console::Signal;
use laravel::event::Event;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_kafka::events::{CouldNotPublishMessage, MessagePublished};
use laravel_kafka::rdkafka::admin::{AdminClient, AdminOptions, NewTopic, TopicReplication};
use laravel_kafka::rdkafka::client::DefaultClientContext;
use laravel_kafka::rdkafka::config::ClientConfig;
use laravel_kafka::{
    BoxError, ConsumedMessage, ContextAwareError, Error, JsonDeserializer, Kafka,
    KafkaServiceProvider, Message, MessageConsumer, MessageDeserializer, Offset, RawDeserializer,
    Sasl, SecurityProtocol, TopicPartition,
};
use serde_json::json;

fn brokers() -> Option<String> {
    std::env::var("LARAVEL_KAFKA_BROKERS")
        .ok()
        .filter(|brokers| !brokers.is_empty())
}

fn configure(brokers: &str) -> ApplicationBuilder {
    configure_with(brokers, KafkaServiceProvider::new())
}

fn configure_with(brokers: &str, provider: KafkaServiceProvider) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("KAFKA_BROKERS", brokers),
            ("KAFKA_OFFSET_RESET", "earliest"),
            ("KAFKA_CONSUMER_DEFAULT_TIMEOUT", "1000"),
        ])
        .with_providers(move |providers| {
            providers.add(provider.clone());
        })
}

/// A name no other test or run has used.
fn unique(name: &str) -> String {
    format!("{name}-{}", laravel::str::uuid().simple())
}

async fn create_topic(brokers: &str, topic: &str, partitions: i32) {
    let admin: AdminClient<DefaultClientContext> = ClientConfig::new()
        .set("bootstrap.servers", brokers)
        .create()
        .expect("an admin client");
    let results = admin
        .create_topics(
            &[NewTopic::new(topic, partitions, TopicReplication::Fixed(1))],
            &AdminOptions::new().operation_timeout(Some(Duration::from_secs(10))),
        )
        .await
        .expect("the topic is created");
    for result in results {
        result.expect("the topic is created");
    }
}

/// Everything on a topic, read from the beginning by a group of its own.
async fn read_all(topic: &str) -> Vec<ConsumedMessage> {
    let received = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&received);

    // JSON where the payload is JSON, and the text where it isn't, so nothing fails.
    let lenient = |message: &ConsumedMessage| -> Result<serde_json::Value, BoxError> {
        JsonDeserializer
            .deserialize(message)
            .or_else(|_| RawDeserializer.deserialize(message))
    };

    Kafka::consumer()
        .subscribe(topic)
        .with_consumer_group_id(unique("reader"))
        .using_deserializer(lenient)
        .stop_after_last_message()
        .with_max_time(Duration::from_secs(30))
        .with_handler(move |message: ConsumedMessage| {
            let kept = Arc::clone(&kept);
            async move {
                kept.lock().unwrap().push(message);
            }
        })
        .build()
        .expect("a reader")
        .consume()
        .await
        .expect("the topic is read");

    received.lock().unwrap().clone()
}

/// A handler that keeps every message it gets.
#[allow(clippy::type_complexity)]
fn keeper() -> (
    Arc<Mutex<Vec<ConsumedMessage>>>,
    impl Fn(ConsumedMessage) -> std::future::Ready<()> + Send + Sync + 'static,
) {
    let received = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&received);
    let handler = move |message: ConsumedMessage| {
        kept.lock().unwrap().push(message);
        std::future::ready(())
    };
    (received, handler)
}

#[laravel::test]
async fn messages_with_keys_spread_over_partitions_and_keep_their_order() {
    let Some(brokers) = brokers() else { return };
    configure(&brokers)
        .create()
        .scope(async || {
            let topic = unique("orders");
            create_topic(&brokers, &topic, 3).await;

            let mut partitions_of = HashMap::new();
            for order in 0..30_i64 {
                let customer = format!("customer-{}", order % 5);
                let delivery = Kafka::publish()
                    .on_topic(&topic)
                    .with_kafka_key(customer.as_str())
                    .with_body(json!({ "order": order, "customer": customer }))
                    .send()
                    .await
                    .expect("the broker stores the message");
                assert!(delivery.is_confirmed());
                let partition = delivery.partition().unwrap();
                // A key always goes to the same partition.
                assert_eq!(
                    *partitions_of.entry(customer).or_insert(partition),
                    partition
                );
            }

            let received = read_all(&topic).await;
            assert_eq!(received.len(), 30);

            let used: BTreeSet<i32> = received.iter().map(ConsumedMessage::partition).collect();
            assert!(
                used.len() > 1,
                "the keys went to one partition only: {used:?}"
            );

            let mut orders_of: BTreeMap<String, Vec<i64>> = BTreeMap::new();
            for message in &received {
                assert_eq!(message.key(), message.body()["customer"].as_str());
                orders_of
                    .entry(message.key().unwrap().to_owned())
                    .or_default()
                    .push(message.body()["order"].as_i64().unwrap());
            }
            for (customer, orders) in orders_of {
                let mut sorted = orders.clone();
                sorted.sort_unstable();
                assert_eq!(orders, sorted, "{customer}'s orders came out of order");
                assert_eq!(orders.len(), 6);
            }
        })
        .await;
}

#[laravel::test]
async fn headers_keys_and_raw_bodies_arrive_as_they_were_sent() {
    let Some(brokers) = brokers() else { return };
    configure(&brokers)
        .create()
        .scope(async || {
            let topic = unique("documents");

            let json = Kafka::publish()
                .on_topic(&topic)
                .with_kafka_key("doc-1")
                .with_headers([("tenant", "acme"), ("trace", "abc123")])
                .with_header("attempt", 2.to_string())
                .with_body_key("title", "Invoice")
                .send()
                .await
                .unwrap();
            Kafka::publish()
                .on_topic(&topic)
                .with_raw_body([0xde_u8, 0xad, 0xbe, 0xef])
                .with_header("binary", vec![0_u8, 1, 2])
                .send()
                .await
                .unwrap();
            Kafka::publish()
                .on_topic(&topic)
                .with_kafka_key("doc-1")
                .send()
                .await
                .unwrap();

            let received = read_all(&topic).await;
            assert_eq!(received.len(), 3);

            let first = &received[0];
            assert_eq!(first.key(), Some("doc-1"));
            assert_eq!(first.header("tenant"), Some("acme"));
            assert_eq!(first.header("trace"), Some("abc123"));
            assert_eq!(first.header("attempt"), Some("2"));
            assert_eq!(first.body(), &json!({ "title": "Invoice" }));
            assert_eq!(first.text(), Some(r#"{"title":"Invoice"}"#));
            assert_eq!(first.message_id(), json.message_id());
            assert_eq!(first.header("laravel-kafka::message-id"), json.message_id());
            assert!(first.timestamp().is_some());

            // The raw body isn't JSON, so the reader keeps its text.
            let second = &received[1];
            assert_eq!(
                second.payload(),
                Some([0xde_u8, 0xad, 0xbe, 0xef].as_slice())
            );
            assert_eq!(
                second.headers().get_bytes("binary"),
                Some([0_u8, 1, 2].as_slice())
            );
            assert_eq!(second.key(), None);

            // A message without a body is a tombstone: no value at all.
            let third = &received[2];
            assert_eq!(third.payload(), None);
            assert_eq!(third.body(), &serde_json::Value::Null);
        })
        .await;
}

#[laravel::test]
async fn two_consumers_of_a_group_share_the_partitions() {
    let Some(brokers) = brokers() else { return };
    configure(&brokers)
        .create()
        .scope(async || {
            let topic = unique("payments");
            let group = unique("billing");
            create_topic(&brokers, &topic, 4).await;

            let total = Arc::new(AtomicUsize::new(0));
            let given = Arc::new(Mutex::new(Vec::new()));
            let consumer = |name: &'static str, kept: Arc<Mutex<Vec<(String, i32)>>>| {
                let total = Arc::clone(&total);
                let given = Arc::clone(&given);
                Kafka::consumer()
                    .subscribe(&topic)
                    .with_consumer_group_id(&group)
                    .with_partition_assignment_callback(move |partitions| {
                        given.lock().unwrap().push((name, partitions.len()));
                    })
                    .with_handler(move |message: ConsumedMessage| {
                        kept.lock()
                            .unwrap()
                            .push((name.to_owned(), message.partition()));
                        total.fetch_add(1, Ordering::SeqCst);
                        std::future::ready(())
                    })
                    .build()
                    .unwrap()
            };
            let first_kept = Arc::new(Mutex::new(Vec::new()));
            let second_kept = Arc::new(Mutex::new(Vec::new()));
            let first = consumer("first", Arc::clone(&first_kept));
            let second = consumer("second", Arc::clone(&second_kept));

            let drive = async {
                // Wait until the group has given each consumer its share.
                let shared = wait_until(Duration::from_secs(60), || {
                    let a = first.assigned_partitions();
                    let b = second.assigned_partitions();
                    !a.is_empty() && !b.is_empty() && a.len() + b.len() == 4
                })
                .await;
                assert!(shared, "the group didn't share the partitions in time");

                let a: BTreeSet<i32> = first
                    .assigned_partitions()
                    .iter()
                    .map(TopicPartition::partition)
                    .collect();
                let b: BTreeSet<i32> = second
                    .assigned_partitions()
                    .iter()
                    .map(TopicPartition::partition)
                    .collect();
                assert!(a.is_disjoint(&b), "{a:?} and {b:?} overlap");

                for payment in 0..40 {
                    Kafka::publish()
                        .on_topic(&topic)
                        .with_kafka_key(format!("account-{payment}"))
                        .with_body_key("payment", payment)
                        .send()
                        .await
                        .unwrap();
                }

                let all = wait_until(Duration::from_secs(60), || {
                    total.load(Ordering::SeqCst) >= 40
                })
                .await;
                first.stop_consuming();
                second.stop_consuming();
                assert!(
                    all,
                    "only {} of 40 messages were consumed",
                    total.load(Ordering::SeqCst)
                );
                (a, b)
            };

            let (first_result, second_result, (a, b)) =
                tokio::join!(first.consume(), second.consume(), drive);
            first_result.unwrap();
            second_result.unwrap();

            // The callback heard every assignment, the last of which split the four partitions.
            let given = given.lock().unwrap();
            assert!(given.iter().any(|(name, _)| *name == "first"), "{given:?}");
            assert!(given.iter().any(|(name, _)| *name == "second"), "{given:?}");

            let first_kept = first_kept.lock().unwrap();
            let second_kept = second_kept.lock().unwrap();
            assert_eq!(first_kept.len() + second_kept.len(), 40);
            assert!(!first_kept.is_empty() && !second_kept.is_empty());
            assert!(
                first_kept
                    .iter()
                    .all(|(_, partition)| a.contains(partition))
            );
            assert!(
                second_kept
                    .iter()
                    .all(|(_, partition)| b.contains(partition))
            );
        })
        .await;
}

async fn wait_until(limit: Duration, done: impl Fn() -> bool) -> bool {
    let deadline = tokio::time::Instant::now() + limit;
    while tokio::time::Instant::now() < deadline {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    done()
}

#[laravel::test]
async fn a_group_resumes_from_its_committed_offset() {
    let Some(brokers) = brokers() else { return };
    configure(&brokers)
        .create()
        .scope(async || {
            let topic = unique("invoices");
            let group = unique("ledger");
            create_topic(&brokers, &topic, 1).await;
            let messages: Vec<_> = (0..10)
                .map(|invoice| Message::new().with_body_key("invoice", invoice))
                .collect();
            let deliveries = Kafka::publish()
                .on_topic(&topic)
                .send_batch(messages)
                .await
                .unwrap();
            assert_eq!(
                deliveries
                    .iter()
                    .map(|delivery| delivery.offset().unwrap())
                    .collect::<Vec<_>>(),
                (0..10).collect::<Vec<_>>()
            );

            // Auto commit: the first consumer commits each of the four it handles.
            let (first, handler) = keeper();
            Kafka::consumer()
                .subscribe(&topic)
                .with_consumer_group_id(&group)
                .with_max_messages(4)
                .with_handler(handler)
                .build()
                .unwrap()
                .consume()
                .await
                .unwrap();
            assert_eq!(offsets(&first), [0, 1, 2, 3]);

            // Manual commit: the second commits only after offset 5, so 6 and 7 come again.
            let (second, _) = keeper();
            let kept = Arc::clone(&second);
            Kafka::consumer()
                .subscribe(&topic)
                .with_consumer_group_id(&group)
                .with_manual_commit()
                .with_max_messages(4)
                .with_handler(move |message: ConsumedMessage, consumer: MessageConsumer| {
                    let kept = Arc::clone(&kept);
                    async move {
                        if message.offset() == 5 {
                            consumer.commit(&message).await?;
                        }
                        kept.lock().unwrap().push(message);
                        laravel::Result::Ok(())
                    }
                })
                .build()
                .unwrap()
                .consume()
                .await
                .unwrap();
            assert_eq!(offsets(&second), [4, 5, 6, 7]);

            let (third, handler) = keeper();
            Kafka::consumer()
                .subscribe(&topic)
                .with_consumer_group_id(&group)
                .stop_after_last_message()
                .with_handler(handler)
                .build()
                .unwrap()
                .consume()
                .await
                .unwrap();
            assert_eq!(offsets(&third), [6, 7, 8, 9]);
        })
        .await;
}

fn offsets(received: &Arc<Mutex<Vec<ConsumedMessage>>>) -> Vec<i64> {
    received
        .lock()
        .unwrap()
        .iter()
        .map(ConsumedMessage::offset)
        .collect()
}

#[laravel::test]
async fn a_failed_message_goes_to_the_dead_letter_queue_and_the_rest_go_on() {
    let Some(brokers) = brokers() else { return };
    configure(&brokers)
        .create()
        .scope(async || {
            let topic = unique("shipments");
            let group = unique("warehouse");
            create_topic(&brokers, &topic, 1).await;

            for shipment in 1..=3 {
                Kafka::publish()
                    .on_topic(&topic)
                    .with_kafka_key(format!("shipment-{shipment}"))
                    .with_header("tenant", "acme")
                    .with_body_key("shipment", shipment)
                    .send()
                    .await
                    .unwrap();
            }
            Kafka::publish()
                .on_topic(&topic)
                .with_raw_body("not json")
                .send()
                .await
                .unwrap();

            let handled = Arc::new(Mutex::new(Vec::new()));
            let kept = Arc::clone(&handled);
            let consumer = Kafka::consumer()
                .subscribe(&topic)
                .with_consumer_group_id(&group)
                .with_dlq()
                .stop_after_last_message()
                .with_handler(move |message: ConsumedMessage| {
                    let kept = Arc::clone(&kept);
                    async move {
                        let shipment = message.body()["shipment"].as_i64().unwrap_or_default();
                        if shipment == 2 {
                            return Err(ContextAwareError::new("the carrier refused the parcel")
                                .with_context("x-shipment", shipment.to_string())
                                .into());
                        }
                        kept.lock().unwrap().push(shipment);
                        laravel::Result::Ok(())
                    }
                })
                .build()
                .unwrap();
            assert_eq!(consumer.dlq_topic(), Some(format!("{topic}-dlq").as_str()));
            consumer.consume().await.unwrap();
            assert_eq!(*handled.lock().unwrap(), [1, 3]);

            let dead = read_all(&format!("{topic}-dlq")).await;
            assert_eq!(dead.len(), 2);

            let refused = &dead[0];
            assert_eq!(refused.key(), Some("shipment-2"));
            assert_eq!(refused.header("tenant"), Some("acme"));
            assert_eq!(refused.header("x-shipment"), Some("2"));
            assert_eq!(
                refused.header("kafka_throwable_message"),
                Some("the carrier refused the parcel")
            );
            assert!(
                refused
                    .header("kafka_throwable_class_name")
                    .unwrap()
                    .ends_with("ContextAwareError")
            );
            assert_eq!(refused.body(), &json!({ "shipment": 2 }));

            // A payload the deserializer can't read fails too, and goes as it came.
            let unreadable = &dead[1];
            assert_eq!(unreadable.text(), Some("not json"));
            assert!(
                unreadable
                    .header("kafka_throwable_message")
                    .unwrap()
                    .contains("couldn't be deserialized")
            );

            // Every offset was committed, the failed ones too.
            let (again, handler) = keeper();
            Kafka::consumer()
                .subscribe(&topic)
                .with_consumer_group_id(&group)
                .with_max_time(Duration::from_secs(5))
                .stop_after_last_message()
                .with_handler(handler)
                .build()
                .unwrap()
                .consume()
                .await
                .unwrap();
            assert!(again.lock().unwrap().is_empty());
        })
        .await;
}

#[laravel::test]
async fn a_consumer_that_stops_on_failure_reads_the_message_again_next_time() {
    let Some(brokers) = brokers() else { return };
    configure(&brokers)
        .create()
        .scope(async || {
            let topic = unique("emails");
            let group = unique("mailer");
            create_topic(&brokers, &topic, 1).await;
            for email in 0..3 {
                Kafka::publish()
                    .on_topic(&topic)
                    .with_body_key("email", email)
                    .send()
                    .await
                    .unwrap();
            }

            let attempts = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&attempts);
            let error = Kafka::consumer()
                .subscribe(&topic)
                .with_consumer_group_id(&group)
                .retry_failed_messages(2, Duration::from_millis(50))
                .stop_on_failure()
                .with_handler(move |message: ConsumedMessage| {
                    let counted = Arc::clone(&counted);
                    async move {
                        if message.body()["email"] == 1 {
                            counted.fetch_add(1, Ordering::SeqCst);
                            return Err(laravel::Error::msg("the mail server is down"));
                        }
                        Ok(())
                    }
                })
                .build()
                .unwrap()
                .consume()
                .await
                .expect_err("the consumer stops");

            assert!(
                matches!(error, Error::StoppedOnFailure { offset: 1, .. }),
                "{error}"
            );
            assert_eq!(attempts.load(Ordering::SeqCst), 3);

            let (again, handler) = keeper();
            Kafka::consumer()
                .subscribe(&topic)
                .with_consumer_group_id(&group)
                .stop_after_last_message()
                .with_handler(handler)
                .build()
                .unwrap()
                .consume()
                .await
                .unwrap();
            assert_eq!(offsets(&again), [1, 2]);
        })
        .await;
}

#[laravel::test]
async fn an_asynchronous_send_returns_before_the_broker_confirms() {
    let Some(brokers) = brokers() else { return };
    configure(&brokers)
        .create()
        .scope(async || {
            let topic = unique("clicks");

            let mut ids = Vec::new();
            for click in 0..20 {
                let delivery = Kafka::async_publish()
                    .on_topic(&topic)
                    .with_body_key("click", click)
                    .send()
                    .await
                    .unwrap();
                assert!(!delivery.is_confirmed());
                ids.push(delivery.message_id().unwrap().to_owned());
            }
            Kafka::flush(Duration::from_secs(10)).await.unwrap();

            let received = read_all(&topic).await;
            assert_eq!(
                received
                    .iter()
                    .map(|message| message.message_id().unwrap().to_owned())
                    .collect::<Vec<_>>(),
                ids
            );
        })
        .await;
}

#[laravel::test]
async fn listeners_hear_what_is_published_and_what_couldnt_be() {
    let Some(brokers) = brokers() else { return };
    let published = Arc::new(Mutex::new(Vec::new()));
    let failed = Arc::new(Mutex::new(Vec::new()));
    let (heard, refused) = (Arc::clone(&published), Arc::clone(&failed));
    let app = configure(&brokers)
        .with_events(move |events, _| {
            let heard = Arc::clone(&heard);
            events.listen(move |event: Event<MessagePublished>| {
                heard
                    .lock()
                    .unwrap()
                    .push((event.delivery.topic().to_owned(), event.delivery.offset()));
                std::future::ready(())
            });
            let refused = Arc::clone(&refused);
            events.listen(move |event: Event<CouldNotPublishMessage>| {
                refused.lock().unwrap().push(event.error.clone());
                std::future::ready(())
            });
        })
        .create();

    app.scope(async || {
        let topic = unique("receipts");
        Kafka::publish()
            .on_topic(&topic)
            .with_body_key("receipt", 1)
            .send()
            .await
            .unwrap();
        Kafka::async_publish()
            .on_topic(&topic)
            .with_body_key("receipt", 2)
            .send()
            .await
            .unwrap();
        Kafka::flush(Duration::from_secs(10)).await.unwrap();
        assert!(
            wait_until(Duration::from_secs(10), || published.lock().unwrap().len()
                == 2)
            .await,
            "{:?}",
            published.lock().unwrap()
        );
        assert_eq!(
            *published.lock().unwrap(),
            [(topic.clone(), Some(0)), (topic.clone(), Some(1))]
        );

        // Nothing listens on this port.
        let error = Kafka::publish()
            .on_topic(&topic)
            .with_brokers("127.0.0.1:8869")
            .with_flush_retries(1)
            .with_body_key("receipt", 3)
            .send()
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Timeout { .. }), "{error}");
        assert_eq!(failed.lock().unwrap().len(), 1);
        assert!(failed.lock().unwrap()[0].contains("didn't confirm"));
    })
    .await;
}

#[laravel::test]
async fn the_last_message_stops_a_consumer_with_an_empty_partition_too() {
    let Some(brokers) = brokers() else { return };
    configure(&brokers)
        .create()
        .scope(async || {
            let topic = unique("refunds");
            create_topic(&brokers, &topic, 3).await;
            for refund in 0..4 {
                Kafka::publish()
                    .on_topic(&topic)
                    .with_partition(if refund % 2 == 0 { 0 } else { 2 })
                    .with_body_key("refund", refund)
                    .send()
                    .await
                    .unwrap();
            }

            // Partition 1 has nothing, so only its end says that it is read.
            let (received, handler) = keeper();
            let consumer = Kafka::consumer()
                .subscribe(&topic)
                .with_consumer_group_id(unique("refunders"))
                .stop_after_last_message()
                .with_handler(handler)
                .build()
                .unwrap();
            tokio::time::timeout(Duration::from_secs(30), consumer.consume())
                .await
                .expect("the consumer stops at the end of every partition")
                .unwrap();

            let mut partitions: Vec<i32> = received
                .lock()
                .unwrap()
                .iter()
                .map(ConsumedMessage::partition)
                .collect();
            partitions.sort_unstable();
            assert_eq!(partitions, [0, 0, 2, 2]);
        })
        .await;
}

#[laravel::test]
async fn assigned_partitions_start_where_they_are_told() {
    let Some(brokers) = brokers() else { return };
    configure(&brokers)
        .create()
        .scope(async || {
            let topic = unique("audit");
            create_topic(&brokers, &topic, 2).await;
            for entry in 0..6 {
                Kafka::publish()
                    .on_topic(&topic)
                    .with_partition(entry % 2)
                    .with_body_key("entry", entry)
                    .send()
                    .await
                    .unwrap();
            }

            let (received, handler) = keeper();
            Kafka::consumer()
                .assign_partitions([TopicPartition::new(&topic, 1).with_offset(Offset::At(1))])
                .with_consumer_group_id(unique("auditor"))
                .stop_after_last_message()
                .with_handler(handler)
                .build()
                .unwrap()
                .consume()
                .await
                .unwrap();

            let entries: Vec<_> = received
                .lock()
                .unwrap()
                .iter()
                .map(|message| {
                    (
                        message.partition(),
                        message.body()["entry"].as_i64().unwrap(),
                    )
                })
                .collect();
            assert_eq!(entries, [(1, 3), (1, 5)]);
        })
        .await;
}

#[laravel::test]
async fn the_restart_signal_stops_a_running_consumer() {
    let Some(brokers) = brokers() else { return };
    let app = configure(&brokers).create();
    app.scope(async || {
        let topic = unique("signals");
        Kafka::publish()
            .on_topic(&topic)
            .with_body_key("a", 1)
            .send()
            .await
            .unwrap();

        let consumer = Kafka::consumer()
            .subscribe(&topic)
            .with_consumer_group_id(unique("restartable"))
            .with_max_time(Duration::from_secs(60))
            .with_handler(async |_message: ConsumedMessage| {})
            .build()
            .unwrap();

        let restart = async {
            wait_until(Duration::from_secs(30), || {
                consumer.consumed_messages_count() == 1
            })
            .await;
            app.command("kafka:restart-consumers")
                .await
                .assert_successful();
        };
        let started = tokio::time::Instant::now();
        let (result, ()) = tokio::join!(consumer.consume(), restart);
        result.unwrap();
        assert!(started.elapsed() < Duration::from_secs(30));
    })
    .await;
}

#[laravel::test]
async fn kafka_consume_runs_a_named_consumer() {
    let Some(brokers) = brokers() else { return };
    let topic = unique("tickets");
    let handled = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&handled);
    let provider = KafkaServiceProvider::new().consumer("tickets", {
        let topic = topic.clone();
        move |consumer| {
            let kept = Arc::clone(&kept);
            consumer
                .subscribe(topic.as_str())
                .with_handler(move |message: ConsumedMessage| {
                    let kept = Arc::clone(&kept);
                    async move {
                        if message.body()["ticket"] == 2 {
                            return Err(laravel::Error::msg("ticket 2 is broken"));
                        }
                        kept.lock()
                            .unwrap()
                            .push(message.body()["ticket"].as_i64().unwrap());
                        Ok(())
                    }
                })
        }
    });
    let app = configure_with(&brokers, provider).create();

    app.scope(async || {
        for ticket in 1..=3 {
            Kafka::publish()
                .on_topic(&topic)
                .with_body_key("ticket", ticket)
                .send()
                .await
                .unwrap();
        }
    })
    .await;

    app.command(&format!(
        "kafka:consume --consumer=tickets --group-id={} --dlq={topic}-broken --stop-after-last-message",
        unique("support")
    ))
    .await
    .assert_successful()
    .assert_error_output_contains(&format!("Consuming `{topic}`"))
    .assert_error_output_contains(&format!("{topic} [0] @1 failed and went to `{topic}-broken`"))
    .assert_error_output_contains("Stopped after 3 messages.");

    assert_eq!(*handled.lock().unwrap(), [1, 3]);
    app.scope(async || {
        let dead = read_all(&format!("{topic}-broken")).await;
        assert_eq!(dead.len(), 1);
        assert_eq!(dead[0].body()["ticket"], 2);
    })
    .await;
}

#[laravel::test]
async fn kafka_consume_stops_gracefully_on_a_signal() {
    let Some(brokers) = brokers() else { return };
    let topic = unique("tickets");
    let provider = KafkaServiceProvider::new().consumer("tickets", {
        let topic = topic.clone();
        move |consumer| {
            consumer
                .subscribe(topic.as_str())
                .with_handler(async |_message: ConsumedMessage| {})
        }
    });
    let app = configure_with(&brokers, provider).create();

    for signal in [Signal::Interrupt, Signal::Terminate, Signal::Quit] {
        let started = tokio::time::Instant::now();
        app.command(&format!(
            "kafka:consume --consumer=tickets --group-id={}",
            unique("support")
        ))
        .sends_signal(signal)
        .await
        .assert_successful()
        .assert_error_output_contains("Stopped after 0 messages.");
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{signal:?} took too long"
        );
    }
}

fn secure(brokers: &str, protocol: SecurityProtocol) -> ApplicationBuilder {
    let mut envs = vec![
        ("KAFKA_BROKERS".to_owned(), brokers.to_owned()),
        ("KAFKA_OFFSET_RESET".to_owned(), "earliest".to_owned()),
        (
            "KAFKA_CONSUMER_DEFAULT_TIMEOUT".to_owned(),
            "1000".to_owned(),
        ),
        (
            "KAFKA_SECURITY_PROTOCOL".to_owned(),
            protocol.as_str().to_owned(),
        ),
    ];
    if protocol.uses_sasl() {
        envs.push((
            "KAFKA_USERNAME".to_owned(),
            std::env::var("LARAVEL_KAFKA_SASL_USERNAME").unwrap(),
        ));
        envs.push((
            "KAFKA_PASSWORD".to_owned(),
            std::env::var("LARAVEL_KAFKA_SASL_PASSWORD").unwrap(),
        ));
        envs.push((
            "KAFKA_MECHANISMS".to_owned(),
            std::env::var("LARAVEL_KAFKA_SASL_MECHANISM").unwrap(),
        ));
    }
    if protocol.uses_tls() {
        envs.push((
            "KAFKA_SSL_CA_LOCATION".to_owned(),
            std::env::var("LARAVEL_KAFKA_TLS_CA").unwrap(),
        ));
    }

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs(envs)
        .with_providers(|providers| {
            providers.add(KafkaServiceProvider::new());
        })
}

async fn round_trip() {
    let topic = unique("secure");
    let delivery = Kafka::publish()
        .on_topic(&topic)
        .with_body_key("secret", "shared")
        .send()
        .await
        .expect("the broker takes the message");
    assert!(delivery.is_confirmed());

    let received = read_all(&topic).await;
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].body()["secret"], "shared");
}

#[laravel::test]
async fn sasl_logs_in_with_the_configured_user() {
    let Some(brokers) = std::env::var("LARAVEL_KAFKA_SASL_BROKERS").ok() else {
        return;
    };
    secure(&brokers, SecurityProtocol::SaslPlaintext)
        .create()
        .scope(round_trip)
        .await;
}

#[laravel::test]
async fn a_wrong_password_is_refused() {
    let Some(brokers) = std::env::var("LARAVEL_KAFKA_SASL_BROKERS").ok() else {
        return;
    };
    secure(&brokers, SecurityProtocol::SaslPlaintext)
        .create()
        .scope(async || {
            let username = std::env::var("LARAVEL_KAFKA_SASL_USERNAME").unwrap();
            let mechanism = std::env::var("LARAVEL_KAFKA_SASL_MECHANISM").unwrap();
            let error = Kafka::publish()
                .on_topic(unique("secure"))
                .with_sasl(Sasl::new(username, "wrong-password", mechanism))
                .with_flush_retries(3)
                .with_body_key("a", 1)
                .send()
                .await
                .expect_err("the broker refuses the login");
            assert!(
                matches!(error, Error::Publish { .. } | Error::Timeout { .. }),
                "{error}"
            );
        })
        .await;
}

#[laravel::test]
async fn sasl_over_tls_logs_in_and_checks_the_certificate() {
    let Some(brokers) = std::env::var("LARAVEL_KAFKA_SASL_SSL_BROKERS").ok() else {
        return;
    };
    secure(&brokers, SecurityProtocol::SaslSsl)
        .create()
        .scope(round_trip)
        .await;
}

#[laravel::test]
async fn a_certificate_from_another_authority_is_refused() {
    let Some(brokers) = std::env::var("LARAVEL_KAFKA_SSL_BROKERS").ok() else {
        return;
    };
    let Some(other) = std::env::var("LARAVEL_KAFKA_OTHER_CA").ok() else {
        return;
    };
    secure(&brokers, SecurityProtocol::Ssl)
        .with_env("KAFKA_SSL_CA_LOCATION", other)
        .create()
        .scope(async || {
            let error = Kafka::publish()
                .on_topic(unique("secure"))
                .with_flush_retries(3)
                .with_body_key("a", 1)
                .send()
                .await
                .expect_err("the broker's certificate isn't trusted");
            assert!(
                matches!(error, Error::Publish { .. } | Error::Timeout { .. }),
                "{error}"
            );
        })
        .await;
}

#[laravel::test]
async fn tls_without_sasl_works() {
    let Some(brokers) = std::env::var("LARAVEL_KAFKA_SSL_BROKERS").ok() else {
        return;
    };
    secure(&brokers, SecurityProtocol::Ssl)
        .create()
        .scope(round_trip)
        .await;
}
