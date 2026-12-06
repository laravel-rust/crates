//! What is sent to Rollbar: an item, and the parts it is made of.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{Map, Value, json};

use crate::level::Level;
use crate::scrub::Scrubber;

/// The longest person ID Rollbar keeps.
const PERSON_ID_LIMIT: usize = 40;

/// The longest username, email address, title and environment Rollbar keeps.
const TEXT_FIELD_LIMIT: usize = 255;

/// One occurrence sent to Rollbar: an error or a message, with what was known when it happened.
///
/// The fields are public, so a [`before_send`](crate::RollbarConfig::before_send) callback, the
/// closure of [`report_with`](crate::report_with) and a test can read and change them.
#[derive(Clone)]
#[non_exhaustive]
pub struct Item {
    /// How severe it is.
    pub level: Level,
    /// The error with its causes, or the message.
    pub body: Body,
    /// When it happened, in seconds since the Unix epoch.
    pub timestamp: i64,
    /// The environment the application runs in.
    pub environment: String,
    /// The version of the code, from `ROLLBAR_CODE_VERSION`.
    pub code_version: Option<String>,
    /// Where it happened: `GET /orders/{order}` for a request, the job's or the command's name.
    pub context: Option<String>,
    /// The request it happened in.
    pub request: Option<RequestInfo>,
    /// Who it happened to.
    pub person: Option<Person>,
    /// The server it happened on.
    pub server: Server,
    /// Anything else: Laravel's context, the job or command, and data your code added.
    pub custom: Map<String, Value>,
    /// Rollbar groups occurrences with the same fingerprint into one item. Left unset, Rollbar
    /// decides.
    pub fingerprint: Option<String>,
    /// The title of the item, in place of the one Rollbar makes from the error.
    pub title: Option<String>,
    /// The occurrence's own ID, which finds it in Rollbar.
    pub uuid: String,
    /// What happened before it in the same request, job or command, oldest first.
    pub telemetry: Vec<TelemetryEvent>,
    pub(crate) original: Option<laravel::Error>,
    /// The person that Laravel's context names, for when nothing better is known.
    pub(crate) context_person: Option<Person>,
}

impl fmt::Debug for Item {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Item")
            .field("level", &self.level)
            .field("body", &self.body)
            .field("timestamp", &self.timestamp)
            .field("environment", &self.environment)
            .field("code_version", &self.code_version)
            .field("context", &self.context)
            .field("request", &self.request)
            .field("person", &self.person)
            .field("server", &self.server)
            .field("custom", &self.custom)
            .field("fingerprint", &self.fingerprint)
            .field("title", &self.title)
            .field("uuid", &self.uuid)
            .field("telemetry", &self.telemetry)
            .finish_non_exhaustive()
    }
}

/// The main part of an item: an error with its causes, or a message.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Body {
    /// An error and its causes, the error itself first. Rollbar receives one as a `trace`, and
    /// several as a `trace_chain`.
    Trace(Vec<Trace>),
    /// A message, with data that came with it.
    Message(Message),
}

/// A message, as a logged message or [`log`](crate::log()) sends it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Message {
    /// The text.
    pub body: String,
    /// Data that came with it, such as the fields of a logged message.
    pub extra: Map<String, Value>,
}

/// One error, and where it came from.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Trace {
    /// What the error is.
    pub exception: Exception,
    /// The stack, with the most recent call last.
    pub frames: Vec<Frame>,
}

/// What an error is: its type and its message.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Exception {
    /// The error's type, such as `app::billing::PaymentError`, or `Panic`.
    pub class: String,
    /// The error's message.
    pub message: String,
    /// A description written for people, when there is one.
    pub description: Option<String>,
}

/// One frame of a stack.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Frame {
    /// The file, as a full path for your application's own files.
    pub filename: String,
    /// The line.
    pub lineno: Option<u32>,
    /// The column.
    pub colno: Option<u32>,
    /// The function, or the module the file holds.
    pub method: Option<String>,
    /// The line of code, when code context is sent.
    pub code: Option<String>,
    /// The lines of code before and after it, when code context is sent.
    pub context: Option<CodeContext>,
}

/// The lines of code around a frame's line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct CodeContext {
    /// The lines before.
    pub pre: Vec<String>,
    /// The lines after.
    pub post: Vec<String>,
}

/// The person an item happened to.
///
/// ```
/// use laravel_rollbar::Person;
///
/// let person = Person::new(42).username("sara").email("sara@example.com");
/// ```
///
/// Rollbar receives the username and the email address only when `ROLLBAR_CAPTURE_USERNAME`
/// and `ROLLBAR_CAPTURE_EMAIL` say so.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Person {
    /// The person's ID in your application, up to 40 characters.
    pub id: String,
    /// The person's username.
    pub username: Option<String>,
    /// The person's email address.
    pub email: Option<String>,
}

