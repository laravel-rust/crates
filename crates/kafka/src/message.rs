//! Messages: the ones you publish, and the ones a consumer hands to your handler.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// The headers of a message: names with values, in the order they were added.
///
/// Values are bytes. [`get`](Headers::get) reads one as text, which is what most headers are.
/// Inserting a name that is already there replaces its value.
///
/// ```
/// use laravel_kafka::Headers;
///
/// let mut headers = Headers::from([("tenant", "acme")]);
/// headers.insert("attempt", 2.to_string());
///
/// assert_eq!(headers.get("tenant"), Some("acme"));
/// assert_eq!(headers.get("attempt"), Some("2"));
/// assert_eq!(headers.len(), 2);
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Headers(Vec<(String, Vec<u8>)>);

impl Headers {
    /// No headers.
    #[must_use]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Set a header, replacing any value it had.
    pub fn insert(&mut self, name: impl Into<String>, value: impl Into<Vec<u8>>) -> &mut Self {
        let name = name.into();
        let value = value.into();
        self.0.retain(|(existing, _)| *existing != name);
        self.0.push((name, value));
        self
    }

    /// Add a header as it came, without replacing one of the same name.
    pub(crate) fn append(&mut self, name: impl Into<String>, value: impl Into<Vec<u8>>) {
        self.0.push((name.into(), value.into()));
    }

    /// The value of a header as text, or `None` when the message hasn't got it or the value
    /// isn't UTF-8. When a name came more than once, the last value counts.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.get_bytes(name)
            .and_then(|value| std::str::from_utf8(value).ok())
    }

    /// The value of a header as bytes.
    #[must_use]
    pub fn get_bytes(&self, name: &str) -> Option<&[u8]> {
        self.0
            .iter()
            .rev()
            .find(|(existing, _)| existing == name)
            .map(|(_, value)| value.as_slice())
    }

    /// Whether the message has a header of that name.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.0.iter().any(|(existing, _)| existing == name)
    }

    /// Remove a header, and say whether it was there.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.0.len();
        self.0.retain(|(existing, _)| existing != name);
        self.0.len() != before
    }

    /// How many headers there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Every header, in order, with its value as bytes.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.0
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_slice()))
    }
}

impl<K: Into<String>, V: Into<Vec<u8>>> FromIterator<(K, V)> for Headers {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(headers: I) -> Self {
        let mut collected = Self::new();
        for (name, value) in headers {
            collected.insert(name, value);
        }
        collected
    }
}

impl<K: Into<String>, V: Into<Vec<u8>>, const N: usize> From<[(K, V); N]> for Headers {
    fn from(headers: [(K, V); N]) -> Self {
        headers.into_iter().collect()
    }
}

impl<K: Into<String>, V: Into<Vec<u8>>> From<Vec<(K, V)>> for Headers {
    fn from(headers: Vec<(K, V)>) -> Self {
        headers.into_iter().collect()
    }
}

impl<K: Into<String>, V: Into<Vec<u8>>, S> From<std::collections::HashMap<K, V, S>> for Headers {
    fn from(headers: std::collections::HashMap<K, V, S>) -> Self {
        headers.into_iter().collect()
    }
}

impl<K: Into<String>, V: Into<Vec<u8>>> From<std::collections::BTreeMap<K, V>> for Headers {
    fn from(headers: std::collections::BTreeMap<K, V>) -> Self {
        headers.into_iter().collect()
    }
}

impl<K: Into<String>, V: Into<Vec<u8>>> Extend<(K, V)> for Headers {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, headers: I) {
        for (name, value) in headers {
            self.insert(name, value);
        }
    }
}

/// A message to publish: its topic, partition, key, headers and body.
///
/// The body is JSON unless you give the message a raw body. A message without a body is sent
/// with no value, which Kafka treats as a tombstone on a compacted topic.
///
/// ```
/// use laravel_kafka::Message;
/// use serde_json::json;
///
/// let message = Message::new()
///     .on_topic("orders")
///     .with_key("order-1042")
///     .with_header("tenant", "acme")
///     .with_body(json!({ "id": 1042, "total": 2500 }));
///
/// assert_eq!(message.body()["total"], 2500);
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    topic: Option<String>,
    partition: Option<i32>,
    key: Option<Vec<u8>>,
    headers: Headers,
    body: Value,
    raw_body: Option<Vec<u8>>,
    invalid_body: Option<String>,
}

