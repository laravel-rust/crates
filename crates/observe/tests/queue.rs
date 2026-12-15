//! Work that crosses from one execution to another through the queue: a job stays on the
//! trace of the request that dispatched it, and a failed job is found with its error.

mod common;

use laravel::console::{Console, command};
use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::queue::{Queueable, job};
use laravel::routing::Params;
use laravel::testing::prelude::*;
use laravel_observe::{ObserveConfig, ObserveServiceProvider};
use serde_json::Value;

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

#[derive(Queueable)]
struct SendReceipt {
    order: i64,
}

#[job]
impl SendReceipt {
    async fn handle(self) -> laravel::Result<()> {
        db::table("observe_operations").count().await?;
        tracing::info!(order = self.order, "Sent the receipt");

        // The first order's receipt asks for a follow-up, which is a job dispatched by a job.
        if self.order == 1 {
            FollowUp { order: self.order }.dispatch().await?;
        }

        if self.order == 13 {
            return Err(laravel::Error::msg("the printer is out of paper"));
        }

        Ok(())
    }
}

#[derive(Queueable)]
struct FollowUp {
    order: i64,
}

#[job]
impl FollowUp {
    async fn handle(self) -> laravel::Result<()> {
        tracing::info!(order = self.order, "Followed up");

        Ok(())
    }
}

/// A job that looks something up and hands its work on to another job, without a log line
/// in between: the statement is all that is seen of it before that job is dispatched.
#[derive(Queueable)]
struct Relay {
    order: i64,
}

#[job]
impl Relay {
    async fn handle(self) -> laravel::Result<()> {
        db::table("observe_operations").count().await?;
        FollowUp { order: self.order }.dispatch().await?;

        Ok(())
    }
}

async fn relay(Params(order): Params<i64>) -> laravel::Result<&'static str> {
    Relay { order }.dispatch().await?;

    Ok("accepted")
}

async fn checkout(Params(order): Params<i64>) -> laravel::Result<String> {
    laravel_observe::identify(format!("customer-{order}"));
    SendReceipt { order }.dispatch().await?;

    Ok(format!("order {order}"))
}

/// A handler that does nothing but hand its work to the queue, as a webhook's does: there
/// is no statement, no log line and no span before the job is dispatched.
async fn webhook(Params(order): Params<i64>) -> laravel::Result<&'static str> {
    SendReceipt { order }.dispatch().await?;

    Ok("accepted")
}

/// A command that does nothing but hand its work to the queue.
#[command("receipts:resend")]
async fn resend_receipts(console: &mut Console) -> laravel::Result<()> {
    SendReceipt { order: 21 }.dispatch().await?;
    console.line("queued");

    Ok(())
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_migrations(migrations())
        .with_providers(|providers| {
            providers.add(ObserveServiceProvider);
        })
        .with_routing(|routing, _config| {
            routing.web(|route| {
                route.get("/checkout/{order}", checkout);
                route.post("/webhook/{order}", webhook);
                route.post("/relay/{order}", relay);
            });
        })
        .with_commands(|commands, _config| {
            commands.discover(env!("CARGO_CRATE_NAME"));
        })
        .with_schedule(|schedule, _config| {
            schedule
                .job(SendReceipt { order: 34 })
                .name("Send the nightly receipt")
                .every_minute();
        })
        .with_config(|config, _env| {
            config
                .section_mut::<ObserveConfig>()
                .allow(|_request| async { Ok(true) });
        })
        .with_env("APP_NAME", "Storefront")
        .with_env("DB_CONNECTION", common::connection())
        .with_env("DATABASE_URL", common::database_url("queue"))
        .with_env("QUEUE_CONNECTION", "database")
        .refresh_database()
}

fn create() -> Application {
    configure().create()
}

async fn json_of(app: &Application, path: &str) -> Value {
    let response = app.get(path).await;
    response.assert_ok();

    serde_json::from_str(&response.text())
        .unwrap_or_else(|error| panic!("{path} did not answer with JSON: {error}"))
}