impl Person {
    /// A person with an ID, such as a user's primary key.
    #[must_use]
    pub fn new(id: impl ToString) -> Self {
        Self {
            id: id.to_string(),
            username: None,
            email: None,
        }
    }

    /// The person's username.
    #[must_use]
    pub fn username(mut self, username: impl Into<String>) -> Self {
        self.username = Some(username.into());
        self
    }

    /// The person's email address.
    #[must_use]
    pub fn email(mut self, email: impl Into<String>) -> Self {
        self.email = Some(email.into());
        self
    }
}

/// The request an item happened in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct RequestInfo {
    /// The URL, without its query string.
    pub url: Option<String>,
    /// The method, such as `POST`.
    pub method: Option<String>,
    /// The route's URI pattern, such as `/orders/{order}`.
    pub route: Option<String>,
    /// The request's ID, as the `X-Request-Id` header carries it.
    pub request_id: Option<String>,
    /// The client's IP address, unless `ROLLBAR_CAPTURE_IP` says otherwise.
    pub user_ip: Option<String>,
    /// The headers, when `ROLLBAR_CAPTURE_HEADERS` is on.
    pub headers: BTreeMap<String, String>,
    /// The query parameters, when `ROLLBAR_CAPTURE_QUERY` is on.
    pub query: BTreeMap<String, String>,
    /// The query string, when `ROLLBAR_CAPTURE_QUERY` is on.
    pub query_string: Option<String>,
}

/// The server an item happened on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Server {
    /// The server's name.
    pub host: Option<String>,
    /// Where your code is. Rollbar folds the frames outside it.
    pub root: Option<String>,
    /// The branch the code was built from.
    pub branch: Option<String>,
}

/// What kind of thing a telemetry event records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TelemetryKind {
    /// A message the application logged.
    Log,
    /// A request to another service.
    Network,
    /// Moving from one place to another.
    Navigation,
    /// An item reported earlier.
    Error,
    /// Anything else, such as a query or a job starting.
    Manual,
}

impl TelemetryKind {
    /// The kind as Rollbar writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Log => "log",
            Self::Network => "network",
            Self::Navigation => "navigation",
            Self::Error => "error",
            Self::Manual => "manual",
        }
    }
}

/// One event on the trail that leads up to an item.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TelemetryEvent {
    /// How severe the event was.
    pub level: Level,
    /// What kind of thing it records.
    pub kind: TelemetryKind,
    /// When it happened, in milliseconds since the Unix epoch.
    pub timestamp_ms: i64,
    /// What it says, such as `message` for a log line or `url` for a request.
    pub body: Map<String, Value>,
}

impl TelemetryEvent {
    pub(crate) fn new(kind: TelemetryKind, level: Level, timestamp_ms: i64) -> Self {
        Self {
            level,
            kind,
            timestamp_ms,
            body: Map::new(),
        }
    }

    /// Add one value to the event's body.
    #[must_use]
    pub(crate) fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.body.insert(key.to_owned(), value.into());
        self
    }

    fn to_json(&self) -> Value {
        json!({
            "level": self.level.as_str(),
            "type": self.kind.as_str(),
            "source": "server",
            "timestamp_ms": self.timestamp_ms,
            "body": self.body,
        })
    }
}

impl Item {
    pub(crate) fn new(level: Level, body: Body, uuid: String, timestamp: i64) -> Self {
        Self {
            level,
            body,
            timestamp,
            environment: String::new(),
            code_version: None,
            context: None,
            request: None,
            person: None,
            server: Server::default(),
            custom: Map::new(),
            fingerprint: None,
            title: None,
            uuid,
            telemetry: Vec::new(),
            original: None,
            context_person: None,
        }
    }

    /// The error's message, or the message's text.
    #[must_use]
    pub fn message(&self) -> &str {
        match &self.body {
            Body::Trace(traces) => traces
                .first()
                .map_or("", |trace| trace.exception.message.as_str()),
            Body::Message(message) => &message.body,
        }
    }

    /// The error's type, or `None` for a message.
    #[must_use]
    pub fn class(&self) -> Option<&str> {
        match &self.body {
            Body::Trace(traces) => traces.first().map(|trace| trace.exception.class.as_str()),
            Body::Message(_) => None,
        }
    }

    /// The error and its causes, the error itself first, or nothing for a message.
    #[must_use]
    pub fn traces(&self) -> &[Trace] {
        match &self.body {
            Body::Trace(traces) => traces,
            Body::Message(_) => &[],
        }
    }

