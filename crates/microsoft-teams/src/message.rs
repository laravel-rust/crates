use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::Error;

/// The Adaptive Card schema version sent when a message doesn't choose one.
///
/// Teams renders version 1.4 in every client, including mobile.
pub const DEFAULT_CARD_VERSION: &str = "1.4";

/// The mood of a message, shown as the color of its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    /// The client's normal text color.
    #[default]
    Default,
    /// Blue: something worth knowing.
    Info,
    /// Green: something went well.
    Success,
    /// Amber: something needs attention soon.
    Warning,
    /// Red: something failed.
    Error,
}

impl Tone {
    /// The Adaptive Card color name for this tone, if it has one.
    fn color(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Info => Some("Accent"),
            Self::Success => Some("Good"),
            Self::Warning => Some("Warning"),
            Self::Error => Some("Attention"),
        }
    }
}

/// One piece of a message's body, in the order it was added.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Block {
    Title { text: String },
    Text { text: String, subtle: bool },
    Facts { facts: Vec<(String, String)> },
    Image { url: String, alt: Option<String> },
    Element { json: Value },
}

/// A button under the message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Action {
    OpenUrl { title: String, url: String },
    Raw { json: Value },
}

/// A person the message mentions with `<at>Name</at>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Mention {
    id: String,
    name: String,
}

/// A message for a Microsoft Teams channel or chat, sent as an Adaptive Card.
///
/// Build one with the chained methods, in the order the parts should appear:
///
/// ```
/// use laravel_microsoft_teams::{TeamsMessage, Tone};
///
/// let message = TeamsMessage::new()
///     .tone(Tone::Success)
///     .title("Invoice paid")
///     .text("Invoice **#1042** was paid in full.")
///     .fact("Customer", "Acme Inc.")
///     .fact("Total", "$1,200.00")
///     .button("View invoice", "https://example.com/invoices/1042");
///
/// assert!(message.validate().is_ok());
/// ```
///
/// Titles, text, and fact values understand the Markdown that Teams supports in
/// Adaptive Cards: bold, italic, links, and lists.
///
/// A plain string converts into a message with one block of text, so a notification's
/// Teams method may return a `String`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[must_use]
pub struct TeamsMessage {
    tone: Tone,
    version: String,
    blocks: Vec<Block>,
    actions: Vec<Action>,
    mentions: Vec<Mention>,
    full_width: bool,
    fallback_text: Option<String>,
    card: Option<Value>,
}

impl Default for TeamsMessage {
    fn default() -> Self {
        Self::new()
    }
}

impl TeamsMessage {
    /// Start an empty message.
    pub fn new() -> Self {
        Self {
            tone: Tone::Default,
            version: DEFAULT_CARD_VERSION.to_owned(),
            blocks: Vec::new(),
            actions: Vec::new(),
            mentions: Vec::new(),
            full_width: false,
            fallback_text: None,
            card: None,
        }
    }

    /// Send an Adaptive Card you built yourself, such as one exported from the
    /// [Adaptive Cards Designer](https://adaptivecards.microsoft.com/designer).
    ///
    /// `card` is the card object itself, the one whose `type` is `AdaptiveCard`. The other
    /// builder methods have no effect on a message made this way.
    pub fn card(card: Value) -> Self {
        Self {
            card: Some(card),
            ..Self::new()
        }
    }

    /// Color the title to match the message's mood.
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// Add a large, bold heading.
    pub fn title(mut self, text: impl Into<String>) -> Self {
        self.blocks.push(Block::Title { text: text.into() });
        self
    }

