//! The layer against spans and events shaped like the ones Laravel emits.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tracing::field::Empty;
use tracing::level_filters::LevelFilter;
use tracing::{Level, debug, debug_span, error, info, info_span};
use tracing_subscriber::Layer;
use tracing_subscriber::Registry;
use tracing_subscriber::filter::{FilterExt, filter_fn};
use tracing_subscriber::layer::SubscriberExt;

use super::*;
use crate::record::buffer::tests::settings;
use crate::record::buffer::{Batch, Settings};

/// Run `work` with the layer installed the way the provider installs it, and return what
/// was recorded and how often the end of a command was announced.
fn record_with(settings: Settings, work: impl FnOnce()) -> (Batch, usize) {
    let recorder = Arc::new(Recorder::new(settings));
    let commands = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&commands);
    let layer = ObserveLayer::new(Arc::clone(&recorder), LevelFilter::INFO).on_command_finished(
        move || {
            counted.fetch_add(1, Ordering::SeqCst);
        },
    );
    let spans = filter_fn(|metadata| metadata.is_span() && *metadata.level() <= Level::DEBUG);
    let markers = filter_fn(|metadata| {
        metadata.is_event()
            && matches!(
                metadata.target(),
                "laravel::request"
                    | "laravel::console"
                    | "laravel::queue"
                    | "laravel::view"
                    | IDENTIFY_TARGET
                    | CONTINUE_TARGET
                    | TIE_TARGET
                    | ENDED_TARGET
            )
    });
    let lines: LevelFilter = LevelFilter::INFO;
    let wanted = FilterExt::<Registry>::or(FilterExt::<Registry>::or(lines, spans), markers);

    tracing::subscriber::with_default(
        tracing_subscriber::registry().with(layer.with_filter(wanted)),
        work,
    );

    (recorder.take(), commands.load(Ordering::SeqCst))
}

fn record(work: impl FnOnce()) -> Batch {
    record_with(settings(), work).0
}

fn request(method: &str, path: &str) -> tracing::Span {
    info_span!(
        target: "laravel::request",
        "request",
        id = "req-1",
        method = method,
        path = path,
        otel.name = method,
        otel.kind = "server",
        http.request.method = method,
        url.path = path,
        url.scheme = "http",
        route = Empty,
        http.route = Empty,
        http.response.status_code = Empty,
        otel.status_code = Empty,
    )
}

fn answered(span: &tracing::Span, status: u16, milliseconds: f64) {
    span.record("http.response.status_code", i64::from(status));
    span.in_scope(|| debug!(target: "laravel::request", status, duration_ms = milliseconds, "request finished"));
}

fn query(statement: &str, name: &str) {
    let span = debug_span!(
        target: "laravel::db",
        "db_query",
        otel.name = "sqlite",
        otel.kind = "client",
        db.system.name = "sqlite",
        db.query.text = Empty,
        db.operation.name = Empty,
        otel.status_code = Empty,
    );
    span.record("db.query.text", statement);
    span.record("otel.name", name);
}

fn figures<'batch>(batch: &'batch Batch, kind: Kind, name: &str) -> &'batch Figures {
    batch
        .figures
        .iter()
        .find(|((_, operation), _)| operation.kind == kind && operation.name == name)
        .map(|(_, figures)| figures)
        .unwrap_or_else(|| {
            panic!(
                "no figures for {kind:?} {name}: {:?}",
                batch.figures.keys().collect::<Vec<_>>()
            )
        })
}

#[test]
fn a_request_becomes_an_execution_with_what_it_did() {
    let batch = record(|| {
        let span = request("GET", "/users/7");
        span.record("route", "/users/{user}");
        span.record("http.route", "/users/{user}");

        span.in_scope(|| {
            crate::identify(7);
            query("select * from \"users\" where \"id\" = ? limit 1", "SELECT users");

            let price = info_span!("price_cart", items = 3);
            price.in_scope(|| {
                query("select * from \"prices\" where \"sku\" in (?, ?, ?)", "SELECT prices");
                info!(target: "app::cart", total = 1290, "Priced the cart");
            });
            drop(price);

            let cache = debug_span!(target: "laravel::cache", "cache", otel.name = "cache.get", otel.kind = "client", cache.store = "memory", cache.key = "cart:7", cache.hit = Empty);
            cache.record("cache.hit", true);
            drop(cache);

            debug!(target: "app::cart", "Below the application's level");
        });

        answered(&span, 200, 1.75);
    });

    assert_eq!(batch.entries.len(), 1);
    let entry = &batch.entries[0];

    assert_eq!(entry.operation.kind, Kind::Request);
    assert_eq!(entry.operation.name, "GET /users/{user}");
    assert_eq!(entry.operation.method.as_deref(), Some("GET"));
    assert_eq!(entry.path.as_deref(), Some("/users/7"));
    assert_eq!(entry.status, Some(200));
    assert_eq!(entry.duration, 1_750);
    assert!(!entry.failed && !entry.client_error);
    assert_eq!(entry.user.as_deref(), Some("7"));
    assert_eq!(entry.uid.len(), 26);
    assert_eq!(entry.trace_id.len(), 32);
    assert_eq!(entry.parent_uid, None);

    // What it did, in the order it happened, nested as it was.
    let spans: Vec<(&str, Kind, Option<u32>)> = entry
        .spans
        .iter()
        .map(|span| (span.name.as_str(), span.kind, span.parent))
        .collect();
    assert_eq!(spans.len(), 4, "{spans:?}");
    assert_eq!(spans[0], ("SELECT users", Kind::Query, Some(0)));
    assert_eq!(spans[1].0, "price_cart");
    assert_eq!(spans[1].1, Kind::Span);
    assert_eq!(
        spans[2],
        ("SELECT prices", Kind::Query, Some(entry.spans[1].id))
    );
    assert_eq!(spans[3], ("cache.get", Kind::Cache, Some(0)));

    assert_eq!(
        entry.spans[0].attrs["db.query.text"],
        "select * from \"users\" where \"id\" = ? limit 1"
    );
    assert_eq!(entry.spans[1].attrs["items"], 3);
    assert_eq!(
        entry.spans[1].attrs["code.module"],
        "laravel_observe::record::layer::tests"
    );
    assert_eq!(entry.spans[3].attrs["cache.hit"], true);
    assert_eq!(entry.spans[3].attrs["cache.key"], "cart:7");

    // The request's own fields are kept once, without the telemetry copies.
    assert_eq!(entry.attrs["id"], "req-1");
    assert!(
        !entry.attrs.contains_key("otel.kind")
            && !entry.attrs.contains_key("url.path")
            && !entry.attrs.contains_key("method")
    );

    // One log line: the one at the application's level, tied to the span it was written in.
    assert_eq!(entry.logs.len(), 1);
    assert_eq!(entry.logs[0].message, "Priced the cart");
    assert_eq!(entry.logs[0].level, 3);
    assert_eq!(entry.logs[0].fields["total"], 1290);
    assert_eq!(entry.logs[0].span, Some(entry.spans[1].id));
    assert_eq!(batch.logs.len(), 1);
    assert_eq!(batch.logs[0].entry_uid.as_deref(), Some(entry.uid.as_str()));

    // Everything is counted.
    assert_eq!(figures(&batch, Kind::Request, "GET /users/{user}").count, 1);
    assert_eq!(figures(&batch, Kind::Query, "SELECT users").count, 1);
    assert_eq!(figures(&batch, Kind::Query, "SELECT prices").count, 1);
    assert_eq!(figures(&batch, Kind::Span, "price_cart").count, 1);
    assert_eq!(figures(&batch, Kind::Cache, "cache.get").count, 1);
    assert_eq!(figures(&batch, Kind::Log, "info").count, 1);
}