    /// The error this item was made from, when it was made from a Rust error.
    #[must_use]
    pub fn original_error(&self) -> Option<&laravel::Error> {
        self.original.as_ref()
    }

    /// Add one value to the item's custom data.
    pub fn add_custom(&mut self, key: impl Into<String>, value: impl Into<Value>) -> &mut Self {
        self.custom.insert(key.into(), value.into());
        self
    }

    /// The item as Rollbar's item API receives it: the object under `data`.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut body = match &self.body {
            Body::Trace(traces) if traces.len() == 1 => json!({ "trace": trace_json(&traces[0]) }),
            Body::Trace(traces) => {
                json!({ "trace_chain": traces.iter().map(trace_json).collect::<Vec<_>>() })
            }
            Body::Message(message) => {
                let mut object = message.extra.clone();
                // The text is the one key the extra data can't take.
                object.insert("body".to_owned(), Value::from(message.body.as_str()));
                json!({ "message": object })
            }
        };
        if !self.telemetry.is_empty() {
            body["telemetry"] =
                Value::Array(self.telemetry.iter().map(TelemetryEvent::to_json).collect());
        }

        let mut data = json!({
            "environment": clip(&self.environment, TEXT_FIELD_LIMIT),
            "body": body,
            "level": self.level.as_str(),
            "timestamp": self.timestamp,
            "platform": std::env::consts::OS,
            "language": "rust",
            "framework": format!("laravel-rust {}", laravel::VERSION),
            "server": server_json(&self.server),
            "uuid": self.uuid,
            "notifier": {
                "name": "laravel-rollbar",
                "version": env!("CARGO_PKG_VERSION"),
            },
        });

        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                data[key] = value;
            }
        };
        put(
            "code_version",
            self.code_version.as_deref().map(Value::from),
        );
        put("context", self.context.as_deref().map(Value::from));
        put("request", self.request.as_ref().map(request_json));
        put("person", self.person.as_ref().map(person_json));
        put(
            "custom",
            (!self.custom.is_empty()).then(|| Value::Object(self.custom.clone())),
        );
        put("fingerprint", self.fingerprint.as_deref().map(Value::from));
        put(
            "title",
            self.title
                .as_deref()
                .map(|title| Value::from(clip(title, TEXT_FIELD_LIMIT))),
        );

        data
    }

    /// Replace the values of secret fields, wherever they are.
    pub(crate) fn scrub(&mut self, scrubber: &Scrubber) {
        match &mut self.body {
            Body::Trace(traces) => {
                for trace in traces {
                    scrubber.scrub_string(&mut trace.exception.message);
                    if let Some(description) = &mut trace.exception.description {
                        scrubber.scrub_string(description);
                    }
                }
            }
            Body::Message(message) => {
                scrubber.scrub_string(&mut message.body);
                scrubber.scrub_map(&mut message.extra, "body.message");
            }
        }

        for (index, event) in self.telemetry.iter_mut().enumerate() {
            scrubber.scrub_map(&mut event.body, &format!("body.telemetry.{index}.body"));
        }

        if let Some(request) = &mut self.request {
            for (name, value) in &mut request.headers {
                if scrubber.hides(name) {
                    crate::scrub::SCRUBBED.clone_into(value);
                } else {
                    scrubber.scrub_string(value);
                }
            }
            for (name, value) in &mut request.query {
                if scrubber.hides(name) {
                    crate::scrub::SCRUBBED.clone_into(value);
                }
            }
            if let Some(query) = &mut request.query_string {
                scrubber.scrub_string(query);
            }
            if let Some(url) = &mut request.url {
                scrubber.scrub_string(url);
            }
        }

        scrubber.scrub_map(&mut self.custom, "custom");
        if let Some(title) = &mut self.title {
            scrubber.scrub_string(title);
        }
    }

    /// Keep the person's username and email address only where they may be sent.
    pub(crate) fn limit_person(&mut self, username: bool, email: bool) {
        if let Some(person) = &mut self.person {
            if !username {
                person.username = None;
            }
            if !email {
                person.email = None;
            }
        }
    }
}

fn trace_json(trace: &Trace) -> Value {
    let mut exception = json!({
        "class": trace.exception.class,
        "message": trace.exception.message,
    });
    if let Some(description) = &trace.exception.description {
        exception["description"] = Value::from(description.as_str());
    }

    json!({
        "frames": trace.frames.iter().map(frame_json).collect::<Vec<_>>(),
        "exception": exception,
    })
}

