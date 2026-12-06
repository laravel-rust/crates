//! An event: one error, with everything Bugsnag is told about it.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::breadcrumb::Breadcrumb;
use crate::redact::{FILTERED, Redactor};

/// The longest message kept for one exception.
const MESSAGE_LIMIT: usize = 10_000;

/// How serious an event is. Bugsnag lets you filter and alert on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// The application failed at what it was doing. The default for unhandled errors.
    Error,
    /// Something went wrong and the application carried on. The default for errors you
    /// report yourself.
    Warning,
    /// Worth knowing, not a problem.
    Info,
}

impl Severity {
    /// The severity as Bugsnag writes it: `error`, `warning` or `info`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

/// Why an event has the severity it has. Bugsnag reads it to tell handled errors from
/// unhandled ones, and you rarely set it yourself.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeverityReason {
    /// One of the reasons Bugsnag knows, such as `handledException`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Details some reasons carry, such as the framework a request failed in.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub attributes: Map<String, Value>,
}

impl SeverityReason {
    /// A reason without details.
    #[must_use]
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            attributes: Map::new(),
        }
    }

    /// Add a detail to the reason.
    #[must_use]
    pub fn with(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.attributes.insert(key.into(), value.into());
        self
    }

    /// An error the application reported and carried on from.
    pub(crate) fn handled_exception() -> Self {
        Self::new("handledException")
    }

    /// A name and a message the application reported.
    pub(crate) fn handled_error() -> Self {
        Self::new("handledError")
    }

    /// An error that failed a request.
    pub(crate) fn unhandled_in_request() -> Self {
        Self::new("unhandledExceptionMiddleware").with("framework", "Laravel Rust")
    }

    /// An error that failed a job, a command or other work.
    pub(crate) fn unhandled_exception() -> Self {
        Self::new("unhandledException")
    }

    /// A panic the framework caught.
    pub(crate) fn unhandled_panic() -> Self {
        Self::new("unhandledPanic")
    }

    /// A message the application logged.
    pub(crate) fn log(level: &str) -> Self {
        Self::new("log").with("level", level)
    }

    /// The severity your code gave when it reported the error.
    pub(crate) fn user_specified() -> Self {
        Self::new("userSpecifiedSeverity")
    }

    /// A severity one of your callbacks changed.
    pub(crate) fn callback_set() -> Self {
        Self::new("userCallbackSetSeverity")
    }
}

/// Who was using the application when the error happened.
///
/// ```
/// use laravel_bugsnag::User;
///
/// let user = User::new(42).name("Sara Lee").email("sara@example.com");
///
/// assert_eq!(user.id.as_deref(), Some("42"));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct User {
    /// Anything that tells this user from the others: an ID, or an IP address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The user's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The user's email address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

impl User {
    /// A user with an ID.
    #[must_use]
    pub fn new(id: impl ToString) -> Self {
        Self {
            id: Some(id.to_string()),
            ..Self::default()
        }
    }

    /// Set the user's name.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Set the user's email address.
    #[must_use]
    pub fn email(mut self, email: impl Into<String>) -> Self {
        self.email = Some(email.into());
        self
    }
}

/// A feature flag or experiment that was switched on when the error happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FeatureFlag {
    /// The flag's name.
    #[serde(rename = "featureFlag")]
    pub name: String,
    /// Which variant of the flag was active, when it has variants.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
}

impl FeatureFlag {
    /// A flag without a variant.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            variant: None,
        }
    }

    /// A flag with the variant that was active.
    #[must_use]
    pub fn with_variant(name: impl Into<String>, variant: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            variant: Some(variant.into()),
        }
    }
}

/// One line of a stack trace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stackframe {
    /// The source file, with the project root taken off the front.
    pub file: String,
    /// The line in the file.
    pub line_number: u32,
    /// The column in the line, when it is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column_number: Option<u32>,
    /// The function, or the module when the function isn't known.
    pub method: String,
    /// Whether the file belongs to your application, and not to a dependency.
    pub in_project: bool,
    /// The lines of code around the line, by line number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<BTreeMap<u32, String>>,
}

/// One error in an event. An error with causes becomes several, outermost first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exception {
    /// The error's type, which Bugsnag groups events by.
    pub error_class: String,
    /// The error's message.
    pub message: String,
    /// Where the error came from.
    pub stacktrace: Vec<Stackframe>,
}

