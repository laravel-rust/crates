use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{Error, Target};

/// The language every OneSignal message has to include.
const ENGLISH: &str = "en";

/// A push notification.
///
/// ```
/// use laravel_onesignal_channel::{OneSignalMessage, WebButton};
///
/// let message = OneSignalMessage::new()
///     .subject("Your account was approved!")
///     .body("Click here to see details.")
///     .url("https://example.com/account")
///     .web_button(
///         WebButton::new("link-1")
///             .text("Click here")
///             .icon("https://example.com/icon.png")
///             .url("https://example.com/account"),
///     );
/// ```
///
/// Plain text converts into a message with that body, so a notification's method can
/// return a `String`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[must_use]
pub struct OneSignalMessage {
    contents: BTreeMap<String, String>,
    headings: BTreeMap<String, String>,
    subtitles: BTreeMap<String, String>,
    url: Option<String>,
    icon: Option<String>,
    image: Option<String>,
    buttons: Vec<Button>,
    web_buttons: Vec<WebButton>,
    data: Map<String, Value>,
    template: Option<String>,
    name: Option<String>,
    ttl: Option<u64>,
    priority: Option<Priority>,
    collapse_id: Option<String>,
    idempotency_key: Option<String>,
    silent: bool,
    parameters: Map<String, Value>,
}

/// How urgently a notification is delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    /// Delivered at once. This is OneSignal's default.
    High,
    /// Delivered when it suits the device, which saves battery.
    Normal,
}

/// An action button on an iOS or Android notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[must_use]
pub struct Button {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
}

impl Button {
    /// A button your app recognizes by this ID when it is tapped.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            text: None,
            icon: None,
        }
    }

    /// The button's label.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// The button's icon, which only Android shows.
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

/// An action button on a web push notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[must_use]
pub struct WebButton {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

impl WebButton {
    /// A button identified by this ID.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            text: None,
            icon: None,
            url: None,
        }
    }

    /// The button's label.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// The URL of the button's icon.
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// The page the button opens.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }
}

impl OneSignalMessage {
    /// An empty message. Give it at least a [`body`](Self::body).
    pub fn new() -> Self {
        Self::default()
    }

    /// The notification's title.
    pub fn subject(self, subject: impl Into<String>) -> Self {
        self.subject_in(ENGLISH, subject)
    }

    /// The title in another language, by its code, such as `es`. OneSignal shows each user
    /// the language of their device, and English where there is no translation.
    pub fn subject_in(mut self, language: impl Into<String>, subject: impl Into<String>) -> Self {
        self.headings.insert(language.into(), subject.into());
        self
    }

    /// The notification's text.
    pub fn body(self, body: impl Into<String>) -> Self {
        self.body_in(ENGLISH, body)
    }

    /// The text in another language, by its code. The English text is still needed.
    pub fn body_in(mut self, language: impl Into<String>, body: impl Into<String>) -> Self {
        self.contents.insert(language.into(), body.into());
        self
    }