#[test]
fn a_failed_request_keeps_its_error() {
    let batch = record(|| {
        let span = request("POST", "/checkout/9/pay");
        span.record("route", "/checkout/{order}/pay");

        span.in_scope(|| {
            let outgoing = info_span!(
                target: "laravel::http::client",
                "http_client",
                method = "POST",
                url = "https://api.stripe.com/v1/payment_intents",
                otel.name = "POST",
                url.full = "https://api.stripe.com/v1/payment_intents?key=REDACTED",
                server.address = "api.stripe.com",
                http.response.status_code = Empty,
                otel.status_code = Empty,
            );
            outgoing.record("http.response.status_code", 504);
            outgoing.record("otel.status_code", "error");
            drop(outgoing);

            error!(
                target: "laravel::errors",
                r#type = "app::payments::GatewayTimeout",
                location = "src/payments/stripe.rs:118:9",
                causes = "[\"connection reset\"]",
                "the payment gateway timed out"
            );
        });

        span.record("otel.status_code", "error");
        answered(&span, 500, 912.4);
    });

    let entry = &batch.entries[0];
    assert!(entry.failed);
    assert_eq!(entry.status, Some(500));
    assert_eq!(entry.duration, 912_400);

    assert_eq!(entry.spans.len(), 1);
    assert_eq!(entry.spans[0].name, "POST api.stripe.com");
    assert_eq!(entry.spans[0].kind, Kind::Outgoing);
    assert!(entry.spans[0].failed);
    assert_eq!(
        entry.spans[0].attrs["url.full"],
        "https://api.stripe.com/v1/payment_intents?key=REDACTED"
    );
    assert_eq!(entry.spans[0].attrs["http.response.status_code"], 504);

    assert_eq!(entry.errors.len(), 1);
    let error = &entry.errors[0];
    assert_eq!(error.type_name, "app::payments::GatewayTimeout");
    assert_eq!(error.message, "the payment gateway timed out");
    assert_eq!(
        error.location.as_deref(),
        Some("src/payments/stripe.rs:118:9")
    );
    assert_eq!(error.causes, ["connection reset"]);
    assert_eq!(
        error.hash,
        ErrorRecord::group(
            "app::payments::GatewayTimeout",
            Some("src/payments/stripe.rs:118:9"),
            ""
        )
    );

    let seen = &batch.errors[&error.hash];
    assert_eq!(seen.count, 1);
    assert_eq!(seen.entry_uid.as_deref(), Some(entry.uid.as_str()));
    assert_eq!(
        figures(&batch, Kind::Error, "app::payments::GatewayTimeout").count,
        1
    );

    let requests = figures(&batch, Kind::Request, "POST /checkout/{order}/pay");
    assert_eq!((requests.count, requests.failed), (1, 1));
    assert_eq!(
        figures(&batch, Kind::Outgoing, "POST api.stripe.com").failed,
        1
    );

    // The error line is also a log line.
    assert_eq!(entry.logs.len(), 1);
    assert_eq!(entry.logs[0].level, 1);
}

#[test]
fn requests_without_a_route_share_one_operation_per_method() {
    let batch = record(|| {
        for path in ["/wp-login.php", "/.env"] {
            let span = request("GET", path);
            answered(&span, 404, 0.2);
        }

        let span = request("GET", "/build/app.css");
        answered(&span, 200, 0.4);
    });

    assert_eq!(batch.entries.len(), 3);
    let missing = figures(&batch, Kind::Request, "GET (not found)");
    assert_eq!(
        (missing.count, missing.failed, missing.client_errors),
        (2, 0, 2)
    );
    assert_eq!(figures(&batch, Kind::Request, "GET (no route)").count, 1);
    assert!(batch.entries[0].client_error && !batch.entries[0].failed);
}

#[test]
fn the_dashboard_does_not_record_itself() {
    let batch = record(|| {
        let span = request("GET", "/observe/api/overview");
        span.in_scope(|| {
            query(
                "select * from \"observe_rollups\"",
                "SELECT observe_rollups",
            );
            info!("Inside the dashboard");
        });
        answered(&span, 200, 3.0);

        // The package's own work is hidden the same way.
        let own = crate::provider::own_work();
        own.in_scope(|| query("insert into \"observe_entries\"", "INSERT observe_entries"));
    });

    assert!(
        batch.is_empty(),
        "{:?}",
        batch.figures.keys().collect::<Vec<_>>()
    );
}

