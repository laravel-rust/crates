//! The logging layer: it follows what the application is doing, so that an item can be sent
//! with the request, job or command it happened in and the trail that led to it.

use std::fmt::Debug;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

use serde_json::{Map, Value};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record as Values};
use tracing::{Event, Level as LogLevel, Metadata, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

use crate::client::{Logged, Rollbar};
use crate::delivery;
use crate::item::{TelemetryEvent, TelemetryKind, clip};
use crate::level::Level;
use crate::scope::{self, Kind, Node, Scope};
use crate::time;

/// The most fields of a logged message kept on its telemetry event.
const FIELD_LIMIT: usize = 20;

/// The longest text kept in one value of a telemetry event.
const TEXT_LIMIT: usize = 1000;

/// The most verbose level any application in this process sends logged messages at: 0 for
/// none, then 1 for `error`, 2 for `warn`, 3 for `info` and 4 for `debug`.
static REPORTED_LEVEL: AtomicU8 = AtomicU8::new(0);

/// An application sends logged messages from this level.
pub(crate) fn reports_from(level: Level) {
    REPORTED_LEVEL.fetch_max(rank(level.as_log()), Ordering::Relaxed);
}

const fn rank(level: LogLevel) -> u8 {
    match level {
        LogLevel::ERROR => 1,
        LogLevel::WARN => 2,
        LogLevel::INFO => 3,
        LogLevel::DEBUG | LogLevel::TRACE => 4,
    }
}

fn may_be_reported(level: LogLevel) -> bool {
    rank(level) <= REPORTED_LEVEL.load(Ordering::Relaxed)
}

/// What a span is, as far as the trail is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A request, a job, a command, a scheduled task, a tick: work with a trail of its own.
    Work(Kind),
    /// Background work, which belongs to whatever started it.
    Background,
    /// A database query.
    Query,
    /// A request to another service.
    HttpClient,
    /// Anything else.
    Plain,
}

impl Role {
    fn of(metadata: &Metadata<'_>) -> Self {
        match (metadata.name(), metadata.target()) {
            ("request", "laravel::request") => Self::Work(Kind::Request),
            ("job", "laravel::queue") => Self::Work(Kind::Job),
            ("command", "laravel::console") => Self::Work(Kind::Command),
            ("scheduled_task", "laravel::schedule") => Self::Work(Kind::ScheduledTask),
            ("tick", "laravel::tick") => Self::Work(Kind::Tick),
            ("workflow" | "step", "laravel::workflow") => Self::Work(Kind::Other),
            ("db_query", "laravel::db") => Self::Query,
            ("http_client", "laravel::http::client") => Self::HttpClient,
            ("background", target) if target.ends_with("::task") => Self::Background,
            _ => Self::Plain,
        }
    }
}

/// What is kept about a query or a request to another service until it is over.
struct Details {
    started: Instant,
    started_ms: i64,
    fields: Map<String, Value>,
    /// Where the event of a query was added when the query began.
    place: Option<u64>,
}