    /// A second line under the title, which iOS shows.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitles.insert(ENGLISH.to_owned(), subtitle.into());
        self
    }

    /// The page that opens when the notification is tapped.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// The URL of the notification's icon, for web push and Android.
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// The URL of a large image to show in the notification, on every platform that has one.
    pub fn image(mut self, image: impl Into<String>) -> Self {
        self.image = Some(image.into());
        self
    }

    /// Add an action button for iOS and Android. A notification shows up to three.
    pub fn button(mut self, button: Button) -> Self {
        self.buttons.push(button);
        self
    }

    /// Add an action button for web push. A notification shows up to two.
    pub fn web_button(mut self, button: WebButton) -> Self {
        self.web_buttons.push(button);
        self
    }

    /// Attach a value your app receives with the notification. It isn't shown to the user.
    pub fn data(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.data.insert(key.into(), value.into());
        self
    }

    /// Send a template you made in the OneSignal dashboard, by its ID. A message that uses a
    /// template doesn't need a body.
    pub fn template(mut self, id: impl Into<String>) -> Self {
        self.template = Some(id.into());
        self
    }

    /// A name for the notification in the OneSignal dashboard, which users don't see.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// How long OneSignal keeps trying to deliver to a device that is offline.
    pub fn ttl(mut self, ttl: Duration) -> Self {
        self.ttl = Some(ttl.as_secs());
        self
    }

    /// How urgently the notification is delivered.
    pub fn priority(mut self, priority: Priority) -> Self {
        self.priority = Some(priority);
        self
    }

    /// Replace an earlier notification with the same ID on the device, instead of stacking.
    pub fn collapse_id(mut self, id: impl Into<String>) -> Self {
        self.collapse_id = Some(id.into());
        self
    }

    /// A UUID that makes sending the same notification twice safe: OneSignal sends it once.
    pub fn idempotency_key(mut self, key: impl Into<String>) -> Self {
        self.idempotency_key = Some(key.into());
        self
    }

    /// Wake the app in the background without showing anything. A silent message carries
    /// [`data`](Self::data) and doesn't need a body.
    pub fn silent(mut self) -> Self {
        self.silent = true;
        self
    }

    /// Set any other field of
    /// [OneSignal's API](https://documentation.onesignal.com/reference/push-notification),
    /// such as `ios_sound` or `android_channel_id`. A parameter wins over what the other
    /// methods set.
    pub fn parameter(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.parameters.insert(key.into(), value.into());
        self
    }

    /// Check that OneSignal would take the message.
    ///
    /// # Errors
    ///
    /// Returns an error when the message has nothing to show, has text but none in English,
    /// links somewhere that isn't a web address, or has a button that isn't complete.
    pub fn validate(&self) -> Result<(), Error> {
        if self.contents.is_empty() {
            if self.template.is_none() && !self.silent {
                return Err(Error::EmptyMessage);
            }
        } else if !self.contents.contains_key(ENGLISH) {
            return Err(Error::MissingEnglish);
        }

        if let Some(url) = &self.url
            && !is_web_url(url)
        {
            return Err(Error::InvalidUrl(url.clone()));
        }

        for button in &self.buttons {
            if button.text.as_deref().is_none_or(str::is_empty) {
                return Err(Error::IncompleteButton(button.id.clone()));
            }
        }

        for button in &self.web_buttons {
            let Some(url) = button.url.as_deref() else {
                return Err(Error::IncompleteButton(button.id.clone()));
            };

            if button.text.as_deref().is_none_or(str::is_empty) {
                return Err(Error::IncompleteButton(button.id.clone()));
            }

            if !is_web_url(url) {
                return Err(Error::InvalidUrl(url.to_owned()));
            }
        }

        Ok(())
    }

    /// The request OneSignal receives for this message, an app and a target.
    #[must_use]
    pub fn to_payload(&self, app_id: &str, target: &Target) -> Value {
        let mut payload = Map::new();

        payload.insert("app_id".into(), json!(app_id));
        target.apply(&mut payload);

        if !self.contents.is_empty() {
            payload.insert("contents".into(), json!(self.contents));
        }
        if !self.headings.is_empty() {
            payload.insert("headings".into(), json!(self.headings));
        }
        if !self.subtitles.is_empty() {
            payload.insert("subtitle".into(), json!(self.subtitles));
        }
        if let Some(url) = &self.url {
            payload.insert("url".into(), json!(url));
        }
        if let Some(icon) = &self.icon {
            // One icon for the places that take a URL: web push and Android's large icon.
            for field in ["chrome_web_icon", "firefox_icon", "large_icon"] {
                payload.insert(field.into(), json!(icon));
            }
        }
        if let Some(image) = &self.image {
            payload.insert("big_picture".into(), json!(image));
            payload.insert("chrome_web_image".into(), json!(image));
            payload.insert("ios_attachments".into(), json!({ "id1": image }));
        }
        if !self.buttons.is_empty() {
            payload.insert("buttons".into(), json!(self.buttons));
        }
        if !self.web_buttons.is_empty() {
            payload.insert("web_buttons".into(), json!(self.web_buttons));
        }
        if !self.data.is_empty() {
            payload.insert("data".into(), Value::Object(self.data.clone()));
        }
        if let Some(template) = &self.template {
            payload.insert("template_id".into(), json!(template));
        }
        if let Some(name) = &self.name {
            payload.insert("name".into(), json!(name));
        }
        if let Some(ttl) = self.ttl {
            payload.insert("ttl".into(), json!(ttl));
        }
        if let Some(priority) = self.priority {
            let level = match priority {
                Priority::High => 10,
                Priority::Normal => 5,
            };
            payload.insert("priority".into(), json!(level));
        }
        if let Some(collapse_id) = &self.collapse_id {
            payload.insert("collapse_id".into(), json!(collapse_id));
        }
        if let Some(key) = &self.idempotency_key {
            payload.insert("idempotency_key".into(), json!(key));
        }
        if self.silent {
            payload.insert("content_available".into(), json!(true));
        }

        for (key, value) in &self.parameters {
            payload.insert(key.clone(), value.clone());
        }

        Value::Object(payload)
    }
}

