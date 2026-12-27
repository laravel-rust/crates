//! The application's side of `pail`: a `tracing` layer that passes log messages on to the
//! commands that are tailing.

use std::fmt::Debug;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record as Values};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::{EnvFilter, Layer};

use crate::record::{Record, SpanRecord};
use crate::watch::Watchers;

/// How many `pail` commands are running in this very process. A process that is tailing
/// doesn't send its own messages to itself.
static TAILING: AtomicUsize = AtomicUsize::new(0);

/// Held by a running `pail` command.
pub(crate) struct Tailing;

impl Tailing {
    pub(crate) fn start() -> Self {
        TAILING.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for Tailing {
    fn drop(&mut self) {
        TAILING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Appends every log message to the files of the commands that are tailing. While nobody
/// is, all it does for a message is check a list it looked up a moment ago.
#[derive(Debug)]
pub(crate) struct PailLayer {
    watchers: Watchers,
    /// The level the application logs at, which the layer's own filter asks for too.
    levels: EnvFilter,
}

impl PailLayer {
    /// A layer that passes on the messages `levels` lets through.
    pub(crate) fn new(directory: PathBuf, levels: EnvFilter) -> Self {
        Self {
            watchers: Watchers::new(directory),
            levels,
        }
    }
}

/// A span's fields, kept with the span for the messages written inside it.
struct SpanFields(Map<String, Value>);

impl<S> Layer<S> for PailLayer
where
    S: Subscriber + for<'lookup> LookupSpan<'lookup>,
{
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        let Some(span) = context.span(id) else {
            return;
        };

        let mut collect = Collect::default();
        attributes.record(&mut collect);
        span.extensions_mut().insert(SpanFields(collect.fields));
    }

    fn on_record(&self, id: &Id, values: &Values<'_>, context: Context<'_, S>) {
        let Some(span) = context.span(id) else {
            return;
        };

        let mut collect = Collect::default();
        values.record(&mut collect);

        if let Some(SpanFields(fields)) = span.extensions_mut().get_mut::<SpanFields>() {
            fields.extend(collect.fields);
        }
    }

    fn on_event(&self, event: &Event<'_>, context: Context<'_, S>) {
        if TAILING.load(Ordering::Relaxed) > 0 || self.watchers.files().is_empty() {
            return;
        }

        // The filter this layer is added with has refused a message below the application's
        // level, but `tracing` forgets that when a layer before this one opens a span while
        // it handles the message. laravel-observe and laravel-elasticsearch do, for Laravel's
        // `debug` line that says a command has finished. So the layer asks again.
        if !self.levels.enabled(event.metadata(), context.clone()) {
            return;
        }

        let mut collect = Collect::default();
        event.record(&mut collect);

        let spans = context
            .event_scope(event)
            .map(|scope| {
                scope
                    .from_root()
                    .map(|span| SpanRecord {
                        name: span.name().to_owned(),
                        fields: span
                            .extensions()
                            .get::<SpanFields>()
                            .map(|SpanFields(fields)| fields.clone())
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let metadata = event.metadata();
        let record = Record {
            time: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|since| i64::try_from(since.as_millis()).ok())
                .unwrap_or_default(),
            level: metadata.level().to_string(),
            target: metadata.target().to_owned(),
            message: collect.message.unwrap_or_default(),
            fields: collect.fields,
            spans,
            context: laravel::context::Context::current()
                .map(|_| laravel::context::all())
                .unwrap_or_default(),
            file: metadata.file().map(str::to_owned),
            line: metadata.line(),
        };

        if let Ok(line) = serde_json::to_string(&record) {
            self.watchers.write(&line);
        }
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
        let mut text = value.to_string();
        let mut source = value.source();

        while let Some(cause) = source {
            text.push_str(": ");
            text.push_str(&cause.to_string());
            source = cause.source();
        }

        self.put(field, Value::from(text));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.put(field, Value::from(format!("{value:?}")));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tracing_subscriber::layer::SubscriberExt;

    use super::*;
    use crate::watch::Watch;
    use crate::watch::tests::directory;

    fn levels(level: &str) -> EnvFilter {
        EnvFilter::new(level)
    }

    /// Run some logging with the layer in place, and return what a tailing command read.
    ///
    /// One test at a time: the test that starts tailing in this process would otherwise
    /// silence the others for a moment.
    fn tail(name: &str, logging: impl FnOnce()) -> Vec<Record> {
        static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let directory = directory(name);
        let mut watch = Watch::create(&directory).unwrap();
        let subscriber =
            tracing_subscriber::registry().with(PailLayer::new(directory, levels("trace")));

        tracing::subscriber::with_default(subscriber, logging);

        watch
            .read()
            .unwrap()
            .iter()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[test]
    fn a_message_arrives_with_its_level_target_and_fields() {
        let before = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;

        let records = tail("message", || {
            tracing::error!(
                order.id = 42,
                reason = "card declined",
                paid = false,
                total = 19.5,
                "Payment failed"
            );
            tracing::info!(target: "app::users", "User {} registered", "Taylor");
            tracing::warn!(attempts = 3_u64, delay = ?std::time::Duration::from_secs(2), "Retrying");
        });

        assert_eq!(records.len(), 3);

        assert_eq!(records[0].level, "ERROR");
        assert_eq!(records[0].message, "Payment failed");
        assert_eq!(records[0].target, module_path!());
        assert_eq!(
            Value::Object(records[0].fields.clone()),
            json!({ "order.id": 42, "reason": "card declined", "paid": false, "total": 19.5 })
        );
        assert!(
            (before..=before + 60_000).contains(&records[0].time),
            "{}",
            records[0].time
        );
        assert!(
            records[0]
                .file
                .as_deref()
                .is_some_and(|file| file.ends_with("layer.rs"))
        );
        assert!(records[0].line.is_some());
        assert!(records[0].spans.is_empty());

        assert_eq!(records[1].level, "INFO");
        assert_eq!(records[1].target, "app::users");
        assert_eq!(records[1].message, "User Taylor registered");
        assert!(records[1].fields.is_empty());

        assert_eq!(records[2].level, "WARN");
        assert_eq!(
            Value::Object(records[2].fields.clone()),
            json!({ "attempts": 3, "delay": "2s" })
        );
    }

    #[test]
    fn a_message_brings_the_spans_it_was_written_in() {
        let records = tail("spans", || {
            let request = tracing::info_span!(
                "request",
                id = "4bf92f",
                method = "POST",
                path = "/checkout",
                route = tracing::field::Empty,
            );
            let _request = request.enter();
            request.record("route", "/checkout");

            let query = tracing::debug_span!("query", table = "orders");
            let _query = query.enter();

            tracing::info!("Order stored");
        });

        assert_eq!(records.len(), 1);
        assert_eq!(
            records[0].spans,
            [
                SpanRecord {
                    name: "request".to_owned(),
                    // The route was filled in after the span was made.
                    fields: json!({ "id": "4bf92f", "method": "POST", "path": "/checkout", "route": "/checkout" })
                        .as_object()
                        .cloned()
                        .unwrap(),
                },
                SpanRecord {
                    name: "query".to_owned(),
                    fields: json!({ "table": "orders" }).as_object().cloned().unwrap(),
                },
            ]
        );
        assert_eq!(records[0].origin().as_deref(), Some("POST /checkout"));
    }

    #[test]
    fn an_error_arrives_with_its_causes() {
        #[derive(Debug)]
        struct UploadFailed(std::io::Error);

        impl std::fmt::Display for UploadFailed {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("the upload couldn't be stored")
            }
        }

        impl std::error::Error for UploadFailed {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                Some(&self.0)
            }
        }

        let records = tail("error", || {
            let error = UploadFailed(std::io::Error::other("disk full"));
            tracing::error!(error = &error as &dyn std::error::Error, "Upload failed");
        });

        assert_eq!(
            records[0].fields["error"],
            "the upload couldn't be stored: disk full"
        );
    }

    /// A layer that opens a span while it handles a message makes `tracing` hand the message
    /// to the layers after it whatever their filters said. Here the layer has no filter at
    /// all, which is what that comes to.
    #[test]
    fn a_message_below_the_applications_level_is_dropped_by_the_layer_itself() {
        static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let directory = directory("below");
        let mut watch = Watch::create(&directory).unwrap();
        let subscriber = tracing_subscriber::registry()
            .with(PailLayer::new(directory, levels("info,app::billing=debug")));

        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!(target: "laravel::console", exit_code = 0, "Command finished");
            tracing::info!(target: "app::users", "User registered");
            tracing::debug!(target: "app::billing", "Invoice drafted");
        });

        let messages: Vec<String> = watch
            .read()
            .unwrap()
            .iter()
            .map(|line| serde_json::from_str::<Record>(line).unwrap().message)
            .collect();
        assert_eq!(messages, ["User registered", "Invoice drafted"]);
    }

    #[test]
    fn nothing_is_written_while_nobody_is_tailing() {
        let directory = directory("nobody");
        let subscriber =
            tracing_subscriber::registry().with(PailLayer::new(directory.clone(), levels("trace")));

        tracing::subscriber::with_default(subscriber, || tracing::info!("Into the void"));

        assert!(!directory.exists());
    }

    #[test]
    fn a_process_that_is_tailing_doesnt_send_to_itself() {
        let records = tail("self", || {
            tracing::info!("before");
            {
                let _tailing = Tailing::start();
                tracing::info!("while tailing");
            }
            tracing::info!("after");
        });

        let messages: Vec<&str> = records
            .iter()
            .map(|record| record.message.as_str())
            .collect();
        assert_eq!(messages, ["before", "after"]);
    }
}
