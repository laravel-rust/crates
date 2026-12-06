//! The logging layer: it follows what the application is doing, so that an error can be
//! reported with the request, job or command it happened in and the trail that led to it.

use std::fmt::Debug;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

use serde_json::{Map, Value};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record as Values};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

use crate::breadcrumb::{Breadcrumb, BreadcrumbType, clip};
use crate::client::{Bugsnag, Logged, QUERY_BREADCRUMB};
use crate::scope::{self, Kind, Node, Scope};
use crate::{delivery, pending};

/// The most fields of a log message kept on its breadcrumb.
const FIELD_LIMIT: usize = 20;

/// The most verbose level any application in this process reports logged messages at:
/// 0 for none, then 1 for `error`, 2 for `warn`, 3 for `info`.
static REPORTED_LEVEL: AtomicU8 = AtomicU8::new(0);

/// An application reports logged messages from this level.
pub(crate) fn reports_from(level: Level) {
    let rank = match level {
        Level::ERROR => 1,
        Level::WARN => 2,
        _ => 3,
    };

    REPORTED_LEVEL.fetch_max(rank, Ordering::Relaxed);
}

fn may_be_reported(level: Level) -> bool {
    let rank = match level {
        Level::ERROR => 1,
        Level::WARN => 2,
        Level::INFO => 3,
        _ => return false,
    };

    rank <= REPORTED_LEVEL.load(Ordering::Relaxed)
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
    fields: Map<String, Value>,
    /// Where the breadcrumb of a query was left when the query began.
    place: Option<u64>,
}

impl Details {
    /// How long it has taken so far.
    fn time(&self) -> Value {
        Value::from(format!(
            "{:.1}ms",
            self.started.elapsed().as_secs_f64() * 1000.0
        ))
    }

    /// Put a query on the trail as soon as it is known what it runs.
    ///
    /// A query's span can close a moment after the query has failed, on another thread, which
    /// would be after the failure was reported. The query that failed is the one the trail is
    /// read for, so it doesn't wait for that.
    fn begin_query(&mut self, scope: &Scope) {
        if self.place.is_none()
            && !delivery::is_delivering()
            && let Some(breadcrumb) = query(&self.fields)
        {
            self.place = Some(scope.place(breadcrumb));
        }
    }
}

/// A `tracing` layer that follows the application's requests, jobs and commands for Bugsnag.
///
/// [`BugsnagServiceProvider`](crate::BugsnagServiceProvider) adds it to the application's
/// logging, so you only need it where the application's logging isn't installed and you want
/// breadcrumbs anyway: in a test, or in a process with a `tracing` subscriber of its own.
///
/// ```
/// use laravel_bugsnag::BugsnagLayer;
/// use tracing_subscriber::layer::SubscriberExt;
///
/// let subscriber = tracing_subscriber::registry().with(BugsnagLayer::new());
/// let _installed = tracing::subscriber::set_default(subscriber);
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct BugsnagLayer {
    _private: (),
}

impl BugsnagLayer {
    /// The layer.
    #[must_use]
    pub const fn new() -> Self {
        Self { _private: () }
    }
}