#[test]
fn a_command_ends_with_its_exit_code_and_announces_itself() {
    let (batch, announced) = record_with(settings(), || {
        let span = info_span!(target: "laravel::console", "command", command = %"reports:generate", otel.name = "reports:generate", process.exit.code = Empty, otel.status_code = Empty);
        span.in_scope(|| {
            query("select count(*) from \"orders\"", "SELECT orders");
            span.record("process.exit.code", 1);
            span.record("otel.status_code", "error");
            debug!(target: "laravel::console", exit_code = 1u8, duration_ms = 1500.0, "Command finished");
        });

        // A command the application doesn't want recorded is not seen at all.
        let ignored = info_span!(target: "laravel::console", "command", command = %"migrate:fresh", otel.name = "migrate:fresh");
        ignored.in_scope(|| debug!(target: "laravel::console", exit_code = 0u8, duration_ms = 20.0, "Command finished"));
    });

    assert_eq!(batch.entries.len(), 1);
    let entry = &batch.entries[0];
    assert_eq!(entry.operation.kind, Kind::Command);
    assert_eq!(entry.operation.name, "reports:generate");
    assert!(entry.failed);
    assert_eq!(entry.duration, 1_500_000);
    // The exit code is what made it fail; it is not repeated among the attributes.
    assert!(!entry.attrs.contains_key("process.exit.code"));
    assert_eq!(entry.spans.len(), 1);
    assert_eq!(
        announced, 1,
        "an ignored command's line is not seen at all, so only one end is announced"
    );
}

#[test]
fn a_job_ends_with_its_outcome() {
    let job = |name: &str, attempt: u32, outcome: &str| {
        let span = info_span!(target: "laravel::queue", "job", id = "j1", job = name, connection = "database", queue = "default", attempt, otel.name = name, otel.status_code = Empty);
        span.in_scope(|| debug!(target: "laravel::queue", outcome = %outcome, duration_ms = 40u64, "Job processed"));
    };

    let batch = record(|| {
        job("SendInvoice", 1, "succeeded");
        job("SyncInventory", 1, "retrying");
        job("SyncInventory", 2, "failed");
    });

    assert_eq!(batch.entries.len(), 3);
    assert_eq!(batch.entries[0].operation.name, "SendInvoice");
    assert!(!batch.entries[0].failed);
    assert_eq!(batch.entries[0].duration, 40_000);
    assert_eq!(batch.entries[0].attrs["queue"], "default");
    assert_eq!(batch.entries[0].attrs["outcome"], "succeeded");
    assert_eq!(batch.entries[2].attrs["attempt"], 2);

    let sync = figures(&batch, Kind::Job, "SyncInventory");
    assert_eq!((sync.count, sync.failed), (2, 2));
}

/// As a command ends, the package writes what it recorded in a task in the background.
/// Laravel opens a span for such a task, and that span is an execution like any other
/// background task. The provider starts the task under the package's own span, which makes
/// it the package's work: nobody's dashboard lists the writes of the dashboard.
#[test]
fn a_task_the_package_starts_in_the_background_is_not_the_applications_work() {
    let batch = record(|| {
        let command = info_span!(target: "laravel::console", "command", command = %"queue:listen", otel.name = "queue:listen", process.exit.code = Empty, otel.status_code = Empty);

        command.in_scope(|| {
            let own = crate::provider::own_work();
            let background = own.in_scope(|| info_span!(target: "laravel::task", "background"));

            background.in_scope(|| {
                query(
                    "insert into \"observe_entries\" (\"uid\") values (?)",
                    "INSERT observe_entries",
                );
            });
            drop(background);
            drop(own);

            debug!(target: "laravel::console", exit_code = 0u8, duration_ms = 20.0, "Command finished");
        });
    });

    assert_eq!(
        batch
            .entries
            .iter()
            .map(|entry| entry.operation.kind)
            .collect::<Vec<_>>(),
        [Kind::Command],
        "the command, and no background task beside it"
    );
    assert!(
        batch.entries[0].spans.is_empty(),
        "what the package's task did is not among the command's spans"
    );
}

#[test]
fn work_started_by_an_execution_stays_on_its_trace() {
    let batch = record(|| {
        let span = request("POST", "/orders");
        span.record("route", "/orders");

        let background = span.in_scope(|| info_span!(target: "laravel::task", "background"));
        answered(&span, 201, 12.0);

        // The background task outlives the response, and does more work of its own.
        background.in_scope(|| {
            query(
                "insert into \"audit\" (\"what\") values (?)",
                "INSERT audit",
            )
        });
        drop(background);
        drop(span);
    });

    assert_eq!(batch.entries.len(), 2);
    let (request, background) = (&batch.entries[0], &batch.entries[1]);

    assert_eq!(request.operation.kind, Kind::Request);
    assert_eq!(background.operation.kind, Kind::Background);
    assert_eq!(background.trace_id, request.trace_id);
    assert_eq!(background.parent_uid.as_deref(), Some(request.uid.as_str()));
    assert_eq!(background.spans.len(), 1);
    assert_eq!(background.spans[0].name, "INSERT audit");

    // The request ended before the task did, so the task is not one of its spans, and
    // nothing is counted twice.
    assert!(request.spans.is_empty());
    assert_eq!(figures(&batch, Kind::Background, "background").count, 1);
    assert_eq!(figures(&batch, Kind::Query, "INSERT audit").count, 1);
}

