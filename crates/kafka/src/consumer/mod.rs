//! Consuming messages.

mod handler;

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use laravel::context::Context;
use rdkafka::ClientContext;
use rdkafka::config::ClientConfig;
use rdkafka::consumer::{BaseConsumer, CommitMode, Consumer, Rebalance, StreamConsumer};
use rdkafka::error::{KafkaError, RDKafkaErrorCode};
use rdkafka::message::{Headers as _, Message as _};
use rdkafka::topic_partition_list::TopicPartitionList;
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tracing::Instrument;

use self::handler::{
    AssignmentCallback, Chain, ConsumerCallback, ErasedHandler, ErasedMiddleware, Predicate,
    StopCallback, erase_callback, erase_handler, erase_middleware, erase_stop_callback,
};
pub use self::handler::{Handler, Middleware, Next, WithConsumer};
use crate::client::{Client, Outgoing};
use crate::config::{
    Connection, OffsetReset, RebalanceStrategy, Sasl, SecurityProtocol, applies_to_consumers,
};
use crate::dlq::{self, ContextAwareError};
use crate::error::Error;
use crate::events;
use crate::message::{ConsumedMessage, Headers, Message, Offset, TopicPartition};
use crate::serializer::{JsonDeserializer, JsonSerializer, MessageDeserializer};

/// The cache key `kafka:restart-consumers` changes to stop every consumer.
pub(crate) const RESTART_KEY: &str = "laravel-kafka:consumer:restart";

/// How often a consumer looks for the restart signal.
const RESTART_INTERVAL: Duration = Duration::from_secs(1);

/// How long a commit is retried after an error that may pass, such as a rebalance.
const COMMIT_RETRY_WAIT: Duration = Duration::from_millis(250);

/// The topics a consumer subscribes to: one, or several.
pub trait IntoTopics {
    /// The topics' names.
    fn into_topics(self) -> Vec<String>;
}

impl IntoTopics for &str {
    fn into_topics(self) -> Vec<String> {
        vec![self.to_owned()]
    }
}

impl IntoTopics for String {
    fn into_topics(self) -> Vec<String> {
        vec![self]
    }
}

impl IntoTopics for &String {
    fn into_topics(self) -> Vec<String> {
        vec![self.clone()]
    }
}

impl<T: Into<String>> IntoTopics for Vec<T> {
    fn into_topics(self) -> Vec<String> {
        self.into_iter().map(Into::into).collect()
    }
}

impl<T: Into<String>, const N: usize> IntoTopics for [T; N] {
    fn into_topics(self) -> Vec<String> {
        self.into_iter().map(Into::into).collect()
    }
}

impl<T: Clone + Into<String>> IntoTopics for &[T] {
    fn into_topics(self) -> Vec<String> {
        self.iter().cloned().map(Into::into).collect()
    }
}

/// Where the dead letter queue goes.
#[derive(Clone, Debug)]
enum Dlq {
    /// `<first topic>-dlq`.
    Default,
    Named(String),
}

/// Everything a consumer is built from.
#[derive(Clone)]
pub(crate) struct Settings {
    topics: Vec<String>,
    group_id: Option<String>,
    connection: Connection,
    options: BTreeMap<String, String>,
    commit_batch_size: usize,
    auto_commit: Option<bool>,
    middlewares: Vec<ErasedMiddleware>,
    deserializer: Arc<dyn MessageDeserializer>,
    max_messages: Option<u64>,
    max_time: Option<Duration>,
    max_commit_retries: u32,
    dlq: Option<Dlq>,
    stop_after_last_message: bool,
    stop_on_failure: Option<Predicate>,
    retries: u32,
    retry_backoff: Duration,
    retry_when: Option<Predicate>,
    before: Vec<ConsumerCallback>,
    after: Vec<ConsumerCallback>,
    on_stop: Option<StopCallback>,
    assignment: Vec<TopicPartition>,
    on_assignment: Option<AssignmentCallback>,
    offset_reset: Option<OffsetReset>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            topics: Vec::new(),
            group_id: None,
            connection: Connection::default(),
            options: BTreeMap::new(),
            commit_batch_size: 1,
            auto_commit: None,
            middlewares: Vec::new(),
            deserializer: Arc::new(JsonDeserializer),
            max_messages: None,
            max_time: None,
            max_commit_retries: 6,
            dlq: None,
            stop_after_last_message: false,
            stop_on_failure: None,
            retries: 0,
            retry_backoff: Duration::ZERO,
            retry_when: None,
            before: Vec::new(),
            after: Vec::new(),
            on_stop: None,
            assignment: Vec::new(),
            on_assignment: None,
            offset_reset: None,
        }
    }
}

/// Builds a consumer. [`Kafka::consumer`](crate::Kafka::consumer) makes one.
///
/// ```no_run
/// use laravel_kafka::{ConsumedMessage, Kafka};
///
/// async fn handle_order(message: ConsumedMessage) -> laravel::Result<()> {
///     tracing::info!(order = %message.body()["id"], "order received");
///     Ok(())
/// }
///
/// # async fn example() -> Result<(), laravel_kafka::Error> {
/// let consumer = Kafka::consumer()
///     .subscribe("orders")
///     .with_consumer_group_id("billing")
///     .with_dlq()
///     .with_handler(handle_order)
///     .build()?;
///
/// consumer.consume().await?;
/// # Ok(())
/// # }
/// ```
#[must_use = "a consumer does nothing until it is built and consumes"]
pub struct ConsumerBuilder {
    client: Option<Client>,
    settings: Settings,
    handler: Option<ErasedHandler>,
}

impl fmt::Debug for ConsumerBuilder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConsumerBuilder")
            .field("topics", &self.settings.topics)
            .field("group_id", &self.settings.group_id)
            .field("options", &self.settings.options)
            .finish_non_exhaustive()
    }
}

impl ConsumerBuilder {
    pub(crate) fn new(client: Option<Client>) -> Self {
        Self {
            client,
            settings: Settings::default(),
            handler: None,
        }
    }