impl Message {
    /// An empty message.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The topic to publish to.
    #[must_use]
    pub fn on_topic(mut self, topic: impl Into<String>) -> Self {
        self.topic = Some(topic.into());
        self
    }

    /// The partition to publish to. Left unset, Kafka picks one from the key, or any when
    /// there is no key.
    #[must_use]
    pub fn on_partition(mut self, partition: i32) -> Self {
        self.partition = Some(partition);
        self
    }

    /// The key, which decides the partition: messages with the same key stay in order.
    #[must_use]
    pub fn with_key(mut self, key: impl Into<Vec<u8>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Replace every header.
    #[must_use]
    pub fn with_headers(mut self, headers: impl Into<Headers>) -> Self {
        self.headers = headers.into();
        self
    }

    /// Set one header.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<Vec<u8>>) -> Self {
        self.headers.insert(name, value);
        self
    }

    /// The body, as JSON.
    ///
    /// A value that can't be turned into JSON, such as a map with keys that aren't strings,
    /// makes sending fail.
    #[must_use]
    pub fn with_body(mut self, body: impl Serialize) -> Self {
        self.raw_body = None;
        match serde_json::to_value(body) {
            Ok(body) => {
                self.body = body;
                self.invalid_body = None;
            }
            Err(error) => self.invalid_body = Some(error.to_string()),
        }
        self
    }

    /// Set one key of a JSON object body. A body that isn't an object becomes one.
    #[must_use]
    pub fn with_body_key(mut self, key: impl Into<String>, value: impl Serialize) -> Self {
        self.raw_body = None;
        let value = match serde_json::to_value(value) {
            Ok(value) => value,
            Err(error) => {
                self.invalid_body = Some(error.to_string());
                return self;
            }
        };
        if !self.body.is_object() {
            self.body = Value::Object(Map::new());
        }
        if let Value::Object(object) = &mut self.body {
            object.insert(key.into(), value);
        }
        self
    }

    /// Remove one key of a JSON object body.
    #[must_use]
    pub fn forget_body_key(mut self, key: &str) -> Self {
        if let Value::Object(object) = &mut self.body {
            object.remove(key);
        }
        self
    }

    /// A body that is sent as it is, byte for byte, such as Protocol Buffers or plain text.
    #[must_use]
    pub fn with_raw_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.raw_body = Some(body.into());
        self.body = Value::Null;
        self.invalid_body = None;
        self
    }

    /// The topic, once one is set.
    #[must_use]
    pub fn topic(&self) -> Option<&str> {
        self.topic.as_deref()
    }

    /// The partition, when one is set.
    #[must_use]
    pub const fn partition(&self) -> Option<i32> {
        self.partition
    }

    /// The key as text, when there is one and it is UTF-8.
    #[must_use]
    pub fn key(&self) -> Option<&str> {
        self.key_bytes()
            .and_then(|key| std::str::from_utf8(key).ok())
    }

    /// The key as bytes.
    #[must_use]
    pub fn key_bytes(&self) -> Option<&[u8]> {
        self.key.as_deref()
    }

    /// The headers.
    #[must_use]
    pub const fn headers(&self) -> &Headers {
        &self.headers
    }

    /// One header's value as text.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)
    }

    /// The JSON body: `null` when there is none, or when the body is raw.
    #[must_use]
    pub const fn body(&self) -> &Value {
        &self.body
    }

    /// The raw body, when the message has one.
    #[must_use]
    pub fn raw_body(&self) -> Option<&[u8]> {
        self.raw_body.as_deref()
    }

    pub(crate) fn set_topic(&mut self, topic: &str) {
        self.topic = Some(topic.to_owned());
    }

    pub(crate) fn set_partition(&mut self, partition: i32) {
        self.partition = Some(partition);
    }

    pub(crate) const fn headers_mut(&mut self) -> &mut Headers {
        &mut self.headers
    }

    pub(crate) fn invalid_body(&self) -> Option<&str> {
        self.invalid_body.as_deref()
    }
}