#[test]
fn a_request_that_arrives_with_a_trace_continues_it() {
    const TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";
    const CALLER: &str = "01JEXAMPLE0000000000000000";
    let continued = |trace: &str, parent: &str| {
        debug!(target: CONTINUE_TARGET, trace = %trace, parent = parent, "Trace continued");
    };

    let batch = record(|| {
        // Called by another service that records: the trace, and under the execution that
        // made the call. What the request starts afterwards is on that trace too.
        let span = request("GET", "/orders/9");
        let background = span.in_scope(|| {
            continued(TRACE, CALLER);
            // Whoever says it again is not heard: a request has one caller.
            continued(&"f".repeat(32), "01JSOMEONE0000000000000000");
            query("select * from \"orders\" where \"id\" = ?", "SELECT orders");

            info_span!(target: "laravel::task", "background")
        });
        answered(&span, 200, 4.0);
        drop(background);
        drop(span);

        // Called by something that only names the trace.
        let span = request("GET", "/orders/10");
        span.in_scope(|| continued(TRACE, ""));
        answered(&span, 200, 4.0);
        drop(span);

        // A request of its own starts a trace of its own.
        let span = request("GET", "/orders/11");
        answered(&span, 200, 4.0);
        drop(span);

        // Only a request is continued: a job under a marker is left on its trace.
        let job = info_span!(target: "laravel::queue", "job", id = "j1", job = "Sync", connection = "database", queue = "default", attempt = 1u32, otel.name = "Sync", otel.status_code = Empty);
        job.in_scope(|| {
            continued(TRACE, CALLER);
            debug!(target: "laravel::queue", outcome = %"succeeded", duration_ms = 4u64, "Job processed");
        });
    });

    assert_eq!(batch.entries.len(), 5);
    let by = |path: &str| {
        batch
            .entries
            .iter()
            .find(|entry| entry.path.as_deref() == Some(path))
            .unwrap_or_else(|| panic!("no request for {path}"))
    };

    let called = by("/orders/9");
    assert_eq!(called.trace_id, TRACE);
    assert_eq!(called.parent_uid.as_deref(), Some(CALLER));
    assert_eq!(
        called.spans.len(),
        1,
        "the marker is no log line and no span"
    );
    assert!(called.logs.is_empty());

    let background = batch
        .entries
        .iter()
        .find(|entry| entry.operation.kind == Kind::Background)
        .expect("the background task");
    assert_eq!(background.trace_id, TRACE);
    assert_eq!(background.parent_uid.as_deref(), Some(called.uid.as_str()));

    let named = by("/orders/10");
    assert_eq!(named.trace_id, TRACE);
    assert_eq!(named.parent_uid, None);

    let own = by("/orders/11");
    assert_ne!(own.trace_id, TRACE);
    assert_eq!(own.parent_uid, None);

    let job = batch
        .entries
        .iter()
        .find(|entry| entry.operation.kind == Kind::Job)
        .expect("the job");
    assert_ne!(job.trace_id, TRACE);
    assert_eq!(job.parent_uid, None);
}

#[test]
fn an_execution_inside_another_is_listed_in_it_and_recorded_on_its_own() {
    let batch = record(|| {
        let run = info_span!(target: "laravel::console", "command", command = %"reports:nightly", otel.name = "reports:nightly");

        run.in_scope(|| {
            let job = info_span!(target: "laravel::queue", "job", id = "j1", job = "BuildReport", queue = "sync", attempt = 1u32, otel.name = "BuildReport", otel.status_code = Empty);
            job.in_scope(|| query("select * from \"orders\"", "SELECT orders"));
            drop(job);

            debug!(target: "laravel::console", exit_code = 0u8, duration_ms = 30.0, "Command finished");
        });
    });

    assert_eq!(batch.entries.len(), 2);
    let job = batch
        .entries
        .iter()
        .find(|entry| entry.operation.kind == Kind::Job)
        .expect("the job");
    let run = batch
        .entries
        .iter()
        .find(|entry| entry.operation.kind == Kind::Command)
        .expect("the command");

    assert_eq!(job.operation.name, "BuildReport");
    assert_eq!(job.parent_uid.as_deref(), Some(run.uid.as_str()));
    assert_eq!(job.trace_id, run.trace_id);
    assert_eq!(job.spans.len(), 1);

    assert_eq!(run.spans.len(), 1);
    assert_eq!(
        (run.spans[0].name.as_str(), run.spans[0].kind),
        ("BuildReport", Kind::Job)
    );
    assert_eq!(figures(&batch, Kind::Job, "BuildReport").count, 1);
    assert_eq!(figures(&batch, Kind::Query, "SELECT orders").count, 1);
}

#[test]
fn the_scheduler_run_is_only_a_frame_around_its_tasks() {
    let (batch, announced) = record_with(settings(), || {
        let run = info_span!(target: "laravel::console", "command", command = %"schedule:run", otel.name = "schedule:run");

        run.in_scope(|| {
            for name in ["Sync inventory", "Prune abandoned orders"] {
                let task = info_span!(target: "laravel::schedule", "scheduled_task", task = %name, otel.name = name, otel.status_code = Empty);
                task.in_scope(|| {
                    query("select * from \"inventory\"", "SELECT inventory");
                    info!(target: "app::console", "Ran a task");
                });

                if name == "Sync inventory" {
                    task.record("otel.status_code", "error");
                }
            }

            debug!(target: "laravel::console", exit_code = 0u8, duration_ms = 30.0, "Command finished");
        });
    });

    // The tasks are executions; the command that started them is not.
    assert_eq!(batch.entries.len(), 2);
    assert!(
        batch
            .entries
            .iter()
            .all(|entry| entry.operation.kind == Kind::Schedule && entry.parent_uid.is_none())
    );
    assert_ne!(batch.entries[0].trace_id, batch.entries[1].trace_id);
    assert_eq!(batch.entries[0].operation.name, "Sync inventory");
    assert!(batch.entries[0].failed && !batch.entries[1].failed);
    assert_eq!(batch.entries[1].spans.len(), 1);
    assert_eq!(batch.entries[1].logs.len(), 1);
    assert_eq!(figures(&batch, Kind::Query, "SELECT inventory").count, 2);
    assert!(
        batch
            .figures
            .keys()
            .all(|(_, operation)| operation.kind != Kind::Command)
    );

    // Its end is still announced, so that what the tasks recorded is written.
    assert_eq!(announced, 1);
}