    /// Subscribe to one topic or several. A name that starts with `^` is a regular expression,
    /// and matches topics as they are created.
    pub fn subscribe(mut self, topics: impl IntoTopics) -> Self {
        for topic in topics.into_topics() {
            if !self.settings.topics.contains(&topic) {
                self.settings.topics.push(topic);
            }
        }
        self
    }

    /// Consume from other brokers than `KAFKA_BROKERS`, separated by commas.
    pub fn with_brokers(mut self, brokers: impl Into<String>) -> Self {
        self.settings.connection.brokers = Some(brokers.into());
        self
    }

    /// The consumer group, instead of `KAFKA_CONSUMER_GROUP_ID`. Consumers of a group share
    /// the partitions of their topics.
    pub fn with_consumer_group_id(mut self, group_id: impl Into<String>) -> Self {
        self.settings.group_id = Some(group_id.into());
        self
    }

    /// With auto commit, commit once every `size` messages instead of after each one.
    pub fn with_commit_batch_size(mut self, size: usize) -> Self {
        self.settings.commit_batch_size = size.max(1);
        self
    }

    /// The handler every message goes to. See [`Handler`].
    pub fn with_handler<H: Handler<Args>, Args: 'static>(mut self, handler: H) -> Self {
        self.handler = Some(erase_handler(handler));
        self
    }

    /// Read bodies with another deserializer than [`JsonDeserializer`].
    pub fn using_deserializer(mut self, deserializer: impl MessageDeserializer) -> Self {
        self.settings.deserializer = Arc::new(deserializer);
        self
    }

    /// Stop after this many messages.
    pub fn with_max_messages(mut self, max: u64) -> Self {
        self.settings.max_messages = Some(max);
        self
    }

    /// Stop after this long. The message being handled is finished first.
    pub fn with_max_time(mut self, max: Duration) -> Self {
        self.settings.max_time = Some(max);
        self
    }

    /// How many times a commit is tried again when the broker answers that it can't commit
    /// right now, as during a rebalance. The default is 6.
    pub fn with_max_commit_retries(mut self, retries: u32) -> Self {
        self.settings.max_commit_retries = retries;
        self
    }

    /// Send failed messages to the dead letter queue `<first topic>-dlq`.
    pub fn with_dlq(mut self) -> Self {
        self.settings.dlq = Some(Dlq::Default);
        self
    }

    /// Send failed messages to this dead letter queue.
    pub fn with_dlq_topic(mut self, topic: impl Into<String>) -> Self {
        self.settings.dlq = Some(Dlq::Named(topic.into()));
        self
    }

    /// Log in with these credentials instead of `KAFKA_USERNAME` and `KAFKA_PASSWORD`. A
    /// protocol without SASL becomes `SASL_PLAINTEXT`, or `SASL_SSL` over TLS.
    pub fn with_sasl(mut self, sasl: Sasl) -> Self {
        if let Some(client) = &self.client {
            self.settings.connection.sasl(sasl, client.config());
        } else {
            self.settings.connection.sasl = Some(sasl);
        }
        self
    }

    /// Use this security protocol instead of `KAFKA_SECURITY_PROTOCOL`.
    pub fn with_security_protocol(mut self, protocol: SecurityProtocol) -> Self {
        self.settings.connection.security_protocol = Some(protocol);
        self
    }

    /// Add a middleware. Middlewares run in the order they are added. See [`Middleware`].
    pub fn with_middleware(mut self, middleware: impl Middleware) -> Self {
        self.settings.middlewares.push(erase_middleware(middleware));
        self
    }

    /// Commit the offset of each message once it is handled, or leave committing to the
    /// handler. The default is `KAFKA_AUTO_COMMIT`.
    pub fn with_auto_commit(mut self, auto_commit: bool) -> Self {
        self.settings.auto_commit = Some(auto_commit);
        self
    }

    /// Leave committing to the handler, through [`MessageConsumer::commit`].
    pub fn with_manual_commit(self) -> Self {
        self.with_auto_commit(false)
    }

    /// How the group shares out partitions.
    pub fn with_rebalance_strategy(self, strategy: RebalanceStrategy) -> Self {
        self.with_option("partition.assignment.strategy", strategy.as_str())
    }

    /// Where the group starts reading a partition it has no committed offset for, instead
    /// of `KAFKA_OFFSET_RESET`.
    pub fn with_offset_reset(mut self, reset: OffsetReset) -> Self {
        self.settings.offset_reset = Some(reset);
        self
    }

    /// Set a librdkafka option for this consumer, such as `session.timeout.ms`.
    pub fn with_option(mut self, name: impl Into<String>, value: impl ToString) -> Self {
        self.settings.options.insert(name.into(), value.to_string());
        self
    }

    /// Set several librdkafka options.
    pub fn with_options<K: Into<String>, V: ToString>(
        mut self,
        options: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        for (name, value) in options {
            self = self.with_option(name, value);
        }
        self
    }

    /// Stop once every assigned partition has been read to its end. librdkafka's
    /// `enable.partition.eof` is turned on for it. A consumer that never gets a partition, such
    /// as one subscribed to a topic that doesn't exist, keeps waiting, so give it
    /// [`with_max_time`](Self::with_max_time) too where that can happen.
    pub fn stop_after_last_message(mut self) -> Self {
        self.settings.stop_after_last_message = true;
        self
    }

    /// Stop when a message fails and there is no dead letter queue for it. The consumer
    /// returns [`Error::StoppedOnFailure`], and the message is read again when a consumer of
    /// the group starts.
    pub fn stop_on_failure(mut self) -> Self {
        self.settings.stop_on_failure = Some(Arc::new(|_| true));
        self
    }

    /// Stop when a message fails with an error for which `when` returns `true`. Other
    /// failed messages are skipped.
    pub fn stop_on_failure_when(
        mut self,
        when: impl Fn(&laravel::Error) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.settings.stop_on_failure = Some(Arc::new(when));
        self
    }

    /// Call the handler again when it fails, up to `times` more times, waiting `backoff`
    /// before each try.
    pub fn retry_failed_messages(mut self, times: u32, backoff: Duration) -> Self {
        self.settings.retries = times;
        self.settings.retry_backoff = backoff;
        self.settings.retry_when = None;
        self
    }

    /// Retry failed messages as [`retry_failed_messages`](Self::retry_failed_messages) does,
    /// but only while `when` returns `true` for the error.
    pub fn retry_failed_messages_when(
        mut self,
        times: u32,
        backoff: Duration,
        when: impl Fn(&laravel::Error) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.settings.retries = times;
        self.settings.retry_backoff = backoff;
        self.settings.retry_when = Some(Arc::new(when));
        self
    }

    /// Run a callback before the consumer waits for each message.
    pub fn before_consuming<C, F>(mut self, callback: C) -> Self
    where
        C: Fn(MessageConsumer) -> F + Send + Sync + 'static,
        F: Future<Output = ()> + Send,
    {
        self.settings.before.push(erase_callback(callback));
        self
    }

    /// Run a callback after each message, or after each wait that brought none.
    pub fn after_consuming<C, F>(mut self, callback: C) -> Self
    where
        C: Fn(MessageConsumer) -> F + Send + Sync + 'static,
        F: Future<Output = ()> + Send,
    {
        self.settings.after.push(erase_callback(callback));
        self
    }

    /// Run a callback when the consumer stops without an error.
    pub fn on_stop_consuming<C, F>(mut self, callback: C) -> Self
    where
        C: Fn() -> F + Send + Sync + 'static,
        F: Future<Output = ()> + Send,
    {
        self.settings.on_stop = Some(erase_stop_callback(callback));
        self
    }

    /// Read these partitions instead of joining the group's share-out of the topics. Each
    /// partition starts at its [`Offset`].
    pub fn assign_partitions(
        mut self,
        partitions: impl IntoIterator<Item = TopicPartition>,
    ) -> Self {
        self.settings.assignment = partitions.into_iter().collect();
        self
    }

    /// Call `callback` with the partitions the group gives this consumer, each time it gives
    /// them.
    pub fn with_partition_assignment_callback(
        mut self,
        callback: impl Fn(&[TopicPartition]) + Send + Sync + 'static,
    ) -> Self {
        self.settings.on_assignment = Some(Arc::new(callback));
        self
    }

    /// The topics so far.
    pub fn topics(&self) -> &[String] {
        &self.settings.topics
    }

    /// Subscribe to these topics instead of the ones so far.
    pub(crate) fn replace_topics(mut self, topics: Vec<String>) -> Self {
        self.settings.topics.clear();
        self.subscribe(topics)
    }

    /// Build the consumer. It connects when it starts consuming.
    ///
    /// # Errors
    ///
    /// Fails without the provider, without a handler, without topics or partitions, and with
    /// a default dead letter queue but no topic to name it after.
    pub fn build(self) -> Result<MessageConsumer, Error> {
        let client = self.client.ok_or(Error::NotRegistered)?;
        let handler = self.handler.ok_or(Error::NoHandler)?;
        if self.settings.topics.is_empty() && self.settings.assignment.is_empty() {
            return Err(Error::NoTopics);
        }

        let dlq = match &self.settings.dlq {
            None => None,
            Some(Dlq::Named(topic)) => Some(topic.clone()),
            Some(Dlq::Default) => {
                let first = self
                    .settings
                    .topics
                    .first()
                    .cloned()
                    .or_else(|| {
                        self.settings
                            .assignment
                            .first()
                            .map(|partition| partition.topic().to_owned())
                    })
                    .ok_or(Error::NoDlqTopic)?;
                Some(format!("{first}-dlq"))
            }
        };

        let config = client.config();
        let group_id = self
            .settings
            .group_id
            .clone()
            .unwrap_or_else(|| config.consumer_group_id.clone());
        let auto_commit = self.settings.auto_commit.unwrap_or(config.auto_commit);
        let chain = Arc::new(Chain {
            middlewares: self.settings.middlewares.clone(),
            handler,
        });
        let (stop, _) = watch::channel(false);

        Ok(MessageConsumer(Arc::new(Shared {
            client,
            settings: self.settings,
            group_id,
            auto_commit,
            dlq,
            chain,
            stop,
            consuming: AtomicBool::new(false),
            faked: AtomicBool::new(false),
            consumed: AtomicU64::new(0),
            native: Mutex::new(None),
            observer: Mutex::new(None),
        })))
    }
}

