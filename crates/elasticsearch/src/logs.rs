//! The application's log, written to Elasticsearch in the Elastic Common Schema.
//!
//! A layer turns every line the application logs into a document and puts it in a queue.
//! A tick sends what waits there every few seconds, in bulk requests, and a console command
//! sends what it logged as it ends. Nothing here ever makes the application wait for
//! Elasticsearch, and a cluster that is away costs the lines that don't fit in the queue.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use laravel::http::Method;
use serde_json::{Map, Value, json};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Instrument, Level, Subscriber};
use tracing_log::NormalizeEvent;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::{FilterExt, LevelFilter, filter_fn};
use tracing_subscriber::layer::{Context, Filter};
use tracing_subscriber::registry::{LookupSpan, Registry};

use crate::config::LogsConfig;
use crate::connection::{Connection, segment};
use crate::manager::Manager;

/// The version of the Elastic Common Schema the documents follow.
const ECS_VERSION: &str = "8.11.0";
/// Laravel's target for work that isn't the application's own.
const UNTRACED: &str = "laravel::untraced";
/// Lines Laravel logs with what a mail or a text message says. They stay out, as they stay
/// out of what Laravel itself exports.
const CONTENT: [&str; 7] = ["to", "from", "cc", "bcc", "subject", "html", "text"];
/// The libraries a request to Elasticsearch travels through. What they log at `debug` and
/// `trace` stays out: every request that carried such lines would log more of them, for
/// the next request to carry.
const CARRIERS: [&str; 12] = [
    "h2",
    "httparse",
    "hyper",
    "hyper_rustls",
    "hyper_util",
    "mio",
    "reqwest",
    "rustls",
    "tokio",
    "tokio_rustls",
    "tokio_util",
    "tower",
];
/// How long one request with lines of the log may take.
const PATIENCE: Duration = Duration::from_secs(10);
/// The longest message, and the longest value of a field, in characters.
const MESSAGE: usize = 32_768;
const VALUE: usize = 8_192;

tokio::task_local! {
    /// Set around the requests that carry the log, so that what they log isn't carried too.
    static SHIPPING: ();
}

/// The trace a span belongs to, for the lines logged inside it.
///
/// Elastic's APM ties a log line to a trace by the line's `trace.id`. A tracer that knows
/// the trace of a span puts this into the span's extensions, and every line logged in the
/// span, or in a span inside it, carries the ids:
///
/// ```
/// use laravel_elasticsearch::TraceContext;
///
/// let context = TraceContext::new("0af7651916cd43dd8448eb211c80319c").span("b7ad6b7169203331");
/// assert_eq!(context.trace_id, "0af7651916cd43dd8448eb211c80319c");
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceContext {
    /// The trace: 32 hexadecimal digits in W3C Trace Context.
    pub trace_id: String,
    /// The span the line was logged in: 16 hexadecimal digits.
    pub span_id: Option<String>,
    /// The transaction, in APM's sense: the request or the job as a whole.
    pub transaction_id: Option<String>,
}

impl TraceContext {
    /// The context of a trace.
    #[must_use]
    pub fn new(trace_id: impl Into<String>) -> Self {
        Self {
            trace_id: trace_id.into(),
            span_id: None,
            transaction_id: None,
        }
    }

    /// With the id of the span.
    #[must_use]
    pub fn span(mut self, span_id: impl Into<String>) -> Self {
        self.span_id = Some(span_id.into());
        self
    }

    /// With the id of the transaction.
    #[must_use]
    pub fn transaction(mut self, transaction_id: impl Into<String>) -> Self {
        self.transaction_id = Some(transaction_id.into());
        self
    }
}

/// The lines that wait to be sent, and what is needed to send them.
#[derive(Clone)]
pub(crate) struct Shipper(Arc<Inner>);

struct Inner {
    config: LogsConfig,
    /// The parts every document has: the service, the host, the process, the data stream.
    constant: Map<String, Value>,
    queue: Mutex<VecDeque<Vec<u8>>>,
    /// Lines left out because the queue was full, since the last warning.
    dropped: AtomicU64,
    /// Lines Elasticsearch refused, since the last warning.
    refused: AtomicU64,
    warned: Mutex<Option<Instant>>,
    /// One flush at a time.
    flushing: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for Shipper {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Shipper")
            .field("index", &self.0.config.index)
            .field("waiting", &self.waiting())
            .finish_non_exhaustive()
    }
}