/// A message a consumer received, as your handler gets it.
///
/// ```
/// use laravel_kafka::ConsumedMessage;
/// use serde::Deserialize;
/// use serde_json::json;
///
/// #[derive(Deserialize)]
/// struct Order {
///     id: i64,
/// }
///
/// let message = ConsumedMessage::new("orders").with_body(json!({ "id": 1042 }));
///
/// let order: Order = message.json()?;
/// assert_eq!(order.id, 1042);
/// assert_eq!(message.body()["id"], 1042);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct ConsumedMessage {
    topic: String,
    partition: i32,
    offset: i64,
    timestamp: Option<i64>,
    key: Option<Vec<u8>>,
    headers: Headers,
    payload: Option<Vec<u8>>,
    body: Value,
    message_id: Option<String>,
}

impl ConsumedMessage {
    /// A message on a topic, at partition 0 and offset 0, for tests and for
    /// [`KafkaFake::should_receive_messages`](crate::KafkaFake::should_receive_messages).
    #[must_use]
    pub fn new(topic: impl Into<String>) -> Self {
        Self {
            topic: topic.into(),
            partition: 0,
            offset: 0,
            timestamp: None,
            key: None,
            headers: Headers::new(),
            payload: None,
            body: Value::Null,
            message_id: None,
        }
    }

    /// The partition it came from.
    #[must_use]
    pub const fn with_partition(mut self, partition: i32) -> Self {
        self.partition = partition;
        self
    }

    /// Its offset in the partition.
    #[must_use]
    pub const fn with_offset(mut self, offset: i64) -> Self {
        self.offset = offset;
        self
    }

    /// When it was published, in milliseconds since the Unix epoch.
    #[must_use]
    pub const fn with_timestamp(mut self, timestamp: i64) -> Self {
        self.timestamp = Some(timestamp);
        self
    }

    /// Its key.
    #[must_use]
    pub fn with_key(mut self, key: impl Into<Vec<u8>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// One of its headers.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<Vec<u8>>) -> Self {
        self.headers.insert(name, value);
        self
    }

    /// All of its headers.
    #[must_use]
    pub fn with_headers(mut self, headers: impl Into<Headers>) -> Self {
        self.headers = headers.into();
        self
    }

    /// A JSON body. The payload is the body's JSON text.
    ///
    /// # Panics
    ///
    /// Panics when the value can't be turned into JSON, such as a map with keys that aren't
    /// strings.
    #[must_use]
    pub fn with_body(mut self, body: impl Serialize) -> Self {
        let body = serde_json::to_value(body).expect("the body of a consumed message must be JSON");
        self.payload = Some(body.to_string().into_bytes());
        self.body = body;
        self
    }

    /// A payload as it came off the wire. The consumer's deserializer reads the body from it.
    #[must_use]
    pub fn with_payload(mut self, payload: impl Into<Vec<u8>>) -> Self {
        self.payload = Some(payload.into());
        self.body = Value::Null;
        self
    }

    pub(crate) fn from_parts(
        topic: &str,
        partition: i32,
        offset: i64,
        timestamp: Option<i64>,
        key: Option<&[u8]>,
        headers: Headers,
        payload: Option<&[u8]>,
    ) -> Self {
        Self {
            topic: topic.to_owned(),
            partition,
            offset,
            timestamp,
            key: key.map(<[u8]>::to_vec),
            headers,
            payload: payload.map(<[u8]>::to_vec),
            body: Value::Null,
            message_id: None,
        }
    }

    /// The topic it came from.
    #[must_use]
    pub fn topic(&self) -> &str {
        &self.topic
    }

    /// The partition it came from.
    #[must_use]
    pub const fn partition(&self) -> i32 {
        self.partition
    }

    /// Its offset in the partition.
    #[must_use]
    pub const fn offset(&self) -> i64 {
        self.offset
    }

    /// When it was published, in milliseconds since the Unix epoch, when the broker says.
    #[must_use]
    pub const fn timestamp(&self) -> Option<i64> {
        self.timestamp
    }

    /// The key as text, when there is one and it is UTF-8.
    #[must_use]
    pub fn key(&self) -> Option<&str> {
        self.key_bytes()
            .and_then(|key| std::str::from_utf8(key).ok())
    }

