//! The package inside a booted application with a database: what is recorded, what is
//! written, what the dashboard's API answers, and who may open the dashboard.

mod common;

use laravel::db::{self, col, values};
use laravel::foundation::ApplicationBuilder;
use laravel::routing::Params;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_observe::{ObserveConfig, ObserveServiceProvider};
use serde_json::{Value, json};

async fn hello(Params(name): Params<String>) -> laravel::Result<String> {
    let operations = db::table("observe_operations").count().await?;

    tracing::info!(name = %name, "Saying hello");
    laravel_observe::identify(&name);

    Ok(format!("Hello {name}, {operations} operations so far"))
}

async fn broken() -> laravel::Result<String> {
    Err(laravel::Error::msg("the payment gateway timed out"))
}

async fn missing() -> laravel::Result<String> {
    laravel::abort!(404)
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ObserveServiceProvider);
        })
        .with_routing(|routing, _config| {
            routing.web(|route| {
                route.get("/hello/{name}", hello);
                route.get("/broken", broken);
                route.get("/missing", missing);
            });
        })
        .with_env("APP_NAME", "Storefront")
        .with_env("DB_CONNECTION", common::connection())
        .with_env("DATABASE_URL", common::database_url("observe"))
        .refresh_database()
}

/// An application whose dashboard is open to the tests.
fn create() -> Application {
    configure()
        .with_config(|config, _env| {
            config
                .section_mut::<ObserveConfig>()
                .allow(|_request| async { Ok(true) });
        })
        .create()
}

async fn json_of(app: &Application, path: &str) -> Value {
    let response = app.get(path).await;
    response.assert_ok();

    serde_json::from_str(&response.text())
        .unwrap_or_else(|error| panic!("{path} did not answer with JSON: {error}"))
}

async fn written(app: &Application) -> laravel::Result<()> {
    app.tick("observe:flush").await
}

fn row<'rows>(body: &'rows Value, name: &str) -> &'rows Value {
    body["rows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["name"] == name))
        .unwrap_or_else(|| panic!("no row named {name} in {body}"))
}