    /// Add a paragraph of text. Markdown is rendered.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.blocks.push(Block::Text {
            text: text.into(),
            subtle: false,
        });
        self
    }

    /// Add a paragraph of quieter text, such as a timestamp or a footnote.
    pub fn subtle(mut self, text: impl Into<String>) -> Self {
        self.blocks.push(Block::Text {
            text: text.into(),
            subtle: true,
        });
        self
    }

    /// Add a name and value pair. Facts added one after another form a single list.
    pub fn fact(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let fact = (name.into(), value.into());

        if let Some(Block::Facts { facts }) = self.blocks.last_mut() {
            facts.push(fact);
        } else {
            self.blocks.push(Block::Facts { facts: vec![fact] });
        }

        self
    }

    /// Add several name and value pairs at once.
    pub fn facts<N, V>(mut self, facts: impl IntoIterator<Item = (N, V)>) -> Self
    where
        N: Into<String>,
        V: Into<String>,
    {
        for (name, value) in facts {
            self = self.fact(name, value);
        }

        self
    }

    /// Add an image from an `http` or `https` URL that Teams can reach.
    pub fn image(mut self, url: impl Into<String>) -> Self {
        self.blocks.push(Block::Image {
            url: url.into(),
            alt: None,
        });
        self
    }

    /// Add an image with a description for screen readers.
    pub fn image_with_alt(mut self, url: impl Into<String>, alt: impl Into<String>) -> Self {
        self.blocks.push(Block::Image {
            url: url.into(),
            alt: Some(alt.into()),
        });
        self
    }

    /// Add a button that opens a URL.
    pub fn button(mut self, title: impl Into<String>, url: impl Into<String>) -> Self {
        self.actions.push(Action::OpenUrl {
            title: title.into(),
            url: url.into(),
        });
        self
    }

    /// Mention a person, so Teams notifies them.
    ///
    /// `id` is the person's Microsoft Entra object ID or their user principal name, such as
    /// `taylor@example.com`. The mention shows where a title or text contains
    /// `<at>name</at>`, which [`TeamsMessage::at`] writes for you:
    ///
    /// ```
    /// use laravel_microsoft_teams::TeamsMessage;
    ///
    /// let message = TeamsMessage::new()
    ///     .text(format!("{} the deploy failed.", TeamsMessage::at("Taylor")))
    ///     .mention("taylor@example.com", "Taylor");
    ///
    /// assert!(message.validate().is_ok());
    /// ```
    pub fn mention(mut self, id: impl Into<String>, name: impl Into<String>) -> Self {
        self.mentions.push(Mention {
            id: id.into(),
            name: name.into(),
        });
        self
    }

    /// The text that marks where a [mention](Self::mention) of `name` appears.
    #[must_use]
    pub fn at(name: &str) -> String {
        format!("<at>{name}</at>")
    }

    /// Let the card use the full width of the channel instead of the default narrow column.
    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }

    /// The text a client shows when it can't render the card.
    pub fn fallback_text(mut self, text: impl Into<String>) -> Self {
        self.fallback_text = Some(text.into());
        self
    }

    /// Choose the Adaptive Card schema version, such as `"1.5"`.
    pub fn version(mut self, version: impl Into<String>) -> Self {
        self.version = version.into();
        self
    }

    /// Add any Adaptive Card element as JSON, such as a `ColumnSet` or a `Table`.
    pub fn element(mut self, element: Value) -> Self {
        self.blocks.push(Block::Element { json: element });
        self
    }

    /// Add any Adaptive Card action as JSON, such as an `Action.ShowCard`.
    pub fn action(mut self, action: Value) -> Self {
        self.actions.push(Action::Raw { json: action });
        self
    }

    /// Whether the message has nothing to show.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.card.is_none() && self.blocks.is_empty()
    }

    /// Check the message the way the channel does before it sends.
    ///
    /// # Errors
    ///
    /// Returns what Teams would refuse or silently drop: an empty message, a button or image
    /// whose URL isn't `http` or `https`, or a mention that no text refers to.
    pub fn validate(&self) -> Result<(), Error> {
        if self.card.is_some() {
            return Ok(());
        }

        if self.blocks.is_empty() {
            return Err(Error::EmptyMessage);
        }

        for block in &self.blocks {
            if let Block::Image { url, .. } = block {
                ensure_web_url(url)?;
            }
        }

        for action in &self.actions {
            if let Action::OpenUrl { url, .. } = action {
                ensure_web_url(url)?;
            }
        }

        for mention in &self.mentions {
            let tag = Self::at(&mention.name);
            let used = self.blocks.iter().any(|block| match block {
                Block::Title { text } | Block::Text { text, .. } => text.contains(&tag),
                Block::Facts { facts } => facts.iter().any(|(_, value)| value.contains(&tag)),
                Block::Element { json } => json.to_string().contains(&tag),
                Block::Image { .. } => false,
            });

            if !used {
                return Err(Error::UnusedMention(mention.name.clone()));
            }
        }

        Ok(())
    }

    /// The Adaptive Card this message renders to.
    #[must_use]
    pub fn to_card(&self) -> Value {
        if let Some(card) = &self.card {
            return card.clone();
        }

        let mut card = Map::new();
        card.insert(
            "$schema".into(),
            json!("http://adaptivecards.io/schemas/adaptive-card.json"),
        );
        card.insert("type".into(), json!("AdaptiveCard"));
        card.insert("version".into(), json!(self.version));
        card.insert(
            "body".into(),
            Value::Array(self.blocks.iter().map(|block| self.render(block)).collect()),
        );

        if !self.actions.is_empty() {
            let actions = self
                .actions
                .iter()
                .map(|action| match action {
                    Action::OpenUrl { title, url } => {
                        json!({ "type": "Action.OpenUrl", "title": title, "url": url })
                    }
                    Action::Raw { json } => json.clone(),
                })
                .collect();

            card.insert("actions".into(), Value::Array(actions));
        }

        if let Some(text) = &self.fallback_text {
            card.insert("fallbackText".into(), json!(text));
        }

        let mut teams = Map::new();

        if self.full_width {
            teams.insert("width".into(), json!("Full"));
        }

        if !self.mentions.is_empty() {
            let entities = self
                .mentions
                .iter()
                .map(|mention| {
                    json!({
                        "type": "mention",
                        "text": Self::at(&mention.name),
                        "mentioned": { "id": mention.id, "name": mention.name },
                    })
                })
                .collect();

            teams.insert("entities".into(), Value::Array(entities));
        }

        if !teams.is_empty() {
            card.insert("msteams".into(), Value::Object(teams));
        }

        Value::Object(card)
    }

    /// The JSON body posted to the webhook: a message with the card as its one attachment.
    #[must_use]
    pub fn to_payload(&self) -> Value {
        json!({
            "type": "message",
            "attachments": [{
                "contentType": "application/vnd.microsoft.card.adaptive",
                "contentUrl": null,
                "content": self.to_card(),
            }],
        })
    }

    fn render(&self, block: &Block) -> Value {
        match block {
            Block::Title { text } => {
                let mut title = json!({
                    "type": "TextBlock",
                    "text": text,
                    "size": "Large",
                    "weight": "Bolder",
                    "wrap": true,
                });

                if let Some(color) = self.tone.color() {
                    title["color"] = json!(color);
                }

                title
            }
            Block::Text { text, subtle } => {
                let mut paragraph = json!({ "type": "TextBlock", "text": text, "wrap": true });

                if *subtle {
                    paragraph["isSubtle"] = json!(true);
                }

                paragraph
            }
            Block::Facts { facts } => json!({
                "type": "FactSet",
                "facts": facts
                    .iter()
                    .map(|(name, value)| json!({ "title": name, "value": value }))
                    .collect::<Vec<_>>(),
            }),
            Block::Image { url, alt } => {
                let mut image = json!({ "type": "Image", "url": url });

                if let Some(alt) = alt {
                    image["altText"] = json!(alt);
                }

                image
            }
            Block::Element { json } => json.clone(),
        }
    }
}