impl Details {
    /// How long it has taken so far, in milliseconds.
    fn time(&self) -> Value {
        Value::from((self.started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0)
    }

    /// Put a query on the trail as soon as it is known what it runs.
    ///
    /// A query's span can close a moment after the query has failed, on another thread, which
    /// would be after the failure was reported. The query that failed is the one the trail is
    /// read for, so it doesn't wait for that.
    fn begin_query(&mut self, scope: &Scope) {
        if self.place.is_none()
            && !delivery::is_delivering()
            && let Some(event) = query(&self.fields, self.started_ms)
        {
            self.place = Some(scope.place(event));
        }
    }
}

/// A `tracing` layer that follows the application's requests, jobs and commands for Rollbar.
///
/// [`RollbarServiceProvider`](crate::RollbarServiceProvider) adds it to the application's
/// logging, so you only need it where the application's logging isn't installed and you want
/// telemetry anyway: in a test, or in a process with a `tracing` subscriber of its own.
///
/// ```
/// use laravel_rollbar::RollbarLayer;
/// use tracing_subscriber::layer::SubscriberExt;
///
/// let subscriber = tracing_subscriber::registry().with(RollbarLayer::new());
/// let _installed = tracing::subscriber::set_default(subscriber);
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct RollbarLayer {
    _private: (),
}

impl RollbarLayer {
    /// The layer.
    #[must_use]
    pub const fn new() -> Self {
        Self { _private: () }
    }
}

impl<S> Layer<S> for RollbarLayer
where
    S: Subscriber + for<'lookup> LookupSpan<'lookup>,
{
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        let Some(span) = context.span(id) else {
            return;
        };

        let role = Role::of(attributes.metadata());
        let of_parent = span.parent().and_then(|parent| {
            parent
                .extensions()
                .get::<Arc<Node>>()
                .map(|node| Arc::clone(&node.scope))
        });

        let mut collect = Collect::default();
        if !matches!(role, Role::Plain | Role::Background) {
            attributes.record(&mut collect);
        }

        let scope = match (role, of_parent) {
            (Role::Work(kind), _) => {
                let scope = Arc::new(Scope::new(kind));
                if let Some(event) = started(kind, &collect.fields) {
                    scope.record(event);
                }
                scope.lock().fields = std::mem::take(&mut collect.fields);
                scope
            }
            (_, Some(scope)) => scope,
            (_, None) => Arc::new(Scope::new(Kind::Other)),
        };

        let mut extensions = span.extensions_mut();
        if matches!(role, Role::Query | Role::HttpClient) {
            let mut details = Details {
                started: Instant::now(),
                started_ms: time::milliseconds(),
                fields: collect.fields,
                place: None,
            };
            if role == Role::Query {
                details.begin_query(&scope);
            }
            extensions.insert(details);
        }
        extensions.insert(Arc::new(Node { scope }));
        extensions.insert(role);
    }

    fn on_record(&self, id: &Id, values: &Values<'_>, context: Context<'_, S>) {
        let Some(span) = context.span(id) else {
            return;
        };

        let mut collect = Collect::default();
        values.record(&mut collect);

        let mut extensions = span.extensions_mut();
        let Some(node) = extensions
            .get_mut::<Arc<Node>>()
            .map(|node| Arc::clone(node))
        else {
            return;
        };
        let role = extensions
            .get_mut::<Role>()
            .map_or(Role::Plain, |role| *role);

        match role {
            Role::Work(kind) => {
                // A request's route is recorded once the router has matched it.
                let route = (kind == Kind::Request)
                    .then(|| collect.fields.get("route").and_then(Value::as_str))
                    .flatten()
                    .filter(|route| !route.is_empty())
                    .map(str::to_owned);

                node.scope.lock().fields.extend(collect.fields);
                if let Some(route) = route
                    && !delivery::is_delivering()
                {
                    node.scope.record(
                        TelemetryEvent::new(
                            TelemetryKind::Manual,
                            Level::Info,
                            time::milliseconds(),
                        )
                        .with("message", "Route matched")
                        .with("route", route),
                    );
                }
            }
            Role::Query | Role::HttpClient => {
                if let Some(details) = extensions.get_mut::<Details>() {
                    details.fields.extend(collect.fields);
                    if role == Role::Query {
                        details.begin_query(&node.scope);
                    }
                }
            }
            Role::Background | Role::Plain => {}
        }
    }

    fn on_enter(&self, id: &Id, context: Context<'_, S>) {
        let node = context
            .span(id)
            .and_then(|span| span.extensions().get::<Arc<Node>>().map(Arc::clone));

        if let Some(node) = node {
            scope::enter(id.into_u64(), node);
        }
    }

    fn on_exit(&self, id: &Id, context: Context<'_, S>) {
        // A query is over when its task leaves its span for the last time. Which time is the
        // last isn't known here, so every time says how long the query has taken by then.
        if let Some(span) = context.span(id) {
            let extensions = span.extensions();

            if let Some(details) = extensions.get::<Details>()
                && let Some(place) = details.place
                && let Some(node) = extensions.get::<Arc<Node>>()
            {
                let time = details.time();
                node.scope.amend(place, |event| {
                    event.body.insert("time".to_owned(), time);
                });
            }
        }

        scope::exit(id.into_u64());

        // Leaving a span is a safe moment to finish the items of logged messages.
        crate::client::settle();
    }

