use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::Error;

/// The largest payload APNs accepts, in bytes, and the larger one it accepts for VoIP.
const PAYLOAD_LIMIT: usize = 4096;
const VOIP_PAYLOAD_LIMIT: usize = 5120;

/// The longest collapse ID APNs accepts, in bytes.
const COLLAPSE_ID_LIMIT: usize = 64;

/// A push notification for an Apple device.
///
/// ```
/// use laravel_apn::ApnMessage;
///
/// let message = ApnMessage::new()
///     .badge(1)
///     .title("Account approved")
///     .body("Your account was approved!");
/// ```
///
/// Plain text converts into a message with that body, so a notification's method can
/// return a `String`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[must_use]
pub struct ApnMessage {
    title: Option<String>,
    subtitle: Option<String>,
    body: Option<String>,
    title_loc_key: Option<String>,
    title_loc_args: Vec<String>,
    loc_key: Option<String>,
    loc_args: Vec<String>,
    action_loc_key: Option<String>,
    badge: Option<u32>,
    sound: Option<String>,
    category: Option<String>,
    thread_id: Option<String>,
    content_available: bool,
    mutable_content: bool,
    interruption_level: Option<InterruptionLevel>,
    push_type: Option<PushType>,
    priority: Option<Priority>,
    expiration: Option<i64>,
    collapse_id: Option<String>,
    apns_id: Option<String>,
    topic: Option<String>,
    aps: Map<String, Value>,
    custom: Map<String, Value>,
}

/// What kind of notification a message is, which APNs has to be told.
///
/// A message works its own type out: [`Background`](Self::Background) when it only wakes the
/// app, and [`Alert`](Self::Alert) otherwise. Set one of the others yourself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushType {
    /// Something the user sees or hears: an alert, a badge or a sound.
    Alert,
    /// New content for the app to fetch in the background, with nothing shown.
    Background,
    /// An incoming voice-over-IP call.
    Voip,
    /// An update for a watchOS complication.
    Complication,
    /// A change for a File Provider extension.
    FileProvider,
    /// An update to a Live Activity.
    LiveActivity,
    /// A request for the user's location.
    Location,
    /// An update for a Push to Talk service.
    PushToTalk,
    /// A reload for widgets made with WidgetKit.
    Widgets,
    /// A reload for a control.
    Controls,
    /// A request for a managed device to contact its MDM server. Set the
    /// [topic](ApnMessage::topic) yourself: it comes from the MDM certificate.
    Mdm,
}

impl PushType {
    /// The value of the `apns-push-type` header.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Alert => "alert",
            Self::Background => "background",
            Self::Voip => "voip",
            Self::Complication => "complication",
            Self::FileProvider => "fileprovider",
            Self::LiveActivity => "liveactivity",
            Self::Location => "location",
            Self::PushToTalk => "pushtotalk",
            Self::Widgets => "widgets",
            Self::Controls => "controls",
            Self::Mdm => "mdm",
        }
    }

    /// What APNs wants added to the app's bundle ID to make the topic for this type.
    const fn topic_suffix(self) -> &'static str {
        match self {
            Self::Alert | Self::Background | Self::Mdm => "",
            Self::Voip => ".voip",
            Self::Complication => ".complication",
            Self::FileProvider => ".pushkit.fileprovider",
            Self::LiveActivity => ".push-type.liveactivity",
            Self::Location => ".location-query",
            Self::PushToTalk => ".voip-ptt",
            Self::Widgets => ".push-type.widgets",
            Self::Controls => ".push-type.controls",
        }
    }
}

/// How urgently APNs delivers a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    /// At once. This is what APNs does when it isn't told.
    High,
    /// When it suits the device's battery. Background notifications must use this.
    Low,
}

/// How much a notification may interrupt the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InterruptionLevel {
    /// Added to the notification list without lighting the screen or playing a sound.
    Passive,
    /// Shown at once, lighting the screen and playing a sound. This is the default.
    Active,
    /// Shown at once, even through a Focus the user allows time-sensitive notifications in.
    TimeSensitive,
    /// Shown at once, even when the device is muted. Needs an entitlement from Apple.
    Critical,
}