fn rows(body: &Value) -> &Vec<Value> {
    body["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("no rows in {body}"))
}

#[laravel::test(app = create)]
async fn a_job_stays_on_the_trace_of_the_request_that_dispatched_it(
    app: Application,
) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/checkout/1").await.assert_ok();
    app.get("/checkout/2").await.assert_ok();
    app.command("queue:work --stop-when-empty").await;
    app.tick("observe:flush").await?;

    let requests = json_of(&app, "/observe/api/entries?kind=request").await;
    let request = |order: i64| {
        rows(&requests)
            .iter()
            .find(|row| row["path"] == format!("/checkout/{order}"))
            .unwrap_or_else(|| panic!("no request for order {order} in {requests}"))
    };
    let jobs = json_of(&app, "/observe/api/entries?kind=job").await;
    assert_eq!(rows(&jobs).len(), 3, "{jobs}");

    // Each request and the receipt job it dispatched share a trace, and the two requests
    // don't share one with each other.
    assert_ne!(request(1)["trace_id"], request(2)["trace_id"]);

    for order in [1, 2] {
        let trace = request(order)["trace_id"].as_str().expect("a trace");
        let on_it = json_of(&app, &format!("/observe/api/entries?trace={trace}")).await;
        let kinds: Vec<&str> = rows(&on_it)
            .iter()
            .filter_map(|row| row["kind"].as_str())
            .collect();

        assert_eq!(
            kinds.iter().filter(|kind| **kind == "request").count(),
            1,
            "{on_it}"
        );
        assert_eq!(
            kinds.iter().filter(|kind| **kind == "job").count(),
            if order == 1 { 2 } else { 1 },
            "{on_it}"
        );
    }

    // The job names the request as what started it, and the job a job dispatched names
    // that job.
    let uid = request(1)["id"].as_str().expect("an id");
    let receipt = rows(&jobs)
        .iter()
        .find(|row| {
            row["trace_id"] == request(1)["trace_id"]
                && row["name"]
                    .as_str()
                    .is_some_and(|name| name.ends_with("SendReceipt"))
        })
        .expect("the receipt job of order 1");
    let receipt = json_of(
        &app,
        &format!(
            "/observe/api/entries/{}",
            receipt["id"].as_str().expect("an id")
        ),
    )
    .await;
    assert_eq!(receipt["parent"], uid, "{receipt}");
    assert!(
        rows_of(&receipt, "related")
            .iter()
            .any(|row| row["id"] == uid),
        "{receipt}"
    );

    let follow_up = rows(&jobs)
        .iter()
        .find(|row| {
            row["name"]
                .as_str()
                .is_some_and(|name| name.ends_with("FollowUp"))
        })
        .expect("the follow-up job");
    let follow_up = json_of(
        &app,
        &format!(
            "/observe/api/entries/{}",
            follow_up["id"].as_str().expect("an id")
        ),
    )
    .await;
    assert_eq!(follow_up["parent"], receipt["id"], "{follow_up}");
    assert_eq!(follow_up["trace_id"], request(1)["trace_id"]);

    // What travelled with the job to say so is not shown as part of its context.
    assert!(!receipt.to_string().contains("observe.trace"), "{receipt}");

    Ok(())
}

fn rows_of<'body>(body: &'body Value, list: &str) -> &'body Vec<Value> {
    body[list]
        .as_array()
        .unwrap_or_else(|| panic!("no list {list} in {body}"))
}

#[laravel::test(app = create)]
async fn a_failed_job_is_found_with_its_error_and_its_request(
    app: Application,
) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/checkout/13").await.assert_ok();
    app.command("queue:work --stop-when-empty").await;
    app.tick("observe:flush").await?;

    let jobs = json_of(&app, "/observe/api/entries?kind=job&order=failed").await;
    let failed = rows(&jobs);
    assert_eq!(failed.len(), 1, "{jobs}");
    assert_eq!(failed[0]["failed"], true);
    assert_eq!(failed[0]["error"], "the printer is out of paper");

    let errors = json_of(&app, "/observe/api/errors").await;
    assert_eq!(rows(&errors).len(), 1, "{errors}");
    assert_eq!(rows(&errors)[0]["message"], "the printer is out of paper");
    assert_eq!(rows(&errors)[0]["count"], 1);

    // The error's page leads to the job run, and the job run to the request behind it.
    let error = json_of(
        &app,
        &format!("/observe/api/errors/{}", rows(&errors)[0]["id"]),
    )
    .await;
    let run = &rows_of(&error, "entries")[0];
    assert_eq!(run["kind"], "job");
    let run = json_of(
        &app,
        &format!(
            "/observe/api/entries/{}",
            run["id"].as_str().expect("an id")
        ),
    )
    .await;
    let request = rows_of(&run, "related")
        .iter()
        .find(|row| row["kind"] == "request")
        .unwrap_or_else(|| panic!("no request on the trace of {run}"));
    assert_eq!(request["path"], "/checkout/13");
    assert_eq!(request["user"], "customer-13");

    Ok(())
}

/// The job runs that are on a trace, and the entry that started them.
async fn trace_of(app: &Application, started_by: &Value) -> (String, Vec<Value>) {
    let trace = started_by["trace_id"].as_str().expect("a trace").to_owned();
    let on_it = json_of(app, &format!("/observe/api/entries?trace={trace}")).await;
    let jobs = rows(&on_it)
        .iter()
        .filter(|row| row["kind"] == "job")
        .cloned()
        .collect();

    (trace, jobs)
}