    fn on_close(&self, id: Id, context: Context<'_, S>) {
        let Some(span) = context.span(&id) else {
            return;
        };

        let (event, scope) = {
            let mut extensions = span.extensions_mut();
            let Some(details) = extensions.remove::<Details>() else {
                return;
            };
            let (Some(role), Some(node)) = (
                extensions.get_mut::<Role>().map(|role| *role),
                extensions
                    .get_mut::<Arc<Node>>()
                    .map(|node| Arc::clone(node)),
            ) else {
                return;
            };

            // A query has been on the trail since it began.
            if let Some(place) = details.place {
                let time = details.time();
                node.scope.amend(place, |event| {
                    event.body.entry("time").or_insert(time);
                });
                return;
            }

            (finished(role, &details), Arc::clone(&node.scope))
        };

        // What this crate asks of Rollbar isn't part of the application's trail.
        if let Some(event) = event
            && !delivery::is_delivering()
        {
            scope.record(event);
        }
    }

    fn on_event(&self, event: &Event<'_>, context: Context<'_, S>) {
        let metadata = event.metadata();
        let target = metadata.target();

        // The error handler's own line: the error itself is reported through the handler. The
        // request's summary line and this crate's own warnings say nothing new either.
        if target == "laravel::errors"
            || target == "laravel::request"
            || target.starts_with("laravel_rollbar")
            || delivery::is_delivering()
        {
            return;
        }

        let level = *metadata.level();
        let scope = context.event_span(event).and_then(|span| {
            span.extensions()
                .get::<Arc<Node>>()
                .map(|node| Arc::clone(&node.scope))
        });

        let mut collect = Collect::default();
        event.record(&mut collect);
        let message = collect.message.take().unwrap_or_default();

        if may_be_reported(level)
            && let Some(client) = Rollbar::current()
            && client.enabled()
            && client.passes(Level::of_log(level))
        {
            client.report_logged(
                Logged {
                    level,
                    message,
                    target: target.to_owned(),
                    fields: collect.fields,
                    file: metadata.file().map(str::to_owned),
                    line: metadata.line(),
                },
                scope,
            );
            return;
        }

        if let Some(scope) = scope {
            let mut telemetry = TelemetryEvent::new(
                TelemetryKind::Log,
                Level::of_log(level),
                time::milliseconds(),
            )
            .with("message", clip(&message, TEXT_LIMIT))
            .with("target", target);

            for (key, value) in collect.fields.into_iter().take(FIELD_LIMIT) {
                let value = match value {
                    Value::String(text) => Value::from(clip(&text, TEXT_LIMIT)),
                    other => other,
                };
                telemetry.body.entry(key).or_insert(value);
            }

            scope.record(telemetry);
        }
    }
}

fn field(fields: &Map<String, Value>, key: &str) -> Option<Value> {
    fields
        .get(key)
        .filter(|value| !value.is_null() && value.as_str() != Some(""))
        .cloned()
}

/// The event that opens the trail of a piece of work.
fn started(kind: Kind, fields: &Map<String, Value>) -> Option<TelemetryEvent> {
    let (message, keys): (&str, &[&str]) = match kind {
        Kind::Request => ("Request started", &["method", "path"]),
        Kind::Job => ("Job started", &["job", "queue", "attempt"]),
        Kind::Command => ("Command started", &["command"]),
        Kind::ScheduledTask => ("Scheduled task started", &["task"]),
        Kind::Tick | Kind::Other => return None,
    };

    let mut event = TelemetryEvent::new(TelemetryKind::Manual, Level::Info, time::milliseconds())
        .with("message", message);
    for key in keys {
        if let Some(value) = field(fields, key) {
            event.body.insert((*key).to_owned(), value);
        }
    }

    Some(event)
}