impl Shipper {
    pub(crate) fn new(config: LogsConfig) -> Self {
        let mut constant = Map::new();
        let mut service = Map::new();
        service.insert("name".to_owned(), Value::from(config.service.as_str()));
        service.insert(
            "environment".to_owned(),
            Value::from(config.environment.as_str()),
        );
        if let Some(version) = &config.version {
            service.insert("version".to_owned(), Value::from(version.as_str()));
        }
        constant.insert("ecs".to_owned(), json!({ "version": ECS_VERSION }));
        constant.insert("service".to_owned(), Value::Object(service));
        constant.insert(
            "host".to_owned(),
            json!({ "name": gethostname::gethostname().to_string_lossy() }),
        );
        constant.insert("process".to_owned(), json!({ "pid": std::process::id() }));
        // A data stream's name says what is in it: `logs-<dataset>-<namespace>`.
        if let Some((dataset, namespace)) = data_stream(&config.index) {
            constant.insert(
                "data_stream".to_owned(),
                json!({ "type": "logs", "dataset": dataset, "namespace": namespace }),
            );
            constant.insert("event".to_owned(), json!({ "dataset": dataset }));
        }

        Self(Arc::new(Inner {
            config,
            constant,
            queue: Mutex::new(VecDeque::new()),
            dropped: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            warned: Mutex::new(None),
            flushing: tokio::sync::Mutex::new(()),
        }))
    }

    /// The setting that says what is written, when there is one of the log's own.
    pub(crate) fn level(&self) -> Option<&str> {
        self.0.config.level.as_deref()
    }