impl<S> Layer<S> for BugsnagLayer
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
                if let Some(started) = started(kind, &collect.fields) {
                    scope.leave(started);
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
                fields: collect.fields,
                place: None,
            };
            if role == Role::Query {
                details.begin_query(&scope);
            }
            extensions.insert(details);
        }
        extensions.insert(Arc::new(Node::new(scope)));
        extensions.insert(role);
    }

    fn on_record(&self, id: &Id, values: &Values<'_>, context: Context<'_, S>) {
        let Some(span) = context.span(id) else {
            return;
        };

        let mut collect = Collect::default();
        values.record(&mut collect);
        let failed = collect
            .fields
            .get("otel.status_code")
            .and_then(Value::as_str)
            .is_some_and(|status| status.eq_ignore_ascii_case("error"));

        let role = {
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

            if failed {
                node.failed.store(true, Ordering::Relaxed);
            }
            match role {
                Role::Work(_) => node.scope.lock().fields.extend(collect.fields),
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

            role
        };

        // The framework marks work as failed right after it reports the error that failed it.
        if failed && matches!(role, Role::Work(_) | Role::Background) {
            pending::work_failed();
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
                node.scope.amend(place, |breadcrumb| {
                    breadcrumb.metadata.insert("time".to_owned(), time);
                });
            }
        }

        let depth = scope::exit(id.into_u64());

        // An error reported inside the span that didn't fail anything by now never will.
        pending::left_span(depth);
    }

    fn on_close(&self, id: Id, context: Context<'_, S>) {
        let Some(span) = context.span(&id) else {
            return;
        };

        let (breadcrumb, scope) = {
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
                node.scope.amend(place, |breadcrumb| {
                    breadcrumb.metadata.entry("time").or_insert(time);
                });
                return;
            }

            (finished(role, &details), Arc::clone(&node.scope))
        };

        // What this crate asks of Bugsnag isn't part of the application's trail.
        if let Some(breadcrumb) = breadcrumb
            && !delivery::is_delivering()
        {
            scope.leave(breadcrumb);
        }
    }

    fn on_event(&self, event: &Event<'_>, context: Context<'_, S>) {
        let metadata = event.metadata();
        let target = metadata.target();

        // The error handler's own line: the error itself is reported through the handler.
        // The request's summary line and this crate's own warnings say nothing new either.
        if target == "laravel::errors"
            || target == "laravel::request"
            || target.starts_with("laravel_bugsnag")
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
            && let Some(client) = Bugsnag::current()
            && client
                .config()
                .logger_notify_level
                .is_some_and(|from| level <= from.level())
            && client.should_notify()
        {
            client.notify_log(
                Logged {
                    level,
                    message,
                    target: target.to_owned(),
                    fields: collect.fields,
                    file: metadata.file().map(str::to_owned),
                    line: metadata.line(),
                    module: metadata.module_path().map(str::to_owned),
                },
                scope,
            );
            return;
        }

        if let Some(scope) = scope {
            let mut breadcrumb =
                Breadcrumb::new(format!("Log {}", level_name(level)), BreadcrumbType::Log)
                    .with("message", clip(&message))
                    .with("target", target);

            for (key, value) in collect.fields.into_iter().take(FIELD_LIMIT) {
                let value = match value {
                    Value::String(text) => Value::from(clip(&text)),
                    other => other,
                };
                breadcrumb.metadata.entry(key).or_insert(value);
            }

            scope.leave(breadcrumb.fitted());
        }
    }
}

const fn level_name(level: Level) -> &'static str {
    match level {
        Level::ERROR => "error",
        Level::WARN => "warning",
        Level::INFO => "info",
        Level::DEBUG => "debug",
        Level::TRACE => "trace",
    }
}

fn field(fields: &Map<String, Value>, key: &str) -> Option<Value> {
    fields
        .get(key)
        .filter(|value| !value.is_null() && value.as_str() != Some(""))
        .cloned()
}

/// The breadcrumb that opens the trail of a piece of work.
fn started(kind: Kind, fields: &Map<String, Value>) -> Option<Breadcrumb> {
    let mut breadcrumb = match kind {
        Kind::Request => Breadcrumb::new("Request started", BreadcrumbType::Navigation),
        Kind::Job => Breadcrumb::new("Job started", BreadcrumbType::State),
        Kind::Command => Breadcrumb::new("Command started", BreadcrumbType::State),
        Kind::ScheduledTask => Breadcrumb::new("Scheduled task started", BreadcrumbType::State),
        Kind::Tick | Kind::Other => return None,
    };

    let keys: &[&str] = match kind {
        Kind::Request => &["method", "path"],
        Kind::Job => &["job", "queue", "attempt"],
        Kind::Command => &["command"],
        _ => &["task"],
    };
    for key in keys {
        if let Some(value) = field(fields, key) {
            breadcrumb.metadata.insert((*key).to_owned(), value);
        }
    }

    Some(breadcrumb)
}

/// The breadcrumb of a query, once it is known what the query runs.
fn query(fields: &Map<String, Value>) -> Option<Breadcrumb> {
    let sql = match field(fields, "db.query.text") {
        Some(Value::String(sql)) => Value::from(clip(&sql)),
        _ => field(fields, "db.operation.name")?,
    };
    let mut breadcrumb =
        Breadcrumb::new(QUERY_BREADCRUMB, BreadcrumbType::Process).with("sql", sql);

    if let Some(connection) = field(fields, "db.system.name") {
        breadcrumb = breadcrumb.with("connection", connection);
    }

    Some(breadcrumb)
}

