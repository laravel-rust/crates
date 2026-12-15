//! A trace across services: a request one service makes to another takes its trace along,
//! the other service continues it, and a dashboard shows both on one trace.

mod common;

use std::collections::BTreeSet;

use laravel::foundation::ApplicationBuilder;
use laravel::http::client;
use laravel::queue::{Queueable, job};
use laravel::routing::Params;
use laravel::testing::prelude::*;
use laravel_observe::{ObserveConfig, ObserveServiceProvider};
use serde_json::Value;

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

/// On a database server the tests of this file that share a store take turns at it.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const ORDERS: &str = "http://orders.internal";

/// A request that asks another service for something on its way.
async fn checkout() -> laravel::Result<String> {
    tracing::info!("Checking out");

    let answered = client::get(format!("{ORDERS}/orders/9")).await?;

    Ok(format!("paid, and orders answered {}", answered.status()))
}

/// A request whose handler names a trace of its own choosing.
async fn chosen() -> laravel::Result<&'static str> {
    client::get(format!("{ORDERS}/orders/9"))
        .header(
            "traceparent",
            "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
        )
        .await?;

    Ok("asked")
}

async fn order(Params(id): Params<i64>) -> String {
    tracing::info!(order = id, "Looking up an order");

    format!("order {id}")
}

#[derive(Queueable)]
struct SyncOrder {
    order: i64,
}

#[job]
impl SyncOrder {
    async fn handle(self) -> laravel::Result<()> {
        client::post(format!("{ORDERS}/orders/{}/sync", self.order)).await?;

        Ok(())
    }
}

/// A request that hands its call to another service to the queue.
async fn ship(Params(id): Params<i64>) -> laravel::Result<&'static str> {
    SyncOrder { order: id }.dispatch().await?;

    Ok("queued")
}

fn routes(builder: ApplicationBuilder) -> ApplicationBuilder {
    builder
        .with_providers(|providers| {
            providers.add(ObserveServiceProvider);
        })
        .with_routing(|routing, _config| {
            routing.web(|route| {
                route.get("/checkout", checkout);
                route.get("/chosen", chosen);
                route.get("/ship/{id}", ship);
                route.get("/orders/{id}", order);
            });
        })
        .with_config(|config, _env| {
            config
                .section_mut::<ObserveConfig>()
                .allow(|_request| async { Ok(true) });
        })
}

/// A service that keeps what it records in a store it shares with others, as the pods of
/// a deployment do. Nothing of it runs in a test's transaction.
fn service(name: &str, store: &str) -> ApplicationBuilder {
    routes(Application::configure().for_testing(env!("CARGO_MANIFEST_DIR")))
        .with_env("APP_NAME", name)
        .with_env("DB_CONNECTION", common::connection())
        .with_env("DATABASE_URL", common::database_url("traces-app"))
        .with_env("OBSERVE_DATABASE_URL", store)
}

/// An application on its own, with its tables in its own database.
fn standalone(name: &str) -> ApplicationBuilder {
    routes(Application::configure().for_testing(env!("CARGO_MANIFEST_DIR")))
        .with_migrations(migrations())
        .with_env("APP_NAME", name)
        .with_env("DB_CONNECTION", common::connection())
        .with_env("DATABASE_URL", common::database_url("traces"))
        .with_env("QUEUE_CONNECTION", "database")
        .refresh_database()
}

async fn body_of(app: &Application, path: &str) -> Value {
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

fn text<'value>(value: &'value Value, what: &str) -> &'value str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("{what} is no text: {value}"))
}

/// Answer every request the application makes to another service, and keep what it sent.
async fn faked(app: &Application) -> laravel::Result<client::HttpFake> {
    app.scope(async || Ok::<_, laravel::Error>(client::fake()))
        .await
}

