//! The application's connection to Kafka: its configuration, its producers, and its fake.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, Weak};
use std::time::Duration;

use laravel::context::Context;
use rdkafka::config::ClientConfig;
use rdkafka::error::{KafkaError, RDKafkaErrorCode};
use rdkafka::message::{Header, OwnedHeaders};
use rdkafka::producer::future_producer::OwnedDeliveryResult;
use rdkafka::producer::{DeliveryFuture, FutureProducer, FutureRecord, Producer};
use tokio::time::Instant;

use crate::config::{Connection, KafkaConfig, applies_to_producers};
use crate::consumer::ConsumerBuilder;
use crate::error::Error;
use crate::events;
use crate::message::{ConsumedMessage, Delivery, Message};
use crate::serializer::MessageSerializer;

/// A consumer the application defines by name, for `kafka:consume`.
pub(crate) type Definition = Arc<dyn Fn(ConsumerBuilder) -> ConsumerBuilder + Send + Sync>;

/// The client of the application that registered the provider last, for code that runs
/// outside any application.
static LATEST: RwLock<Weak<Inner>> = RwLock::new(Weak::new());

/// Where an application keeps its client, so that code anywhere in it can find the client.
#[derive(Debug, Default)]
pub(crate) struct Handle(OnceLock<Client>);

impl Handle {
    pub(crate) fn set(&self, client: Client) {
        let _ = self.0.set(client);
    }
}

/// The application's connection to Kafka.
#[derive(Clone)]
pub(crate) struct Client(Arc<Inner>);

