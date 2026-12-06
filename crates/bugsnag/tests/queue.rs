//! The crate in an application with a database: queued jobs that a real worker runs, and the
//! queries on an error's trail.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::http::client;
use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use laravel::testing::prelude::*;
use laravel_bugsnag::{BreadcrumbType, BugsnagServiceProvider, Event, Severity};
use serde_json::{Value, json};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

#[derive(Debug, thiserror::Error)]
#[error("The card was declined: {0}")]
struct Declined(&'static str);

/// Fails on its only attempt.
#[derive(Queueable)]
struct ChargeOrder {
    order: i64,
}

#[job]
impl ChargeOrder {
    async fn handle(self) -> laravel::Result<()> {
        tracing::info!(order = self.order, "Charging the order");
        laravel_bugsnag::add_metadata("order", "id", self.order);

        Err(Declined("in a queued job").into())
    }
}

/// Fails on each of its three attempts.
#[derive(Queueable)]
struct SyncStock {
    sku: String,
}

#[job(tries = 3)]
impl SyncStock {
    async fn handle(self) -> laravel::Result<()> {
        tracing::info!(sku = %self.sku, "Asking the warehouse");

        Err(Declined("by the warehouse").into())
    }
}

/// Reports an error and finishes.
#[derive(Queueable)]
struct SendReceipt {
    order: i64,
}

#[job]
impl SendReceipt {
    async fn handle(self) -> laravel::Result<()> {
        laravel::report(Declined("but the receipt was sent anyway"));
        tracing::info!(order = self.order, "Receipt sent");

        Ok(())
    }
}

async fn queues() -> laravel::Result<&'static str> {
    ChargeOrder { order: 1042 }.dispatch().await?;

    Ok("queued")
}

async fn counts() -> laravel::Result<String> {
    db::table("orders")
        .insert(db::values! { reference: "A-1" })
        .await?;
    let orders = db::table("orders").count().await?;
    // A table that isn't there.
    let invoices = db::table("invoices").count().await?;

    Ok(format!("{orders} {invoices}"))
}

/// A database file that no other test of this run uses, so tests don't wait for each other.
fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    format!(
        "sqlite://{}/bugsnag-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(migrations())
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_env("QUEUE_CONNECTION", "database")
        .with_env("BUGSNAG_API_KEY", "0123456789abcdef0123456789abcdef")
        .with_providers(|providers| {
            providers.add(BugsnagServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/queues", queues);
                route.get("/counts", counts);
            });
        })
        .refresh_database()
}

fn create() -> Application {
    configure().create()
}

fn create_without_queries() -> Application {
    configure().with_env("BUGSNAG_QUERY", "false").create()
}

#[track_caller]
fn only(events: Vec<Event>) -> Event {
    assert_eq!(events.len(), 1, "expected one event, got {events:#?}");

    events.into_iter().next().unwrap()
}

fn names(event: &Event) -> Vec<&str> {
    event
        .breadcrumbs
        .iter()
        .map(|breadcrumb| breadcrumb.name.as_str())
        .collect()
}

#[laravel::test(app = create)]
async fn a_job_that_fails_for_good_is_reported_once_as_unhandled(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/queues").await.assert_ok();
    // Queueing a job isn't an error.
    bugsnag.assert_nothing_notified();

    app.command("queue:work --stop-when-empty").await;

    let event = only(bugsnag.events());
    assert_eq!(event.error_class(), "queue::Declined");
    assert_eq!(event.message(), "The card was declined: in a queued job");
    assert!(event.unhandled);
    assert_eq!(event.severity, Severity::Error);
    assert_eq!(event.severity_reason.kind, "unhandledException");
    assert_eq!(event.app.kind.as_deref(), Some("Queue"));
    assert_eq!(event.context.as_deref(), Some("queue::ChargeOrder"));
    assert!(event.request.is_none());

    assert_eq!(
        event.metadata_value("job", "name"),
        Some(&json!("queue::ChargeOrder"))
    );
    assert_eq!(
        event.metadata_value("job", "connection"),
        Some(&json!("database"))
    );
    assert_eq!(
        event.metadata_value("job", "queue"),
        Some(&json!("default"))
    );
    assert_eq!(event.metadata_value("job", "attempts"), Some(&json!(1)));
    assert!(event.metadata_value("job", "id").is_some());
    // What the job said about itself comes along.
    assert_eq!(event.metadata_value("order", "id"), Some(&json!(1042)));

    // As it is sent.
    let sent = event.to_json();
    assert_eq!(sent["app"]["type"], "Queue");
    assert_eq!(sent["metaData"]["job"]["name"], "queue::ChargeOrder");
    assert_eq!(sent["metaData"]["order"]["id"], 1042);

    let trail = names(&event);
    assert_eq!(trail.first(), Some(&"Job started"));
    assert!(trail.contains(&"Log info"), "{trail:?}");
    let started = &event.breadcrumbs[0];
    assert_eq!(started.kind, BreadcrumbType::State);
    assert_eq!(started.metadata["job"], "queue::ChargeOrder");
}