/// What happened to one message, for `kafka:consume`'s output.
#[derive(Debug, Clone)]
pub(crate) struct Processed {
    pub(crate) topic: String,
    pub(crate) partition: i32,
    pub(crate) offset: i64,
    pub(crate) outcome: Outcome,
    pub(crate) duration: Duration,
}

#[derive(Debug, Clone)]
pub(crate) enum Outcome {
    Handled,
    Skipped(String),
    SentToDlq { topic: String, error: String },
}

type Native = StreamConsumer<KafkaContext>;

struct Shared {
    client: Client,
    settings: Settings,
    group_id: String,
    auto_commit: bool,
    dlq: Option<String>,
    chain: Arc<Chain>,
    stop: watch::Sender<bool>,
    consuming: AtomicBool,
    faked: AtomicBool,
    consumed: AtomicU64,
    native: Mutex<Option<Arc<Native>>>,
    observer: Mutex<Option<mpsc::UnboundedSender<Processed>>>,
}

/// A consumer, ready to consume. Handlers can take it as their second argument to commit or
/// to stop.
///
/// It is cheap to clone, and every clone is the same consumer.
#[derive(Clone)]
pub struct MessageConsumer(Arc<Shared>);

impl fmt::Debug for MessageConsumer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MessageConsumer")
            .field("topics", &self.0.settings.topics)
            .field("group_id", &self.0.group_id)
            .field("consumed", &self.consumed_messages_count())
            .finish_non_exhaustive()
    }
}

/// Clears the consuming flag when consuming ends, however it ends.
struct Consuming<'a>(&'a Shared);

impl Drop for Consuming<'_> {
    fn drop(&mut self) {
        self.0.consuming.store(false, Ordering::SeqCst);
        self.0.faked.store(false, Ordering::SeqCst);
    }
}