impl ApnMessage {
    /// An empty message.
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty message that starts, updates or ends a Live Activity. Give it an
    /// [`event`](Self::event), a [`timestamp`](Self::timestamp) and a
    /// [`content_state`](Self::content_state).
    pub fn live_activity() -> Self {
        Self::new().push_type(PushType::LiveActivity)
    }

    /// The alert's title.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// A second line under the title.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// The alert's text.
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// The key of a title in the app's own `Localizable.strings`, shown in the user's
    /// language instead of [`title`](Self::title).
    pub fn title_loc_key(mut self, key: impl Into<String>) -> Self {
        self.title_loc_key = Some(key.into());
        self
    }

    /// The values that replace the placeholders in the localized title.
    pub fn title_loc_args<I>(mut self, arguments: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        self.title_loc_args = arguments.into_iter().map(Into::into).collect();
        self
    }

    /// The key of a text in the app's own `Localizable.strings`, shown in the user's language
    /// instead of [`body`](Self::body).
    pub fn loc_key(mut self, key: impl Into<String>) -> Self {
        self.loc_key = Some(key.into());
        self
    }

    /// The values that replace the placeholders in the localized text.
    pub fn loc_args<I>(mut self, arguments: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        self.loc_args = arguments.into_iter().map(Into::into).collect();
        self
    }

    /// The key of a localized label for the alert's action button.
    pub fn action_loc_key(mut self, key: impl Into<String>) -> Self {
        self.action_loc_key = Some(key.into());
        self
    }

    /// The number on the app's icon. Zero removes it.
    pub fn badge(mut self, badge: u32) -> Self {
        self.badge = Some(badge);
        self
    }

    /// The sound to play: `default` for the system's, or the name of a sound file in the app.
    pub fn sound(mut self, sound: impl Into<String>) -> Self {
        self.sound = Some(sound.into());
        self
    }

    /// A sound for a critical alert, which plays even when the device is muted. The volume
    /// goes from `0.0` to `1.0`. The app needs Apple's critical alerts entitlement.
    pub fn critical_sound(self, name: impl Into<String>, volume: f64) -> Self {
        self.aps(
            "sound",
            json!({ "critical": 1, "name": name.into(), "volume": volume }),
        )
    }