#[test]
fn a_statement_whose_span_closes_a_moment_after_its_execution_ended_is_still_part_of_it() {
    // SQLite's driver works on a thread of its own, and lets go of a statement's span a
    // moment after the statement has answered: the request can be over by then.
    let recorder = Arc::new(Recorder::new(settings()));
    let layer = ObserveLayer::new(Arc::clone(&recorder), LevelFilter::INFO);

    tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
        let span = request("GET", "/export");
        span.record("route", "/export");

        let late = span.in_scope(|| debug_span!(target: "laravel::db", "db_query", otel.name = "SELECT rows", db.query.text = "select * from \"rows\""));
        answered(&span, 200, 4.0);

        // The request has ended, and waits for the statement.
        assert!(recorder.take().entries.is_empty());

        drop(late);
    });

    let batch = recorder.take();
    assert_eq!(batch.entries.len(), 1);
    assert_eq!(batch.entries[0].duration, 4_000);
    assert_eq!(batch.entries[0].spans.len(), 1);
    assert_eq!(batch.entries[0].spans[0].name, "SELECT rows");
    assert!(batch.entries[0].breakdown.total() > 0);
    assert_eq!(figures(&batch, Kind::Query, "SELECT rows").count, 1);
    assert_eq!(figures(&batch, Kind::Request, "GET /export").count, 1);

    // The statement is counted once, as what the request ran.
    let edges: Vec<_> = batch.edges.values().collect();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].count, 1);
}

#[test]
fn an_execution_waits_for_every_statement_that_is_still_open() {
    let recorder = Arc::new(Recorder::new(settings()));
    let layer = ObserveLayer::new(Arc::clone(&recorder), LevelFilter::INFO);

    tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
        let span = request("GET", "/export");
        span.record("route", "/export");

        let open = || {
            span.in_scope(|| {
                debug_span!(target: "laravel::db", "db_query", otel.name = "SELECT rows", db.query.text = "select * from rows")
            })
        };
        let (first, second) = (open(), open());
        answered(&span, 200, 4.0);

        drop(first);
        assert!(recorder.take().entries.is_empty());
        drop(second);
    });

    let batch = recorder.take();
    assert_eq!(batch.entries.len(), 1);
    assert_eq!(batch.entries[0].spans.len(), 2);
    assert_eq!(figures(&batch, Kind::Query, "SELECT rows").count, 2);
}

#[test]
fn an_execution_does_not_wait_for_the_application_s_own_spans() {
    // A span the application made may stay open for as long as it likes: for work it
    // handed to a task of its own, say.
    let recorder = Arc::new(Recorder::new(settings()));
    let layer = ObserveLayer::new(Arc::clone(&recorder), LevelFilter::INFO);

    tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
        let span = request("GET", "/export");
        span.record("route", "/export");

        let late = span.in_scope(|| info_span!("export_in_the_background"));
        answered(&span, 200, 4.0);

        let batch = recorder.take();
        assert_eq!(batch.entries.len(), 1);
        assert!(batch.entries[0].spans.is_empty());

        // It is still counted when it closes.
        drop(late);
    });

    let batch = recorder.take();
    assert!(batch.entries.is_empty());
    assert_eq!(batch.figures.len(), 1);
}

#[test]
fn an_execution_that_waited_long_enough_is_recorded_without_the_statement() {
    let recorder = Arc::new(Recorder::new(settings()));
    let layer = ObserveLayer::new(Arc::clone(&recorder), LevelFilter::INFO);

    tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
        let span = request("GET", "/export");
        span.record("route", "/export");

        let late = span.in_scope(|| debug_span!(target: "laravel::db", "db_query", otel.name = "SELECT rows", db.query.text = "select * from \"rows\""));
        answered(&span, 200, 4.0);

        // Not yet: it has only just ended.
        assert_eq!(recorder.lingering.release(&recorder), 1);
        assert!(recorder.take().entries.is_empty());

        std::thread::sleep(LINGER + std::time::Duration::from_millis(20));
        assert_eq!(recorder.lingering.release(&recorder), 0);

        let batch = recorder.take();
        assert_eq!(batch.entries.len(), 1);
        assert!(batch.entries[0].spans.is_empty());

        // The statement is still counted when its span closes at last.
        drop(late);
    });

    let batch = recorder.take();
    assert!(batch.entries.is_empty());
    assert_eq!(figures(&batch, Kind::Query, "SELECT rows").count, 1);
}

#[test]
fn spans_beyond_the_limit_are_counted_but_not_listed() {
    let (batch, _) = record_with(
        Settings {
            max_spans: 2,
            ..settings()
        },
        || {
            let span = request("GET", "/report");
            span.record("route", "/report");
            span.in_scope(|| {
                for _ in 0..5 {
                    query("select * from \"rows\" where \"id\" = ?", "SELECT rows");
                }
            });
            answered(&span, 200, 5.0);
        },
    );

    let entry = &batch.entries[0];
    assert_eq!(entry.spans.len(), 2);
    assert_eq!(entry.dropped_spans, 3);
    assert_eq!(figures(&batch, Kind::Query, "SELECT rows").count, 5);
}