impl MessageConsumer {
    /// The topics it subscribes to.
    #[must_use]
    pub fn topics(&self) -> &[String] {
        &self.0.settings.topics
    }

    /// Its consumer group.
    #[must_use]
    pub fn group_id(&self) -> &str {
        &self.0.group_id
    }

    /// The partitions it reads instead of subscribing, from
    /// [`assign_partitions`](ConsumerBuilder::assign_partitions).
    #[must_use]
    pub fn assignment(&self) -> &[TopicPartition] {
        &self.0.settings.assignment
    }

    /// The dead letter queue's topic, when it has one.
    #[must_use]
    pub fn dlq_topic(&self) -> Option<&str> {
        self.0.dlq.as_deref()
    }

    /// Consume until a reason to stop: [`stop_consuming`](Self::stop_consuming), the maximum
    /// number of messages or time, the end of the partitions with
    /// [`stop_after_last_message`](ConsumerBuilder::stop_after_last_message), `kafka:restart-consumers`,
    /// or a failure that stops it. The message being handled is always finished first.
    ///
    /// While a [fake](crate::KafkaFake) is active, the consumer handles the messages the fake
    /// was given for its topics instead, and returns.
    ///
    /// # Errors
    ///
    /// Fails when librdkafka refuses the settings, when the brokers refuse the consumer, when
    /// a commit fails, when a failed message can't be sent to the dead letter queue, and when
    /// a message stops the consumer.
    pub async fn consume(&self) -> Result<(), Error> {
        let shared = &*self.0;
        if shared.consuming.swap(true, Ordering::SeqCst) {
            return Err(Error::AlreadyConsuming);
        }
        let _consuming = Consuming(shared);
        shared.stop.send_replace(false);

        let result = match shared.client.recorder() {
            Some(recorder) => {
                shared.faked.store(true, Ordering::SeqCst);
                self.consume_fake(recorder.to_consume()).await
            }
            None => self.consume_kafka().await,
        };

        if result.is_ok()
            && let Some(on_stop) = &shared.settings.on_stop
        {
            on_stop().await;
        }

        result
    }

    /// Consume as [`consume`](Self::consume) does, and stop gracefully when `signal`
    /// completes, such as when a command's [`Shutdown`](laravel::console::Shutdown) is
    /// requested.
    ///
    /// # Errors
    ///
    /// Fails as [`consume`](Self::consume) does.
    pub async fn consume_until(
        &self,
        signal: impl Future<Output = ()> + Send,
    ) -> Result<(), Error> {
        let consume = self.consume();
        tokio::pin!(consume);
        tokio::pin!(signal);

        tokio::select! {
            result = &mut consume => return result,
            () = &mut signal => self.stop_consuming(),
        }

        consume.await
    }

    /// Stop once the message being handled is finished.
    pub fn stop_consuming(&self) {
        self.0.stop.send_replace(true);
    }

    /// How many messages it has received so far.
    #[must_use]
    pub fn consumed_messages_count(&self) -> u64 {
        self.0.consumed.load(Ordering::SeqCst)
    }

    /// The partitions the group gives it at the moment. Empty before it has joined the
    /// group, and while faked.
    #[must_use]
    pub fn assigned_partitions(&self) -> Vec<TopicPartition> {
        self.native()
            .and_then(|native| native.assignment().ok())
            .map(|assignment| topic_partitions(&assignment))
            .unwrap_or_default()
    }

    /// Commit a message's offset, waiting for the broker. The group resumes after it.
    ///
    /// # Errors
    ///
    /// Fails when the consumer isn't consuming, and when the broker refuses the commit.
    pub async fn commit(&self, message: &ConsumedMessage) -> Result<(), Error> {
        let Some(native) = self.native() else {
            return self.not_consuming();
        };
        let offsets = next_offset(message)?;
        let retries = self.0.settings.max_commit_retries;
        commit_with_retries(native, Some(offsets), CommitMode::Sync, retries).await
    }

    /// Commit a message's offset without waiting for the broker.
    ///
    /// # Errors
    ///
    /// Fails when the consumer isn't consuming.
    pub fn commit_async(&self, message: &ConsumedMessage) -> Result<(), Error> {
        let Some(native) = self.native() else {
            return self.not_consuming();
        };
        let offsets = next_offset(message)?;
        ignore_no_offset(native.commit(&offsets, CommitMode::Async))
    }

    /// Commit the offsets of everything consumed so far, in every assigned partition,
    /// waiting for the broker.
    ///
    /// # Errors
    ///
    /// Fails when the consumer isn't consuming, and when the broker refuses the commit.
    pub async fn commit_assignment(&self) -> Result<(), Error> {
        let Some(native) = self.native() else {
            return self.not_consuming();
        };
        let retries = self.0.settings.max_commit_retries;
        commit_with_retries(native, None, CommitMode::Sync, retries).await
    }

    /// Commit the offsets of everything consumed so far without waiting for the broker.
    ///
    /// # Errors
    ///
    /// Fails when the consumer isn't consuming.
    pub fn commit_assignment_async(&self) -> Result<(), Error> {
        let Some(native) = self.native() else {
            return self.not_consuming();
        };
        ignore_no_offset(native.commit_consumer_state(CommitMode::Async))
    }

    /// Have each processed message reported, for `kafka:consume`.
    pub(crate) fn observe(&self) -> mpsc::UnboundedReceiver<Processed> {
        let (sender, receiver) = mpsc::unbounded_channel();
        *self
            .0
            .observer
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(sender);
        receiver
    }

    fn native(&self) -> Option<Arc<Native>> {
        self.0
            .native
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// A commit without a consumer: fine while faked, an error otherwise.
    fn not_consuming(&self) -> Result<(), Error> {
        if self.0.faked.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(Error::NotConsuming)
        }
    }

    fn stop_requested(&self) -> bool {
        *self.0.stop.borrow()
    }

    fn reached_max_messages(&self) -> bool {
        self.0
            .settings
            .max_messages
            .is_some_and(|max| self.consumed_messages_count() >= max)
    }

