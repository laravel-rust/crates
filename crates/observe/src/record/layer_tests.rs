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
fn a_span_that_outlives_its_execution_is_still_counted() {
    let batch = record(|| {
        let span = request("GET", "/export");
        span.record("route", "/export");

        let late = span.in_scope(|| debug_span!(target: "laravel::db", "db_query", otel.name = "SELECT rows", db.query.text = "select * from \"rows\""));
        answered(&span, 200, 4.0);
        drop(late);
    });

    assert_eq!(batch.entries.len(), 1);
    assert!(batch.entries[0].spans.is_empty());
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