async fn entry(app: &Application, row: &Value) -> Value {
    json_of(
        app,
        &format!(
            "/observe/api/entries/{}",
            row["id"].as_str().expect("an id")
        ),
    )
    .await
}

#[laravel::test(app = create)]
async fn a_handler_that_only_dispatches_still_hands_its_trace_over(
    app: Application,
) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    app.post("/webhook/5").await.assert_ok();
    app.command("queue:work --stop-when-empty").await;
    app.tick("observe:flush").await?;

    let requests = json_of(&app, "/observe/api/entries?kind=request").await;
    let request = &rows(&requests)[0];
    let (_, jobs) = trace_of(&app, request).await;

    assert_eq!(jobs.len(), 1, "{jobs:?}");
    assert_eq!(entry(&app, &jobs[0]).await["parent"], request["id"]);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_job_that_dispatches_after_a_statement_is_the_one_its_job_came_from(
    app: Application,
) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    app.post("/relay/8").await.assert_ok();
    app.command("queue:work --stop-when-empty").await;
    app.tick("observe:flush").await?;

    let requests = json_of(&app, "/observe/api/entries?kind=request").await;
    let request = &rows(&requests)[0];
    let (_, jobs) = trace_of(&app, request).await;
    let named = |name: &str| {
        jobs.iter()
            .find(|job| job["name"].as_str().is_some_and(|job| job.ends_with(name)))
            .unwrap_or_else(|| panic!("no {name} among {jobs:?}"))
    };

    assert_eq!(jobs.len(), 2, "{jobs:?}");
    assert_eq!(named("Relay")["parent"], request["id"]);
    assert_eq!(
        named("FollowUp")["parent"],
        named("Relay")["id"],
        "the request dispatched the relay, and the relay the follow-up"
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn a_job_stays_on_the_trace_of_the_command_that_dispatched_it(
    app: Application,
) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    app.command("receipts:resend")
        .await
        .assert_successful()
        .assert_output_contains("queued");
    app.command("queue:work --stop-when-empty").await;
    app.tick("observe:flush").await?;

    let commands = json_of(&app, "/observe/api/entries?kind=command").await;
    let command = rows(&commands)
        .iter()
        .find(|row| row["name"] == "receipts:resend")
        .unwrap_or_else(|| panic!("the command is not in {commands}"));
    let (_, jobs) = trace_of(&app, command).await;

    assert_eq!(jobs.len(), 1, "{jobs:?}");
    assert_eq!(entry(&app, &jobs[0]).await["parent"], command["id"]);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_job_stays_on_the_trace_of_the_scheduled_task_that_dispatched_it(
    app: Application,
) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    app.command("schedule:run").await.assert_successful();
    app.command("queue:work --stop-when-empty").await;
    app.tick("observe:flush").await?;

    let tasks = json_of(&app, "/observe/api/entries?kind=schedule").await;
    assert_eq!(rows(&tasks).len(), 1, "{tasks}");
    let task = &rows(&tasks)[0];
    let (_, jobs) = trace_of(&app, task).await;

    assert_eq!(jobs.len(), 1, "{jobs:?}");
    assert_eq!(entry(&app, &jobs[0]).await["parent"], task["id"]);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_job_that_nothing_recorded_dispatched_starts_a_trace_for_the_jobs_it_dispatches(
    app: Application,
) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    // Dispatched from outside any execution, twice: the two runs have nothing in common.
    app.scope(async || SendReceipt { order: 1 }.dispatch().await)
        .await?;
    app.scope(async || SendReceipt { order: 1 }.dispatch().await)
        .await?;
    app.command("queue:work --stop-when-empty").await;
    app.tick("observe:flush").await?;

    let jobs = json_of(&app, "/observe/api/entries?kind=job").await;
    let named = |ending: &str| -> Vec<&Value> {
        rows(&jobs)
            .iter()
            .filter(|row| {
                row["name"]
                    .as_str()
                    .is_some_and(|name| name.ends_with(ending))
            })
            .collect()
    };
    let (receipts, follow_ups) = (named("SendReceipt"), named("FollowUp"));
    assert_eq!((receipts.len(), follow_ups.len()), (2, 2), "{jobs}");
    assert_ne!(receipts[0]["trace_id"], receipts[1]["trace_id"]);

    for receipt in receipts {
        assert_eq!(entry(&app, receipt).await["parent"], Value::Null);

        let (_, on_it) = trace_of(&app, receipt).await;
        assert_eq!(on_it.len(), 2, "{on_it:?}");

        let follow_up = on_it
            .iter()
            .find(|row| row["id"] != receipt["id"])
            .expect("the follow-up");
        assert_eq!(entry(&app, follow_up).await["parent"], receipt["id"]);
    }

    Ok(())
}