/// The HTTP request the application was answering.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestInfo {
    /// The client's IP address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_ip: Option<String>,
    /// The request's headers. The values of headers that hold secrets are replaced.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// The request's method.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_method: Option<String>,
    /// The request's full URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The page the request came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referer: Option<String>,
    /// The query string's parameters. They are sent on the event's `request` tab.
    #[serde(skip)]
    pub params: Map<String, Value>,
    /// The request's ID, from `X-Request-Id`. It is sent on the event's `request` tab.
    #[serde(skip)]
    pub id: Option<String>,
}

/// The application the event came from.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    /// The application's version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The release stage, such as `production`.
    pub release_stage: String,
    /// What kind of work the process was doing: `HTTP`, `Queue` or `Console`.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// How long the process had been running, in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<u64>,
    /// The processor architecture the application was built for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binary_arch: Option<String>,
}

/// The machine the event came from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    /// The machine's hostname.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    /// The operating system, such as `linux`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_name: Option<String>,
    /// When the error happened, as an ISO 8601 time in UTC.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
}

/// The session an event belongs to. Bugsnag works out stability scores from sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    /// The session's ID.
    pub id: String,
    /// When the session started.
    pub started_at: String,
    /// How many events the session has had, this one included.
    pub events: SessionEvents,
}

/// How many handled and unhandled events a session has had.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SessionEvents {
    /// Errors the application reported and carried on from.
    pub handled: u32,
    /// Errors that failed what the application was doing.
    pub unhandled: u32,
}

/// One error, with everything Bugsnag is told about it.
///
/// Your [callbacks](crate::BugsnagConfig::on_error) receive every event before it is sent and
/// may change it, and [`BugsnagFake`](crate::BugsnagFake) hands events to your tests.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Event {
    /// The error and its causes, outermost first.
    pub exceptions: Vec<Exception>,
    /// What happened before the error, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub breadcrumbs: Vec<Breadcrumb>,
    /// The request the application was answering.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<RequestInfo>,
    /// What the application was doing: `GET /orders/{order}`, a job's name, a command's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// Set it to group events your own way instead of Bugsnag's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grouping_hash: Option<String>,
    /// Whether the error failed what the application was doing.
    pub unhandled: bool,
    /// How serious the event is.
    pub severity: Severity,
    /// Why the event has its severity.
    pub severity_reason: SeverityReason,
    /// Who was using the application.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<User>,
    /// The application.
    pub app: App,
    /// The machine.
    pub device: Device,
    /// The session the event belongs to, when sessions are captured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<Session>,
    /// The feature flags that were switched on.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub feature_flags: Vec<FeatureFlag>,
    /// Everything else, as tabs of keys and values. Bugsnag shows each tab on the event.
    #[serde(rename = "metaData", skip_serializing_if = "Map::is_empty")]
    pub metadata: Map<String, Value>,
    /// The error the event was made from.
    #[serde(skip)]
    pub(crate) original: Option<laravel::Error>,
}

impl Event {
    /// An event for one error, before the application's details are added.
    pub(crate) fn new(
        exceptions: Vec<Exception>,
        severity: Severity,
        reason: SeverityReason,
    ) -> Self {
        Self {
            exceptions,
            breadcrumbs: Vec::new(),
            request: None,
            context: None,
            grouping_hash: None,
            unhandled: false,
            severity,
            severity_reason: reason,
            user: None,
            app: App::default(),
            device: Device::default(),
            session: None,
            feature_flags: Vec::new(),
            metadata: Map::new(),
            original: None,
        }
    }

    /// The type of the error, such as `app::billing::PaymentError`.
    #[must_use]
    pub fn error_class(&self) -> &str {
        self.exceptions
            .first()
            .map_or("", |exception| exception.error_class.as_str())
    }

    /// The error's message.
    #[must_use]
    pub fn message(&self) -> &str {
        self.exceptions
            .first()
            .map_or("", |exception| exception.message.as_str())
    }

    /// The error the event was made from, when it was made from one. Use it to tell your own
    /// error types apart:
    ///
    /// ```
    /// # #[derive(Debug)] struct CardDeclined;
    /// # impl std::fmt::Display for CardDeclined {
    /// #     fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("declined") }
    /// # }
    /// # impl std::error::Error for CardDeclined {}
    /// # fn check(event: &laravel_bugsnag::Event) -> bool {
    /// event
    ///     .original_error()
    ///     .is_some_and(|error| error.is::<CardDeclined>())
    /// # }
    /// ```
    #[must_use]
    pub const fn original_error(&self) -> Option<&laravel::Error> {
        self.original.as_ref()
    }

    /// Change how serious the event is.
    pub const fn set_severity(&mut self, severity: Severity) -> &mut Self {
        self.severity = severity;
        self
    }