/// The trace a `traceparent` header names, and whether it says the trace is kept.
fn sent(traceparent: &str) -> (&str, bool) {
    let parts: Vec<&str> = traceparent.split('-').collect();

    assert_eq!(parts.len(), 4, "{traceparent}");
    assert_eq!(parts[0], "00", "{traceparent}");
    assert_eq!(parts[1].len(), 32, "{traceparent}");
    assert_eq!(parts[2].len(), 16, "{traceparent}");
    assert!(
        parts[1..3].iter().all(|part| part
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())),
        "{traceparent}"
    );
    assert!(matches!(parts[3], "00" | "01"), "{traceparent}");

    (parts[1], parts[3] == "01")
}

fn of(name: &str) -> String {
    name.replace(' ', "%20")
}

#[laravel::test]
async fn a_call_to_another_service_stays_on_one_trace() -> laravel::Result<()> {
    let _turn = TURN.lock().await;
    let run = common::service("run").replace(' ', "-");
    let (shop, orders) = (format!("{run} Shop"), format!("{run} Orders"));
    let store = common::store_url();

    common::migrate_store(&store).await;

    // The shop checks out, and asks the orders service on its way.
    let (traceparent, tracestate) = {
        let app = service(&shop, &store)
            .with_env("OBSERVE_MODE", "record")
            .create();
        let _recording = laravel_observe::testing::record(&app).await?;
        let http = faked(&app).await?;

        app.get("/checkout")
            .await
            .assert_ok()
            .assert_see("orders answered 200");
        app.tick("observe:flush").await?;

        let asked = http.recorded();
        assert_eq!(asked.len(), 1);
        let (request, _) = &asked[0];
        assert_eq!(request.url(), "http://orders.internal/orders/9");

        (
            request
                .header("traceparent")
                .expect("a traceparent header")
                .to_owned(),
            request
                .header("tracestate")
                .expect("a tracestate header")
                .to_owned(),
        )
    };
    let (trace, kept) = sent(&traceparent);
    assert!(kept, "every trace is kept until a share is asked for");

    // The orders service answers that request, and one that nobody traced.
    {
        let app = service(&orders, &store)
            .with_env("OBSERVE_MODE", "record")
            .create();
        let _recording = laravel_observe::testing::record(&app).await?;

        app.get("/orders/9")
            .header("traceparent", traceparent.as_str())
            .header("tracestate", tracestate.as_str())
            .await
            .assert_ok();
        app.get("/orders/10").await.assert_ok();
        app.tick("observe:flush").await?;
    }

    let dashboard = service(&format!("{run} Dashboard"), &store)
        .with_env("OBSERVE_MODE", "dashboard")
        .with_env("OBSERVE_SERVICES", format!("{run}*"))
        .create();
    let requests = async |name: &str| {
        body_of(
            &dashboard,
            &format!("/observe/api/entries?kind=request&service={}", of(name)),
        )
        .await
    };

    let in_shop = requests(&shop).await;
    assert_eq!(rows(&in_shop).len(), 1, "{in_shop}");
    let paid = &rows(&in_shop)[0];
    let paid_id = text(&paid["id"], "the checkout's id");
    assert_eq!(paid["service"], shop.as_str());
    assert_eq!(
        paid["trace_id"], trace,
        "the header named the checkout's trace"
    );
    assert_eq!(paid["parent"], Value::Null);
    assert_eq!(
        tracestate,
        format!("observe={paid_id}"),
        "and the checkout as the execution that asked"
    );

    let in_orders = requests(&orders).await;
    assert_eq!(rows(&in_orders).len(), 2, "{in_orders}");
    let by_path = |path: &str| {
        rows(&in_orders)
            .iter()
            .find(|row| row["path"] == path)
            .unwrap_or_else(|| panic!("no request for {path} in {in_orders}"))
    };
    let asked = by_path("/orders/9");
    assert_eq!(asked["trace_id"], trace, "the request continued the trace");
    assert_eq!(asked["parent"], paid_id, "under the checkout that asked");
    let alone = by_path("/orders/10");
    assert_ne!(alone["trace_id"], trace);
    assert_eq!(alone["parent"], Value::Null);

    // Opened, each of the two shows the other, with the service it ran in.
    let opened = body_of(
        &dashboard,
        &format!("/observe/api/entries/{paid_id}?service={}", of(&shop)),
    )
    .await;
    let related = opened["related"].as_array().expect("related executions");
    assert_eq!(related.len(), 1, "{opened}");
    assert_eq!(related[0]["id"], asked["id"]);
    assert_eq!(related[0]["service"], orders.as_str());
    assert_eq!(related[0]["name"], "GET /orders/{id}");
    assert_eq!(related[0]["parent"], paid_id);
    assert_eq!(opened["related_cut"], false);

    let asked_id = text(&asked["id"], "the order request's id");
    let opened = body_of(
        &dashboard,
        &format!("/observe/api/entries/{asked_id}?service={}", of(&orders)),
    )
    .await;
    let related = opened["related"].as_array().expect("related executions");
    assert_eq!(related.len(), 1, "{opened}");
    assert_eq!(related[0]["id"], paid_id);
    assert_eq!(related[0]["service"], shop.as_str());

    // A trace is found in each service by its identifier.
    let found = body_of(
        &dashboard,
        &format!("/observe/api/entries?service={}&trace={trace}", of(&orders)),
    )
    .await;
    assert_eq!(rows(&found).len(), 1, "{found}");
    assert_eq!(rows(&found)[0]["id"], asked["id"]);

    // The list of services says who asks whom.
    let services = body_of(&dashboard, "/observe/api/services").await;
    let calls = services["calls"].as_array().expect("calls");
    assert_eq!(calls.len(), 1, "{services}");
    assert_eq!(calls[0]["from"], shop.as_str());
    assert_eq!(calls[0]["to"], orders.as_str());
    assert_eq!(calls[0]["kind"], "request");
    assert_eq!(calls[0]["count"], 1);
    assert_eq!(calls[0]["failed"], 0);
    assert!(calls[0]["avg"].as_u64().is_some(), "{services}");
    assert_eq!(services["calls_sampled"], false);

    // A dashboard shows of a trace what it may show of anything: the services it was told
    // to show, and no other.
    let narrow = service(&format!("{run} Narrow"), &store)
        .with_env("OBSERVE_MODE", "dashboard")
        .with_env("OBSERVE_SERVICES", orders.as_str())
        .create();
    let opened = body_of(
        &narrow,
        &format!("/observe/api/entries/{asked_id}?service={}", of(&orders)),
    )
    .await;
    assert_eq!(opened["related"], serde_json::json!([]), "{opened}");
    let services = body_of(&narrow, "/observe/api/services").await;
    assert_eq!(services["calls"], serde_json::json!([]), "{services}");

    common::forget(&dashboard, &[shop.as_str(), orders.as_str()]).await?;

    Ok(())
}