    /// The notification's category, which decides the actions the app offers with it.
    pub fn category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(category.into());
        self
    }

    /// An ID that groups notifications together in Notification Center.
    pub fn thread_id(mut self, thread_id: impl Into<String>) -> Self {
        self.thread_id = Some(thread_id.into());
        self
    }

    /// Wake the app in the background to fetch new content. A message with only this, and
    /// maybe [`custom`](Self::custom) data, is a silent background notification.
    pub fn content_available(mut self) -> Self {
        self.content_available = true;
        self
    }

    /// Let the app's notification service extension change the notification before it is
    /// shown, to download an image for it, for example.
    pub fn mutable_content(mut self) -> Self {
        self.mutable_content = true;
        self
    }

    /// How much the notification may interrupt the user.
    pub fn interruption_level(mut self, level: InterruptionLevel) -> Self {
        self.interruption_level = Some(level);
        self
    }

    /// Say what kind of notification this is, when the message can't work it out.
    pub fn push_type(mut self, push_type: PushType) -> Self {
        self.push_type = Some(push_type);
        self
    }

    /// How urgently APNs delivers the notification.
    pub fn priority(mut self, priority: Priority) -> Self {
        self.priority = Some(priority);
        self
    }

    /// The moment after which the notification is no longer worth delivering. Until then,
    /// APNs keeps it for a device that is offline.
    pub fn expires_at(mut self, moment: impl Into<Timestamp>) -> Self {
        self.expiration = Some(moment.into().as_second());
        self
    }

    /// Try to deliver once and don't keep the notification for a device that is offline.
    pub fn deliver_once(mut self) -> Self {
        self.expiration = Some(0);
        self
    }

    /// Replace an earlier notification that has the same ID on the device, instead of adding
    /// another. At most 64 bytes.
    pub fn collapse_id(mut self, collapse_id: impl Into<String>) -> Self {
        self.collapse_id = Some(collapse_id.into());
        self
    }

    /// A UUID of your own to track the notification by. APNs makes one up otherwise.
    pub fn apns_id(mut self, apns_id: impl Into<String>) -> Self {
        self.apns_id = Some(apns_id.into());
        self
    }

    /// Send to another topic than the configured bundle ID with the push type's suffix.
    pub fn topic(mut self, topic: impl Into<String>) -> Self {
        self.topic = Some(topic.into());
        self
    }

    /// The values for the placeholders in a Safari website's URL format, for a web push
    /// notification.
    pub fn url_args<I>(self, arguments: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        let arguments: Vec<String> = arguments.into_iter().map(Into::into).collect();

        self.aps("url-args", arguments)
    }

    /// What a Live Activity message does: `start`, `update` or `end`.
    pub fn event(self, event: impl Into<String>) -> Self {
        self.aps("event", event.into())
    }

    /// When a Live Activity message was made. APNs requires it, and the device drops a
    /// message older than the last one it showed.
    pub fn timestamp(self, moment: impl Into<Timestamp>) -> Self {
        self.aps("timestamp", moment.into().as_second())
    }

    /// The new state of a Live Activity, in the shape of the app's `ContentState`.
    pub fn content_state(self, state: impl Into<Value>) -> Self {
        self.aps("content-state", state)
    }

    /// The name of the app's `ActivityAttributes` type, for a message that starts a Live
    /// Activity.
    pub fn attributes_type(self, name: impl Into<String>) -> Self {
        self.aps("attributes-type", name.into())
    }

    /// One of the attributes of a Live Activity that is being started.
    pub fn attribute(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        let attributes = self
            .aps
            .entry("attributes")
            .or_insert_with(|| Value::Object(Map::new()));

        if let Some(attributes) = attributes.as_object_mut() {
            attributes.insert(key.into(), value.into());
        }

        self
    }

    /// When the system starts showing a Live Activity as out of date.
    pub fn stale_date(self, moment: impl Into<Timestamp>) -> Self {
        self.aps("stale-date", moment.into().as_second())
    }

    /// When the system removes a Live Activity that has ended from the Lock Screen.
    pub fn dismissal_date(self, moment: impl Into<Timestamp>) -> Self {
        self.aps("dismissal-date", moment.into().as_second())
    }

    /// Attach a value of your own, which the app reads from the notification's payload next
    /// to `aps`.
    pub fn custom(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.custom.insert(key.into(), value.into());
        self
    }

    /// Set any other key of the payload's `aps` dictionary, such as `relevance-score` or
    /// `target-content-id`. It wins over what the other methods set.
    pub fn aps(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.aps.insert(key.into(), value.into());
        self
    }

    /// Check that APNs would take the message.
    ///
    /// # Errors
    ///
    /// Returns an error when the message is empty, larger than APNs accepts, or has a
    /// collapse ID that is too long.
    pub fn validate(&self) -> Result<(), Error> {
        let payload = self.to_payload();

        if payload.as_object().is_some_and(|payload| {
            payload.len() == 1 && payload["aps"].as_object().is_some_and(Map::is_empty)
        }) {
            return Err(Error::EmptyMessage);
        }

        let bytes = payload.to_string().len();
        let limit = match self.resolved_push_type() {
            PushType::Voip => VOIP_PAYLOAD_LIMIT,
            _ => PAYLOAD_LIMIT,
        };

        if bytes > limit {
            return Err(Error::PayloadTooLarge { bytes, limit });
        }

        if let Some(collapse_id) = &self.collapse_id
            && collapse_id.len() > COLLAPSE_ID_LIMIT
        {
            return Err(Error::CollapseIdTooLong(collapse_id.len()));
        }

        Ok(())
    }

    /// The JSON payload APNs receives for this message.
    #[must_use]
    pub fn to_payload(&self) -> Value {
        let mut alert = Map::new();
        let mut put = |key: &str, value: &Option<String>| {
            if let Some(value) = value {
                alert.insert(key.to_owned(), json!(value));
            }
        };

        put("title", &self.title);
        put("subtitle", &self.subtitle);
        put("body", &self.body);
        put("title-loc-key", &self.title_loc_key);
        put("loc-key", &self.loc_key);
        put("action-loc-key", &self.action_loc_key);

        if !self.title_loc_args.is_empty() {
            alert.insert("title-loc-args".into(), json!(self.title_loc_args));
        }
        if !self.loc_args.is_empty() {
            alert.insert("loc-args".into(), json!(self.loc_args));
        }

        let mut aps = Map::new();

        if !alert.is_empty() {
            aps.insert("alert".into(), Value::Object(alert));
        }
        if let Some(badge) = self.badge {
            aps.insert("badge".into(), json!(badge));
        }
        if let Some(sound) = &self.sound {
            aps.insert("sound".into(), json!(sound));
        }
        if let Some(category) = &self.category {
            aps.insert("category".into(), json!(category));
        }
        if let Some(thread_id) = &self.thread_id {
            aps.insert("thread-id".into(), json!(thread_id));
        }
        if self.content_available {
            aps.insert("content-available".into(), json!(1));
        }
        if self.mutable_content {
            aps.insert("mutable-content".into(), json!(1));
        }
        if let Some(level) = self.interruption_level {
            aps.insert("interruption-level".into(), json!(level));
        }

        for (key, value) in &self.aps {
            aps.insert(key.clone(), value.clone());
        }

        // The custom values go in first, so that one named `aps` can't replace the real one.
        let mut payload = self.custom.clone();
        payload.insert("aps".into(), Value::Object(aps));

        Value::Object(payload)
    }

    /// The push type that was set, or the one the message's contents call for: a message that
    /// only wakes the app is a background notification, and any other is an alert.
    #[must_use]
    pub fn resolved_push_type(&self) -> PushType {
        self.push_type.unwrap_or_else(|| {
            let shows_something = self.title.is_some()
                || self.subtitle.is_some()
                || self.body.is_some()
                || self.title_loc_key.is_some()
                || self.loc_key.is_some()
                || self.badge.is_some()
                || self.sound.is_some()
                || ["alert", "badge", "sound"]
                    .iter()
                    .any(|key| self.aps.contains_key(*key));

            if self.content_available && !shows_something {
                PushType::Background
            } else {
                PushType::Alert
            }
        })
    }

    /// The topic for an app's bundle ID: the one that was set, or the bundle ID with what the
    /// push type adds to it.
    #[must_use]
    pub fn topic_for(&self, bundle_id: &str) -> String {
        self.topic
            .clone()
            .unwrap_or_else(|| format!("{bundle_id}{}", self.resolved_push_type().topic_suffix()))
    }

    /// The headers that describe the notification to APNs, beyond the topic and the token.
    pub(crate) fn headers(&self) -> Vec<(&'static str, String)> {
        let push_type = self.resolved_push_type();
        let mut headers = vec![("apns-push-type", push_type.as_str().to_owned())];

        // APNs refuses a background notification sent at high priority, so one that doesn't
        // say gets the low priority it needs.
        let priority = self
            .priority
            .or((push_type == PushType::Background).then_some(Priority::Low));

        if let Some(priority) = priority {
            let level = match priority {
                Priority::High => "10",
                Priority::Low => "5",
            };
            headers.push(("apns-priority", level.to_owned()));
        }
        if let Some(expiration) = self.expiration {
            headers.push(("apns-expiration", expiration.max(0).to_string()));
        }
        if let Some(collapse_id) = &self.collapse_id {
            headers.push(("apns-collapse-id", collapse_id.clone()));
        }
        if let Some(apns_id) = &self.apns_id {
            headers.push(("apns-id", apns_id.clone()));
        }

        headers
    }
}