#[laravel::test(app = create)]
async fn a_request_is_recorded_written_and_shown(app: Application) -> laravel::Result<()> {
    let recording = laravel_observe::testing::record(&app).await?;

    app.get("/hello/taylor")
        .await
        .assert_ok()
        .assert_see("Hello taylor");
    app.get("/hello/abigail").await.assert_ok();
    written(&app).await?;

    // The route is listed with its figures.
    let listed = json_of(&app, "/observe/api/operations?kind=request").await;
    let route = row(&listed, "GET /hello/{name}");
    assert_eq!(route["count"], 2);
    assert_eq!(route["failed"], 0);
    assert_eq!(route["method"], "GET");
    assert!(
        route["p50"].as_u64().is_some_and(|micros| micros > 0),
        "{route}"
    );
    assert_eq!(
        route["spark"]
            .as_array()
            .map(|spark| spark.iter().filter_map(Value::as_u64).sum::<u64>()),
        Some(2)
    );
    assert_eq!(listed["summary"]["totals"]["count"], 2);
    assert_eq!(listed["total"], 1);

    // So is the statement it ran, under its own kind.
    let queries = json_of(&app, "/observe/api/operations?kind=query").await;
    let statement = row(&queries, "SELECT observe_operations");
    assert_eq!(statement["count"], 2);
    assert!(
        statement["detail"].as_str().is_some_and(
            |sql| sql.contains("observe_operations") && sql.to_lowercase().contains("count")
        ),
        "{statement}"
    );

    // The route's own page.
    let id = route["id"].as_i64().expect("an operation id");
    let page = json_of(&app, &format!("/observe/api/operations/{id}")).await;
    assert_eq!(page["operation"]["name"], "GET /hello/{name}");
    assert_eq!(page["totals"]["count"], 2);
    assert_eq!(page["distribution"].as_array().map(Vec::len), Some(40));
    assert_eq!(
        page["series"]["ok"]
            .as_array()
            .map(|slots| slots.iter().filter_map(Value::as_u64).sum::<u64>()),
        Some(2)
    );

    // Both executions were kept, newest first.
    let executions = json_of(&app, &format!("/observe/api/entries?operation={id}")).await;
    let rows = executions["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["user"], "abigail");
    assert_eq!(rows[1]["user"], "taylor");
    assert_eq!(rows[1]["status"], 200);
    assert_eq!(rows[1]["path"], "/hello/taylor");

    // One of them, with what it did.
    let uid = rows[1]["id"].as_str().expect("an execution id");
    let one = json_of(&app, &format!("/observe/api/entries/{uid}")).await;
    assert_eq!(one["name"], "GET /hello/{name}");
    assert_eq!(one["trace_id"].as_str().map(str::len), Some(32));
    assert_eq!(one["typical"]["count"], 2);
    assert_eq!(one["error"], Value::Null);
    // What Laravel adds to its spans for its own telemetry export isn't kept as an attribute.
    let text = one.to_string();
    assert!(
        !text.contains("sentry.") && !text.contains("otel."),
        "{text}"
    );

    let spans = one["spans"].as_array().expect("spans");
    assert_eq!(spans[0]["id"], 0);
    assert_eq!(spans[0]["kind"], "request");
    let statement = spans
        .iter()
        .find(|span| span["kind"] == "query")
        .unwrap_or_else(|| panic!("no statement among {spans:?}"));
    assert_eq!(statement["name"], "SELECT observe_operations");
    assert_eq!(statement["parent"], 0);
    assert!(
        statement["attrs"]["db.query.text"]
            .as_str()
            .is_some_and(|sql| sql.contains("observe_operations"))
    );

    let logs = one["logs"].as_array().expect("logs");
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0]["message"], "Saying hello");
    assert_eq!(logs[0]["level"], "INFO");
    assert_eq!(logs[0]["fields"]["name"], "taylor");

    // The same line is in the log view.
    let lines = json_of(&app, "/observe/api/logs").await;
    assert_eq!(lines["rows"].as_array().map(Vec::len), Some(2));
    assert_eq!(lines["rows"][0]["message"], "Saying hello");
    assert_eq!(lines["totals"]["info"], 2);
    assert!(lines["rows"][0]["entry"].is_string());

    // And the overview adds it all up.
    let overview = json_of(&app, "/observe/api/overview").await;
    assert_eq!(overview["requests"]["totals"]["count"], 2);
    assert_eq!(overview["requests"]["totals"]["failed"], 0);
    assert_eq!(overview["busiest"][0]["name"], "GET /hello/{name}");
    assert_eq!(overview["errors"]["open"], 0);
    assert!(overview["time"].as_array().is_some_and(|parts| {
        parts
            .iter()
            .any(|part| part["kind"] == "query" && part["total"].as_u64() > Some(0))
    }));

    let tape = json_of(&app, "/observe/api/tape").await;
    assert_eq!(
        tape["count"]
            .as_array()
            .map(|slots| slots.iter().filter_map(Value::as_u64).sum::<u64>()),
        Some(2)
    );
    assert_eq!(tape["noun"], "request");

    drop(recording);
    Ok(())
}

#[laravel::test(app = create)]
async fn the_dashboard_does_not_record_itself(app: Application) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/hello/taylor").await.assert_ok();
    written(&app).await?;

    for _ in 0..3 {
        json_of(&app, "/observe/api/overview").await;
        json_of(&app, "/observe/api/operations?kind=request").await;
        app.get("/observe").await.assert_ok();
        written(&app).await?;
    }

    let requests = json_of(&app, "/observe/api/operations?kind=request").await;
    assert_eq!(
        requests["rows"].as_array().map(Vec::len),
        Some(1),
        "{requests}"
    );

    // Its own statements are not counted either: only the one the route ran.
    let queries = json_of(&app, "/observe/api/operations?kind=query").await;
    assert_eq!(queries["summary"]["totals"]["count"], 1, "{queries}");

    Ok(())
}