    async fn run_callbacks(&self, callbacks: &[ConsumerCallback]) {
        for callback in callbacks {
            callback(self.clone()).await;
        }
    }

    /// The librdkafka options of the consumer.
    fn options(&self) -> BTreeMap<String, String> {
        let shared = &*self.0;
        let settings = &shared.settings;
        let config = shared.client.config();
        let mut options = settings.connection.options(config);
        let mut set = |name: &str, value: &str| {
            options.insert(name.to_owned(), value.to_owned());
        };

        set("group.id", &shared.group_id);
        set(
            "auto.offset.reset",
            settings
                .offset_reset
                .unwrap_or(config.offset_reset)
                .as_option(),
        );
        if settings.stop_after_last_message {
            set("enable.partition.eof", "true");
        }

        for (name, value) in config.options.iter().chain(&settings.options) {
            if applies_to_consumers(name) {
                options.insert(name.clone(), value.clone());
            }
        }

        // The commit mode decides these two. With auto commit, an offset is stored once its
        // message is handled, and librdkafka commits stored offsets in the background too.
        options.insert(
            "enable.auto.commit".to_owned(),
            shared.auto_commit.to_string(),
        );
        if shared.auto_commit {
            options.insert("enable.auto.offset.store".to_owned(), "false".to_owned());
        }

        options
    }