/// The breadcrumb a finished outgoing request leaves, or a finished query that never said
/// what it ran.
fn finished(role: Role, details: &Details) -> Option<Breadcrumb> {
    let fields = &details.fields;

    match role {
        Role::Query => {
            let mut breadcrumb = Breadcrumb::new(QUERY_BREADCRUMB, BreadcrumbType::Process);

            if let Some(connection) = field(fields, "db.system.name") {
                breadcrumb = breadcrumb.with("connection", connection);
            }

            Some(breadcrumb.with("time", details.time()))
        }
        Role::HttpClient => {
            let mut breadcrumb = Breadcrumb::new("HTTP request", BreadcrumbType::Request);

            for key in ["method", "url", "status"] {
                if let Some(value) = field(fields, key) {
                    breadcrumb = breadcrumb.with(key, value);
                }
            }

            Some(breadcrumb.with("time", details.time()))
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
        let subscriber = tracing_subscriber::registry().with(BugsnagLayer::new());

        tracing::subscriber::with_default(subscriber, work)
    }

    fn names(scope: &Scope) -> Vec<String> {
        scope
            .lock()
            .breadcrumbs
            .iter()
            .map(|breadcrumb| breadcrumb.name.clone())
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
                // Inside this crate a message needs a target of its own: the crate's own are skipped.
                tracing::info!(target: "app::orders", order_id = 5, "Loading the order");

                scope::current().unwrap()
            });

            let data = scope.lock();
            assert_eq!(data.kind, Kind::Request);
            assert_eq!(data.fields["route"], "/orders/{order}");
            assert_eq!(data.fields["method"], "GET");

            let breadcrumbs: Vec<_> = data.breadcrumbs.iter().collect();
            assert_eq!(breadcrumbs.len(), 2);
            assert_eq!(breadcrumbs[0].name, "Request started");
            assert_eq!(breadcrumbs[0].kind, BreadcrumbType::Navigation);
            assert_eq!(breadcrumbs[0].metadata["path"], "/orders/5");
            assert_eq!(breadcrumbs[1].name, "Log info");
            assert_eq!(breadcrumbs[1].kind, BreadcrumbType::Log);
            assert_eq!(breadcrumbs[1].metadata["message"], "Loading the order");
            assert_eq!(breadcrumbs[1].metadata["order_id"], 5);
            assert_eq!(breadcrumbs[1].metadata["target"], "app::orders");
        });

        assert!(scope::current().is_none());
    }

    #[test]
    fn queries_and_outgoing_requests_leave_breadcrumbs_when_they_finish() {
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
                    call.record("status", 202);
                }

                scope::current().unwrap()
            });

            assert_eq!(
                names(&scope),
                ["Job started", "Query executed", "HTTP request"]
            );

            let data = scope.lock();
            let query = &data.breadcrumbs[1];
            assert_eq!(query.kind, BreadcrumbType::Process);
            assert_eq!(query.metadata["sql"], "select * from invoices where id = ?");
            assert_eq!(query.metadata["connection"], "sqlite");
            assert!(query.metadata["time"].as_str().unwrap().ends_with("ms"));

            let call = &data.breadcrumbs[2];
            assert_eq!(call.kind, BreadcrumbType::Request);
            assert_eq!(call.metadata["method"], "POST");
            assert_eq!(call.metadata["status"], 202);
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
    fn a_span_the_framework_marks_as_failed_is_known_to_have_failed() {
        traced(|| {
            let tick = tracing::info_span!(
                target: "laravel::tick",
                "tick",
                tick = "flush",
                otel.status_code = tracing::field::Empty,
            );

            tick.in_scope(|| {
                assert!(!scope::any_failed());
                tick.record("otel.status_code", "error");
                assert!(scope::any_failed());
            });
        });
    }

    #[test]
    fn the_error_handlers_own_lines_leave_no_breadcrumb() {
        traced(|| {
            let request = tracing::info_span!(target: "laravel::request", "request", method = "GET", path = "/");
            let scope = request.in_scope(|| {
                tracing::error!(target: "laravel::errors", "the disk is full");
                tracing::info!(target: "laravel::request", "GET / 500 1.2ms");
                tracing::warn!(target: "laravel_bugsnag", "Errors couldn't be reported");
                tracing::warn!(target: "app::orders", "Slow query");

                scope::current().unwrap()
            });

            assert_eq!(names(&scope), ["Request started", "Log warning"]);
        });
    }

    #[test]
    fn levels_that_may_be_reported_only_grow() {
        // Other tests in this process may have raised the level already.
        reports_from(Level::ERROR);
        assert!(may_be_reported(Level::ERROR));
        assert!(!may_be_reported(Level::DEBUG));

        reports_from(Level::WARN);
        assert!(may_be_reported(Level::WARN));
        assert!(may_be_reported(Level::ERROR));
    }
}