impl From<String> for ApnMessage {
    fn from(body: String) -> Self {
        Self::new().body(body)
    }
}

impl From<&str> for ApnMessage {
    fn from(body: &str) -> Self {
        Self::new().body(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header<'a>(headers: &'a [(&'static str, String)], name: &str) -> Option<&'a str> {
        headers
            .iter()
            .find(|(header, _)| *header == name)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn a_plain_message_is_an_alert_with_a_body() {
        let message = ApnMessage::from("Your order shipped.");

        assert_eq!(
            message.to_payload(),
            json!({ "aps": { "alert": { "body": "Your order shipped." } } })
        );
        assert_eq!(message.resolved_push_type(), PushType::Alert);
        assert_eq!(message.headers(), [("apns-push-type", "alert".to_owned())]);
        assert_eq!(message.topic_for("com.example.App"), "com.example.App");
    }

    #[test]
    fn every_part_of_a_message_has_its_place_in_the_payload() {
        let message = ApnMessage::new()
            .title("Account approved")
            .subtitle("Welcome")
            .body("Your account was approved!")
            .badge(1)
            .sound("default")
            .category("ACCOUNT")
            .thread_id("account-42")
            .mutable_content()
            .content_available()
            .interruption_level(InterruptionLevel::TimeSensitive)
            .custom("account_id", 42)
            .custom("plan", "pro")
            .aps("relevance-score", 0.8);

        assert_eq!(
            message.to_payload(),
            json!({
                "aps": {
                    "alert": {
                        "title": "Account approved",
                        "subtitle": "Welcome",
                        "body": "Your account was approved!",
                    },
                    "badge": 1,
                    "sound": "default",
                    "category": "ACCOUNT",
                    "thread-id": "account-42",
                    "content-available": 1,
                    "mutable-content": 1,
                    "interruption-level": "time-sensitive",
                    "relevance-score": 0.8,
                },
                "account_id": 42,
                "plan": "pro",
            })
        );
    }

    #[test]
    fn localized_alerts_name_keys_and_their_arguments() {
        let message = ApnMessage::new()
            .title_loc_key("GAME_INVITE_TITLE")
            .title_loc_args(["Taylor"])
            .loc_key("GAME_INVITE_BODY")
            .loc_args(["Taylor", "Chess"])
            .action_loc_key("PLAY");

        assert_eq!(
            message.to_payload(),
            json!({ "aps": { "alert": {
                "title-loc-key": "GAME_INVITE_TITLE",
                "title-loc-args": ["Taylor"],
                "loc-key": "GAME_INVITE_BODY",
                "loc-args": ["Taylor", "Chess"],
                "action-loc-key": "PLAY",
            } } })
        );
        assert_eq!(message.resolved_push_type(), PushType::Alert);
    }

    #[test]
    fn a_message_that_only_wakes_the_app_is_a_background_notification() {
        let message = ApnMessage::new()
            .content_available()
            .custom("sync", "orders");

        assert_eq!(
            message.to_payload(),
            json!({ "aps": { "content-available": 1 }, "sync": "orders" })
        );
        assert_eq!(message.resolved_push_type(), PushType::Background);
        assert_eq!(
            message.headers(),
            [
                ("apns-push-type", "background".to_owned()),
                ("apns-priority", "5".to_owned()),
            ]
        );

        // With something to show as well, it is an alert that also wakes the app.
        let message = ApnMessage::new().content_available().badge(3);
        assert_eq!(message.resolved_push_type(), PushType::Alert);
        assert_eq!(header(&message.headers(), "apns-priority"), None);
    }

    #[test]
    fn delivery_options_become_headers() {
        let message = ApnMessage::new()
            .body("Hello")
            .priority(Priority::Low)
            .expires_at(Timestamp::from_second(1_800_000_000).unwrap())
            .collapse_id("order-1042")
            .apns_id("123e4567-e89b-12d3-a456-4266554400a0");

        assert_eq!(
            message.headers(),
            [
                ("apns-push-type", "alert".to_owned()),
                ("apns-priority", "5".to_owned()),
                ("apns-expiration", "1800000000".to_owned()),
                ("apns-collapse-id", "order-1042".to_owned()),
                ("apns-id", "123e4567-e89b-12d3-a456-4266554400a0".to_owned()),
            ]
        );

        let headers = ApnMessage::new()
            .body("Hello")
            .priority(Priority::High)
            .deliver_once()
            .headers();
        assert_eq!(header(&headers, "apns-priority"), Some("10"));
        assert_eq!(header(&headers, "apns-expiration"), Some("0"));
    }

    #[test]
    fn each_push_type_has_its_header_and_its_topic() {
        let topic = |push_type| {
            ApnMessage::new()
                .body("x")
                .push_type(push_type)
                .topic_for("com.example.App")
        };

        assert_eq!(topic(PushType::Alert), "com.example.App");
        assert_eq!(topic(PushType::Background), "com.example.App");
        assert_eq!(topic(PushType::Voip), "com.example.App.voip");
        assert_eq!(
            topic(PushType::Complication),
            "com.example.App.complication"
        );
        assert_eq!(
            topic(PushType::FileProvider),
            "com.example.App.pushkit.fileprovider"
        );
        assert_eq!(
            topic(PushType::LiveActivity),
            "com.example.App.push-type.liveactivity"
        );
        assert_eq!(topic(PushType::Location), "com.example.App.location-query");
        assert_eq!(topic(PushType::PushToTalk), "com.example.App.voip-ptt");
        assert_eq!(
            topic(PushType::Widgets),
            "com.example.App.push-type.widgets"
        );
        assert_eq!(
            topic(PushType::Controls),
            "com.example.App.push-type.controls"
        );
        assert_eq!(topic(PushType::Mdm), "com.example.App");

        assert_eq!(
            ApnMessage::new()
                .push_type(PushType::Mdm)
                .topic("com.apple.mgmt.External.1")
                .topic_for("com.example.App"),
            "com.apple.mgmt.External.1"
        );

        for (push_type, header) in [
            (PushType::Alert, "alert"),
            (PushType::Background, "background"),
            (PushType::Voip, "voip"),
            (PushType::Complication, "complication"),
            (PushType::FileProvider, "fileprovider"),
            (PushType::LiveActivity, "liveactivity"),
            (PushType::Location, "location"),
            (PushType::PushToTalk, "pushtotalk"),
            (PushType::Widgets, "widgets"),
            (PushType::Controls, "controls"),
            (PushType::Mdm, "mdm"),
        ] {
            assert_eq!(push_type.as_str(), header);
        }
    }

    #[test]
    fn an_aps_key_wins_and_a_custom_aps_cant_replace_the_real_one() {
        let message = ApnMessage::new()
            .body("Hello")
            .badge(1)
            .aps("badge", 9)
            .custom("aps", "not this");

        assert_eq!(
            message.to_payload(),
            json!({ "aps": { "alert": { "body": "Hello" }, "badge": 9 } })
        );
    }

    #[test]
    fn a_live_activity_message_has_its_own_keys() {
        let started = Timestamp::from_second(1_796_500_000).unwrap();
        let message = ApnMessage::live_activity()
            .event("start")
            .timestamp(started)
            .attributes_type("DeliveryAttributes")
            .attribute("order", 1042)
            .attribute("shop", "Anne's")
            .content_state(json!({ "driver": "Anne", "eta": 12 }))
            .stale_date(Timestamp::from_second(1_796_503_600).unwrap())
            .dismissal_date(Timestamp::from_second(1_796_507_200).unwrap())
            .title("Order 1042")
            .body("Your order is on its way.");

        assert_eq!(
            message.to_payload(),
            json!({ "aps": {
                "alert": { "title": "Order 1042", "body": "Your order is on its way." },
                "event": "start",
                "timestamp": 1_796_500_000,
                "attributes-type": "DeliveryAttributes",
                "attributes": { "order": 1042, "shop": "Anne's" },
                "content-state": { "driver": "Anne", "eta": 12 },
                "stale-date": 1_796_503_600,
                "dismissal-date": 1_796_507_200,
            } })
        );
        assert_eq!(message.resolved_push_type(), PushType::LiveActivity);
        assert_eq!(
            message.topic_for("com.example.App"),
            "com.example.App.push-type.liveactivity"
        );
        assert!(message.validate().is_ok());
    }

    #[test]
    fn a_critical_sound_and_url_arguments_go_into_aps() {
        let message = ApnMessage::new()
            .body("The door is open.")
            .sound("default")
            .critical_sound("alarm.caf", 0.8)
            .url_args(["orders", "1042"]);

        assert_eq!(
            message.to_payload(),
            json!({ "aps": {
                "alert": { "body": "The door is open." },
                "sound": { "critical": 1, "name": "alarm.caf", "volume": 0.8 },
                "url-args": ["orders", "1042"],
            } })
        );

        // An alert set through `aps` is still something to show, so the message is an alert.
        let message = ApnMessage::new()
            .content_available()
            .aps("alert", "Plain text");
        assert_eq!(message.resolved_push_type(), PushType::Alert);
        assert_eq!(
            message.to_payload(),
            json!({ "aps": { "alert": "Plain text", "content-available": 1 } })
        );
    }

    #[test]
    fn an_empty_message_is_refused() {
        assert_eq!(ApnMessage::new().validate(), Err(Error::EmptyMessage));
        assert_eq!(
            ApnMessage::new().collapse_id("x").validate(),
            Err(Error::EmptyMessage)
        );

        assert!(ApnMessage::new().body("Hello").validate().is_ok());
        assert!(ApnMessage::new().badge(0).validate().is_ok());
        assert!(ApnMessage::new().content_available().validate().is_ok());
        assert!(ApnMessage::new().custom("sync", true).validate().is_ok());
    }

    #[test]
    fn a_payload_larger_than_apns_accepts_is_refused() {
        let fits = ApnMessage::new().body("a".repeat(4096 - 29));
        assert_eq!(fits.to_payload().to_string().len(), 4096);
        assert!(fits.validate().is_ok());

        let too_large = ApnMessage::new().body("a".repeat(4096 - 28));
        assert_eq!(
            too_large.validate(),
            Err(Error::PayloadTooLarge {
                bytes: 4097,
                limit: 4096
            })
        );

        // VoIP notifications may be larger.
        assert!(
            too_large
                .clone()
                .push_type(PushType::Voip)
                .validate()
                .is_ok()
        );
        assert_eq!(
            ApnMessage::new()
                .body("a".repeat(6000))
                .push_type(PushType::Voip)
                .validate(),
            Err(Error::PayloadTooLarge {
                bytes: 6029,
                limit: 5120
            })
        );
    }

    #[test]
    fn a_collapse_id_has_a_limit() {
        assert!(
            ApnMessage::new()
                .body("x")
                .collapse_id("a".repeat(64))
                .validate()
                .is_ok()
        );
        assert_eq!(
            ApnMessage::new()
                .body("x")
                .collapse_id("a".repeat(65))
                .validate(),
            Err(Error::CollapseIdTooLong(65))
        );
    }

    #[test]
    fn a_message_survives_a_queue() {
        let message = ApnMessage::new()
            .title("Account approved")
            .body("Your account was approved!")
            .badge(1)
            .sound("default")
            .interruption_level(InterruptionLevel::TimeSensitive)
            .push_type(PushType::Alert)
            .priority(Priority::High)
            .expires_at(Timestamp::from_second(1_800_000_000).unwrap())
            .collapse_id("account")
            .custom("account_id", 42)
            .aps("target-content-id", "account");

        let stored = serde_json::to_string(&message).unwrap();
        let restored: ApnMessage = serde_json::from_str(&stored).unwrap();

        assert_eq!(restored, message);
        assert_eq!(restored.to_payload(), message.to_payload());
        assert_eq!(restored.headers(), message.headers());

        // A message stored by a version with fewer fields still loads.
        let old: ApnMessage = serde_json::from_str(r#"{"body":"Hi"}"#).unwrap();
        assert_eq!(old, ApnMessage::from("Hi"));
    }
}