/// The event of a query, once it is known what the query runs. The statement is the one the
/// framework records: as it was prepared, without the values bound to it.
fn query(fields: &Map<String, Value>, started_ms: i64) -> Option<TelemetryEvent> {
    let sql = match field(fields, "db.query.text") {
        Some(Value::String(sql)) => Value::from(clip(&sql, TEXT_LIMIT)),
        _ => field(fields, "db.operation.name")?,
    };
    let mut event = TelemetryEvent::new(TelemetryKind::Manual, Level::Info, started_ms)
        .with("message", "Query executed")
        .with("query", sql);

    if let Some(connection) = field(fields, "db.system.name") {
        event = event.with("connection", connection);
    }

    Some(event)
}

/// The event a finished outgoing request leaves, or a finished query that never said what it
/// ran.
fn finished(role: Role, details: &Details) -> Option<TelemetryEvent> {
    let fields = &details.fields;

    match role {
        Role::Query => {
            let mut event =
                TelemetryEvent::new(TelemetryKind::Manual, Level::Info, details.started_ms)
                    .with("message", "Query executed");
            if let Some(connection) = field(fields, "db.system.name") {
                event = event.with("connection", connection);
            }

            Some(event.with("time", details.time()))
        }
        Role::HttpClient => {
            let status = field(fields, "status");
            let failed = status
                .as_ref()
                .and_then(Value::as_u64)
                .is_none_or(|status| status >= 400);
            let level = if failed { Level::Warning } else { Level::Info };

            let mut event = TelemetryEvent::new(TelemetryKind::Network, level, details.started_ms);
            for key in ["method", "url"] {
                if let Some(value) = field(fields, key) {
                    event = event.with(key, value);
                }
            }
            // Rollbar reads the status as text.
            if let Some(status) = status {
                let status = status
                    .as_str()
                    .map_or_else(|| status.to_string(), str::to_owned);
                event = event.with("status_code", status);
            }

            Some(
                event
                    .with("start_timestamp_ms", details.started_ms)
                    .with("end_timestamp_ms", time::milliseconds()),
            )
        }
        _ => None,
    }
}

/// Gathers the fields of a message or a span as JSON values.
#[derive(Default)]
struct Collect {
    message: Option<String>,
    fields: Map<String, Value>,
}

impl Collect {
    fn put(&mut self, field: &Field, value: Value) {
        if field.name() == "message" {
            self.message = Some(match value {
                Value::String(text) => text,
                other => other.to_string(),
            });
        } else {
            self.fields.insert(field.name().to_owned(), value);
        }
    }
}

impl Visit for Collect {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, Value::from(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, Value::from(value));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, Value::from(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, Value::from(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.put(field, Value::from(value));
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.put(field, Value::from(value.to_string()));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.put(field, Value::from(format!("{value:?}")));
    }
}

#[cfg(test)]
mod tests {
    use tracing_subscriber::layer::SubscriberExt;

    use super::*;

    fn traced<R>(work: impl FnOnce() -> R) -> R {
        let subscriber = tracing_subscriber::registry().with(RollbarLayer::new());

        tracing::subscriber::with_default(subscriber, work)
    }