    /// How many lines wait to be sent.
    pub(crate) fn waiting(&self) -> usize {
        self.0
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    fn push(&self, document: Vec<u8>) {
        let mut queue = self.0.queue.lock().unwrap_or_else(PoisonError::into_inner);

        if queue.len() >= self.0.config.buffer {
            self.0.dropped.fetch_add(1, Ordering::Relaxed);
        } else {
            queue.push_back(document);
        }
    }

    fn connection(&self) -> Result<Connection, crate::Error> {
        let manager = Manager::current()?;

        match &self.0.config.connection {
            Some(name) => manager.connection(name),
            None => manager.default_connection(),
        }
    }

    /// Send what waits, a batch at a time, until the queue is empty or a batch can't be
    /// sent. Returns how many lines Elasticsearch took.
    pub(crate) async fn flush(&self) -> usize {
        let work = async {
            let _one = self.0.flushing.lock().await;
            let mut sent = 0;
            // What waits now. Lines that come while these are sent wait for the next time.
            let mut left = self.waiting();

            loop {
                let batch: Vec<Vec<u8>> = {
                    let mut queue = self.0.queue.lock().unwrap_or_else(PoisonError::into_inner);
                    let take = queue.len().min(self.0.config.batch).min(left);
                    queue.drain(..take).collect()
                };
                if batch.is_empty() {
                    break;
                }
                left -= batch.len();

                // A cluster that takes a request and then says nothing must not hold up the
                // lines behind it, nor a process that is stopping, for as long as a request
                // may take.
                let outcome = match tokio::time::timeout(PATIENCE, self.send(&batch)).await {
                    Ok(outcome) => outcome,
                    Err(_) => Err(format!("no answer in {} seconds", PATIENCE.as_secs())),
                };

                match outcome {
                    Ok(taken) => sent += taken,
                    Err(reason) => {
                        // Back to the front, in their order, for as many as there is room.
                        let mut queue = self.0.queue.lock().unwrap_or_else(PoisonError::into_inner);
                        let room = self.0.config.buffer.saturating_sub(queue.len());
                        let lost = batch.len().saturating_sub(room);
                        for document in batch.into_iter().take(room).rev() {
                            queue.push_front(document);
                        }
                        drop(queue);
                        self.0.dropped.fetch_add(lost as u64, Ordering::Relaxed);
                        self.warn(Some(&reason));
                        break;
                    }
                }
            }

            self.warn(None);
            sent
        };

        // What these requests log is not the application's log, and not its work either.
        SHIPPING
            .scope(
                (),
                work.instrument(tracing::debug_span!(target: UNTRACED, "untraced")),
            )
            .await
    }

    /// One bulk request. `Ok` with how many lines were taken, `Err` when the request as a
    /// whole failed and the lines are worth sending again.
    async fn send(&self, batch: &[Vec<u8>]) -> Result<usize, String> {
        let connection = self.connection().map_err(|error| error.to_string())?;
        let mut body = Vec::with_capacity(batch.iter().map(|line| line.len() + 14).sum());
        for document in batch {
            body.extend_from_slice(b"{\"create\":{}}\n");
            body.extend_from_slice(document);
            body.push(b'\n');
        }

        let answer = connection
            .request(
                Method::POST,
                format!("/{}/_bulk", segment(&self.0.config.index)),
            )
            .ndjson(body)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let answer = answer.value().map_err(|error| error.to_string())?;

        // A line Elasticsearch can't take, such as one whose field is of another type than
        // the index has for it, would be refused again: it is counted, and not sent twice.
        let mut taken = batch.len();
        if answer.get("errors").and_then(Value::as_bool) == Some(true) {
            let refused = answer
                .get("items")
                .and_then(Value::as_array)
                .map_or(0, |items| {
                    items
                        .iter()
                        .filter(|item| {
                            item.get("create")
                                .and_then(|create| create.get("error"))
                                .is_some()
                        })
                        .count()
                });
            taken -= refused.min(taken);
            self.0.refused.fetch_add(refused as u64, Ordering::Relaxed);
        }

        Ok(taken)
    }

    /// Say that lines are being lost, once a minute at most, to the application's other
    /// log channels. This layer doesn't see what is logged here.
    fn warn(&self, reason: Option<&str>) {
        let dropped = self.0.dropped.load(Ordering::Relaxed);
        let refused = self.0.refused.load(Ordering::Relaxed);
        if reason.is_none() && dropped == 0 && refused == 0 {
            return;
        }

        {
            let mut warned = self.0.warned.lock().unwrap_or_else(PoisonError::into_inner);
            if warned.is_some_and(|at| at.elapsed() < Duration::from_secs(60)) {
                return;
            }
            *warned = Some(Instant::now());
        }

        let dropped = self.0.dropped.swap(0, Ordering::Relaxed);
        let refused = self.0.refused.swap(0, Ordering::Relaxed);
        match reason {
            Some(reason) => tracing::warn!(
                target: "laravel_elasticsearch::logs",
                index = %self.0.config.index, waiting = self.waiting(), dropped, refused,
                "The log couldn't be sent to Elasticsearch: {reason}"
            ),
            None => tracing::warn!(
                target: "laravel_elasticsearch::logs",
                index = %self.0.config.index, dropped, refused,
                "Lines of the log didn't reach Elasticsearch"
            ),
        }
    }
}

/// The dataset and the namespace of a name that follows the data stream naming scheme for
/// logs, `logs-<dataset>-<namespace>`.
fn data_stream(index: &str) -> Option<(&str, &str)> {
    let rest = index.strip_prefix("logs-")?;
    let (dataset, namespace) = rest.rsplit_once('-')?;

    (!dataset.is_empty() && !namespace.is_empty() && !index.contains('*'))
        .then_some((dataset, namespace))
}

/// The layer, seeing exactly what it needs: the lines the filter lets through, the spans
/// that say what the application is doing, and Laravel's line that says a command has ended.
/// `lines` and `inner` are the same filter twice: one decides what reaches the layer, the
/// other tells the layer which of the lines that reached it are lines to write.
pub(crate) fn layer<F>(
    shipper: Shipper,
    lines: F,
    inner: F,
) -> impl Layer<Registry> + Send + Sync + 'static
where
    F: Filter<Registry> + Send + Sync + 'static,
{
    let spans = filter_fn(|metadata| {
        metadata.is_span() && (*metadata.level() <= Level::INFO || metadata.target() == UNTRACED)
    })
    .with_max_level_hint(LevelFilter::DEBUG);
    let ended = filter_fn(|metadata| {
        metadata.is_event()
            && metadata.target() == "laravel::console"
            && *metadata.level() <= Level::DEBUG
    })
    .with_max_level_hint(LevelFilter::DEBUG);

    EcsLayer {
        shipper,
        lines: inner,
    }
    .with_filter(lines.or(spans).or(ended))
}

struct EcsLayer<F> {
    shipper: Shipper,
    lines: F,
}

/// The fields of a span, kept with it for the lines logged inside.
struct Fields(Map<String, Value>);

impl<S, F> Layer<S> for EcsLayer<F>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    F: Filter<S> + 'static,
{
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        let Some(span) = context.span(id) else { return };
        let mut fields = Map::new();
        attributes.record(&mut Collect(&mut fields));