    async fn consume_kafka(&self) -> Result<(), Error> {
        let shared = &*self.0;
        let settings = &shared.settings;

        let mut config = ClientConfig::new();
        for (name, value) in self.options() {
            config.set(name, value);
        }
        let context = KafkaContext {
            on_assignment: settings.on_assignment.clone(),
        };
        let native: Native = config.create_with_context(context).map_err(Error::Client)?;
        let native = Arc::new(native);

        if settings.assignment.is_empty() {
            let topics: Vec<&str> = settings.topics.iter().map(String::as_str).collect();
            native.subscribe(&topics).map_err(Error::Consume)?;
        } else {
            native
                .assign(&partition_list(&settings.assignment)?)
                .map_err(Error::Consume)?;
        }
        *shared.native.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&native));

        let mut uncommitted = 0;
        let result = self.poll(&native, &mut uncommitted).await;

        if shared.auto_commit && uncommitted > 0 {
            let retries = settings.max_commit_retries;
            if let Err(error) =
                commit_with_retries(Arc::clone(&native), None, CommitMode::Sync, retries).await
            {
                tracing::warn!(%error, "the last offsets couldn't be committed when the Kafka consumer stopped");
            }
        }

        shared
            .native
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        close(native).await;

        result
    }

    async fn poll(&self, native: &Arc<Native>, uncommitted: &mut usize) -> Result<(), Error> {
        let shared = &*self.0;
        let settings = &shared.settings;
        let wait = shared.client.config().consumer_timeout;
        let deadline = settings.max_time.map(|max| Instant::now() + max);
        let mut stop = shared.stop.subscribe();
        let mut restart = Restart::watch(shared.client.config().cache_store.clone()).await;
        let mut eof = Eof::default();

        loop {
            if self.stop_requested()
                || self.reached_max_messages()
                || deadline.is_some_and(|deadline| Instant::now() >= deadline)
            {
                return Ok(());
            }

            self.run_callbacks(&settings.before).await;

            let polled = tokio::select! {
                biased;
                Ok(()) = stop.changed() => None,
                () = sleep_until(deadline) => None,
                received = tokio::time::timeout(wait, native.recv()) => Some(match received {
                    Err(_) => Polled::Timeout,
                    Ok(Ok(message)) => Polled::Message(Box::new(consumed(&message))),
                    Ok(Err(error)) => Polled::Error(error),
                }),
            };

            if settings.stop_after_last_message {
                eof.follow(assigned(native));
            }

            match polled {
                None | Some(Polled::Timeout) => {}
                Some(Polled::Message(message)) => {
                    eof.received(message.partition());
                    self.0.consumed.fetch_add(1, Ordering::SeqCst);
                    self.process(*message, Some(native), uncommitted).await?;
                }
                Some(Polled::Error(KafkaError::PartitionEOF(partition))) => {
                    // Only the end of every partition stops it: a wait without a message may
                    // just be a slow fetch after a rebalance.
                    if settings.stop_after_last_message
                        && eof.reached(partition)
                        && self.read_to_the_end(native).await
                    {
                        self.stop_consuming();
                    }
                }
                Some(Polled::Error(error)) if passes(&error) => {
                    tracing::debug!(%error, "the Kafka consumer goes on after an error");
                }
                Some(Polled::Error(error)) => return Err(Error::Consume(error)),
            }

            self.run_callbacks(&settings.after).await;

            if restart.requested().await {
                tracing::info!("the Kafka consumer stops for kafka:restart-consumers");
                return Ok(());
            }
        }
    }

    /// Whether every assigned partition has been read to its end. With one topic, the end of
    /// each partition said so. With several, the end of partition 0 may be the end of either
    /// topic's, so the brokers are asked.
    async fn read_to_the_end(&self, native: &Arc<Native>) -> bool {
        let assigned = assigned(native);
        let topics: HashSet<&str> = assigned.iter().map(|(topic, _)| topic.as_str()).collect();
        if topics.len() <= 1 {
            return true;
        }

        let native = Arc::clone(native);
        tokio::task::spawn_blocking(move || {
            let Ok(positions) = native.position() else {
                return false;
            };
            assigned.iter().all(|(topic, partition)| {
                let Ok((low, high)) =
                    native.fetch_watermarks(topic, *partition, Duration::from_secs(5))
                else {
                    return false;
                };
                match positions
                    .find_partition(topic, *partition)
                    .map(|element| element.offset())
                {
                    Some(rdkafka::Offset::Offset(position)) => position >= high,
                    _ => low == high,
                }
            })
        })
        .await
        .unwrap_or(false)
    }

    async fn consume_fake(&self, messages: Vec<ConsumedMessage>) -> Result<(), Error> {
        let settings = &self.0.settings;
        let deadline = settings.max_time.map(|max| Instant::now() + max);
        let subscribed: Vec<&str> = settings
            .topics
            .iter()
            .map(String::as_str)
            .chain(settings.assignment.iter().map(TopicPartition::topic))
            .collect();
        let mut uncommitted = 0;

        for message in messages {
            if self.stop_requested()
                || self.reached_max_messages()
                || deadline.is_some_and(|deadline| Instant::now() >= deadline)
            {
                break;
            }
            if !subscribed
                .iter()
                .any(|topic| *topic == message.topic() || topic.starts_with('^'))
            {
                continue;
            }

            self.run_callbacks(&settings.before).await;
            self.0.consumed.fetch_add(1, Ordering::SeqCst);
            self.process(message, None, &mut uncommitted).await?;
            self.run_callbacks(&settings.after).await;
        }

        Ok(())
    }

    /// Hand one message to the middlewares and the handler, deal with a failure, and commit.
    async fn process(
        &self,
        mut message: ConsumedMessage,
        native: Option<&Arc<Native>>,
        uncommitted: &mut usize,
    ) -> Result<(), Error> {
        let shared = &*self.0;
        let started = Instant::now();
        message.identify(shared.client.config().message_id_key.as_deref());
        let span = tracing::info_span!(
            "kafka_message",
            topic = message.topic(),
            partition = message.partition(),
            offset = message.offset(),
        );

        async {
            events::started_consuming(&message).await;

            let outcome = match self.handle(&mut message).await {
                Ok(()) => {
                    events::consumed(&message).await;
                    Outcome::Handled
                }
                Err(error) => self.fail(&message, error).await?,
            };

            if let Some(native) = native
                && shared.auto_commit
            {
                store_offset(native, &message)?;
                *uncommitted += 1;
                let now = matches!(outcome, Outcome::SentToDlq { .. })
                    || *uncommitted >= shared.settings.commit_batch_size
                    || self.reached_max_messages();
                if now {
                    let retries = shared.settings.max_commit_retries;
                    commit_with_retries(Arc::clone(native), None, CommitMode::Sync, retries)
                        .await?;
                    *uncommitted = 0;
                }
            }

            let observer = shared
                .observer
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if let Some(observer) = observer {
                let _ = observer.send(Processed {
                    topic: message.topic().to_owned(),
                    partition: message.partition(),
                    offset: message.offset(),
                    outcome,
                    duration: started.elapsed(),
                });
            }

            Ok(())
        }
        .instrument(span)
        .await
    }

    /// Deserialize the message, then run it through the middlewares and the handler, trying
    /// again while it fails and retries are left.
    async fn handle(&self, message: &mut ConsumedMessage) -> laravel::Result<()> {
        let settings = &self.0.settings;
        let body = settings
            .deserializer
            .deserialize(message)
            .map_err(|error| Error::Deserialize {
                topic: message.topic().to_owned(),
                partition: message.partition(),
                offset: message.offset(),
                message: error.to_string(),
            })?;
        message.set_body(body);

        let mut attempt = 0;
        loop {
            attempt += 1;
            let next = Next::start(Arc::clone(&self.0.chain), self.clone());
            let Err(error) = next.run(message.clone()).await else {
                return Ok(());
            };

            let retry = attempt <= settings.retries
                && !self.stop_requested()
                && settings.retry_when.as_ref().is_none_or(|when| when(&error));
            if !retry {
                return Err(error);
            }

            tracing::warn!(attempt, %error, "a Kafka message failed, and will be tried again");
            let mut stop = self.0.stop.subscribe();
            tokio::select! {
                () = tokio::time::sleep(settings.retry_backoff) => {}
                Ok(()) = stop.changed() => return Err(error),
            }
        }
    }

    /// Deal with a message that failed: send it to the dead letter queue, stop, or skip it.
    async fn fail(
        &self,
        message: &ConsumedMessage,
        error: laravel::Error,
    ) -> Result<Outcome, Error> {
        let shared = &*self.0;
        if Context::current().is_some() {
            laravel::report(error.clone());
        } else {
            tracing::error!(%error, "a Kafka message failed");
        }

        if let Some(dlq) = &shared.dlq {
            self.send_to_dlq(message, dlq, &error).await?;
            events::sent_to_dlq(message, dlq, &error).await;
            return Ok(Outcome::SentToDlq {
                topic: dlq.clone(),
                error: error.to_string(),
            });
        }

        if shared
            .settings
            .stop_on_failure
            .as_ref()
            .is_some_and(|when| when(&error))
        {
            return Err(Error::StoppedOnFailure {
                topic: message.topic().to_owned(),
                partition: message.partition(),
                offset: message.offset(),
                source: error.into(),
            });
        }

        Ok(Outcome::Skipped(error.to_string()))
    }

    async fn send_to_dlq(
        &self,
        message: &ConsumedMessage,
        dlq: &str,
        error: &laravel::Error,
    ) -> Result<(), Error> {
        let shared = &*self.0;
        let context = error.downcast_ref::<ContextAwareError>();
        let headers: Headers = dlq::headers(message.headers(), error, context);

        let mut dead = Message::new().on_topic(dlq).with_headers(headers);
        if let Some(key) = message.key_bytes() {
            dead = dead.with_key(key);
        }
        if let Some(payload) = message.payload() {
            dead = dead.with_raw_body(payload);
        }

        let outgoing = Outgoing {
            connection: shared.settings.connection.clone(),
            options: shared.settings.options.clone(),
            serializer: Arc::new(JsonSerializer),
            asynchronous: false,
            flush_retries: None,
            flush_timeout: None,
        };
        shared.client.publish(&outgoing, dead).await?;

        Ok(())
    }
}

enum Polled {
    Message(Box<ConsumedMessage>),
    Error(KafkaError),
    Timeout,
}