impl From<String> for OneSignalMessage {
    fn from(body: String) -> Self {
        Self::new().body(body)
    }
}

impl From<&str> for OneSignalMessage {
    fn from(body: &str) -> Self {
        Self::new().body(body)
    }
}

/// Whether a link is one a browser can open.
pub(crate) fn is_web_url(url: &str) -> bool {
    ["https://", "http://"].iter().any(|scheme| {
        url.strip_prefix(scheme)
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(message: &OneSignalMessage) -> Value {
        message.to_payload("app-1", &Target::external_id(42))
    }

    #[test]
    fn a_plain_message_is_its_app_its_target_and_its_text() {
        assert_eq!(
            payload(&"Your order shipped.".into()),
            json!({
                "app_id": "app-1",
                "include_aliases": { "external_id": ["42"] },
                "target_channel": "push",
                "contents": { "en": "Your order shipped." },
            })
        );
    }

    #[test]
    fn every_part_of_a_message_has_its_field() {
        let message = OneSignalMessage::new()
            .subject("Order shipped")
            .body("Your order is on its way.")
            .subtitle("Order 1042")
            .subject_in("es", "Pedido enviado")
            .body_in("es", "Tu pedido va en camino.")
            .url("https://example.com/orders/1042")
            .icon("https://example.com/icon.png")
            .image("https://example.com/box.jpg")
            .button(Button::new("track").text("Track").icon("ic_track"))
            .button(Button::new("later").text("Later"))
            .web_button(
                WebButton::new("link-1")
                    .text("Click here")
                    .icon("https://example.com/a.png")
                    .url("https://example.com/orders/1042"),
            )
            .data("order_id", 1042)
            .data("express", true)
            .template("be4a8044-bbd6-11e4-a581-000c2940e62c")
            .name("Order shipped")
            .ttl(Duration::from_secs(3600))
            .priority(Priority::Normal)
            .collapse_id("order-1042")
            .idempotency_key("3f1d2c9e-0b1a-4e7b-9a53-6f2d8c1b7e10");

        assert_eq!(
            payload(&message),
            json!({
                "app_id": "app-1",
                "include_aliases": { "external_id": ["42"] },
                "target_channel": "push",
                "contents": { "en": "Your order is on its way.", "es": "Tu pedido va en camino." },
                "headings": { "en": "Order shipped", "es": "Pedido enviado" },
                "subtitle": { "en": "Order 1042" },
                "url": "https://example.com/orders/1042",
                "chrome_web_icon": "https://example.com/icon.png",
                "firefox_icon": "https://example.com/icon.png",
                "large_icon": "https://example.com/icon.png",
                "big_picture": "https://example.com/box.jpg",
                "chrome_web_image": "https://example.com/box.jpg",
                "ios_attachments": { "id1": "https://example.com/box.jpg" },
                "buttons": [
                    { "id": "track", "text": "Track", "icon": "ic_track" },
                    { "id": "later", "text": "Later" },
                ],
                "web_buttons": [{
                    "id": "link-1",
                    "text": "Click here",
                    "icon": "https://example.com/a.png",
                    "url": "https://example.com/orders/1042",
                }],
                "data": { "order_id": 1042, "express": true },
                "template_id": "be4a8044-bbd6-11e4-a581-000c2940e62c",
                "name": "Order shipped",
                "ttl": 3600,
                "priority": 5,
                "collapse_id": "order-1042",
                "idempotency_key": "3f1d2c9e-0b1a-4e7b-9a53-6f2d8c1b7e10",
            })
        );
    }

    #[test]
    fn a_parameter_sets_any_field_and_wins() {
        let message = OneSignalMessage::new()
            .body("Hello")
            .priority(Priority::High)
            .parameter("ios_sound", "ping.aiff")
            .parameter("ios_badgeCount", 3)
            .parameter("priority", 5)
            .parameter("target_channel", "push");

        let payload = payload(&message);

        assert_eq!(payload["ios_sound"], "ping.aiff");
        assert_eq!(payload["ios_badgeCount"], 3);
        assert_eq!(payload["priority"], 5);
    }

    #[test]
    fn a_silent_message_wakes_the_app_with_data() {
        let message = OneSignalMessage::new().silent().data("sync", "orders");

        assert!(message.validate().is_ok());
        assert_eq!(
            payload(&message),
            json!({
                "app_id": "app-1",
                "include_aliases": { "external_id": ["42"] },
                "target_channel": "push",
                "data": { "sync": "orders" },
                "content_available": true,
            })
        );
    }

    #[test]
    fn a_message_needs_something_to_show() {
        assert_eq!(OneSignalMessage::new().validate(), Err(Error::EmptyMessage));
        assert_eq!(
            OneSignalMessage::new().subject("Only a title").validate(),
            Err(Error::EmptyMessage)
        );

        assert!(OneSignalMessage::new().body("Text").validate().is_ok());
        assert!(OneSignalMessage::new().template("id").validate().is_ok());
        assert!(OneSignalMessage::new().silent().validate().is_ok());
    }

    #[test]
    fn text_in_another_language_needs_english_too() {
        assert_eq!(
            OneSignalMessage::new().body_in("es", "Hola").validate(),
            Err(Error::MissingEnglish)
        );
        assert!(
            OneSignalMessage::new()
                .body("Hello")
                .body_in("es", "Hola")
                .validate()
                .is_ok()
        );
    }

    #[test]
    fn links_must_be_web_addresses() {
        assert_eq!(
            OneSignalMessage::new()
                .body("x")
                .url("example.com")
                .validate(),
            Err(Error::InvalidUrl("example.com".into()))
        );
        assert_eq!(
            OneSignalMessage::new()
                .body("x")
                .url("myapp://orders")
                .validate(),
            Err(Error::InvalidUrl("myapp://orders".into()))
        );
        assert!(
            OneSignalMessage::new()
                .body("x")
                .url("https://example.com")
                .validate()
                .is_ok()
        );

        assert!(is_web_url("http://localhost:8000/a"));
        assert!(!is_web_url("https://"));
        assert!(!is_web_url("https:///nowhere"));
        assert!(!is_web_url("ftp://example.com"));
    }

    #[test]
    fn buttons_must_be_complete() {
        let incomplete = Err(Error::IncompleteButton("b".into()));

        assert_eq!(
            OneSignalMessage::new()
                .body("x")
                .button(Button::new("b"))
                .validate(),
            incomplete
        );
        assert_eq!(
            OneSignalMessage::new()
                .body("x")
                .button(Button::new("b").text(""))
                .validate(),
            incomplete
        );
        assert_eq!(
            OneSignalMessage::new()
                .body("x")
                .web_button(WebButton::new("b").text("Open"))
                .validate(),
            incomplete
        );
        assert_eq!(
            OneSignalMessage::new()
                .body("x")
                .web_button(WebButton::new("b").url("https://example.com"))
                .validate(),
            incomplete
        );
        assert_eq!(
            OneSignalMessage::new()
                .body("x")
                .web_button(WebButton::new("b").text("Open").url("/orders"))
                .validate(),
            Err(Error::InvalidUrl("/orders".into()))
        );
        assert!(
            OneSignalMessage::new()
                .body("x")
                .button(Button::new("a").text("Yes"))
                .web_button(WebButton::new("b").text("Open").url("https://example.com"))
                .validate()
                .is_ok()
        );
    }

    #[test]
    fn a_message_survives_a_queue() {
        let message = OneSignalMessage::new()
            .subject("Order shipped")
            .body("On its way.")
            .button(Button::new("track").text("Track"))
            .web_button(WebButton::new("w").text("Open").url("https://example.com"))
            .data("order_id", 1042)
            .priority(Priority::Normal)
            .ttl(Duration::from_secs(60))
            .silent()
            .parameter("ios_sound", "ping.aiff");

        let stored = serde_json::to_string(&message).unwrap();
        let restored: OneSignalMessage = serde_json::from_str(&stored).unwrap();

        assert_eq!(restored, message);
        assert_eq!(payload(&restored), payload(&message));

        // A message stored by a version with fewer fields still loads.
        let old: OneSignalMessage = serde_json::from_str(r#"{"contents":{"en":"Hi"}}"#).unwrap();
        assert_eq!(old, OneSignalMessage::new().body("Hi"));
    }
}