#[test]
fn outside_any_execution_lines_and_errors_are_kept_but_spans_are_not() {
    let batch = record(|| {
        // A queue worker asking for the next job, for example.
        query(
            "select * from \"jobs\" where \"queue\" = ? limit 1",
            "SELECT jobs",
        );
        info!(target: "app::boot", "Warming the cache");
        error!(target: "laravel::errors", r#type = "app::BootError", "could not reach the cache");
    });

    assert!(batch.entries.is_empty());
    assert!(
        batch
            .figures
            .keys()
            .all(|(_, operation)| operation.kind != Kind::Query),
        "{:?}",
        batch.figures.keys().collect::<Vec<_>>()
    );
    assert_eq!(batch.logs.len(), 2);
    assert!(batch.logs.iter().all(|log| log.entry_uid.is_none()));
    assert_eq!(batch.errors.len(), 1);
    assert_eq!(
        batch
            .errors
            .values()
            .next()
            .map(|seen| seen.record.location.clone()),
        Some(None)
    );
}

#[test]
fn a_rendered_view_is_a_span() {
    let batch = record(|| {
        let span = request("GET", "/");
        span.record("route", "/");
        span.in_scope(|| debug!(target: "laravel::view", view = "welcome", duration_ms = 0.8, "View rendered"));
        answered(&span, 200, 2.0);
    });

    let entry = &batch.entries[0];
    assert_eq!(entry.spans.len(), 1);
    assert_eq!(
        (
            entry.spans[0].name.as_str(),
            entry.spans[0].kind,
            entry.spans[0].duration
        ),
        ("welcome", Kind::View, 800)
    );
    assert_eq!(figures(&batch, Kind::View, "welcome").count, 1);
    assert!(entry.logs.is_empty());
}

#[test]
fn what_an_email_says_is_not_stored() {
    let batch = record(|| {
        info!(target: "laravel::mail", id = "m1", from = "shop@example.com", to = "taylor@example.com", subject = "Your order", text = "Thanks!", attachments = 0, "Mail logged");
        info!(target: "app::audit", from = "draft", to = "published", "Status changed");
    });

    assert_eq!(batch.logs.len(), 2);
    let mail = &batch.logs[0].line;
    assert_eq!(
        mail.fields.keys().collect::<Vec<_>>(),
        ["id", "attachments"]
    );

    // An application's own fields with the same names are its own business.
    assert_eq!(batch.logs[1].line.fields["to"], "published");
}

#[test]
fn log_lines_can_be_switched_off() {
    let (batch, _) = record_with(
        Settings {
            record_logs: false,
            ..settings()
        },
        || {
            info!("Not stored");
            error!(target: "laravel::errors", r#type = "app::Oops", "still an error");
        },
    );

    assert!(batch.logs.is_empty());
    assert_eq!(batch.errors.len(), 1);
}

#[test]
fn where_the_time_went_counts_each_moment_once() {
    let batch = record(|| {
        let span = request("GET", "/slow");
        span.record("route", "/slow");
        span.in_scope(|| {
            let outer = info_span!("outer");
            outer.in_scope(|| {
                let inner = debug_span!(target: "laravel::db", "db_query", otel.name = "SELECT rows", db.query.text = "select 1");
                inner.in_scope(|| std::thread::sleep(std::time::Duration::from_millis(20)));
            });
            std::thread::sleep(std::time::Duration::from_millis(1));
        });
        answered(&span, 200, 25.0);
    });

    let entry = &batch.entries[0];
    assert!(entry.breakdown.query >= 20_000, "{:?}", entry.breakdown);
    // The span around the statement spent next to nothing itself.
    assert!(entry.breakdown.spans < 5_000, "{:?}", entry.breakdown);
    assert_eq!(
        figures(&batch, Kind::Request, "GET /slow").breakdown,
        entry.breakdown
    );
}

#[test]
fn statements_that_differ_only_in_the_length_of_a_list_are_one_operation() {
    assert_eq!(
        statement_shape("select * from t where id in (?, ?, ?)"),
        "select * from t where id in (?, ...)"
    );
    assert_eq!(
        statement_shape("select * from t where id in (?)"),
        "select * from t where id in (?)"
    );
    assert_eq!(
        statement_shape("select * from t where id in ($1, $2) and b = $3"),
        "select * from t where id in (?, ...) and b = ?"
    );
    assert_eq!(
        statement_shape("insert into t (a, b) values (?, ?), (?, ?), (?, ?)"),
        "insert into t (a, b) values (?, ...), ..."
    );
    assert_eq!(
        statement_shape("insert into t (a, b) values (?, ?)"),
        "insert into t (a, b) values (?, ...)"
    );
    assert_eq!(
        statement_shape("update t set a = ?, b = ? where id = ?"),
        "update t set a = ?, b = ? where id = ?"
    );
    assert_eq!(
        statement_shape("select count(*) from t"),
        "select count(*) from t"
    );
    assert_eq!(
        statement_shape("select '$' || name, price::text from t limit ?"),
        "select '$' || name, price::text from t limit ?"
    );

    let batch = record(|| {
        let span = request("GET", "/list");
        span.record("route", "/list");
        span.in_scope(|| {
            query(
                "select * from \"rows\" where \"id\" in (?, ?)",
                "SELECT rows",
            );
            query(
                "select * from \"rows\" where \"id\" in (?, ?, ?, ?)",
                "SELECT rows",
            );
        });
        answered(&span, 200, 1.0);
    });

    let statements: Vec<_> = batch
        .figures
        .iter()
        .filter(|((_, operation), _)| operation.kind == Kind::Query)
        .collect();
    assert_eq!(statements.len(), 1);
    assert_eq!(statements[0].1.count, 2);
    assert_eq!(
        statements[0].0.1.detail.as_deref(),
        Some("select * from \"rows\" where \"id\" in (?, ...)")
    );
}

fn pause(milliseconds: u64) {
    std::thread::sleep(std::time::Duration::from_millis(milliseconds));
}

/// The settings with a stretch of 20 milliseconds on a thread counting as a stall.
fn strict() -> Settings {
    Settings {
        blocking: 20_000,
        ..settings()
    }
}

#[test]
fn code_that_keeps_the_thread_is_a_stall_of_the_span_it_runs_in() {
    let (batch, _) = record_with(strict(), || {
        let span = request("GET", "/report");
        span.record("route", "/report");

        span.in_scope(|| {
            info_span!(target: "app::images", "resize_image").in_scope(|| pause(60));
        });
        answered(&span, 200, 61.0);
    });

    let entry = &batch.entries[0];
    let resize = &entry.spans[0];

    assert_eq!(resize.name, "resize_image");
    assert!(
        resize.stall >= 60_000,
        "the span's stretch: {}",
        resize.stall
    );
    assert!(
        resize.busy >= 60_000,
        "the span's time on the thread: {}",
        resize.busy
    );
    assert!(resize.busy <= resize.duration + 1_000);

    // The execution names the span as the place where the thread was kept.
    assert!(entry.stall >= 60_000);
    assert_eq!(entry.stall_span, Some(resize.id));
    assert!(
        entry.busy >= 60_000,
        "the request's time on the thread: {}",
        entry.busy
    );

    // The stall is the function's finding. The route's own code didn't keep the thread.
    assert_eq!(figures(&batch, Kind::Span, "resize_image").stalls, 1);
    assert_eq!(figures(&batch, Kind::Request, "GET /report").stalls, 0);
    assert!(figures(&batch, Kind::Span, "resize_image").busy_sum >= 60_000);
}

#[test]
fn waiting_is_not_time_on_the_thread() {
    let (batch, _) = record_with(strict(), || {
        let span = request("GET", "/slow-service");
        span.record("route", "/slow-service");

        // Polled, then waiting for an answer with nobody holding the thread, then woken up.
        span.in_scope(|| {});
        pause(60);
        span.in_scope(|| {});
        answered(&span, 200, 61.0);
    });

    let entry = &batch.entries[0];

    assert_eq!(entry.duration, 61_000);
    assert!(entry.busy < 20_000, "time on the thread: {}", entry.busy);
    assert!(entry.stall < 20_000, "longest stretch: {}", entry.stall);
    assert_eq!(entry.stall_span, None);
    assert_eq!(
        figures(&batch, Kind::Request, "GET /slow-service").stalls,
        0
    );
}

#[test]
fn a_span_is_not_blamed_for_what_the_spans_under_it_do() {
    let (batch, _) = record_with(strict(), || {
        let span = request("GET", "/checkout");
        span.record("route", "/checkout");

        span.in_scope(|| {
            let outer = info_span!(target: "app::checkout", "place_order");

            outer.in_scope(|| {
                info_span!(target: "app::checkout", "hash_receipt").in_scope(|| pause(60));
            });
        });
        answered(&span, 200, 61.0);
    });

    let entry = &batch.entries[0];
    let span = |name: &str| entry.spans.iter().find(|span| span.name == name).unwrap();

    // The inner function kept the thread. The outer one was on it just as long, but its own
    // code did nothing that took time.
    assert!(span("hash_receipt").stall >= 60_000);
    assert!(span("place_order").busy >= 60_000);
    assert!(
        span("place_order").stall < 20_000,
        "{}",
        span("place_order").stall
    );
    assert_eq!(entry.stall_span, Some(span("hash_receipt").id));
    assert_eq!(figures(&batch, Kind::Span, "hash_receipt").stalls, 1);
    assert_eq!(figures(&batch, Kind::Span, "place_order").stalls, 0);

    // Its own time is what the spans under it left.
    let outer = figures(&batch, Kind::Span, "place_order");
    let inner = figures(&batch, Kind::Span, "hash_receipt");
    assert!(outer.own_sum < 20_000, "{}", outer.own_sum);
    assert!(inner.own_sum >= 60_000);
    assert_eq!(inner.own_sum, inner.duration_sum);
}

#[test]
fn the_stretch_that_ends_an_execution_is_counted() {
    let (batch, _) = record_with(strict(), || {
        let span = request("GET", "/export");
        span.record("route", "/export");

        // Laravel says the request has ended from inside the poll that did all the work.
        span.in_scope(|| {
            pause(60);
            debug!(target: "laravel::request", status = 200, duration_ms = 60.5, "request finished");
        });
    });

    let entry = &batch.entries[0];

    assert!(entry.busy >= 60_000, "time on the thread: {}", entry.busy);
    assert!(entry.stall >= 60_000, "longest stretch: {}", entry.stall);
    assert_eq!(entry.stall_span, None);
    assert_eq!(figures(&batch, Kind::Request, "GET /export").stalls, 1);
}

#[test]
fn a_span_entered_inside_itself_is_one_stretch() {
    let (batch, _) = record_with(strict(), || {
        let span = request("GET", "/nested");
        span.record("route", "/nested");

        span.in_scope(|| {
            let twice = info_span!(target: "app::nested", "twice");

            twice.in_scope(|| {
                twice.in_scope(|| pause(30));
            });
        });
        answered(&span, 200, 31.0);
    });

    let twice = &batch.entries[0].spans[0];

    assert!(twice.busy >= 30_000);
    assert!(
        twice.busy <= twice.duration + 1_000,
        "{} of {}",
        twice.busy,
        twice.duration
    );
    assert!(twice.stall >= 30_000);
}

#[test]
fn an_exit_nobody_entered_changes_nothing() {
    let (batch, _) = record_with(strict(), || {
        let span = request("GET", "/odd");
        span.record("route", "/odd");
        let stray = info_span!(target: "app::odd", "stray");

        span.in_scope(|| {
            // A span is left that this thread never entered.
            if let Some(id) = stray.id() {
                tracing::dispatcher::get_default(|dispatch| dispatch.exit(&id));
            }

            info_span!(target: "app::odd", "after").in_scope(|| pause(30));
        });
        answered(&span, 200, 31.0);
    });

    let entry = &batch.entries[0];
    let after = entry
        .spans
        .iter()
        .find(|span| span.name == "after")
        .unwrap();

    assert!(after.stall >= 30_000);
    assert_eq!(entry.stall_span, Some(after.id));
    assert!(entry.busy >= 30_000);
}

#[test]
fn the_check_for_stalls_can_be_switched_off() {
    let off = Settings {
        blocking: 0,
        ..settings()
    };
    let (batch, _) = record_with(off, || {
        let span = request("GET", "/report");
        span.record("route", "/report");
        span.in_scope(|| info_span!("resize_image").in_scope(|| pause(30)));
        answered(&span, 200, 31.0);
    });

    assert_eq!(figures(&batch, Kind::Span, "resize_image").stalls, 0);
    assert_eq!(figures(&batch, Kind::Request, "GET /report").stalls, 0);
    // The time is still measured.
    assert!(batch.entries[0].spans[0].stall >= 30_000);
}

#[test]
fn functions_of_one_name_in_two_modules_are_two_operations() {
    let batch = record(|| {
        let span = request("GET", "/dashboard");
        span.record("route", "/dashboard");

        span.in_scope(|| {
            info_span!(target: "app::orders", "load").in_scope(|| {});
            info_span!(target: "app::users", "load").in_scope(|| {});
            info_span!(target: "app::users", "load").in_scope(|| {});
        });
        answered(&span, 200, 1.0);
    });

    let loads: Vec<(&Operation, &Figures)> = batch
        .figures
        .iter()
        .filter(|((_, operation), _)| operation.kind == Kind::Span && operation.name == "load")
        .map(|((_, operation), figures)| (operation, figures))
        .collect();

    assert_eq!(loads.len(), 2);

    let of = |module: &str| {
        loads
            .iter()
            .find(|(operation, _)| {
                operation
                    .detail
                    .as_deref()
                    .is_some_and(|detail| detail.starts_with(module))
            })
            .unwrap()
    };

    assert_eq!(of("app::orders").1.count, 1);
    assert_eq!(of("app::users").1.count, 2);
    assert_ne!(of("app::orders").0.hash(), of("app::users").0.hash());

    // The detail is the module, and on a second line the place in the source.
    let detail = of("app::orders").0.detail.clone().unwrap();
    let (module, location) = detail.split_once('\n').unwrap();
    assert_eq!(module, "app::orders");
    assert!(location.contains("layer_tests.rs:"), "{location}");
}

#[test]
fn measured_work_is_a_function_under_the_name_it_was_given() {
    let (batch, _) = record_with(strict(), || {
        let span = request("GET", "/totals");
        span.record("route", "/totals");

        span.in_scope(|| {
            let total = crate::measure_sync("sum_totals", || {
                pause(30);
                (1..=10_u64).sum::<u64>()
            });
            assert_eq!(total, 55);
        });
        answered(&span, 200, 31.0);
    });

    let (operation, figures) = batch
        .figures
        .iter()
        .find(|((_, operation), _)| operation.kind == Kind::Span)
        .map(|((_, operation), figures)| (operation, figures))
        .unwrap();

    assert_eq!(operation.name, "sum_totals");
    assert_eq!(operation.key.as_deref(), Some("measure::sum_totals"));
    assert!(
        operation
            .detail
            .as_deref()
            .is_some_and(|detail| detail.starts_with('\n') && detail.contains("layer_tests.rs:")),
        "{:?}",
        operation.detail
    );
    assert_eq!(figures.count, 1);
    assert_eq!(figures.stalls, 1);

    let span = &batch.entries[0].spans[0];
    assert_eq!(span.name, "sum_totals");
    assert!(!span.attrs.contains_key("name"));
    assert!(span.attrs.contains_key("code.location"));
}

#[test]
fn measured_asynchronous_work_is_timed_poll_by_poll() {
    let (batch, _) = record_with(strict(), || {
        let span = request("GET", "/async");
        span.record("route", "/async");

        span.in_scope(|| {
            // A future that is polled twice, with a wait in between that isn't its own.
            let mut polls = 0;
            let work = std::future::poll_fn(move |_| {
                polls += 1;

                if polls == 1 {
                    std::task::Poll::Pending
                } else {
                    std::task::Poll::Ready(polls)
                }
            });
            let mut measured = std::pin::pin!(crate::measure("load_prices", work));
            let waker = std::task::Waker::noop();
            let mut context = std::task::Context::from_waker(waker);

            assert!(measured.as_mut().poll(&mut context).is_pending());
            pause(40);
            assert_eq!(
                measured.as_mut().poll(&mut context),
                std::task::Poll::Ready(2)
            );
        });
        answered(&span, 200, 41.0);
    });

    let span = &batch.entries[0].spans[0];

    assert_eq!(span.name, "load_prices");
    assert!(span.duration >= 40_000);
    assert!(span.busy < 20_000, "time on the thread: {}", span.busy);
    assert_eq!(figures(&batch, Kind::Span, "load_prices").stalls, 0);
}

#[test]
fn a_statement_that_runs_once_per_row_is_marked_as_repeated() {
    let batch = record(|| {
        let span = request("GET", "/orders");
        span.record("route", "/orders");

        span.in_scope(|| {
            query("select * from \"orders\" limit ?", "SELECT orders");

            for _ in 0..8 {
                query(
                    "select * from \"items\" where \"order_id\" = ?",
                    "SELECT items",
                );
            }
        });
        answered(&span, 200, 5.0);
    });

    assert_eq!(batch.edges.len(), 2);

    for ((_, parent, child), edge) in &batch.edges {
        assert_eq!(parent.name, "GET /orders");

        match child.name.as_str() {
            "SELECT orders" => assert_eq!(
                (edge.count, edge.executions, edge.repeated_executions),
                (1, 1, 0)
            ),
            "SELECT items" => assert_eq!(
                (
                    edge.count,
                    edge.executions,
                    edge.repeated_executions,
                    edge.repeated_count
                ),
                (8, 1, 1, 8)
            ),
            other => panic!("an edge to {other}"),
        }
    }
}

#[test]
fn a_driver_working_on_its_own_thread_is_not_a_stall() {
    let (batch, _) = record_with(strict(), || {
        let span = request("POST", "/orders");
        span.record("route", "/orders");

        span.in_scope(|| {
            // A statement whose span is entered for as long as the database takes, the way a
            // driver with a worker thread of its own does it.
            let statement = debug_span!(
                target: "laravel::db",
                "db_query",
                otel.name = "INSERT orders",
                db.system.name = "sqlite",
                db.query.text = "insert into `orders` (`total`) values (?)",
            );
            statement.in_scope(|| pause(40));
        });
        answered(&span, 201, 41.0);
    });

    let entry = &batch.entries[0];
    let statement = &entry.spans[0];

    assert_eq!(statement.kind, Kind::Query);
    assert!(statement.duration >= 40_000);
    assert_eq!((statement.busy, statement.stall), (0, 0));
    assert_eq!(figures(&batch, Kind::Query, "INSERT orders").stalls, 0);
    assert_eq!(figures(&batch, Kind::Query, "INSERT orders").busy_sum, 0);

    // The request is not blamed for it either: that time was inside the statement.
    assert!(entry.stall < 20_000, "{}", entry.stall);
    assert_eq!(entry.stall_span, None);
    assert_eq!(figures(&batch, Kind::Request, "POST /orders").stalls, 0);
}
