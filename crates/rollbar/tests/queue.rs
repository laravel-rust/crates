//! The crate in an application with a database: queued jobs that a real worker runs, and the
//! queries on an item's trail.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::http::client;
use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use laravel::testing::prelude::*;
use laravel_rollbar::{Item, Level, Person, RollbarServiceProvider, TelemetryKind};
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
        laravel_rollbar::add_custom("order", self.order);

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
    laravel::context::add("user.id", 7);
    ChargeOrder { order: 1042 }.dispatch().await?;

    Ok("queued")
}

async fn counts() -> laravel::Result<String> {
    let jobs = db::table("jobs").count().await?;
    // A table that isn't there.
    let invoices = db::table("invoices").count().await?;

    Ok(format!("{jobs} {invoices}"))
}

/// A database file that no other test of this run uses, so tests don't wait for each other.
fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    format!(
        "sqlite://{}/rollbar-{}.sqlite?mode=rwc",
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
        .with_env("ROLLBAR_TOKEN", "aaaabbbbccccddddeeeeffff00001111")
        .with_providers(|providers| {
            providers.add(RollbarServiceProvider);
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
    configure()
        .with_env("ROLLBAR_TELEMETRY_QUERIES", "false")
        .create()
}

#[track_caller]
fn only(items: Vec<Item>) -> Item {
    assert_eq!(items.len(), 1, "expected one item, got {items:#?}");

    items.into_iter().next().unwrap()
}

fn messages(item: &Item) -> Vec<String> {
    item.telemetry
        .iter()
        .map(|event| {
            event
                .body
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

#[laravel::test(app = create)]
async fn a_job_that_fails_for_good_is_reported_once(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/queues").await.assert_ok();
    // Queueing a job isn't an error.
    rollbar.assert_nothing_reported();

    app.command("queue:work --stop-when-empty").await;

    let item = only(rollbar.items());
    assert_eq!(item.class(), Some("queue::Declined"));
    assert_eq!(item.message(), "The card was declined: in a queued job");
    assert_eq!(item.level, Level::Error);
    assert_eq!(item.context.as_deref(), Some("queue::ChargeOrder"));
    assert!(item.request.is_none());

    let job = &item.custom["job"];
    assert_eq!(job["name"], "queue::ChargeOrder");
    assert_eq!(job["connection"], "database");
    assert_eq!(job["queue"], "default");
    assert_eq!(job["attempt"], 1);
    assert!(job["id"].is_string() || job["id"].is_number(), "{job}");

    // What the job said about itself comes along, and so does the context of the request
    // that queued it.
    assert_eq!(item.custom["order"], 1042);
    assert_eq!(item.person, Some(Person::new(7)));

    let trail = messages(&item);
    assert_eq!(trail.first().map(String::as_str), Some("Job started"));
    assert!(
        trail.contains(&"Charging the order".to_owned()),
        "{trail:?}"
    );
    assert_eq!(item.telemetry[0].body["job"], "queue::ChargeOrder");

    let sent = item.to_json();
    assert_eq!(sent["context"], "queue::ChargeOrder");
    assert_eq!(sent["custom"]["job"]["name"], "queue::ChargeOrder");
}

#[laravel::test(app = create)]
async fn attempts_that_are_tried_again_arent_reported(app: Application) -> laravel::Result<()> {
    let rollbar = laravel_rollbar::fake();

    SyncStock {
        sku: "SKU-1".to_owned(),
    }
    .dispatch()
    .await?;
    app.command("queue:work --stop-when-empty").await;

    let item = only(rollbar.items());
    assert_eq!(item.message(), "The card was declined: by the warehouse");
    assert_eq!(item.context.as_deref(), Some("queue::SyncStock"));
    assert_eq!(item.custom["job"]["attempt"], 3);

    // Every attempt has a trail of its own.
    assert_eq!(item.telemetry[0].body["attempt"], 3);
    assert_eq!(
        messages(&item)
            .iter()
            .filter(|message| *message == "Job started")
            .count(),
        1
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn an_error_a_job_reports_and_finishes_after_is_reported(
    app: Application,
) -> laravel::Result<()> {
    let rollbar = laravel_rollbar::fake();

    SendReceipt { order: 7 }.dispatch().await?;
    app.command("queue:work --stop-when-empty").await;

    let item = only(rollbar.items());
    assert_eq!(
        item.message(),
        "The card was declined: but the receipt was sent anyway"
    );
    assert_eq!(item.level, Level::Error);
    assert_eq!(item.context.as_deref(), Some("queue::SendReceipt"));

    Ok(())
}

#[laravel::test(app = create)]
async fn each_job_has_a_trail_of_its_own(app: Application) -> laravel::Result<()> {
    let rollbar = laravel_rollbar::fake();

    ChargeOrder { order: 1 }.dispatch().await?;
    ChargeOrder { order: 2 }.dispatch().await?;
    app.command("queue:work --stop-when-empty").await;

    let items = rollbar.items();
    assert_eq!(items.len(), 2);

    for (item, order) in items.iter().zip([1, 2]) {
        assert_eq!(item.custom["order"], order);

        let charged: Vec<&Value> = item
            .telemetry
            .iter()
            .filter(|event| event.body.get("message") == Some(&json!("Charging the order")))
            .map(|event| &event.body["order"])
            .collect();
        assert_eq!(charged, [&json!(order)]);
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn a_failed_job_is_sent_by_the_worker(app: Application) -> laravel::Result<()> {
    // No fake here, so nothing follows the worker's spans for this test the way the
    // application's logging does in production. The item is sent all the same.
    let http = client::fake();

    ChargeOrder { order: 1042 }.dispatch().await?;
    app.command("queue:work --stop-when-empty").await;
    laravel_rollbar::flush().await;

    http.assert_sent_count(1);
    let request = &http.sent()[0];
    assert_eq!(request.url(), "https://api.rollbar.com/api/1/item/");

    let body: Value = request.json().expect("a JSON body");
    assert_eq!(body["data"]["level"], "error");
    assert_eq!(
        body["data"]["body"]["trace"]["exception"]["class"],
        "queue::Declined"
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn queries_are_on_the_trail(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/counts").await.assert_server_error();

    let item = only(rollbar.items());
    let queries: Vec<&Value> = item
        .telemetry
        .iter()
        .filter(|event| {
            event.kind == TelemetryKind::Manual
                && event.body.get("message") == Some(&json!("Query executed"))
        })
        .map(|event| &event.body["query"])
        .collect();

    assert_eq!(queries.len(), 2, "{:#?}", item.telemetry);
    assert!(
        queries[0].as_str().unwrap().contains("from `jobs`"),
        "{}",
        queries[0]
    );
    assert!(
        queries[1].as_str().unwrap().contains("from `invoices`"),
        "{}",
        queries[1]
    );

    let failed = item
        .telemetry
        .iter()
        .find(|event| event.body.get("query") == Some(queries[1]))
        .unwrap();
    assert_eq!(failed.body["connection"], "sqlite");
    assert!(failed.body["time"].is_number());
}

#[laravel::test(app = create_without_queries)]
async fn queries_can_be_left_off_the_trail(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/counts").await.assert_server_error();

    let item = only(rollbar.items());
    assert!(
        item.telemetry
            .iter()
            .all(|event| event.body.get("message") != Some(&json!("Query executed"))),
        "{:#?}",
        item.telemetry
    );
}