        span.extensions_mut().insert(Fields(fields));
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, context: Context<'_, S>) {
        let Some(span) = context.span(id) else { return };
        let mut extensions = span.extensions_mut();

        if let Some(Fields(fields)) = extensions.get_mut::<Fields>() {
            values.record(&mut Collect(fields));
        }
    }

    fn on_event(&self, event: &Event<'_>, context: Context<'_, S>) {
        if SHIPPING.try_with(|()| ()).is_ok() {
            return;
        }

        // A line that came through the `log` crate says who wrote it in its fields.
        let normalized = event.normalized_metadata();
        let metadata = normalized.as_ref().unwrap_or_else(|| event.metadata());
        let mut fields = Map::new();
        event.record(&mut Collect(&mut fields));
        if normalized.is_some() {
            fields.retain(|name, _| !name.starts_with("log."));
        }
        let message = match fields.remove("message") {
            Some(Value::String(message)) => message,
            Some(other) => other.to_string(),
            None => String::new(),
        };

        // A command is over before the next tick: what it logged is sent as it ends.
        // Laravel waits for work in the background before the process exits.
        if metadata.target() == "laravel::console" && message == "Command finished" {
            let shipper = self.shipper.clone();
            // The future is boxed: Laravel wraps what it is given several times over, and
            // a large future would be copied onto the stack at each of them.
            let sending: std::pin::Pin<
                Box<dyn std::future::Future<Output = laravel::Result<()>> + Send>,
            > = Box::pin(async move {
                let _ =
                    laravel::task::timeout(laravel::time::ToSpan::seconds(3_i64), shipper.flush())
                        .await;
                Ok(())
            });
            let untraced = tracing::debug_span!(target: UNTRACED, "untraced");
            let _within = untraced.enter();
            drop(laravel::task::background(sending));
        }

        if !self.lines.enabled(event.metadata(), &context) {
            return;
        }
        if CONTENT.iter().any(|name| fields.contains_key(*name)) {
            return;
        }
        if *metadata.level() >= Level::DEBUG
            && CARRIERS.contains(&metadata.target().split("::").next().unwrap_or_default())
        {
            return;
        }

        let mut document = self.shipper.0.constant.clone();
        // Laravel's line for a request it has answered says the status and how long it took:
        // the schema has fields of its own for both.
        let (mut status, mut took) = (None, None);
        if metadata.target() == "laravel::request" {
            status = fields.remove("status").filter(Value::is_number);
            took = fields.remove("duration_ms").and_then(|took| took.as_f64());
        }
        let mut laravel_part = Map::new();
        let mut trace: Option<TraceContext> = None;
        let mut request: Option<Map<String, Value>> = None;

        if let Some(scope) = context.event_scope(event) {
            for span in scope {
                if span.metadata().target() == UNTRACED {
                    return;
                }

                let extensions = span.extensions();
                if trace.is_none() {
                    trace = extensions.get::<TraceContext>().cloned();
                }
                let Some(Fields(of_span)) = extensions.get::<Fields>() else {
                    continue;
                };
                let text = |name: &str| of_span.get(name).filter(|value| !value.is_null()).cloned();

                match (span.metadata().target(), span.name()) {
                    ("laravel::request", "request") if request.is_none() => {
                        request = Some(of_span.clone());
                    }
                    ("laravel::queue", "job") if !laravel_part.contains_key("job") => {
                        let mut job = Map::new();
                        for (from, to) in [
                            ("id", "id"),
                            ("job", "name"),
                            ("queue", "queue"),
                            ("connection", "connection"),
                            ("attempt", "attempt"),
                        ] {
                            if let Some(value) = text(from) {
                                job.insert(to.to_owned(), value);
                            }
                        }
                        laravel_part.insert("job".to_owned(), Value::Object(job));
                    }
                    ("laravel::console", "command") if !laravel_part.contains_key("command") => {
                        if let Some(command) = text("command") {
                            laravel_part.insert("command".to_owned(), command);
                        }
                    }
                    ("laravel::schedule", "scheduled_task")
                        if !laravel_part.contains_key("task") =>
                    {
                        if let Some(task) = text("task") {
                            laravel_part.insert("task".to_owned(), task);
                        }
                    }
                    _ => {}
                }
            }
        }

        document.insert(
            "@timestamp".to_owned(),
            Value::from(laravel::time::Timestamp::now().to_string()),
        );
        document.insert("message".to_owned(), Value::from(clip(&message, MESSAGE)));

        let mut log = Map::new();
        log.insert(
            "level".to_owned(),
            Value::from(metadata.level().as_str().to_ascii_lowercase()),
        );
        log.insert("logger".to_owned(), Value::from(metadata.target()));

        // What Laravel logs about a failure names the error's type and where it was made.
        let mut origin = metadata
            .file()
            .map(|file| (file.to_owned(), metadata.line()));
        if metadata.target() == "laravel::errors" {
            let mut error = Map::new();
            error.insert("message".to_owned(), Value::from(clip(&message, MESSAGE)));
            if let Some(Value::String(kind)) = fields.remove("type") {
                error.insert("type".to_owned(), Value::from(kind));
            }
            if let Some(Value::String(causes)) = fields.remove("causes") {
                error.insert(
                    "stack_trace".to_owned(),
                    Value::from(clip(&causes, MESSAGE)),
                );
            }
            if let Some(Value::String(location)) = fields.remove("location") {
                origin = Some(place(&location));
            }
            document.insert("error".to_owned(), Value::Object(error));
        }
        if let Some((file, line)) = origin {
            let mut at = Map::new();
            at.insert("name".to_owned(), Value::from(file));
            if let Some(line) = line {
                at.insert("line".to_owned(), Value::from(line));
            }
            log.insert("origin".to_owned(), json!({ "file": at }));
        }
        document.insert("log".to_owned(), Value::Object(log));

        let mut http = Map::new();
        if let Some(of_request) = request {
            let get = |name: &str| {
                of_request
                    .get(name)
                    .filter(|value| !value.is_null())
                    .cloned()
            };
            let mut about = Map::new();
            if let Some(id) = get("id") {
                about.insert("id".to_owned(), id);
            }
            if let Some(method) = get("method") {
                about.insert("method".to_owned(), method);
            }
            if !about.is_empty() {
                http.insert("request".to_owned(), Value::Object(about));
            }
            if let Some(path) = get("path") {
                document.insert("url".to_owned(), json!({ "path": path }));
            }
            if let Some(route) = get("route") {
                laravel_part.insert("route".to_owned(), route);
            }
        }
        if let Some(status) = status {
            http.insert("response".to_owned(), json!({ "status_code": status }));
        }
        if !http.is_empty() {
            document.insert("http".to_owned(), Value::Object(http));
        }
        if let Some(milliseconds) = took.filter(|took| took.is_finite() && *took >= 0.0) {
            // `event.duration` is in nanoseconds.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let nanoseconds = (milliseconds * 1_000_000.0).round() as u64;
            match document.get_mut("event").and_then(Value::as_object_mut) {
                Some(event) => {
                    event.insert("duration".to_owned(), Value::from(nanoseconds));
                }
                None => {
                    document.insert("event".to_owned(), json!({ "duration": nanoseconds }));
                }
            }
        }
        if !laravel_part.is_empty() {
            document.insert("laravel".to_owned(), Value::Object(laravel_part));
        }

        if let Some(trace) = trace {
            document.insert("trace".to_owned(), json!({ "id": trace.trace_id }));
            if let Some(span) = trace.span_id {
                document.insert("span".to_owned(), json!({ "id": span }));
            }
            if let Some(transaction) = trace.transaction_id {
                document.insert("transaction".to_owned(), json!({ "id": transaction }));
            }
        }

        // The line's own fields: words under `labels`, numbers under `numeric_labels`, as
        // Elastic's own agents write them.
        let mut labels = Map::new();
        let mut numbers = Map::new();
        for (name, value) in fields {
            let name = label(&name);
            match value {
                Value::Number(_) => {
                    numbers.insert(name, value);
                }
                Value::String(text) => {
                    labels.insert(name, Value::from(clip(&text, VALUE)));
                }
                Value::Null => {}
                other => {
                    labels.insert(name, Value::from(clip(&other.to_string(), VALUE)));
                }
            }
        }
        if !labels.is_empty() {
            document.insert("labels".to_owned(), Value::Object(labels));
        }
        if !numbers.is_empty() {
            document.insert("numeric_labels".to_owned(), Value::Object(numbers));
        }

        if let Ok(line) = serde_json::to_vec(&Value::Object(document)) {
            self.shipper.push(line);
        }
    }
}