    fn messages(scope: &Scope) -> Vec<String> {
        scope
            .lock()
            .telemetry
            .iter()
            .map(|event| {
                event.body["message"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect()
    }

    #[test]
    fn a_request_has_a_trail_of_its_own() {
        traced(|| {
            let request = tracing::info_span!(
                target: "laravel::request",
                "request",
                id = "req-1",
                method = "GET",
                path = "/orders/5",
                route = tracing::field::Empty,
            );
            let scope = request.in_scope(|| {
                request.record("route", "/orders/{order}");
                // Inside this crate a message needs a target of its own: the crate's own are
                // skipped.
                tracing::info!(target: "app::orders", order_id = 5, "Loading the order");

                scope::current().unwrap()
            });

            assert_eq!(
                messages(&scope),
                ["Request started", "Route matched", "Loading the order"]
            );

            let data = scope.lock();
            assert_eq!(data.kind, Kind::Request);
            assert_eq!(data.fields["route"], "/orders/{order}");

            let started = &data.telemetry[0];
            assert_eq!(started.kind, TelemetryKind::Manual);
            assert_eq!(started.body["path"], "/orders/5");

            let route = &data.telemetry[1];
            assert_eq!(route.body["route"], "/orders/{order}");

            let log = &data.telemetry[2];
            assert_eq!(log.kind, TelemetryKind::Log);
            assert_eq!(log.level, Level::Info);
            assert_eq!(log.body["order_id"], 5);
            assert_eq!(log.body["target"], "app::orders");
        });

        assert!(scope::current().is_none());
    }

    #[test]
    fn queries_and_outgoing_requests_are_on_the_trail() {
        traced(|| {
            let job = tracing::info_span!(target: "laravel::queue", "job", job = "app::jobs::SendInvoice", queue = "default", attempt = 1);
            let scope = job.in_scope(|| {
                {
                    let query = tracing::debug_span!(
                        target: "laravel::db",
                        "db_query",
                        db.system.name = "sqlite",
                        db.query.text = tracing::field::Empty,
                    );
                    query.record("db.query.text", "select * from invoices where id = ?");
                    let _running = query.enter();
                }
                {
                    let call = tracing::info_span!(
                        target: "laravel::http::client",
                        "http_client",
                        method = "POST",
                        url = "https://mail.example.com/send",
                        status = tracing::field::Empty,
                    );
                    call.record("status", 502);
                }

                scope::current().unwrap()
            });

            let data = scope.lock();
            assert_eq!(data.telemetry.len(), 3);
            assert_eq!(data.telemetry[0].body["message"], "Job started");
            assert_eq!(data.telemetry[0].body["job"], "app::jobs::SendInvoice");

            let query = &data.telemetry[1];
            assert_eq!(query.kind, TelemetryKind::Manual);
            assert_eq!(query.body["message"], "Query executed");
            assert_eq!(query.body["query"], "select * from invoices where id = ?");
            assert_eq!(query.body["connection"], "sqlite");
            assert!(query.body["time"].is_number());

            let call = &data.telemetry[2];
            assert_eq!(call.kind, TelemetryKind::Network);
            assert_eq!(call.level, Level::Warning);
            assert_eq!(call.body["method"], "POST");
            assert_eq!(call.body["status_code"], "502");
            assert!(
                call.body["end_timestamp_ms"].as_i64() >= call.body["start_timestamp_ms"].as_i64()
            );
        });
    }

    #[test]
    fn work_inside_other_work_has_its_own_trail_and_background_work_shares_one() {
        traced(|| {
            let command = tracing::info_span!(target: "laravel::console", "command", command = "schedule:run");
            command.in_scope(|| {
                let of_command = scope::current().unwrap();

                let task = tracing::info_span!(target: "laravel::schedule", "scheduled_task", task = "prune sessions");
                let of_task = task.in_scope(|| scope::current().unwrap());
                assert!(!Arc::ptr_eq(&of_command, &of_task));
                assert_eq!(of_task.lock().kind, Kind::ScheduledTask);

                let background = tracing::info_span!(target: "laravel_core::task", "background");
                let of_background = background.in_scope(|| scope::current().unwrap());
                assert!(Arc::ptr_eq(&of_command, &of_background));
            });
        });
    }

    #[test]
    fn the_error_handlers_own_lines_are_not_on_the_trail() {
        traced(|| {
            let request = tracing::info_span!(target: "laravel::request", "request", method = "GET", path = "/");
            let scope = request.in_scope(|| {
                tracing::error!(target: "laravel::errors", "the disk is full");
                tracing::info!(target: "laravel::request", "GET / 500 1.2ms");
                tracing::warn!(target: "laravel_rollbar", "Items couldn't be reported");
                tracing::warn!(target: "app::orders", "Slow query");

                scope::current().unwrap()
            });

            assert_eq!(messages(&scope), ["Request started", "Slow query"]);
            assert_eq!(scope.lock().telemetry[1].level, Level::Warning);
        });
    }

    #[test]
    fn levels_that_may_be_reported_only_grow() {
        // Other tests in this process may have raised the level already.
        reports_from(Level::Error);
        assert!(may_be_reported(LogLevel::ERROR));

        reports_from(Level::Warning);
        assert!(may_be_reported(LogLevel::WARN));
        assert!(may_be_reported(LogLevel::ERROR));

        reports_from(Level::Debug);
        assert!(may_be_reported(LogLevel::TRACE));
    }
}