    /// The key as bytes.
    #[must_use]
    pub fn key_bytes(&self) -> Option<&[u8]> {
        self.key.as_deref()
    }

    /// The headers.
    #[must_use]
    pub const fn headers(&self) -> &Headers {
        &self.headers
    }

    /// One header's value as text.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)
    }

    /// The payload as it came, or `None` for a message without a value.
    #[must_use]
    pub fn payload(&self) -> Option<&[u8]> {
        self.payload.as_deref()
    }

    /// The payload as text, when it is UTF-8.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.payload()
            .and_then(|payload| std::str::from_utf8(payload).ok())
    }

    /// The body the consumer's deserializer read: the parsed JSON with the default
    /// deserializer, the text with the raw one, and `null` for a message without a value.
    #[must_use]
    pub const fn body(&self) -> &Value {
        &self.body
    }

    /// Read the payload as JSON into your own type. A message without a value reads as
    /// `null`, so `Option<T>` accepts it.
    ///
    /// # Errors
    ///
    /// Fails when the payload isn't JSON of that shape.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, serde_json::Error> {
        match self.payload() {
            Some(payload) => serde_json::from_slice(payload),
            None => serde_json::from_value(Value::Null),
        }
    }

    /// The message's id: the header the publisher put it in, or one the consumer gave it.
    #[must_use]
    pub fn message_id(&self) -> Option<&str> {
        self.message_id.as_deref()
    }

    pub(crate) fn set_body(&mut self, body: Value) {
        self.body = body;
    }

    /// Take the id from its header, or give the message one.
    pub(crate) fn identify(&mut self, key: Option<&str>) {
        let Some(key) = key else {
            return;
        };
        if let Some(id) = self.headers.get(key) {
            self.message_id = Some(id.to_owned());
        } else {
            let id = laravel::str::uuid().to_string();
            self.headers.insert(key, id.clone());
            self.message_id = Some(id);
        }
    }
}

/// Where a published message went.
///
/// A message published with [`Kafka::publish`](crate::Kafka::publish) has been stored by the
/// broker, which says in what partition and at what offset. One published with
/// [`Kafka::async_publish`](crate::Kafka::async_publish) is only queued, so it has neither yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub(crate) topic: String,
    pub(crate) partition: Option<i32>,
    pub(crate) offset: Option<i64>,
    pub(crate) timestamp: Option<i64>,
    pub(crate) message_id: Option<String>,
}

impl Delivery {
    /// The topic.
    #[must_use]
    pub fn topic(&self) -> &str {
        &self.topic
    }

    /// The partition the message was stored in.
    #[must_use]
    pub const fn partition(&self) -> Option<i32> {
        self.partition
    }

    /// The message's offset in its partition.
    #[must_use]
    pub const fn offset(&self) -> Option<i64> {
        self.offset
    }

    /// The message's timestamp, in milliseconds since the Unix epoch.
    #[must_use]
    pub const fn timestamp(&self) -> Option<i64> {
        self.timestamp
    }

    /// The id in the message's id header.
    #[must_use]
    pub fn message_id(&self) -> Option<&str> {
        self.message_id.as_deref()
    }

    /// Whether the broker has confirmed the message.
    #[must_use]
    pub const fn is_confirmed(&self) -> bool {
        self.offset.is_some()
    }
}

/// Where in a partition a consumer starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Offset {
    /// At the oldest message the broker still has.
    Beginning,
    /// After the newest message, so only new messages are read.
    End,
    /// At the consumer group's committed offset. The default.
    #[default]
    Stored,
    /// At this offset.
    At(i64),
}

/// A partition of a topic, and where in it to start, for
/// [`ConsumerBuilder::assign_partitions`](crate::ConsumerBuilder::assign_partitions).
///
/// ```
/// use laravel_kafka::{Offset, TopicPartition};
///
/// let partition = TopicPartition::new("orders", 1).with_offset(Offset::Beginning);
/// assert_eq!(partition.partition(), 1);
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TopicPartition {
    topic: String,
    partition: i32,
    offset: Offset,
}