impl From<String> for TeamsMessage {
    fn from(text: String) -> Self {
        Self::new().text(text)
    }
}

impl From<&str> for TeamsMessage {
    fn from(text: &str) -> Self {
        Self::new().text(text)
    }
}

/// Whether `url` is something Teams can open or load.
pub(crate) fn is_web_url(url: &str) -> bool {
    ["https://", "http://"]
        .iter()
        .any(|scheme| url.len() > scheme.len() && url.starts_with(scheme))
}

fn ensure_web_url(url: &str) -> Result<(), Error> {
    if is_web_url(url) {
        Ok(())
    } else {
        Err(Error::InvalidUrl(url.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_built_message_renders_an_adaptive_card_in_order() {
        let card = TeamsMessage::new()
            .tone(Tone::Error)
            .title("Deploy failed")
            .text("The **api** deploy failed.")
            .fact("Commit", "a1b2c3d")
            .fact("Branch", "main")
            .subtle("2 minutes ago")
            .image_with_alt("https://example.com/graph.png", "Error rate")
            .button("Open logs", "https://example.com/logs")
            .to_card();

        assert_eq!(card["type"], "AdaptiveCard");
        assert_eq!(card["version"], DEFAULT_CARD_VERSION);
        assert_eq!(
            card["$schema"],
            "http://adaptivecards.io/schemas/adaptive-card.json"
        );

        let body = card["body"].as_array().unwrap();
        assert_eq!(body.len(), 5);
        assert_eq!(
            body[0],
            json!({
                "type": "TextBlock",
                "text": "Deploy failed",
                "size": "Large",
                "weight": "Bolder",
                "wrap": true,
                "color": "Attention",
            })
        );
        assert_eq!(
            body[1],
            json!({ "type": "TextBlock", "text": "The **api** deploy failed.", "wrap": true })
        );
        assert_eq!(
            body[2],
            json!({
                "type": "FactSet",
                "facts": [
                    { "title": "Commit", "value": "a1b2c3d" },
                    { "title": "Branch", "value": "main" },
                ],
            })
        );
        assert_eq!(body[3]["isSubtle"], true);
        assert_eq!(
            body[4],
            json!({ "type": "Image", "url": "https://example.com/graph.png", "altText": "Error rate" })
        );
        assert_eq!(
            card["actions"],
            json!([{ "type": "Action.OpenUrl", "title": "Open logs", "url": "https://example.com/logs" }])
        );
        assert!(card.get("msteams").is_none());
        assert!(card.get("fallbackText").is_none());
    }

    #[test]
    fn the_payload_wraps_the_card_as_teams_expects() {
        let payload = TeamsMessage::from("Hello").to_payload();

        assert_eq!(payload["type"], "message");
        let attachments = payload["attachments"].as_array().unwrap();
        assert_eq!(attachments.len(), 1);
        assert_eq!(
            attachments[0]["contentType"],
            "application/vnd.microsoft.card.adaptive"
        );
        assert!(attachments[0]["contentUrl"].is_null());
        assert_eq!(attachments[0]["content"]["body"][0]["text"], "Hello");
    }

    #[test]
    fn facts_separated_by_other_blocks_stay_separate() {
        let card = TeamsMessage::new()
            .fact("A", "1")
            .text("Between")
            .facts([("B", "2"), ("C", "3")])
            .to_card();

        let body = card["body"].as_array().unwrap();
        assert_eq!(body.len(), 3);
        assert_eq!(body[0]["facts"].as_array().unwrap().len(), 1);
        assert_eq!(body[2]["facts"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn mentions_width_and_fallback_text_go_where_teams_reads_them() {
        let card = TeamsMessage::new()
            .text(format!("{} please review.", TeamsMessage::at("Taylor")))
            .mention("taylor@example.com", "Taylor")
            .full_width()
            .fallback_text("Taylor, please review.")
            .version("1.5")
            .to_card();

        assert_eq!(card["version"], "1.5");
        assert_eq!(card["fallbackText"], "Taylor, please review.");
        assert_eq!(card["msteams"]["width"], "Full");
        assert_eq!(
            card["msteams"]["entities"],
            json!([{
                "type": "mention",
                "text": "<at>Taylor</at>",
                "mentioned": { "id": "taylor@example.com", "name": "Taylor" },
            }])
        );
    }

    #[test]
    fn a_card_you_built_yourself_is_sent_untouched() {
        let card = json!({ "type": "AdaptiveCard", "version": "1.5", "body": [] });
        let message = TeamsMessage::card(card.clone()).title("ignored");

        assert_eq!(message.to_card(), card);
        assert!(message.validate().is_ok());
        assert!(!message.is_empty());
    }

    #[test]
    fn raw_elements_and_actions_pass_through() {
        let card = TeamsMessage::new()
            .element(json!({ "type": "ColumnSet", "columns": [] }))
            .action(json!({ "type": "Action.ShowCard", "title": "More" }))
            .to_card();

        assert_eq!(card["body"][0]["type"], "ColumnSet");
        assert_eq!(card["actions"][0]["type"], "Action.ShowCard");
    }

    #[test]
    fn validation_catches_what_teams_would_refuse() {
        assert_eq!(TeamsMessage::new().validate(), Err(Error::EmptyMessage));
        assert!(TeamsMessage::new().is_empty());

        assert_eq!(
            TeamsMessage::new()
                .text("Hi")
                .button("Open", "example.com")
                .validate(),
            Err(Error::InvalidUrl("example.com".into()))
        );

        assert_eq!(
            TeamsMessage::new()
                .image("ftp://example.com/a.png")
                .validate(),
            Err(Error::InvalidUrl("ftp://example.com/a.png".into()))
        );

        assert_eq!(
            TeamsMessage::new()
                .text("Nobody is tagged here.")
                .mention("taylor@example.com", "Taylor")
                .validate(),
            Err(Error::UnusedMention("Taylor".into()))
        );
    }

    #[test]
    fn a_message_survives_the_queue() {
        let message = TeamsMessage::new()
            .tone(Tone::Warning)
            .title("Disk almost full")
            .fact("Host", "db-1")
            .button("Open", "https://example.com")
            .mention("a@example.com", "A")
            .element(json!({ "type": "TextBlock", "text": "<at>A</at>" }));

        let stored = serde_json::to_string(&message).unwrap();
        let restored: TeamsMessage = serde_json::from_str(&stored).unwrap();

        assert_eq!(restored, message);
        assert_eq!(restored.to_payload(), message.to_payload());
    }
}