struct Inner {
    config: KafkaConfig,
    consumers: Vec<(String, Definition)>,
    producers: Mutex<HashMap<BTreeMap<String, String>, FutureProducer>>,
    fake: Mutex<Option<Arc<Recorder>>>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Client")
            .field("config", &self.0.config)
            .field(
                "consumers",
                &self
                    .0
                    .consumers
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

/// How one message, or one batch, is published.
#[derive(Clone)]
pub(crate) struct Outgoing {
    pub(crate) connection: Connection,
    pub(crate) options: BTreeMap<String, String>,
    pub(crate) serializer: Arc<dyn MessageSerializer>,
    pub(crate) asynchronous: bool,
    pub(crate) flush_retries: Option<u32>,
    pub(crate) flush_timeout: Option<Duration>,
}

/// What a fake keeps: the messages published, and the messages consumers should receive.
#[derive(Debug, Default)]
pub(crate) struct Recorder {
    published: Mutex<Vec<Message>>,
    to_consume: Mutex<Vec<ConsumedMessage>>,
}

impl Recorder {
    fn record(&self, message: Message) -> usize {
        let mut published = self
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let topic = message.topic().map(str::to_owned);
        let earlier = published
            .iter()
            .filter(|earlier| earlier.topic() == topic.as_deref())
            .count();
        published.push(message);
        earlier
    }

    pub(crate) fn published(&self) -> Vec<Message> {
        self.published
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn receive(&self, messages: impl IntoIterator<Item = ConsumedMessage>) {
        self.to_consume
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(messages);
    }

    pub(crate) fn to_consume(&self) -> Vec<ConsumedMessage> {
        self.to_consume
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Client {
    pub(crate) fn new(config: KafkaConfig, consumers: Vec<(String, Definition)>) -> Self {
        let inner = Arc::new(Inner {
            config,
            consumers,
            producers: Mutex::default(),
            fake: Mutex::default(),
        });
        *LATEST.write().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(&inner);

        Self(inner)
    }

    /// The client of the application this code runs in.
    ///
    /// Outside any application, such as on a thread you started yourself, it is the client of
    /// the application that registered the provider last.
    pub(crate) fn current() -> Result<Self, Error> {
        if Context::current().is_some() {
            return laravel::config()
                .get::<Handle>()
                .and_then(|handle| handle.0.get().cloned())
                .ok_or(Error::NotRegistered);
        }

        LATEST
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .upgrade()
            .map(Self)
            .ok_or(Error::NotRegistered)
    }

    pub(crate) fn config(&self) -> &KafkaConfig {
        &self.0.config
    }

    pub(crate) fn definition(&self, name: &str) -> Option<Definition> {
        self.0
            .consumers
            .iter()
            .rev()
            .find(|(defined, _)| defined == name)
            .map(|(_, definition)| Arc::clone(definition))
    }

    pub(crate) fn consumer_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .0
            .consumers
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    pub(crate) fn fake(&self) -> Arc<Recorder> {
        let recorder = Arc::new(Recorder::default());
        *self.0.fake.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&recorder));
        recorder
    }

    pub(crate) fn unfake(&self, recorder: &Arc<Recorder>) {
        let mut fake = self.0.fake.lock().unwrap_or_else(PoisonError::into_inner);
        if fake
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, recorder))
        {
            *fake = None;
        }
    }

    pub(crate) fn recorder(&self) -> Option<Arc<Recorder>> {
        self.0
            .fake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The librdkafka options of a producer.
    pub(crate) fn producer_options(
        &self,
        connection: &Connection,
        extra: &BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        let config = self.config();
        let mut options = connection.options(config);
        options.insert(
            "compression.codec".to_owned(),
            config.compression.as_option().to_owned(),
        );
        for (name, value) in config.options.iter().chain(extra) {
            if applies_to_producers(name) {
                options.insert(name.clone(), value.clone());
            }
        }
        options
    }

    /// The producer for these options. Producers are kept, one for each set of options, so
    /// sending a message doesn't open a connection.
    fn producer(&self, options: BTreeMap<String, String>) -> Result<FutureProducer, Error> {
        let mut producers = self
            .0
            .producers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(producer) = producers.get(&options) {
            return Ok(producer.clone());
        }

        let mut config = ClientConfig::new();
        for (name, value) in &options {
            config.set(name, value);
        }
        let producer: FutureProducer = config.create().map_err(Error::Client)?;
        producers.insert(options, producer.clone());

        Ok(producer)
    }

    /// Publish a message, waiting for the broker to confirm it unless the send is
    /// asynchronous.
    pub(crate) async fn publish(
        &self,
        outgoing: &Outgoing,
        message: Message,
    ) -> Result<Delivery, Error> {
        match self.queue(outgoing, message).await? {
            Queued::Recorded(delivery) => Ok(delivery),
            Queued::Pending(pending) if outgoing.asynchronous => Ok(pending.confirm_later()),
            Queued::Pending(pending) => pending.confirm().await,
        }
    }

    /// Hand a message to librdkafka, or to the fake.
    pub(crate) async fn queue(
        &self,
        outgoing: &Outgoing,
        mut message: Message,
    ) -> Result<Queued, Error> {
        let topic = message.topic().ok_or(Error::NoTopic)?.to_owned();
        if let Some(problem) = message.invalid_body() {
            return Err(Error::Serialize {
                topic,
                message: problem.to_owned(),
            });
        }

        if let Some(recorder) = self.recorder() {
            let offset = recorder.record(message.clone());
            return Ok(Queued::Recorded(Delivery {
                topic,
                partition: Some(message.partition().unwrap_or(0)),
                offset: i64::try_from(offset).ok(),
                timestamp: None,
                message_id: self.message_id(&message),
            }));
        }

        let payload =
            outgoing
                .serializer
                .serialize(&message)
                .map_err(|error| Error::Serialize {
                    topic: topic.clone(),
                    message: error.to_string(),
                })?;
        let message_id = self.identify(&mut message);
        events::publishing(&message).await;

        let producer =
            self.producer(self.producer_options(&outgoing.connection, &outgoing.options))?;
        let waited = self
            .config()
            .send_timeout(outgoing.flush_retries, outgoing.flush_timeout);
        let deadline = Instant::now() + waited;

        let future = match enqueue(&producer, &message, &topic, payload.as_deref(), deadline).await
        {
            Ok(future) => future,
            Err(error) => {
                events::could_not_publish(&message, &error).await;
                return Err(error);
            }
        };

        Ok(Queued::Pending(Box::new(Pending {
            future,
            delivery: Delivery {
                topic,
                partition: None,
                offset: None,
                timestamp: None,
                message_id,
            },
            message,
            deadline,
            waited,
        })))
    }

    /// The id a message carries in its id header.
    fn message_id(&self, message: &Message) -> Option<String> {
        let key = self.config().message_id_key.as_deref()?;
        message.header(key).map(str::to_owned)
    }

    /// Give a message an id in its id header, unless it has one.
    fn identify(&self, message: &mut Message) -> Option<String> {
        let key = self.config().message_id_key.clone()?;
        if let Some(id) = message.header(&key) {
            return Some(id.to_owned());
        }
        let id = laravel::str::uuid().to_string();
        message.headers_mut().insert(key, id.clone());
        Some(id)
    }

    /// Wait until every message the application's producers hold has been sent.
    pub(crate) async fn flush(&self, timeout: Duration) -> Result<(), Error> {
        let producers: Vec<FutureProducer> = self
            .0
            .producers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect();

        for producer in producers {
            tokio::task::spawn_blocking(move || producer.flush(timeout))
                .await
                .map_err(|_| Error::Flush(KafkaError::Canceled))?
                .map_err(Error::Flush)?;
        }

        Ok(())
    }
}

/// Hand a message to librdkafka, waiting while its queue is full until the deadline.
async fn enqueue(
    producer: &FutureProducer,
    message: &Message,
    topic: &str,
    payload: Option<&[u8]>,
    deadline: Instant,
) -> Result<DeliveryFuture, Error> {
    let mut headers = OwnedHeaders::new_with_capacity(message.headers().len());
    for (name, value) in message.headers().iter() {
        headers = headers.insert(Header {
            key: name,
            value: Some(value),
        });
    }

    let mut record: FutureRecord<'_, [u8], [u8]> = FutureRecord::to(topic).headers(headers);
    if let Some(payload) = payload {
        record = record.payload(payload);
    }
    if let Some(key) = message.key_bytes() {
        record = record.key(key);
    }
    if let Some(partition) = message.partition() {
        record = record.partition(partition);
    }

    loop {
        match producer.send_result(record) {
            Ok(future) => return Ok(future),
            Err((KafkaError::MessageProduction(RDKafkaErrorCode::QueueFull), returned))
                if Instant::now() < deadline =>
            {
                record = returned;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err((source, _)) => {
                return Err(Error::Publish {
                    topic: topic.to_owned(),
                    source,
                });
            }
        }
    }
}

/// What librdkafka said about a delivery.
fn confirmation(
    result: Result<OwnedDeliveryResult, impl std::any::Any>,
    topic: &str,
) -> Result<rdkafka::producer::future_producer::Delivery, Error> {
    match result {
        Ok(Ok(delivery)) => Ok(delivery),
        Ok(Err((source, _))) => Err(Error::Publish {
            topic: topic.to_owned(),
            source,
        }),
        Err(_) => Err(Error::Publish {
            topic: topic.to_owned(),
            source: KafkaError::Canceled,
        }),
    }
}

/// A message handed to librdkafka, or kept by the fake.
pub(crate) enum Queued {
    Recorded(Delivery),
    Pending(Box<Pending>),
}

/// A message librdkafka is sending.
pub(crate) struct Pending {
    future: DeliveryFuture,
    message: Message,
    delivery: Delivery,
    deadline: Instant,
    waited: Duration,
}

impl Pending {
    /// Wait for the broker to confirm the message.
    pub(crate) async fn confirm(self: Box<Self>) -> Result<Delivery, Error> {
        let Self {
            future,
            message,
            mut delivery,
            deadline,
            waited,
        } = *self;

        let result = match tokio::time::timeout_at(deadline, future).await {
            Err(_) => Err(Error::Timeout {
                topic: delivery.topic.clone(),
                waited,
            }),
            Ok(result) => confirmation(result, &delivery.topic),
        };

        match result {
            Ok(confirmed) => {
                delivery.partition = Some(confirmed.partition);
                delivery.offset = Some(confirmed.offset);
                delivery.timestamp = confirmed.timestamp.to_millis();
                events::published(&message, &delivery).await;
                Ok(delivery)
            }
            Err(error) => {
                events::could_not_publish(&message, &error).await;
                Err(error)
            }
        }
    }

    /// Wait for the confirmation in the background, where the server and commands wait for it
    /// before they exit, and report a failure. Returns the delivery as it stands: queued.
    pub(crate) fn confirm_later(self: Box<Self>) -> Delivery {
        let delivery = self.delivery.clone();
        let Self {
            future,
            message,
            delivery: mut confirmed_delivery,
            ..
        } = *self;

        let wait = async move {
            let topic = confirmed_delivery.topic.clone();
            match confirmation(future.await, &topic) {
                Ok(confirmed) => {
                    confirmed_delivery.partition = Some(confirmed.partition);
                    confirmed_delivery.offset = Some(confirmed.offset);
                    confirmed_delivery.timestamp = confirmed.timestamp.to_millis();
                    events::published(&message, &confirmed_delivery).await;
                    Ok(())
                }
                Err(error) => {
                    events::could_not_publish(&message, &error).await;
                    Err(laravel::Error::from(error))
                }
            }
        };

        if Context::current().is_some() {
            if let Err(refused) = laravel::task::background(wait) {
                // While the application shuts down, nothing new may start in the background.
                // librdkafka still sends the message; only its confirmation goes unheard.
                tracing::debug!(error = %refused, "the confirmation of a Kafka message isn't awaited");
            }
        } else if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Err(error) = wait.await {
                    tracing::error!(%error, "a Kafka message couldn't be published");
                }
            });
        }

        delivery
    }
}