#[laravel::test(app = create)]
async fn a_failure_becomes_an_error_that_can_be_resolved(app: Application) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/broken").await.assert_status(500);
    app.get("/broken").await.assert_status(500);
    app.get("/missing").await.assert_not_found();
    written(&app).await?;

    let requests = json_of(&app, "/observe/api/operations?kind=request").await;
    let broken = row(&requests, "GET /broken");
    assert_eq!(
        (broken["count"].as_u64(), broken["failed"].as_u64()),
        (Some(2), Some(2))
    );

    // A deliberate 404 is a client error, not a failure, and not an error to fix.
    let missing = row(&requests, "GET /missing");
    assert_eq!(
        (missing["failed"].as_u64(), missing["client"].as_u64()),
        (Some(0), Some(1))
    );

    let errors = json_of(&app, "/observe/api/errors").await;
    let groups = errors["rows"].as_array().expect("rows");
    assert_eq!(groups.len(), 1, "{errors}");
    assert_eq!(groups[0]["message"], "the payment gateway timed out");
    assert_eq!(groups[0]["count"], 2);
    assert_eq!(groups[0]["total"], 2);
    assert_eq!(groups[0]["state"], "open");
    assert!(
        groups[0]["location"]
            .as_str()
            .is_some_and(|location| location.contains("tests/package.rs")),
        "{}",
        groups[0]
    );
    assert_eq!(errors["total"], 2);

    let id = groups[0]["id"].as_i64().expect("an error id");
    let group = json_of(&app, &format!("/observe/api/errors/{id}")).await;
    assert_eq!(group["count"], 2);
    assert_eq!(group["entries"].as_array().map(Vec::len), Some(2));
    assert_eq!(group["entries"][0]["status"], 500);
    assert_eq!(
        group["entries"][0]["error"],
        "the payment gateway timed out"
    );

    // The failed execution points at its error.
    let uid = group["entries"][0]["id"].as_str().expect("an execution id");
    let failed = json_of(&app, &format!("/observe/api/entries/{uid}")).await;
    assert_eq!(failed["failed"], true);
    assert_eq!(failed["error"]["id"], id);
    assert_eq!(failed["error"]["message"], "the payment gateway timed out");

    let overview = json_of(&app, "/observe/api/overview").await;
    assert_eq!(overview["errors"]["open"], 1);
    assert_eq!(overview["latest_errors"][0]["id"], id);
    assert_eq!(overview["requests"]["totals"]["failed"], 2);

    // Resolve it: it leaves the open list.
    app.post(format!("/observe/api/errors/{id}"))
        .header("Sec-Fetch-Site", "same-origin")
        .json(json!({ "state": "resolved" }))
        .await
        .assert_ok();
    assert_eq!(
        json_of(&app, "/observe/api/errors").await["rows"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        json_of(&app, "/observe/api/errors?state=resolved").await["rows"][0]["state"],
        "resolved"
    );

    // It happens again: it is open again.
    app.get("/broken").await.assert_status(500);
    written(&app).await?;

    let reopened = json_of(&app, "/observe/api/errors").await;
    assert_eq!(reopened["rows"][0]["state"], "open");
    assert_eq!(reopened["rows"][0]["total"], 3);

    // A state that does not exist is refused.
    app.post(format!("/observe/api/errors/{id}"))
        .header("Sec-Fetch-Site", "same-origin")
        .json(json!({ "state": "gone" }))
        .await
        .assert_status(422);

    // So is a change that says nothing, or the wrong kind of thing: with an answer in JSON,
    // also for a caller that didn't ask for one, and never with a redirect to a form.
    let nothing = app
        .post(format!("/observe/api/errors/{id}"))
        .header("Sec-Fetch-Site", "same-origin")
        .await;
    nothing.assert_status(422);
    assert!(
        nothing.text().contains("open, resolved or ignored"),
        "{}",
        nothing.text()
    );

    for body in [json!({ "state": 7 }), json!({ "state": null }), json!([])] {
        app.post(format!("/observe/api/errors/{id}"))
            .header("Sec-Fetch-Site", "same-origin")
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .await
            .assert_status(422);
    }

    app.post(format!("/observe/api/errors/{id}"))
        .header("Sec-Fetch-Site", "same-origin")
        .header("Content-Type", "application/json")
        .body("{ this is not JSON")
        .await
        .assert_status(400);

    // Nothing of that changed it.
    assert_eq!(
        json_of(&app, "/observe/api/errors").await["rows"][0]["state"],
        "open"
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn the_page_and_its_files_are_served(app: Application) -> laravel::Result<()> {
    let page = app.get("/observe").await;
    page.assert_ok();

    let html = page.text();
    assert!(html.contains("\"app\":\"Storefront\""), "{html}");
    assert!(html.contains("\"base\":\"/observe\""));
    assert!(html.contains("/observe/assets/"));
    assert!(!html.contains("__ASSETS__") && !html.contains("__CONFIG__"));
    assert_eq!(page.header("cache-control"), Some("no-store"));

    // Every page of the dashboard is the same document.
    app.get("/observe/requests/12")
        .await
        .assert_ok()
        .assert_see("observe-config");

    // The files it links to are there, as what they are.
    let script = html
        .split('"')
        .find(|part| part.ends_with("/js/main.js"))
        .expect("a script address");
    let file = app.get(script).await;
    file.assert_ok();
    assert_eq!(
        file.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert!(file.text().contains("route("));

    let style = script.replace("/js/main.js", "/css/observe.css");
    assert_eq!(
        app.get(&style).await.assert_ok().header("content-type"),
        Some("text/css; charset=utf-8")
    );
    app.get(script.replace("/js/main.js", "/js/nothing.js"))
        .await
        .assert_not_found();
    app.get(script.replace("/js/main.js", "/index.html"))
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_dashboard_is_closed_outside_local_unless_someone_is_let_in() -> laravel::Result<()> {
    // No token and no rule: closed, with an explanation.
    let closed = configure().create();
    let page = closed.get("/observe").await;
    page.assert_status(403)
        .assert_see("This dashboard is closed")
        .assert_see("OBSERVE_TOKEN");
    closed
        .get("/observe/api/overview")
        .await
        .assert_status(403)
        .assert_see("You do not have access");
    closed.get("/observe/login").await.assert_status(403);

    // The application's own rule decides.
    let ruled = configure()
        .with_config(|config, _env| {
            config
                .section_mut::<ObserveConfig>()
                .allow(|request| async move { Ok(request.header("x-team") == Some("platform")) });
        })
        .create();
    ruled.get("/observe").await.assert_status(403);
    ruled
        .get("/observe")
        .header("X-Team", "platform")
        .await
        .assert_ok();
    ruled
        .get("/observe/api/overview")
        .header("X-Team", "platform")
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn in_local_the_dashboard_is_open_to_everyone_until_a_rule_is_set() -> laravel::Result<()> {
    // Laravel refreshes a database only in the `testing` environment, so these applications
    // have none: who may open the dashboard is decided before anything is read.
    let local = || {
        Application::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_providers(|providers| {
                providers.add(ObserveServiceProvider);
            })
            .with_env("APP_ENV", "local")
    };

    let open = local().create();
    open.get("/observe").await.assert_ok();
    assert_ne!(open.get("/observe/api/meta").await.status(), 403);

    // A rule decides in every environment, `local` included.
    let ruled = local()
        .with_config(|config, _env| {
            config
                .section_mut::<ObserveConfig>()
                .allow(|request| async move { Ok(request.header("x-team") == Some("platform")) });
        })
        .create();
    ruled
        .get("/observe")
        .await
        .assert_status(403)
        .assert_see("have access to this dashboard")
        .assert_dont_see("OBSERVE_TOKEN");
    ruled.get("/observe/api/meta").await.assert_status(403);
    ruled
        .get("/observe")
        .header("X-Team", "platform")
        .await
        .assert_ok();

    // Set only outside `local`, as the README does, a rule leaves the local dashboard open.
    let spared = local()
        .with_config(|config, _env| {
            if !config.app.env.is_local() {
                config
                    .section_mut::<ObserveConfig>()
                    .allow(|_request| async { Ok(false) });
            }
        })
        .create();
    spared.get("/observe").await.assert_ok();

    Ok(())
}

#[laravel::test]
async fn a_token_opens_the_dashboard() -> laravel::Result<()> {
    let app = configure()
        .with_env("OBSERVE_TOKEN", "a-long-enough-token")
        .create();

    app.get("/observe")
        .await
        .assert_redirect_to("/observe/login");
    app.get("/observe/api/overview").await.assert_status(403);

    let form = app.get("/observe/login").await;
    form.assert_ok().assert_see("Access token");

    app.post("/observe/login")
        .header("Sec-Fetch-Site", "same-origin")
        .form([("token", "not-the-token-at-all")])
        .await
        .assert_status(422)
        .assert_see("That token is not right");

    let signed_in = app
        .post("/observe/login")
        .header("Sec-Fetch-Site", "same-origin")
        .form([("token", "a-long-enough-token")])
        .await;
    let pass = laravel_observe::testing::access_cookie("a-long-enough-token");
    signed_in
        .assert_redirect_to("/observe")
        .assert_cookie("observe_access", &pass);

    // With the cookie, the dashboard and its data open. A cookie for another token doesn't.
    app.get("/observe")
        .cookie("observe_access", &pass)
        .await
        .assert_ok();
    app.get("/observe/api/overview")
        .cookie("observe_access", &pass)
        .await
        .assert_ok();
    app.get("/observe")
        .cookie(
            "observe_access",
            laravel_observe::testing::access_cookie("another-long-token"),
        )
        .await
        .assert_redirect_to("/observe/login");

    app.post("/observe/logout")
        .header("Sec-Fetch-Site", "same-origin")
        .await
        .assert_redirect_to("/observe/login")
        .assert_cookie_expired("observe_access");

    Ok(())
}

#[laravel::test]
async fn settings_change_what_is_recorded_and_where_the_dashboard_is() -> laravel::Result<()> {
    let app = configure()
        .with_env("OBSERVE_PATH", "/admin/insight")
        .with_env("OBSERVE_APPLICATION", "storefront-eu")
        .with_env("OBSERVE_IGNORE_PATHS", "/hello")
        .with_env("OBSERVE_SAMPLE_RATE", "0")
        .with_env("OBSERVE_LOGS", "false")
        .with_config(|config, _env| {
            config
                .section_mut::<ObserveConfig>()
                .allow(|_request| async { Ok(true) });
        })
        .create();
    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/hello/taylor").await.assert_ok();
    app.get("/missing").await.assert_not_found();
    app.get("/broken").await.assert_status(500);
    written(&app).await?;

    app.get("/observe").await.assert_not_found();
    app.get("/admin/insight")
        .await
        .assert_ok()
        .assert_see("\"app\":\"storefront-eu\"")
        .assert_see("\"base\":\"/admin/insight\"");

    let requests = json_of(&app, "/admin/insight/api/operations?kind=request").await;
    let names: Vec<&str> = requests["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["name"].as_str())
        .collect();
    assert!(!names.contains(&"GET /hello/{name}"), "{names:?}");
    assert!(
        names.contains(&"GET /missing") && names.contains(&"GET /broken"),
        "{names:?}"
    );

    // Nothing ordinary is kept one by one; the failure is.
    let kept = json_of(&app, "/admin/insight/api/entries?kind=request").await;
    let kept: Vec<&str> = kept["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["name"].as_str())
        .collect();
    assert_eq!(kept, ["GET /broken"]);

    assert_eq!(
        json_of(&app, "/admin/insight/api/logs").await["rows"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );

    Ok(())
}

#[laravel::test]
#[should_panic(expected = "the sample rate `3` isn't valid: it must be between 0 and 1")]
async fn settings_that_cannot_work_stop_the_application_from_booting() {
    let app = configure().with_env("OBSERVE_SAMPLE_RATE", "3").create();

    app.get("/hello/taylor").await;
}

#[laravel::test]
async fn switched_off_it_adds_nothing() -> laravel::Result<()> {
    let app = configure().with_env("OBSERVE_ENABLED", "false").create();

    app.get("/observe").await.assert_not_found();
    app.get("/hello/taylor").await.assert_ok();
    assert!(laravel_observe::testing::record(&app).await.is_err());

    Ok(())
}

#[laravel::test]
async fn before_the_tables_exist_the_dashboard_says_what_to_do() -> laravel::Result<()> {
    // No `refresh_database`: the migrations have not run.
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ObserveServiceProvider);
        })
        .with_routing(|routing, _config| {
            routing.web(|route| {
                route.get("/missing", missing);
            });
        })
        .with_env("DB_CONNECTION", common::connection())
        .with_env("DATABASE_URL", common::database_url("observe"))
        .with_config(|config, _env| {
            config
                .section_mut::<ObserveConfig>()
                .allow(|_request| async { Ok(true) });
        })
        .create();
    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/missing").await.assert_not_found();
    // Writing finds no tables and gives up quietly.
    written(&app).await?;

    app.get("/observe").await.assert_ok();
    app.get("/observe/api/overview")
        .await
        .assert_status(503)
        .assert_see("migrate");

    Ok(())
}

#[laravel::test(app = create)]
async fn a_dashboard_that_asks_for_everything_at_once_is_answered_everything(
    app: Application,
) -> laravel::Result<()> {
    // A page of the dashboard asks for its tape, its figures and the navigation together.
    // The first of these looks whether the tables are there; the others arrive while it is
    // looking, and used to be told that the tables are missing.
    let (meta, tape, overview, requests, logs) = tokio::join!(
        app.get("/observe/api/meta"),
        app.get("/observe/api/tape"),
        app.get("/observe/api/overview"),
        app.get("/observe/api/operations?kind=request"),
        app.get("/observe/api/logs"),
    );

    for response in [meta, tape, overview, requests, logs] {
        response.assert_ok();
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn old_data_is_cleared_and_old_figures_are_folded_into_hours(
    app: Application,
) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/hello/taylor").await.assert_ok();
    app.get("/hello/abigail").await.assert_ok();
    app.get("/broken").await.assert_status(500);
    written(&app).await?;

    // Three days pass for the figures, ten for the executions and the log lines.
    let now = Timestamp::now();
    let long_ago = Timestamp::from_second(now.as_second() - 10 * 86_400).expect("a moment");
    let (minutes, hours) = app
        .scope(async || {
            db::table("observe_rollups")
                .update(values! { bucket: col("bucket") - 3 * 86_400 })
                .await?;
            db::table("observe_entries")
                .update(values! { started_at: long_ago })
                .await?;
            db::table("observe_entry_details")
                .update(values! { started_at: long_ago })
                .await?;
            db::table("observe_logs")
                .update(values! { logged_at: long_ago })
                .await?;
            // The process that recorded them was last heard from then, too.
            db::table("observe_instances")
                .update(values! { seen_at: long_ago })
                .await?;
            db::table("observe_instance_rollups")
                .update(values! { bucket: col("bucket") - 10 * 86_400 })
                .await?;

            laravel::Result::<(u64, u64)>::Ok((
                db::table("observe_rollups")
                    .filter(col("period").eq(60))
                    .count()
                    .await?,
                db::table("observe_rollups")
                    .filter(col("period").eq(3_600))
                    .count()
                    .await?,
            ))
        })
        .await?;
    assert!(minutes > 0);
    assert_eq!(hours, 0);

    let before = now.as_millisecond() - 3 * 86_400_000;
    let window = format!("from={}&to={}", before - 3_600_000, before + 3_600_000);
    let listed = json_of(
        &app,
        &format!("/observe/api/operations?kind=request&{window}"),
    )
    .await;
    assert_eq!(row(&listed, "GET /hello/{name}")["count"], 2);

    let cleared = app.command("observe:prune").await;
    cleared.assert_successful();
    cleared.assert_output_contains("Cleared 3 executions");
    cleared.assert_output_contains("Folded the figures of 1 hour into hourly rows");

    let (minutes, hours, entries, details, logs) = app
        .scope(async || {
            laravel::Result::<(u64, u64, u64, u64, u64)>::Ok((
                db::table("observe_rollups")
                    .filter(col("period").eq(60))
                    .count()
                    .await?,
                db::table("observe_rollups")
                    .filter(col("period").eq(3_600))
                    .count()
                    .await?,
                db::table("observe_entries").count().await?,
                db::table("observe_entry_details").count().await?,
                db::table("observe_logs").count().await?,
            ))
        })
        .await?;
    assert_eq!(minutes, 0);
    assert!(hours > 0);
    assert_eq!((entries, details, logs), (0, 0, 0));

    // A process that has been silent for as long is forgotten, with what it did.
    let processes = app
        .scope(async || {
            laravel::Result::<(u64, u64)>::Ok((
                db::table("observe_instances").count().await?,
                db::table("observe_instance_rollups").count().await?,
            ))
        })
        .await?;
    assert_eq!(processes, (0, 0));

    // The figures say the same as before, now from the hourly rows.
    let folded = json_of(
        &app,
        &format!("/observe/api/operations?kind=request&{window}"),
    )
    .await;
    assert_eq!(folded["slot"], 3_600);
    assert_eq!(row(&folded, "GET /hello/{name}")["count"], 2);
    assert_eq!(
        row(&folded, "GET /hello/{name}")["p50"],
        row(&listed, "GET /hello/{name}")["p50"]
    );
    assert_eq!(row(&folded, "GET /broken")["failed"], 1);
    assert_eq!(folded["summary"]["totals"]["count"], 3);

    // The error is still known, though the executions it happened in are gone.
    assert_eq!(
        json_of(&app, "/observe/api/errors").await["rows"][0]["total"],
        1
    );

    // Clearing again finds nothing more to do, and the hourly tick runs the same code.
    app.command("observe:prune")
        .await
        .assert_successful()
        .assert_output_contains("Cleared 0 executions");
    app.tick("observe:prune").await?;
    assert_eq!(
        row(
            &json_of(
                &app,
                &format!("/observe/api/operations?kind=request&{window}")
            )
            .await,
            "GET /hello/{name}"
        )["count"],
        2
    );

    Ok(())
}