/// A field's name as the name of a label: a label's name can't have a dot, which would make
/// it an object, nor a space, a star or a backslash.
fn label(name: &str) -> String {
    name.trim()
        .chars()
        .map(|c| {
            if matches!(c, '.' | ' ' | '*' | '\\') {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// `text`, cut at `most` characters.
fn clip(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => text[..end].to_owned(),
        None => text.to_owned(),
    }
}

/// `src/jobs.rs:32:24` as a file and a line.
fn place(location: &str) -> (String, Option<u32>) {
    let mut parts = location.rsplitn(3, ':');
    let last = parts.next();
    let middle = parts.next();
    let first = parts.next();

    match (first, middle, last) {
        // file:line:column
        (Some(file), Some(line), Some(_)) if line.parse::<u32>().is_ok() => {
            (file.to_owned(), line.parse().ok())
        }
        // file:line
        (None, Some(file), Some(line)) if line.parse::<u32>().is_ok() => {
            (file.to_owned(), line.parse().ok())
        }
        _ => (location.to_owned(), None),
    }
}

/// Collects the fields of a line or a span as JSON values.
struct Collect<'a>(&'a mut Map<String, Value>);

impl Visit for Collect<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), Value::from(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0.insert(field.name().to_owned(), Value::from(value));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_owned(), Value::from(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_owned(), Value::from(value));
    }

    fn record_i128(&mut self, field: &Field, value: i128) {
        self.0.insert(
            field.name().to_owned(),
            i64::try_from(value).map_or_else(|_| Value::from(value.to_string()), Value::from),
        );
    }

    fn record_u128(&mut self, field: &Field, value: u128) {
        self.0.insert(
            field.name().to_owned(),
            u64::try_from(value).map_or_else(|_| Value::from(value.to_string()), Value::from),
        );
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        // JSON has no word for a number that isn't one.
        let value = serde_json::Number::from_f64(value)
            .map_or_else(|| Value::from(value.to_string()), Value::Number);
        self.0.insert(field.name().to_owned(), value);
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.0
            .insert(field.name().to_owned(), Value::from(value.to_string()));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0
            .insert(field.name().to_owned(), Value::from(format!("{value:?}")));
    }
}