#[laravel::test]
async fn a_job_takes_the_trace_of_its_request_to_the_service_it_calls() -> laravel::Result<()> {
    let app = standalone("Shipping").create();
    let _recording = laravel_observe::testing::record(&app).await?;
    let http = faked(&app).await?;

    app.get("/ship/7").await.assert_ok();
    http.assert_nothing_sent();
    app.command("queue:work --stop-when-empty").await;
    app.tick("observe:flush").await?;

    let asked = http.recorded();
    assert_eq!(asked.len(), 1);
    let (request, _) = &asked[0];
    assert_eq!(request.url(), "http://orders.internal/orders/7/sync");
    let (trace, _) = sent(request.header("traceparent").expect("a traceparent header"));

    let requests = body_of(&app, "/observe/api/entries?kind=request").await;
    let shipped = &rows(&requests)[0];
    let jobs = body_of(&app, "/observe/api/entries?kind=job").await;
    let synced = &rows(&jobs)[0];

    assert_eq!(
        shipped["trace_id"], trace,
        "the job's call is on the request's trace"
    );
    assert_eq!(synced["trace_id"], trace);
    assert_eq!(synced["parent"], shipped["id"]);
    assert_eq!(
        request.header("tracestate"),
        Some(format!("observe={}", text(&synced["id"], "the job's id")).as_str()),
        "and it is the job that asked, not the request"
    );

    Ok(())
}