fn frame_json(frame: &Frame) -> Value {
    let mut object = json!({ "filename": frame.filename });

    if let Some(line) = frame.lineno {
        object["lineno"] = Value::from(line);
    }
    if let Some(column) = frame.colno {
        object["colno"] = Value::from(column);
    }
    if let Some(method) = &frame.method {
        object["method"] = Value::from(method.as_str());
    }
    if let Some(code) = &frame.code {
        object["code"] = Value::from(code.as_str());
    }
    if let Some(context) = &frame.context {
        object["context"] = json!({ "pre": context.pre, "post": context.post });
    }

    object
}

fn person_json(person: &Person) -> Value {
    let mut object = json!({ "id": clip(&person.id, PERSON_ID_LIMIT) });

    if let Some(username) = &person.username {
        object["username"] = Value::from(clip(username, TEXT_FIELD_LIMIT));
    }
    if let Some(email) = &person.email {
        object["email"] = Value::from(clip(email, TEXT_FIELD_LIMIT));
    }

    object
}

fn request_json(request: &RequestInfo) -> Value {
    let mut object = Map::new();
    let mut put = |key: &str, value: Option<&String>| {
        if let Some(value) = value {
            object.insert(key.to_owned(), Value::from(value.as_str()));
        }
    };

    put("url", request.url.as_ref());
    put("method", request.method.as_ref());
    put("route", request.route.as_ref());
    put("request_id", request.request_id.as_ref());
    put("user_ip", request.user_ip.as_ref());
    put("query_string", request.query_string.as_ref());

    if !request.headers.is_empty() {
        let headers: Map<String, Value> = request
            .headers
            .iter()
            .map(|(name, value)| (header_case(name), Value::from(value.as_str())))
            .collect();
        object.insert("headers".to_owned(), Value::Object(headers));
    }
    if !request.query.is_empty() {
        let query: Map<String, Value> = request
            .query
            .iter()
            .map(|(name, value)| (name.clone(), Value::from(value.as_str())))
            .collect();
        object.insert("GET".to_owned(), Value::Object(query));
    }

    Value::Object(object)
}

fn server_json(server: &Server) -> Value {
    let mut object = Map::new();

    for (key, value) in [
        ("host", &server.host),
        ("root", &server.root),
        ("branch", &server.branch),
    ] {
        if let Some(value) = value {
            object.insert(key.to_owned(), Value::from(value.as_str()));
        }
    }

    Value::Object(object)
}