/// Errors after which a consumer goes on: the end of a partition, a lost connection that
/// librdkafka restores, a timeout, and a topic that doesn't exist yet.
fn passes(error: &KafkaError) -> bool {
    matches!(
        error,
        KafkaError::PartitionEOF(_)
            | KafkaError::MessageConsumption(
                RDKafkaErrorCode::BrokerTransportFailure
                    | RDKafkaErrorCode::AllBrokersDown
                    | RDKafkaErrorCode::RequestTimedOut
                    | RDKafkaErrorCode::OperationTimedOut
                    | RDKafkaErrorCode::UnknownTopicOrPartition
                    | RDKafkaErrorCode::UnknownTopic
                    | RDKafkaErrorCode::UnknownPartition
            )
    )
}

/// A message as a handler gets it.
fn consumed(message: &rdkafka::message::BorrowedMessage<'_>) -> ConsumedMessage {
    let mut headers = Headers::new();
    if let Some(borrowed) = message.headers() {
        for header in borrowed.iter() {
            headers.append(header.key, header.value.unwrap_or_default());
        }
    }

    ConsumedMessage::from_parts(
        message.topic(),
        message.partition(),
        message.offset(),
        message.timestamp().to_millis(),
        message.key(),
        headers,
        message.payload(),
    )
}

fn assigned(native: &Native) -> Vec<(String, i32)> {
    native
        .assignment()
        .map(|assignment| {
            assignment
                .elements()
                .iter()
                .map(|element| (element.topic().to_owned(), element.partition()))
                .collect()
        })
        .unwrap_or_default()
}

fn topic_partitions(list: &TopicPartitionList) -> Vec<TopicPartition> {
    list.elements()
        .iter()
        .map(|element| {
            let offset = match element.offset() {
                rdkafka::Offset::Beginning => Offset::Beginning,
                rdkafka::Offset::End => Offset::End,
                rdkafka::Offset::Offset(offset) => Offset::At(offset),
                _ => Offset::Stored,
            };
            TopicPartition::new(element.topic(), element.partition()).with_offset(offset)
        })
        .collect()
}

fn partition_list(partitions: &[TopicPartition]) -> Result<TopicPartitionList, Error> {
    let mut list = TopicPartitionList::new();
    for partition in partitions {
        let offset = match partition.offset() {
            Offset::Beginning => rdkafka::Offset::Beginning,
            Offset::End => rdkafka::Offset::End,
            Offset::Stored => rdkafka::Offset::Stored,
            Offset::At(offset) => rdkafka::Offset::Offset(offset),
        };
        list.add_partition_offset(partition.topic(), partition.partition(), offset)
            .map_err(Error::Consume)?;
    }
    Ok(list)
}

/// The offset after a message, which is what a group commits to resume after it.
fn next_offset(message: &ConsumedMessage) -> Result<TopicPartitionList, Error> {
    let mut list = TopicPartitionList::new();
    list.add_partition_offset(
        message.topic(),
        message.partition(),
        rdkafka::Offset::Offset(message.offset() + 1),
    )
    .map_err(Error::Commit)?;
    Ok(list)
}

/// Store a handled message's offset, for the next commit.
fn store_offset(native: &Native, message: &ConsumedMessage) -> Result<(), Error> {
    match native.store_offset(message.topic(), message.partition(), message.offset()) {
        Ok(()) => Ok(()),
        // The partition was taken away while the message was handled. Its new owner resumes
        // from the last committed offset.
        Err(KafkaError::StoreOffset(RDKafkaErrorCode::State)) => Ok(()),
        Err(error) => Err(Error::Commit(error)),
    }
}

/// A commit with nothing to commit is no failure.
fn ignore_no_offset(result: Result<(), KafkaError>) -> Result<(), Error> {
    match result {
        Ok(()) | Err(KafkaError::ConsumerCommit(RDKafkaErrorCode::NoOffset)) => Ok(()),
        Err(error) => Err(Error::Commit(error)),
    }
}

/// Commit, trying again while the broker answers that it can't commit right now.
async fn commit_with_retries(
    native: Arc<Native>,
    offsets: Option<TopicPartitionList>,
    mode: CommitMode,
    retries: u32,
) -> Result<(), Error> {
    let mut attempt = 0;
    loop {
        let commit = {
            let native = Arc::clone(&native);
            let offsets = offsets.clone();
            tokio::task::spawn_blocking(move || match &offsets {
                Some(offsets) => native.commit(offsets, mode),
                None => native.commit_consumer_state(mode),
            })
            .await
            .unwrap_or(Err(KafkaError::Canceled))
        };

        match ignore_no_offset(commit) {
            Err(Error::Commit(KafkaError::ConsumerCommit(
                RDKafkaErrorCode::IllegalGeneration
                | RDKafkaErrorCode::RequestTimedOut
                | RDKafkaErrorCode::RebalanceInProgress,
            ))) if attempt < retries => {
                attempt += 1;
                tokio::time::sleep(COMMIT_RETRY_WAIT * attempt).await;
            }
            result => return result,
        }
    }
}