#[laravel::test(app = create)]
async fn attempts_that_are_tried_again_arent_reported(app: Application) -> laravel::Result<()> {
    let bugsnag = laravel_bugsnag::fake();

    SyncStock {
        sku: "SKU-1".to_owned(),
    }
    .dispatch()
    .await?;
    app.command("queue:work --stop-when-empty").await;

    let event = only(bugsnag.events());
    assert_eq!(event.message(), "The card was declined: by the warehouse");
    assert!(event.unhandled);
    assert_eq!(event.context.as_deref(), Some("queue::SyncStock"));
    assert_eq!(event.metadata_value("job", "attempts"), Some(&json!(3)));

    // Every attempt has a trail of its own, so the last one's begins with its own start and
    // has nothing of the two before it.
    assert_eq!(event.breadcrumbs[0].metadata["attempt"], 3);
    assert_eq!(
        names(&event)
            .iter()
            .filter(|name| **name == "Job started")
            .count(),
        1
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn an_error_a_job_reports_and_finishes_after_is_handled(
    app: Application,
) -> laravel::Result<()> {
    let bugsnag = laravel_bugsnag::fake();

    SendReceipt { order: 7 }.dispatch().await?;
    app.command("queue:work --stop-when-empty").await;

    let event = only(bugsnag.events());
    assert_eq!(
        event.message(),
        "The card was declined: but the receipt was sent anyway"
    );
    assert!(!event.unhandled);
    assert_eq!(event.severity, Severity::Warning);
    assert_eq!(event.context.as_deref(), Some("queue::SendReceipt"));
    assert_eq!(event.app.kind.as_deref(), Some("Queue"));

    Ok(())
}

#[laravel::test(app = create)]
async fn each_job_has_a_trail_of_its_own(app: Application) -> laravel::Result<()> {
    let bugsnag = laravel_bugsnag::fake();

    ChargeOrder { order: 1 }.dispatch().await?;
    ChargeOrder { order: 2 }.dispatch().await?;
    app.command("queue:work --stop-when-empty").await;

    let events = bugsnag.events();
    assert_eq!(events.len(), 2);

    for (event, order) in events.iter().zip([1, 2]) {
        assert_eq!(event.metadata_value("order", "id"), Some(&json!(order)));

        let charged: Vec<&Value> = event
            .breadcrumbs
            .iter()
            .filter(|breadcrumb| {
                breadcrumb.metadata.get("message") == Some(&json!("Charging the order"))
            })
            .map(|breadcrumb| &breadcrumb.metadata["order"])
            .collect();
        assert_eq!(charged, [&json!(order)]);
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn a_failed_job_is_sent_by_the_worker(app: Application) -> laravel::Result<()> {
    // No fake here, so nothing follows the worker's spans for this test the way the
    // application's logging does in production. That the job failed is still known, because
    // the framework announces it.
    let http = client::fake();

    ChargeOrder { order: 1042 }.dispatch().await?;
    app.command("queue:work --stop-when-empty").await;
    laravel_bugsnag::flush().await;

    http.assert_sent_count(1);
    let body: Value = http.sent()[0].json().expect("a JSON body");
    let events = body["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);

    assert_eq!(events[0]["exceptions"][0]["errorClass"], "queue::Declined");
    assert_eq!(events[0]["unhandled"], true);
    assert_eq!(events[0]["severity"], "error");
    assert_eq!(events[0]["severityReason"]["type"], "unhandledException");

    Ok(())
}

#[laravel::test(app = create)]
async fn queries_are_on_the_trail(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/counts").await.assert_server_error();

    let event = only(bugsnag.events());
    assert!(event.unhandled);
    assert!(event.message().contains("invoices"), "{}", event.message());

    let queries: Vec<_> = event
        .breadcrumbs
        .iter()
        .filter(|breadcrumb| breadcrumb.name == "Query executed")
        .collect();
    assert_eq!(queries.len(), 3, "{:#?}", event.breadcrumbs);

    for query in &queries {
        assert_eq!(query.kind, BreadcrumbType::Process);
        assert!(query.metadata.contains_key("time"), "{:?}", query.metadata);
    }

    let statements: Vec<&str> = queries
        .iter()
        .map(|query| query.metadata["sql"].as_str().unwrap())
        .collect();
    assert!(statements[0].starts_with("insert into"), "{statements:?}");
    assert!(
        statements[1].starts_with("select") && statements[1].contains("orders"),
        "{statements:?}"
    );
    assert!(
        statements[2].starts_with("select") && statements[2].contains("invoices"),
        "{statements:?}"
    );
    // The statement is sent as it was prepared: the values it was run with stay behind.
    assert!(!statements[0].contains("A-1"), "{statements:?}");
}

#[laravel::test(app = create_without_queries)]
async fn queries_can_be_left_off_the_trail(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/counts").await.assert_server_error();

    let event = only(bugsnag.events());
    assert_eq!(names(&event), ["Request started"]);
}