/// A header's name as HTTP writes it, such as `Content-Type`.
fn header_case(name: &str) -> String {
    name.split('-')
        .map(|part| {
            let mut characters = part.chars();
            characters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(characters).collect()
            })
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// A text cut to at most `limit` bytes, on a character boundary.
pub(crate) fn clip(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }

    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }

    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(class: &str, message: &str, frames: Vec<Frame>) -> Trace {
        Trace {
            exception: Exception {
                class: class.to_owned(),
                message: message.to_owned(),
                description: None,
            },
            frames,
        }
    }

    fn frame(filename: &str, line: u32) -> Frame {
        Frame {
            filename: filename.to_owned(),
            lineno: Some(line),
            colno: None,
            method: Some("app::orders".to_owned()),
            code: None,
            context: None,
        }
    }

    fn item(body: Body) -> Item {
        let mut item = Item::new(
            Level::Error,
            body,
            "d4c7acef-55bf-4c9e-a95e-4fe9428a8287".to_owned(),
            1_796_500_000,
        );
        "production".clone_into(&mut item.environment);
        item
    }

    #[test]
    fn one_error_is_a_trace_and_an_error_with_causes_a_trace_chain() {
        let single = item(Body::Trace(vec![trace(
            "app::PaymentError",
            "declined",
            vec![frame("/srv/app/src/orders.rs", 12)],
        )]))
        .to_json();

        assert_eq!(
            single["body"]["trace"]["exception"]["class"],
            "app::PaymentError"
        );
        assert_eq!(single["body"]["trace"]["exception"]["message"], "declined");
        assert_eq!(
            single["body"]["trace"]["frames"][0]["filename"],
            "/srv/app/src/orders.rs"
        );
        assert_eq!(single["body"]["trace"]["frames"][0]["lineno"], 12);
        assert!(single["body"].get("trace_chain").is_none());

        let chained = item(Body::Trace(vec![
            trace("app::PaymentError", "declined", Vec::new()),
            trace("std::io::Error", "disk full", Vec::new()),
        ]))
        .to_json();

        assert!(chained["body"].get("trace").is_none());
        assert_eq!(chained["body"]["trace_chain"].as_array().unwrap().len(), 2);
        assert_eq!(
            chained["body"]["trace_chain"][1]["exception"]["class"],
            "std::io::Error"
        );
        assert_eq!(chained["body"]["trace_chain"][1]["frames"], json!([]));
    }

    #[test]
    fn a_message_keeps_its_data_beside_its_text() {
        let mut extra = Map::new();
        extra.insert("order".to_owned(), json!(7));
        extra.insert("body".to_owned(), json!("would hide the text"));

        let data = item(Body::Message(Message {
            body: "The warehouse didn't answer".to_owned(),
            extra,
        }))
        .to_json();

        assert_eq!(
            data["body"]["message"],
            json!({ "body": "The warehouse didn't answer", "order": 7 })
        );
    }

    #[test]
    fn the_data_has_what_rollbar_needs_and_leaves_out_what_is_unknown() {
        let data = item(Body::Message(Message {
            body: "hello".to_owned(),
            extra: Map::new(),
        }))
        .to_json();

        assert_eq!(data["environment"], "production");
        assert_eq!(data["level"], "error");
        assert_eq!(data["timestamp"], 1_796_500_000);
        assert_eq!(data["language"], "rust");
        assert_eq!(data["platform"], std::env::consts::OS);
        assert_eq!(data["uuid"], "d4c7acef-55bf-4c9e-a95e-4fe9428a8287");
        assert_eq!(data["notifier"]["name"], "laravel-rollbar");
        assert!(
            data["framework"]
                .as_str()
                .unwrap()
                .starts_with("laravel-rust ")
        );
        for absent in [
            "code_version",
            "context",
            "request",
            "person",
            "custom",
            "fingerprint",
            "title",
        ] {
            assert!(data.get(absent).is_none(), "{absent}");
        }
        assert!(data["body"].get("telemetry").is_none());
    }

    #[test]
    fn the_request_writes_header_names_as_http_does() {
        let mut item = item(Body::Message(Message {
            body: "hello".to_owned(),
            extra: Map::new(),
        }));
        let mut request = RequestInfo {
            url: Some("https://shop.test/orders/5".to_owned()),
            method: Some("POST".to_owned()),
            route: Some("/orders/{order}".to_owned()),
            ..RequestInfo::default()
        };
        request
            .headers
            .insert("content-type".to_owned(), "application/json".to_owned());
        request.query.insert("page".to_owned(), "2".to_owned());
        item.request = Some(request);

        let data = item.to_json();
        assert_eq!(
            data["request"],
            json!({
                "url": "https://shop.test/orders/5",
                "method": "POST",
                "route": "/orders/{order}",
                "headers": { "Content-Type": "application/json" },
                "GET": { "page": "2" },
            })
        );
    }

    #[test]
    fn a_long_person_id_is_cut_to_what_rollbar_keeps() {
        let mut item = item(Body::Message(Message {
            body: "hello".to_owned(),
            extra: Map::new(),
        }));
        item.person = Some(Person::new("x".repeat(60)).email("sara@example.com"));

        let data = item.to_json();
        assert_eq!(data["person"]["id"].as_str().unwrap().len(), 40);
        assert_eq!(data["person"]["email"], "sara@example.com");
        assert!(data["person"].get("username").is_none());
    }

    #[test]
    fn the_username_and_email_go_only_where_they_may() {
        let mut item = item(Body::Message(Message {
            body: "hello".to_owned(),
            extra: Map::new(),
        }));
        item.person = Some(Person::new(7).username("sara").email("sara@example.com"));

        item.limit_person(true, false);
        assert_eq!(
            item.person,
            Some(Person {
                id: "7".to_owned(),
                username: Some("sara".to_owned()),
                email: None,
            })
        );
    }

    #[test]
    fn telemetry_is_written_as_rollbar_reads_it() {
        let mut item = item(Body::Message(Message {
            body: "hello".to_owned(),
            extra: Map::new(),
        }));
        item.telemetry.push(
            TelemetryEvent::new(TelemetryKind::Log, Level::Info, 1_796_500_000_123)
                .with("message", "Cart loaded"),
        );

        assert_eq!(
            item.to_json()["body"]["telemetry"],
            json!([{
                "level": "info",
                "type": "log",
                "source": "server",
                "timestamp_ms": 1_796_500_000_123_i64,
                "body": { "message": "Cart loaded" },
            }])
        );
    }

    #[test]
    fn header_names_are_capitalized_like_http() {
        assert_eq!(header_case("content-type"), "Content-Type");
        assert_eq!(header_case("x-request-id"), "X-Request-Id");
        assert_eq!(header_case("accept"), "Accept");
    }
}