    /// Say what the application was doing.
    pub fn set_context(&mut self, context: impl Into<String>) -> &mut Self {
        self.context = Some(context.into());
        self
    }

    /// Group the event with every other event that has the same hash, whatever Bugsnag would
    /// have grouped it with.
    pub fn set_grouping_hash(&mut self, hash: impl Into<String>) -> &mut Self {
        self.grouping_hash = Some(hash.into());
        self
    }

    /// Say who was using the application.
    pub fn set_user(&mut self, user: User) -> &mut Self {
        self.user = Some(user);
        self
    }

    /// Add one value to a tab of the event. Bugsnag shows each tab by its name.
    ///
    /// ```
    /// # fn change(event: &mut laravel_bugsnag::Event) {
    /// event.add_metadata("order", "id", 1042);
    /// event.add_metadata("order", "total", "49.00");
    /// # }
    /// ```
    pub fn add_metadata(
        &mut self,
        tab: &str,
        key: impl Into<String>,
        value: impl Into<Value>,
    ) -> &mut Self {
        add_to_tab(&mut self.metadata, tab, key.into(), value.into());
        self
    }

    /// Remove a whole tab from the event.
    pub fn clear_metadata(&mut self, tab: &str) -> &mut Self {
        self.metadata.remove(tab);
        self
    }

    /// One value of a tab, when it is there.
    #[must_use]
    pub fn metadata_value(&self, tab: &str, key: &str) -> Option<&Value> {
        self.metadata.get(tab)?.get(key)
    }

    /// Add a feature flag, replacing one of the same name.
    pub fn add_feature_flag(&mut self, flag: FeatureFlag) -> &mut Self {
        self.feature_flags
            .retain(|existing| existing.name != flag.name);
        self.feature_flags.push(flag);
        self
    }

    /// Remove a feature flag.
    pub fn clear_feature_flag(&mut self, name: &str) -> &mut Self {
        self.feature_flags.retain(|flag| flag.name != name);
        self
    }

    /// The event as the JSON object Bugsnag receives.
    #[must_use]
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// Mark the event as an error that failed what the application was doing.
    pub(crate) fn mark_unhandled(&mut self, reason: SeverityReason) {
        self.unhandled = true;
        self.severity = Severity::Error;
        self.severity_reason = reason;
    }

    /// Replace everything that holds a secret, and cut what is too long to send.
    pub(crate) fn prepare(&mut self, redactor: &Redactor) {
        let mut metadata = Value::Object(std::mem::take(&mut self.metadata));
        redactor.redact(&mut metadata);
        if let Value::Object(metadata) = metadata {
            self.metadata = metadata;
        }

        if let Some(request) = &mut self.request {
            for (name, value) in &mut request.headers {
                if redactor.hides(name) {
                    FILTERED.clone_into(value);
                } else if value.contains("://") && value.contains('?') {
                    // A header that holds a URL, such as `Referer`.
                    *value = redactor.redact_url(value);
                }
            }
            if let Some(url) = &mut request.url {
                *url = redactor.redact_url(url);
            }
            if let Some(referer) = &mut request.referer {
                *referer = redactor.redact_url(referer);
            }
        }

        for breadcrumb in &mut self.breadcrumbs {
            let mut metadata = Value::Object(std::mem::take(&mut breadcrumb.metadata));
            redactor.redact(&mut metadata);
            if let Value::Object(metadata) = metadata {
                breadcrumb.metadata = metadata;
            }
        }

        for exception in &mut self.exceptions {
            if exception.message.len() > MESSAGE_LIMIT {
                let mut end = MESSAGE_LIMIT;
                while !exception.message.is_char_boundary(end) {
                    end -= 1;
                }
                exception.message.truncate(end);
                exception.message.push('…');
            }
        }
    }

    /// Make the event smaller, a step at a time, and say whether anything was left to drop.
    pub(crate) fn shrink(&mut self) -> bool {
        if !self.breadcrumbs.is_empty() {
            self.breadcrumbs.clear();
            return true;
        }
        if !self.metadata.is_empty() {
            self.metadata.clear();
            return true;
        }
        if self.exceptions.iter().any(|exception| {
            exception
                .stacktrace
                .iter()
                .any(|frame| frame.code.is_some())
        }) {
            for exception in &mut self.exceptions {
                for frame in &mut exception.stacktrace {
                    frame.code = None;
                }
            }
            return true;
        }

        false
    }
}