impl TopicPartition {
    /// A partition, read from the consumer group's committed offset.
    #[must_use]
    pub fn new(topic: impl Into<String>, partition: i32) -> Self {
        Self {
            topic: topic.into(),
            partition,
            offset: Offset::Stored,
        }
    }

    /// Where to start reading.
    #[must_use]
    pub const fn with_offset(mut self, offset: Offset) -> Self {
        self.offset = offset;
        self
    }

    /// The topic.
    #[must_use]
    pub fn topic(&self) -> &str {
        &self.topic
    }

    /// The partition.
    #[must_use]
    pub const fn partition(&self) -> i32 {
        self.partition
    }

    /// Where reading starts.
    #[must_use]
    pub const fn offset(&self) -> Offset {
        self.offset
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_header_set_twice_keeps_its_last_value() {
        let mut headers = Headers::from([("a", "1"), ("b", "2")]);
        headers.insert("a", "3");

        assert_eq!(headers.get("a"), Some("3"));
        assert_eq!(headers.len(), 2);
        assert_eq!(
            headers.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            ["b", "a"]
        );
        assert!(headers.remove("b"));
        assert!(!headers.remove("b"));
        assert!(!headers.contains("b"));
    }

    #[test]
    fn headers_that_came_twice_read_as_the_last() {
        let mut headers = Headers::new();
        headers.append("a", "1");
        headers.append("a", "2");

        assert_eq!(headers.len(), 2);
        assert_eq!(headers.get("a"), Some("2"));
    }

    #[test]
    fn a_header_that_isnt_text_reads_as_bytes() {
        let headers = Headers::from([("binary", vec![0xff, 0x00])]);

        assert_eq!(headers.get("binary"), None);
        assert_eq!(headers.get_bytes("binary"), Some([0xff, 0x00].as_slice()));
    }

    #[test]
    fn body_keys_build_an_object() {
        let message = Message::new()
            .with_body_key("id", 7)
            .with_body_key("lines", ["a", "b"])
            .forget_body_key("lines");

        assert_eq!(message.body(), &json!({ "id": 7 }));
    }

    #[test]
    fn a_raw_body_replaces_the_json_body_and_the_other_way_round() {
        let raw = Message::new().with_body_key("id", 7).with_raw_body("plain");
        assert_eq!(raw.body(), &Value::Null);
        assert_eq!(raw.raw_body(), Some(b"plain".as_slice()));

        let json = raw.with_body(json!([1, 2]));
        assert_eq!(json.raw_body(), None);
        assert_eq!(json.body(), &json!([1, 2]));
    }

    #[test]
    fn a_body_that_isnt_json_is_kept_as_a_problem() {
        let mut map = std::collections::HashMap::new();
        map.insert((1, 2), "pair keys aren't JSON");

        let message = Message::new().with_body(map);

        assert!(message.invalid_body().is_some());
        assert!(message.with_body(1).invalid_body().is_none());
    }

    #[test]
    fn a_consumed_message_reads_its_payload_as_json() {
        let message = ConsumedMessage::new("orders").with_body(json!({ "id": 1 }));

        assert_eq!(message.text(), Some(r#"{"id":1}"#));
        assert_eq!(message.json::<Value>().unwrap(), json!({ "id": 1 }));

        let empty = ConsumedMessage::new("orders");
        assert_eq!(empty.json::<Option<i64>>().unwrap(), None);
        assert!(empty.json::<i64>().is_err());
    }

    #[test]
    fn a_consumed_message_keeps_the_id_it_came_with() {
        let mut message =
            ConsumedMessage::new("orders").with_header("laravel-kafka::message-id", "abc");
        message.identify(Some("laravel-kafka::message-id"));
        assert_eq!(message.message_id(), Some("abc"));

        let mut anonymous = ConsumedMessage::new("orders");
        anonymous.identify(Some("laravel-kafka::message-id"));
        let id = anonymous.message_id().unwrap().to_owned();
        assert_eq!(
            anonymous.header("laravel-kafka::message-id"),
            Some(id.as_str())
        );

        let mut unnamed = ConsumedMessage::new("orders");
        unnamed.identify(None);
        assert_eq!(unnamed.message_id(), None);
        assert!(unnamed.headers().is_empty());
    }
}