#[laravel::test]
async fn what_others_wrote_is_passed_on_and_a_trace_of_ones_own_choosing_is_left_alone()
-> laravel::Result<()> {
    const TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";

    let app = standalone("Gateway").create();
    let _recording = laravel_observe::testing::record(&app).await?;
    let http = faked(&app).await?;

    // Called by a service that is traced by something else: its trace is continued, and
    // what its tracer wrote goes on to the next service, after Observe's own.
    app.get("/checkout")
        .header("traceparent", format!("00-{TRACE}-00f067aa0ba902b7-01"))
        .header("tracestate", "rojo=00f067aa0ba902b7,congo=t61rcWkgMzE")
        .await
        .assert_ok();
    // A header that is no trace is no trace.
    app.get("/checkout")
        .header("traceparent", "00-not-a-trace-01")
        .header("tracestate", "rojo=1")
        .await
        .assert_ok();
    app.get("/chosen").await.assert_ok();
    app.tick("observe:flush").await?;

    let asked = http.recorded();
    assert_eq!(asked.len(), 3);

    let requests = body_of(&app, "/observe/api/entries?kind=request").await;
    let by_trace = |trace: &str| {
        rows(&requests)
            .iter()
            .find(|row| row["trace_id"] == trace)
            .unwrap_or_else(|| panic!("no request on {trace} in {requests}"))
    };

    let (first, _) = &asked[0];
    let (trace, _) = sent(first.header("traceparent").expect("a traceparent header"));
    assert_eq!(trace, TRACE);
    let continued = by_trace(TRACE);
    assert_eq!(
        continued["parent"],
        Value::Null,
        "nobody Observe knows made the call"
    );
    assert_eq!(
        first.header("tracestate"),
        Some(
            format!(
                "observe={},rojo=00f067aa0ba902b7,congo=t61rcWkgMzE",
                text(&continued["id"], "the request's id")
            )
            .as_str()
        )
    );

    let (second, _) = &asked[1];
    let (trace, _) = sent(second.header("traceparent").expect("a traceparent header"));
    assert_ne!(trace, TRACE);
    let own = by_trace(trace);
    assert_eq!(
        second.header("tracestate"),
        Some(format!("observe={}", text(&own["id"], "the request's id")).as_str()),
        "what came with a broken header is not passed on"
    );

    let (third, _) = &asked[2];
    assert_eq!(
        third.header("traceparent"),
        Some("00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01")
    );
    assert_eq!(third.header("tracestate"), None);

    // Outside a request, a job, a command or a task there is no trace to send.
    app.scope(async || {
        client::get(format!("{ORDERS}/health")).await?;

        Ok::<_, laravel::Error>(())
    })
    .await?;
    let (outside, _) = http.recorded().pop().expect("the request");
    assert_eq!(outside.url(), "http://orders.internal/health");
    assert_eq!(outside.header("traceparent"), None);
    assert_eq!(outside.header("tracestate"), None);

    Ok(())
}