/// Put one value in a tab of metadata, making the tab when it isn't there.
pub(crate) fn add_to_tab(metadata: &mut Map<String, Value>, tab: &str, key: String, value: Value) {
    let entry = metadata
        .entry(tab.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));

    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    if let Value::Object(tab) = entry {
        tab.insert(key, value);
    }
}

/// Lay one set of tabs over another: values of the same tab and key are replaced.
pub(crate) fn merge_tabs(into: &mut Map<String, Value>, from: &Map<String, Value>) {
    for (tab, values) in from {
        match values {
            Value::Object(values) => {
                for (key, value) in values {
                    add_to_tab(into, tab, key.clone(), value.clone());
                }
            }
            other => {
                into.insert(tab.clone(), other.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::breadcrumb::BreadcrumbType;

    fn event() -> Event {
        let mut event = Event::new(
            vec![Exception {
                error_class: "app::billing::PaymentError".to_owned(),
                message: "The card was declined".to_owned(),
                stacktrace: vec![Stackframe {
                    file: "src/billing.rs".to_owned(),
                    line_number: 42,
                    column_number: Some(9),
                    method: "billing".to_owned(),
                    in_project: true,
                    code: Some(BTreeMap::from([
                        (41, "let a = 1;".to_owned()),
                        (42, "charge()?;".to_owned()),
                    ])),
                }],
            }],
            Severity::Warning,
            SeverityReason::handled_exception(),
        );
        event.app.release_stage = "production".to_owned();
        event
    }

    #[test]
    fn an_event_is_written_with_bugsnags_field_names() {
        let mut event = event();
        event.app.kind = Some("HTTP".to_owned());
        event.app.version = Some("1.4.0".to_owned());
        event.device.hostname = Some("web-1".to_owned());
        event.context = Some("GET /orders/{order}".to_owned());
        event.user = Some(User::new(7).email("sara@example.com"));
        event.feature_flags = vec![
            FeatureFlag::new("new-checkout"),
            FeatureFlag::with_variant("pricing", "b"),
        ];
        event.session = Some(Session {
            id: "abc".to_owned(),
            started_at: "2026-12-05T19:46:00Z".to_owned(),
            events: SessionEvents {
                handled: 1,
                unhandled: 0,
            },
        });
        event.request = Some(RequestInfo {
            client_ip: Some("203.0.113.9".to_owned()),
            headers: BTreeMap::from([("accept".to_owned(), "*/*".to_owned())]),
            http_method: Some("GET".to_owned()),
            url: Some("https://example.com/orders/5".to_owned()),
            referer: None,
            params: Map::new(),
            id: Some("req-1".to_owned()),
        });
        event.add_metadata("order", "id", 5);

        assert_eq!(
            event.to_json(),
            json!({
                "exceptions": [{
                    "errorClass": "app::billing::PaymentError",
                    "message": "The card was declined",
                    "stacktrace": [{
                        "file": "src/billing.rs",
                        "lineNumber": 42,
                        "columnNumber": 9,
                        "method": "billing",
                        "inProject": true,
                        "code": { "41": "let a = 1;", "42": "charge()?;" },
                    }],
                }],
                "request": {
                    "clientIp": "203.0.113.9",
                    "headers": { "accept": "*/*" },
                    "httpMethod": "GET",
                    "url": "https://example.com/orders/5",
                },
                "context": "GET /orders/{order}",
                "unhandled": false,
                "severity": "warning",
                "severityReason": { "type": "handledException" },
                "user": { "id": "7", "email": "sara@example.com" },
                "app": { "version": "1.4.0", "releaseStage": "production", "type": "HTTP" },
                "device": { "hostname": "web-1" },
                "session": {
                    "id": "abc",
                    "startedAt": "2026-12-05T19:46:00Z",
                    "events": { "handled": 1, "unhandled": 0 },
                },
                "featureFlags": [
                    { "featureFlag": "new-checkout" },
                    { "featureFlag": "pricing", "variant": "b" },
                ],
                "metaData": { "order": { "id": 5 } },
            })
        );
    }

    #[test]
    fn an_unhandled_event_is_an_error_with_its_reason() {
        let mut event = event();
        event.mark_unhandled(SeverityReason::unhandled_in_request());

        let written = event.to_json();
        assert_eq!(written["unhandled"], true);
        assert_eq!(written["severity"], "error");
        assert_eq!(
            written["severityReason"],
            json!({ "type": "unhandledExceptionMiddleware", "attributes": { "framework": "Laravel Rust" } })
        );
    }

    #[test]
    fn metadata_is_kept_in_tabs() {
        let mut event = event();
        event
            .add_metadata("order", "id", 5)
            .add_metadata("order", "total", "49.00")
            .add_metadata("account", "plan", "pro");

        assert_eq!(
            event.metadata_value("order", "total"),
            Some(&json!("49.00"))
        );
        assert_eq!(event.metadata_value("order", "missing"), None);

        event.clear_metadata("order");
        assert_eq!(
            event.metadata,
            *json!({ "account": { "plan": "pro" } }).as_object().unwrap()
        );
    }

    #[test]
    fn tabs_are_laid_over_each_other() {
        let mut into = json!({ "order": { "id": 5, "total": "49.00" } })
            .as_object()
            .unwrap()
            .clone();
        let from = json!({ "order": { "total": "59.00" }, "account": { "plan": "pro" } });

        merge_tabs(&mut into, from.as_object().unwrap());

        assert_eq!(
            Value::Object(into),
            json!({ "order": { "id": 5, "total": "59.00" }, "account": { "plan": "pro" } })
        );
    }

    #[test]
    fn a_feature_flag_replaces_one_of_the_same_name() {
        let mut event = event();
        event
            .add_feature_flag(FeatureFlag::new("pricing"))
            .add_feature_flag(FeatureFlag::with_variant("pricing", "b"))
            .add_feature_flag(FeatureFlag::new("beta"));

        assert_eq!(event.feature_flags.len(), 2);
        assert_eq!(event.feature_flags[0].variant.as_deref(), Some("b"));

        event.clear_feature_flag("pricing");
        assert_eq!(event.feature_flags, vec![FeatureFlag::new("beta")]);
    }

    #[test]
    fn secrets_are_replaced_before_an_event_is_sent() {
        let redactor = Redactor::new(&[
            "password".to_owned(),
            "authorization".to_owned(),
            "token".to_owned(),
        ]);
        let mut event = event();
        event.request = Some(RequestInfo {
            headers: BTreeMap::from([
                ("authorization".to_owned(), "Bearer abc".to_owned()),
                ("accept".to_owned(), "*/*".to_owned()),
                (
                    "referer".to_owned(),
                    "https://example.com/login?password=x".to_owned(),
                ),
            ]),
            url: Some("https://example.com/reset?token=abc&page=2".to_owned()),
            referer: Some("https://example.com/login?password=x".to_owned()),
            ..RequestInfo::default()
        });
        event.add_metadata("form", "password", "hunter2");
        event.add_metadata("form", "email", "sara@example.com");
        event
            .breadcrumbs
            .push(Breadcrumb::new("Signed in", BreadcrumbType::User).with("api_token", "abc"));

        event.prepare(&redactor);

        let request = event.request.as_ref().unwrap();
        assert_eq!(request.headers["authorization"], "[FILTERED]");
        assert_eq!(request.headers["accept"], "*/*");
        assert_eq!(
            request.headers["referer"],
            "https://example.com/login?password=[FILTERED]"
        );
        assert_eq!(
            request.url.as_deref(),
            Some("https://example.com/reset?token=[FILTERED]&page=2")
        );
        assert_eq!(
            request.referer.as_deref(),
            Some("https://example.com/login?password=[FILTERED]")
        );
        assert_eq!(
            event.metadata_value("form", "password"),
            Some(&json!("[FILTERED]"))
        );
        assert_eq!(
            event.metadata_value("form", "email"),
            Some(&json!("sara@example.com"))
        );
        assert_eq!(event.breadcrumbs[0].metadata["api_token"], "[FILTERED]");
    }

    #[test]
    fn a_very_long_message_is_cut() {
        let mut event = event();
        event.exceptions[0].message = "é".repeat(MESSAGE_LIMIT);

        event.prepare(&Redactor::default());

        assert!(event.exceptions[0].message.len() <= MESSAGE_LIMIT + '…'.len_utf8());
        assert!(event.exceptions[0].message.ends_with('…'));
    }

    #[test]
    fn an_event_shrinks_a_step_at_a_time() {
        let mut event = event();
        event
            .breadcrumbs
            .push(Breadcrumb::new("One", BreadcrumbType::Manual));
        event.add_metadata("order", "id", 5);

        assert!(event.shrink());
        assert!(event.breadcrumbs.is_empty());
        assert!(!event.metadata.is_empty());

        assert!(event.shrink());
        assert!(event.metadata.is_empty());

        assert!(event.shrink());
        assert!(event.exceptions[0].stacktrace[0].code.is_none());

        assert!(!event.shrink());
    }
}
