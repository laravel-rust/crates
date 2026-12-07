//! A fake for your application's tests: messages are kept instead of published, and
//! consumers receive the messages you give them.

use std::sync::Arc;

use crate::client::{Client, Recorder};
use crate::message::{ConsumedMessage, Message};

/// Keeps the messages your application publishes instead of sending them, and hands
/// consumers the messages you choose. [`Kafka::fake`](crate::Kafka::fake) makes one.
///
/// While it lives, nothing reaches Kafka. Dropping it puts things back.
///
/// ```no_run
/// use laravel::testing::prelude::*;
/// use laravel_kafka::Kafka;
///
/// # fn create() -> Application { unimplemented!() }
/// #[laravel::test(app = create)]
/// async fn placing_an_order_publishes_it(app: Application) {
///     let kafka = Kafka::fake();
///
///     app.post("/orders").await.assert_ok();
///
///     kafka.assert_published_on_where("orders", |message| message.body()["total"] == 2500);
/// }
/// ```
#[derive(Debug)]
#[must_use = "the fake stops as soon as it is dropped"]
pub struct KafkaFake {
    client: Client,
    recorder: Arc<Recorder>,
}

impl Drop for KafkaFake {
    fn drop(&mut self) {
        self.client.unfake(&self.recorder);
    }
}

#[track_caller]
pub(crate) fn fake() -> KafkaFake {
    let client = Client::current().expect(
        "`Kafka::fake()` needs `KafkaServiceProvider` in the application's `with_providers`",
    );
    let recorder = client.fake();

    KafkaFake { client, recorder }
}

impl KafkaFake {
    /// Every message published so far, oldest first, as it was given to `send`.
    #[must_use]
    pub fn published(&self) -> Vec<Message> {
        self.recorder.published()
    }

    /// The messages published to one topic.
    #[must_use]
    pub fn published_on(&self, topic: &str) -> Vec<Message> {
        self.published()
            .into_iter()
            .filter(|message| message.topic() == Some(topic))
            .collect()
    }

    /// Give consumers these messages. A consumer handles the ones of the topics it subscribes
    /// to, in this order, and then returns.
    pub fn should_receive_messages(
        &self,
        messages: impl IntoIterator<Item = ConsumedMessage>,
    ) -> &Self {
        self.recorder.receive(messages);
        self
    }

    /// Assert that a message was published.
    ///
    /// # Panics
    ///
    /// Panics when nothing was published.
    #[track_caller]
    pub fn assert_published(&self) -> &Self {
        let published = self.published();
        assert!(!published.is_empty(), "no message was published to Kafka");
        self
    }

    /// Assert that a message for which `matches` returns `true` was published.
    ///
    /// # Panics
    ///
    /// Panics when no such message was published.
    #[track_caller]
    pub fn assert_published_where(&self, matches: impl Fn(&Message) -> bool) -> &Self {
        let published = self.published();
        assert!(
            published.iter().any(matches),
            "no message that matches was published to Kafka. Published: {}",
            summary(&published)
        );
        self
    }

    /// Assert how many messages were published.
    ///
    /// # Panics
    ///
    /// Panics when another number was published.
    #[track_caller]
    pub fn assert_published_times(&self, times: usize) -> &Self {
        let published = self.published();
        assert!(
            published.len() == times,
            "Kafka published {} messages instead of {times}. Published: {}",
            published.len(),
            summary(&published)
        );
        self
    }

    /// Assert that a message was published to a topic.
    ///
    /// # Panics
    ///
    /// Panics when none was.
    #[track_caller]
    pub fn assert_published_on(&self, topic: &str) -> &Self {
        assert!(
            !self.published_on(topic).is_empty(),
            "no message was published to `{topic}`. Published: {}",
            summary(&self.published())
        );
        self
    }

    /// Assert that a message for which `matches` returns `true` was published to a topic.
    ///
    /// # Panics
    ///
    /// Panics when none was.
    #[track_caller]
    pub fn assert_published_on_where(
        &self,
        topic: &str,
        matches: impl Fn(&Message) -> bool,
    ) -> &Self {
        assert!(
            self.published_on(topic).iter().any(matches),
            "no message that matches was published to `{topic}`. Published: {}",
            summary(&self.published())
        );
        self
    }

    /// Assert how many messages were published to a topic.
    ///
    /// # Panics
    ///
    /// Panics when another number was.
    #[track_caller]
    pub fn assert_published_on_times(&self, topic: &str, times: usize) -> &Self {
        let count = self.published_on(topic).len();
        assert!(
            count == times,
            "Kafka published {count} messages to `{topic}` instead of {times}. Published: {}",
            summary(&self.published())
        );
        self
    }

    /// Assert that no message for which `matches` returns `true` was published.
    ///
    /// # Panics
    ///
    /// Panics when one was.
    #[track_caller]
    pub fn assert_not_published_where(&self, matches: impl Fn(&Message) -> bool) -> &Self {
        let published = self.published();
        assert!(
            !published.iter().any(matches),
            "a message that matches was published to Kafka. Published: {}",
            summary(&published)
        );
        self
    }

    /// Assert that nothing was published.
    ///
    /// # Panics
    ///
    /// Panics when something was.
    #[track_caller]
    pub fn assert_nothing_published(&self) -> &Self {
        let published = self.published();
        assert!(
            published.is_empty(),
            "messages were published to Kafka unexpectedly: {}",
            summary(&published)
        );
        self
    }
}

fn summary(published: &[Message]) -> String {
    if published.is_empty() {
        return "nothing".to_owned();
    }

    published
        .iter()
        .map(|message| {
            let body = match message.raw_body() {
                Some(raw) => format!("{} raw bytes", raw.len()),
                None => message.body().to_string(),
            };
            format!("`{}` {body}", message.topic().unwrap_or_default())
        })
        .collect::<Vec<_>>()
        .join("; ")
}
