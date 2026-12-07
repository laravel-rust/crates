//! Turning message bodies into bytes, and bytes back into bodies.

use serde_json::Value;

use crate::message::{ConsumedMessage, Message};

/// The error a serializer or deserializer returns.
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Turns a message's body into the payload Kafka stores.
///
/// [`JsonSerializer`] is the default. A closure with the same signature is a serializer too:
///
/// ```
/// use laravel_kafka::{Message, MessageSerializer};
///
/// let upper = |message: &Message| -> Result<Option<Vec<u8>>, laravel_kafka::BoxError> {
///     Ok(message.body().as_str().map(|text| text.to_uppercase().into_bytes()))
/// };
///
/// let payload = upper.serialize(&Message::new().with_body("hello")).unwrap();
/// assert_eq!(payload.as_deref(), Some(b"HELLO".as_slice()));
/// ```
pub trait MessageSerializer: Send + Sync + 'static {
    /// The payload of a message, or `None` for a message without a value.
    ///
    /// # Errors
    ///
    /// Fails when the body can't be written in this format.
    fn serialize(&self, message: &Message) -> Result<Option<Vec<u8>>, BoxError>;
}

impl<F> MessageSerializer for F
where
    F: Fn(&Message) -> Result<Option<Vec<u8>>, BoxError> + Send + Sync + 'static,
{
    fn serialize(&self, message: &Message) -> Result<Option<Vec<u8>>, BoxError> {
        self(message)
    }
}

/// Writes the body as JSON. A raw body is sent as it is, and a message without a body has no
/// value.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsonSerializer;

impl MessageSerializer for JsonSerializer {
    fn serialize(&self, message: &Message) -> Result<Option<Vec<u8>>, BoxError> {
        if let Some(raw) = message.raw_body() {
            return Ok(Some(raw.to_vec()));
        }
        match message.body() {
            Value::Null => Ok(None),
            body => Ok(Some(serde_json::to_vec(body)?)),
        }
    }
}

/// Sends text as its bytes, without the quotes JSON would add. A raw body is sent as it is,
/// and any other body as JSON.
#[derive(Debug, Clone, Copy, Default)]
pub struct RawSerializer;

impl MessageSerializer for RawSerializer {
    fn serialize(&self, message: &Message) -> Result<Option<Vec<u8>>, BoxError> {
        match message.body() {
            Value::String(text) => Ok(Some(text.clone().into_bytes())),
            _ => JsonSerializer.serialize(message),
        }
    }
}

/// Reads a consumed message's body from its payload.
///
/// [`JsonDeserializer`] is the default. A payload the deserializer can't read fails the
/// message, as a failing handler does, so it can go to the dead letter queue.
pub trait MessageDeserializer: Send + Sync + 'static {
    /// The body of a message.
    ///
    /// # Errors
    ///
    /// Fails when the payload isn't in this format.
    fn deserialize(&self, message: &ConsumedMessage) -> Result<Value, BoxError>;
}

impl<F> MessageDeserializer for F
where
    F: Fn(&ConsumedMessage) -> Result<Value, BoxError> + Send + Sync + 'static,
{
    fn deserialize(&self, message: &ConsumedMessage) -> Result<Value, BoxError> {
        self(message)
    }
}

/// Parses the payload as JSON. A message without a value has a `null` body.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsonDeserializer;

impl MessageDeserializer for JsonDeserializer {
    fn deserialize(&self, message: &ConsumedMessage) -> Result<Value, BoxError> {
        match message.payload() {
            None => Ok(Value::Null),
            Some(payload) => Ok(serde_json::from_slice(payload)?),
        }
    }
}

/// Doesn't parse the payload. The body is the payload's text, or `null` when it isn't UTF-8;
/// [`ConsumedMessage::payload`] has the bytes either way.
#[derive(Debug, Clone, Copy, Default)]
pub struct RawDeserializer;

impl MessageDeserializer for RawDeserializer {
    fn deserialize(&self, message: &ConsumedMessage) -> Result<Value, BoxError> {
        Ok(message
            .text()
            .map_or(Value::Null, |text| Value::String(text.to_owned())))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn json_writes_the_body_and_leaves_raw_bodies_alone() {
        let json = Message::new().with_body(json!({ "id": 1 }));
        assert_eq!(
            JsonSerializer.serialize(&json).unwrap().as_deref(),
            Some(br#"{"id":1}"#.as_slice())
        );

        let text = Message::new().with_body("hello");
        assert_eq!(
            JsonSerializer.serialize(&text).unwrap().as_deref(),
            Some(br#""hello""#.as_slice())
        );

        let raw = Message::new().with_raw_body([0xff_u8, 0x00]);
        assert_eq!(
            JsonSerializer.serialize(&raw).unwrap().as_deref(),
            Some([0xff_u8, 0x00].as_slice())
        );

        assert_eq!(JsonSerializer.serialize(&Message::new()).unwrap(), None);
    }

    #[test]
    fn raw_sends_text_without_quotes() {
        let text = Message::new().with_body("hello");
        assert_eq!(
            RawSerializer.serialize(&text).unwrap().as_deref(),
            Some(b"hello".as_slice())
        );

        let json = Message::new().with_body(json!([1]));
        assert_eq!(
            RawSerializer.serialize(&json).unwrap().as_deref(),
            Some(b"[1]".as_slice())
        );
    }

    #[test]
    fn json_reads_the_payload_and_refuses_what_isnt_json() {
        let message = ConsumedMessage::new("orders").with_payload(r#"{"id":1}"#);
        assert_eq!(
            JsonDeserializer.deserialize(&message).unwrap(),
            json!({ "id": 1 })
        );

        let broken = ConsumedMessage::new("orders").with_payload("{");
        assert!(JsonDeserializer.deserialize(&broken).is_err());

        let empty = ConsumedMessage::new("orders");
        assert_eq!(JsonDeserializer.deserialize(&empty).unwrap(), Value::Null);
    }

    #[test]
    fn raw_keeps_the_text() {
        let message = ConsumedMessage::new("orders").with_payload("plain");
        assert_eq!(
            RawDeserializer.deserialize(&message).unwrap(),
            json!("plain")
        );

        let binary = ConsumedMessage::new("orders").with_payload([0xff_u8]);
        assert_eq!(RawDeserializer.deserialize(&binary).unwrap(), Value::Null);
    }
}