#[laravel::test]
async fn a_service_strangers_can_call_sends_its_trace_and_takes_none() -> laravel::Result<()> {
    const TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";

    for (setting, sends) in [("outgoing", true), ("false", false)] {
        let app = standalone("Edge")
            .with_env("OBSERVE_PROPAGATE", setting)
            .create();
        let _recording = laravel_observe::testing::record(&app).await?;
        let http = faked(&app).await?;

        app.get("/checkout")
            .header("traceparent", format!("00-{TRACE}-00f067aa0ba902b7-01"))
            .header("tracestate", "rojo=1")
            .await
            .assert_ok();
        app.tick("observe:flush").await?;

        let requests = body_of(&app, "/observe/api/entries?kind=request").await;
        let arrived = &rows(&requests)[0];
        assert_ne!(
            arrived["trace_id"], TRACE,
            "{setting}: the trace is not continued"
        );

        let (request, _) = http.recorded().pop().expect("the request");

        if sends {
            let (trace, _) = sent(request.header("traceparent").expect("a traceparent header"));
            assert_eq!(arrived["trace_id"], trace);
            assert_eq!(
                request.header("tracestate"),
                Some(format!("observe={}", text(&arrived["id"], "the request's id")).as_str()),
                "{setting}: and nothing a stranger wrote is passed on"
            );
        } else {
            assert_eq!(request.header("traceparent"), None, "{setting}");
            assert_eq!(request.header("tracestate"), None, "{setting}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn services_that_keep_the_same_share_keep_the_same_traces() -> laravel::Result<()> {
    const CALLS: usize = 48;

    // The shop keeps half of its ordinary requests, and says in each call whether it keeps
    // this one.
    let (headers, kept_by_shop) = {
        let app = standalone("Shop")
            .with_env("OBSERVE_SAMPLE_RATE", "0.5")
            .create();
        let _recording = laravel_observe::testing::record(&app).await?;
        let http = faked(&app).await?;

        for _ in 0..CALLS {
            app.get("/checkout").await.assert_ok();
        }

        app.tick("observe:flush").await?;

        let headers: Vec<(String, String)> = http
            .recorded()
            .iter()
            .map(|(request, _)| {
                (
                    request
                        .header("traceparent")
                        .expect("a traceparent header")
                        .to_owned(),
                    request
                        .header("tracestate")
                        .expect("a tracestate header")
                        .to_owned(),
                )
            })
            .collect();
        let kept: BTreeSet<String> =
            rows(&body_of(&app, "/observe/api/entries?kind=request&limit=500").await)
                .iter()
                .map(|row| text(&row["trace_id"], "a trace").to_owned())
                .collect();

        (headers, kept)
    };

    assert_eq!(headers.len(), CALLS);
    assert!(
        !kept_by_shop.is_empty() && kept_by_shop.len() < CALLS,
        "half of {CALLS} is neither none nor all: {}",
        kept_by_shop.len()
    );

    for (traceparent, _) in &headers {
        let (trace, kept) = sent(traceparent);
        assert_eq!(kept, kept_by_shop.contains(trace), "{traceparent}");
    }

    // The orders service keeps half too, and of these calls exactly the ones the shop kept.
    let app = standalone("Orders")
        .with_env("OBSERVE_SAMPLE_RATE", "0.5")
        .create();
    let _recording = laravel_observe::testing::record(&app).await?;

    for (traceparent, tracestate) in &headers {
        app.get("/orders/9")
            .header("traceparent", traceparent.as_str())
            .header("tracestate", tracestate.as_str())
            .await
            .assert_ok();
    }

    app.tick("observe:flush").await?;

    let kept_by_orders: BTreeSet<String> =
        rows(&body_of(&app, "/observe/api/entries?kind=request&limit=500").await)
            .iter()
            .map(|row| text(&row["trace_id"], "a trace").to_owned())
            .collect();
    assert_eq!(kept_by_orders, kept_by_shop);

    // Every request is counted, whatever is kept of it.
    let counted = body_of(&app, "/observe/api/operations?kind=request").await;
    assert_eq!(rows(&counted)[0]["count"], CALLS);

    Ok(())
}

#[laravel::test]
#[should_panic(
    expected = "`OBSERVE_PROPAGATE` is `sometimes`: it must be `true`, `false` or `outgoing`"
)]
async fn a_setting_that_says_neither_stops_the_application_from_booting() {
    let app = standalone("Unsure")
        .with_env("OBSERVE_PROPAGATE", "sometimes")
        .create();

    app.get("/orders/1").await;
}