/// Close a consumer on a thread that may block: closing commits what is stored and leaves the
/// group.
async fn close(native: Arc<Native>) {
    let _ = tokio::task::spawn_blocking(move || drop(native)).await;
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

/// Which partitions have been read to their end since their last message, under the
/// assignment they were read in.
#[derive(Debug, Default)]
struct Eof {
    at_end: HashSet<i32>,
    assignment: Vec<(String, i32)>,
}

impl Eof {
    /// Start over when the group gives the consumer other partitions: a partition it had read
    /// to its end may have new messages by the time it comes back.
    fn follow(&mut self, mut assignment: Vec<(String, i32)>) {
        assignment.sort();
        if assignment != self.assignment {
            self.at_end.clear();
            self.assignment = assignment;
        }
    }

    fn received(&mut self, partition: i32) {
        self.at_end.remove(&partition);
    }

    /// Note the end of a partition, and say whether every assigned partition is at its end.
    fn reached(&mut self, partition: i32) -> bool {
        self.at_end.insert(partition);
        !self.assignment.is_empty()
            && self
                .assignment
                .iter()
                .all(|(_, partition)| self.at_end.contains(partition))
    }
}

/// Watches the restart signal of `kafka:restart-consumers`.
struct Restart {
    store: Option<String>,
    started_with: Option<Value>,
    next: Instant,
    watching: bool,
    warned: bool,
}

impl Restart {
    async fn watch(store: Option<String>) -> Self {
        let watching = Context::current().is_some();
        let mut restart = Self {
            store,
            started_with: None,
            next: Instant::now() + RESTART_INTERVAL,
            watching,
            warned: false,
        };
        if watching {
            restart.started_with = restart.read().await.unwrap_or_default();
        }
        restart
    }

    async fn read(&mut self) -> Option<Option<Value>> {
        let read = match &self.store {
            Some(store) => match laravel::cache::store(store) {
                Ok(store) => store.get::<Value>(RESTART_KEY).await,
                Err(error) => Err(error),
            },
            None => laravel::cache::get::<Value>(RESTART_KEY).await,
        };
        match read {
            Ok(value) => Some(value),
            Err(error) => {
                if !self.warned {
                    tracing::warn!(%error, "the Kafka consumer couldn't read the restart signal from the cache");
                    self.warned = true;
                }
                None
            }
        }
    }

    async fn requested(&mut self) -> bool {
        if !self.watching || Instant::now() < self.next {
            return false;
        }
        self.next = Instant::now() + RESTART_INTERVAL;
        self.read()
            .await
            .is_some_and(|value| value != self.started_with)
    }
}

/// librdkafka's callbacks for a consumer.
pub(crate) struct KafkaContext {
    on_assignment: Option<AssignmentCallback>,
}

impl ClientContext for KafkaContext {
    fn error(&self, error: KafkaError, reason: &str) {
        match error {
            // The end of a partition comes as a message error too, where the consumer uses it.
            KafkaError::Global(RDKafkaErrorCode::PartitionEOF) => {
                tracing::debug!(target: "librdkafka", reason, "the Kafka consumer reached the end of a partition");
            }
            KafkaError::Global(
                RDKafkaErrorCode::UnknownTopicOrPartition
                | RDKafkaErrorCode::UnknownTopic
                | RDKafkaErrorCode::UnknownPartition,
            ) => {
                tracing::warn!(
                    target: "librdkafka",
                    reason,
                    "a topic the Kafka consumer subscribes to doesn't exist; librdkafka looks for it again every topic.metadata.refresh.interval.ms"
                );
            }
            error => {
                tracing::error!(target: "librdkafka", %error, reason, "librdkafka reported an error")
            }
        }
    }
}

impl rdkafka::consumer::ConsumerContext for KafkaContext {
    fn post_rebalance(&self, _consumer: &BaseConsumer<Self>, rebalance: &Rebalance<'_>) {
        match rebalance {
            Rebalance::Assign(partitions) => {
                let partitions = topic_partitions(partitions);
                tracing::debug!(
                    partitions = partitions.len(),
                    "the Kafka consumer group assigned partitions"
                );
                if let Some(callback) = &self.on_assignment {
                    callback(&partitions);
                }
            }
            Rebalance::Revoke(partitions) => {
                tracing::debug!(
                    partitions = partitions.count(),
                    "the Kafka consumer group revoked partitions"
                );
            }
            Rebalance::Error(error) => {
                tracing::warn!(%error, "the Kafka consumer group couldn't rebalance");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assigned(partitions: &[(&str, i32)]) -> Vec<(String, i32)> {
        partitions
            .iter()
            .map(|(topic, partition)| ((*topic).to_owned(), *partition))
            .collect()
    }

    #[test]
    fn the_end_is_reached_when_every_assigned_partition_has_ended() {
        let mut eof = Eof::default();
        eof.follow(assigned(&[("orders", 1), ("orders", 0)]));

        assert!(!eof.reached(0));
        assert!(eof.reached(1));

        eof.received(0);
        assert!(!eof.reached(1));
        assert!(eof.reached(0));
    }

    #[test]
    fn nothing_has_ended_without_partitions() {
        assert!(!Eof::default().reached(0));
    }

    #[test]
    fn a_new_assignment_starts_over() {
        let mut eof = Eof::default();
        eof.follow(assigned(&[("orders", 0), ("orders", 1)]));
        assert!(!eof.reached(0));

        // The same partitions in another order are the same assignment.
        eof.follow(assigned(&[("orders", 1), ("orders", 0)]));
        assert!(eof.reached(1));

        // After a rebalance, partition 0's end was under the old assignment.
        eof.follow(assigned(&[("orders", 0), ("orders", 1), ("orders", 2)]));
        assert!(!eof.reached(2));
        assert!(!eof.reached(1));
        assert!(eof.reached(0));
    }

    #[test]
    fn some_errors_let_the_consumer_go_on() {
        assert!(passes(&KafkaError::PartitionEOF(0)));
        assert!(passes(&KafkaError::MessageConsumption(
            RDKafkaErrorCode::UnknownTopicOrPartition
        )));
        assert!(!passes(&KafkaError::MessageConsumption(
            RDKafkaErrorCode::GroupAuthorizationFailed
        )));
    }

    #[test]
    fn a_commit_resumes_after_the_message() {
        let message = ConsumedMessage::new("orders")
            .with_partition(2)
            .with_offset(41);
        let list = next_offset(&message).unwrap();
        let element = list.find_partition("orders", 2).unwrap();

        assert_eq!(element.offset(), rdkafka::Offset::Offset(42));
    }

    #[test]
    fn partitions_convert_both_ways() {
        let partitions = vec![
            TopicPartition::new("orders", 0).with_offset(Offset::Beginning),
            TopicPartition::new("orders", 1).with_offset(Offset::At(7)),
            TopicPartition::new("refunds", 0),
        ];

        let list = partition_list(&partitions).unwrap();
        assert_eq!(topic_partitions(&list), partitions);
    }

    #[test]
    fn topics_come_one_or_many() {
        assert_eq!("a".into_topics(), ["a"]);
        assert_eq!(["a", "b"].into_topics(), ["a", "b"]);
        assert_eq!(vec!["a".to_owned()].into_topics(), ["a"]);
        assert_eq!(["a", "b"].as_slice().into_topics(), ["a", "b"]);
    }
}