/// The tick that sends what waits.
pub(crate) async fn flush_tick(
    shipper: laravel::container::Inject<Shipper>,
) -> laravel::Result<()> {
    shipper.flush().await;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_of_the_logs_naming_scheme_says_its_dataset_and_namespace() {
        assert_eq!(
            data_stream("logs-laravel-production"),
            Some(("laravel", "production"))
        );
        assert_eq!(
            data_stream("logs-shop.web-eu_west"),
            Some(("shop.web", "eu_west"))
        );
        assert_eq!(data_stream("application-logs"), None);
        assert_eq!(data_stream("logs-laravel"), None);
        assert_eq!(data_stream("logs-*-*"), None);
    }

    #[test]
    fn a_label_s_name_has_no_dot_and_a_long_value_is_cut() {
        assert_eq!(label("http.status code"), "http_status_code");
        assert_eq!(label("a*b\\c"), "a_b_c");
        assert_eq!(clip("héllo", 2), "hé");
        assert_eq!(clip("short", 100), "short");
    }

    #[test]
    fn a_location_is_a_file_and_a_line() {
        assert_eq!(
            place("src/jobs.rs:32:24"),
            ("src/jobs.rs".to_owned(), Some(32))
        );
        assert_eq!(
            place("src/jobs.rs:32"),
            ("src/jobs.rs".to_owned(), Some(32))
        );
        assert_eq!(place("somewhere"), ("somewhere".to_owned(), None));
        assert_eq!(
            place("C:\\app\\src\\main.rs:7:1"),
            ("C:\\app\\src\\main.rs".to_owned(), Some(7))
        );
    }
}
