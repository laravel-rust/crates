//! The `kafka:consume` and `kafka:restart-consumers` commands.

use std::time::Duration;

use laravel::config::cache::StoreConfig;
use laravel::console::{Console, command};

use crate::client::Client;
use crate::config::SecurityProtocol;
use crate::consumer::{ConsumerBuilder, Outcome, Processed, RESTART_KEY};
use crate::error::Error;
use crate::serializer::{JsonDeserializer, RawDeserializer};

/// How long the restart signal is kept.
const KEPT_FOR: Duration = Duration::from_secs(10 * 365 * 24 * 60 * 60);

/// Run a named Kafka consumer until it is stopped.
///
/// Ctrl+C, SIGTERM and SIGQUIT stop it once the message being handled is finished, as do
/// `kafka:restart-consumers`, `--max-messages` and `--max-time`.
#[allow(clippy::too_many_arguments)]
#[command("kafka:consume", long_running, with_ticks)]
pub async fn consume(
    /// The consumer to run, as named with `KafkaServiceProvider::consumer`
    #[arg(long, value_name = "NAME")]
    consumer: String,
    /// The topics to subscribe to instead of the consumer's own, separated by commas
    #[arg(long, value_delimiter = ',', value_name = "TOPICS")]
    topics: Vec<String>,
    /// The consumer group, instead of the consumer's own or KAFKA_CONSUMER_GROUP_ID
    #[arg(long, alias = "groupId", value_name = "GROUP")]
    group_id: Option<String>,
    /// Commit once every this many messages, instead of after each one
    #[arg(long, value_name = "COUNT")]
    commit: Option<usize>,
    /// Send failed messages to this topic
    #[arg(long, value_name = "TOPIC")]
    dlq: Option<String>,
    /// Stop after this many messages
    #[arg(
        long,
        alias = "maxMessage",
        alias = "maxMessages",
        value_name = "COUNT"
    )]
    max_messages: Option<u64>,
    /// Stop after this many seconds
    #[arg(long, alias = "maxTime", value_name = "SECONDS")]
    max_time: Option<u64>,
    /// PLAINTEXT, SSL, SASL_PLAINTEXT or SASL_SSL, instead of KAFKA_SECURITY_PROTOCOL
    #[arg(long, alias = "securityProtocol", value_name = "PROTOCOL")]
    security_protocol: Option<String>,
    /// Read bodies as json (the default) or raw
    #[arg(long, value_name = "NAME")]
    deserializer: Option<String>,
    /// Stop once every assigned partition has been read to its end
    #[arg(long)]
    stop_after_last_message: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    let client = Client::current()?;
    let define = client
        .definition(&consumer)
        .ok_or_else(|| Error::UnknownConsumer {
            name: consumer.clone(),
            known: client.consumer_names(),
        })?;

    let mut builder = define(ConsumerBuilder::new(Some(client)));
    if !topics.is_empty() {
        builder = builder.replace_topics(topics);
    }
    if let Some(group_id) = group_id {
        builder = builder.with_consumer_group_id(group_id);
    }
    if let Some(size) = commit {
        builder = builder.with_commit_batch_size(size);
    }
    if let Some(dlq) = dlq {
        builder = builder.with_dlq_topic(dlq);
    }
    if let Some(max) = max_messages {
        builder = builder.with_max_messages(max);
    }
    if let Some(seconds) = max_time {
        builder = builder.with_max_time(Duration::from_secs(seconds));
    }
    if let Some(protocol) = security_protocol {
        let protocol = protocol
            .parse::<SecurityProtocol>()
            .map_err(|error| laravel::abort_with(422, format!("--security-protocol: {error}")))?;
        builder = builder.with_security_protocol(protocol);
    }
    match deserializer
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None => {}
        Some("json") => builder = builder.using_deserializer(JsonDeserializer),
        Some("raw") => builder = builder.using_deserializer(RawDeserializer),
        Some(other) => {
            return Err(laravel::abort_with(
                422,
                format!("--deserializer: `{other}` is neither json nor raw"),
            ));
        }
    }
    if stop_after_last_message {
        builder = builder.stop_after_last_message();
    }

    let consumer = builder.build()?;
    let mut processed = consumer.observe();
    let shutdown = console.trap_shutdown()?;
    #[cfg(unix)]
    {
        let consumer = consumer.clone();
        console.trap(laravel::console::Signal::Quit, move |_| {
            consumer.stop_consuming()
        })?;
    }

    let reads: Vec<String> = if consumer.topics().is_empty() {
        consumer
            .assignment()
            .iter()
            .map(|partition| format!("`{}` [{}]", partition.topic(), partition.partition()))
            .collect()
    } else {
        consumer
            .topics()
            .iter()
            .map(|topic| format!("`{topic}`"))
            .collect()
    };
    console.info(format!(
        "Consuming {} as group `{}`. Press Ctrl+C to stop.",
        reads.join(", "),
        consumer.group_id(),
    ));

    let run = consumer.consume_until(shutdown.wait());
    tokio::pin!(run);
    let result = loop {
        tokio::select! {
            result = &mut run => break result,
            Some(message) = processed.recv() => report(&message, console),
        }
    };
    while let Ok(message) = processed.try_recv() {
        report(&message, console);
    }

    result?;
    console.info(format!(
        "Stopped after {} messages.",
        consumer.consumed_messages_count()
    ));
    Ok(())
}

/// One line for each message: where it came from, how it ended, and how long it took.
fn report(processed: &Processed, console: &mut Console) {
    if console.is_quiet() {
        return;
    }
    let place = format!(
        "{} [{}] @{}",
        processed.topic, processed.partition, processed.offset
    );
    let took = format!("{}ms", processed.duration.as_millis());
    match &processed.outcome {
        Outcome::Handled => console.success(format!("{place}  {took}")),
        Outcome::Skipped(error) => {
            console.error(format!("{place} failed and was skipped  {took}\n{error}"));
        }
        Outcome::SentToDlq { topic, error } => console.warn(format!(
            "{place} failed and went to `{topic}`  {took}\n{error}"
        )),
    }
}

/// Stop every Kafka consumer after its current message.
///
/// Your process monitor then starts them again, with the new code.
#[command("kafka:restart-consumers")]
pub async fn restart_consumers(console: &mut Console) -> laravel::Result<()> {
    let client = Client::current()?;
    let config = laravel::config();
    let store = client
        .config()
        .cache_store
        .clone()
        .unwrap_or_else(|| config.cache.default.clone());

    match config.cache.stores.get(&store) {
        Some(StoreConfig::Discard) => {
            return Err(laravel::abort_with(
                500,
                format!(
                    "the cache store `{store}` keeps nothing, so no consumer would see the signal; set KAFKA_CACHE_STORE or CACHE_STORE to a shared store, such as `database` or `redis`"
                ),
            ));
        }
        Some(StoreConfig::Memory) => console.warn(format!(
            "The cache store `{store}` only reaches this process. Set KAFKA_CACHE_STORE or CACHE_STORE to a shared store, such as `database`."
        )),
        _ => {}
    }

    laravel::cache::store(&store)?
        .put(RESTART_KEY, laravel::str::uuid7().to_string(), KEPT_FOR)
        .await?;

    console.success("Kafka consumers restart signal sent.");
    Ok(())
}
