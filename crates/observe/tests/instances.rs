//! The processes that record: what the dashboard says about each, where it runs, what it
//! ran and used, and whether its memory keeps growing.

mod common;

use laravel::db::{self, values};
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_observe::{ObserveConfig, ObserveServiceProvider};
use serde_json::Value;

async fn ping() -> &'static str {
    "pong"
}

async fn broken() -> laravel::Result<String> {
    Err(laravel::Error::msg("the ledger is closed"))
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
                route.get("/ping", ping);
                route.get("/broken", broken);
                route.get("/missing", missing);
            });
        })
        .with_env("APP_NAME", "Ledger")
        .with_env("DB_CONNECTION", common::connection())
        .with_env("DATABASE_URL", common::database_url("observe-instances"))
        .with_env("OBSERVE_RELEASE", "2.4.0")
        .with_config(|config, _env| {
            config
                .section_mut::<ObserveConfig>()
                .allow(|_request| async { Ok(true) });
        })
        .refresh_database()
}

async fn json_of(app: &Application, path: &str) -> Value {
    let response = app.get(path).await;
    response.assert_ok();

    serde_json::from_str(&response.text())
        .unwrap_or_else(|error| panic!("{path} did not answer with JSON: {error}"))
}

#[laravel::test]
async fn a_process_is_listed_with_where_it_runs_and_what_it_ran() -> laravel::Result<()> {
    let app = configure()
        .with_env("OBSERVE_INSTANCE", "ledger-7d9f8b6c5-x2x4q:1")
        .with_env("OBSERVE_CLUSTER", "eu-1")
        .with_env("OBSERVE_NAMESPACE", "payments")
        .with_env("OBSERVE_POD", "ledger-7d9f8b6c5-x2x4q")
        .with_env("OBSERVE_CONTAINER", "app")
        .with_env("OBSERVE_NODE", "node-3")
        .create();
    let _recording = laravel_observe::testing::record(&app).await?;
    laravel_observe::testing::act_as(&app, "server").await?;

    app.get("/ping").await.assert_ok();
    app.get("/ping").await.assert_ok();
    app.get("/broken").await.assert_status(500);
    app.get("/missing").await.assert_not_found();
    app.tick("observe:flush").await?;

    let listed = json_of(&app, "/observe/api/instances").await;
    assert_eq!(listed["service"], "Ledger");
    assert_eq!(
        listed["summary"],
        serde_json::json!({ "instances": 1, "up": 1, "growing": 0 }),
        "{listed}"
    );

    let process = &listed["rows"][0];
    assert_eq!(process["instance"], "ledger-7d9f8b6c5-x2x4q:1");
    assert_eq!(process["cluster"], "eu-1");
    assert_eq!(process["namespace"], "payments");
    assert_eq!(process["pod"], "ledger-7d9f8b6c5-x2x4q");
    assert_eq!(process["container"], "app");
    assert_eq!(process["node"], "node-3");
    assert_eq!(process["release"], "2.4.0");
    assert_eq!(process["environment"], "testing");
    assert_eq!(process["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(process["pid"], std::process::id());
    assert_eq!(process["up"], true);
    assert!(
        process["cpus"].as_u64().is_some_and(|cpus| cpus > 0),
        "{process}"
    );
    assert_eq!(
        process["requests"]["count"], 4,
        "every request this process answered: {process}"
    );
    assert_eq!(process["requests"]["failed"], 1);
    assert_eq!(process["requests"]["client"], 1);
    assert!(process["requests"]["avg"].as_u64().is_some(), "{process}");
    assert_eq!(process["jobs"]["count"], 0);
    assert!(process["growth"].is_null());

    // Where the operating system says what a process uses, its memory is there: what is
    // its own, and no less than that with the files it has mapped.
    if std::path::Path::new("/proc/self/stat").exists() {
        let own = process["memory_max"].as_u64();
        let resident = process["resident_max"].as_u64();

        assert!(own.is_some_and(|bytes| bytes > 1_000_000), "{process}");
        assert!(resident >= own, "{process}");
        assert!(process["cpu"].as_f64().is_some(), "{process}");
    }

    // A second write adds to the same row.
    app.get("/ping").await.assert_ok();
    app.tick("observe:flush").await?;

    let again = json_of(&app, "/observe/api/instances").await;
    assert_eq!(again["rows"].as_array().map(Vec::len), Some(1));
    assert_eq!(again["rows"][0]["requests"]["count"], 5);
    assert_eq!(again["rows"][0]["id"], process["id"]);

    // The application is the one service of its own dashboard.
    let services = json_of(&app, "/observe/api/services").await;
    assert_eq!(
        services["rows"].as_array().map(Vec::len),
        Some(1),
        "{services}"
    );
    let service = &services["rows"][0];
    assert_eq!(service["name"], "Ledger");
    assert_eq!(service["own"], true);
    assert_eq!(service["instances"], 1);
    assert_eq!(service["up"], 1);
    assert_eq!(service["requests"]["count"], 5);
    assert_eq!(service["requests"]["failed"], 1);
    assert_eq!(service["errors"], 1);

    Ok(())
}

#[laravel::test]
async fn a_process_that_says_nothing_about_where_it_runs_is_listed_by_its_host()
-> laravel::Result<()> {
    let app = configure().create();
    let _recording = laravel_observe::testing::record(&app).await?;
    laravel_observe::testing::act_as(&app, "worker").await?;

    app.get("/ping").await.assert_ok();
    app.tick("observe:flush").await?;

    let listed = json_of(&app, "/observe/api/instances").await;
    let process = &listed["rows"][0];

    assert!(
        process["instance"]
            .as_str()
            .is_some_and(|name| name.ends_with(&format!(":{}", std::process::id()))),
        "the host's name and the process's number: {process}"
    );
    assert!(
        process["cluster"].is_null() && process["container"].is_null(),
        "{process}"
    );

    Ok(())
}

#[laravel::test]
async fn memory_that_keeps_growing_is_pointed_out_with_its_rate() -> laravel::Result<()> {
    let app = configure().create();
    let _recording = laravel_observe::testing::record(&app).await?;
    laravel_observe::testing::act_as(&app, "server").await?;

    app.get("/ping").await.assert_ok();
    app.tick("observe:flush").await?;

    let listed = json_of(&app, "/observe/api/instances").await;
    let id = listed["rows"][0]["id"].as_i64().expect("an instance");
    let this_minute = listed["to"].as_i64().expect("the end of the window") / 60_000 * 60;

    // The last hour of this process, as a process that leaks would have left it: 200 MB,
    // and two megabytes more every minute.
    app.scope(async || {
        db::table("observe_instance_rollups")
            .filter(db::col("instance_id").eq(id) & db::col("kind").eq("process"))
            .delete()
            .await?;

        for minute in 0..58_i64 {
            db::table("observe_instance_rollups")
                .insert(values! {
                    application: "Ledger",
                    instance_id: id,
                    kind: "process",
                    bucket: this_minute - (57 - minute) * 60,
                    cpu: 1_500_000_i64,
                    memory: (200 + 2 * minute) * 1_048_576,
                })
                .await?;
        }

        db::table("observe_instances")
            .filter(db::col("id").eq(id))
            .update(values! { memory_limit: 512_i64 * 1_048_576 })
            .await?;

        Ok::<_, laravel::Error>(())
    })
    .await?;

    let listed = json_of(&app, "/observe/api/instances").await;
    assert_eq!(listed["summary"]["growing"], 1, "{listed}");

    let process = &listed["rows"][0];
    let growth = &process["growth"];
    let megabytes = |value: &Value| value.as_f64().map(|bytes| bytes / 1_048_576.0);

    assert!(
        megabytes(&growth["per_hour"]).is_some_and(|rate| (rate - 120.0).abs() < 2.0),
        "two megabytes a minute: {growth}"
    );
    assert!(
        megabytes(&growth["from"]).is_some_and(|from| (from - 200.0).abs() < 2.0),
        "{growth}"
    );
    assert!(
        megabytes(&growth["to"]).is_some_and(|to| (to - 314.0).abs() < 2.0),
        "{growth}"
    );
    // 512 MB allowed, 314 MB held, 120 MB an hour.
    assert!(
        growth["hours_left"]
            .as_f64()
            .is_some_and(|hours| (hours - 1.65).abs() < 0.1),
        "{growth}"
    );
    assert_eq!(megabytes(&process["memory"]), Some(314.0));
    assert_eq!(megabytes(&process["memory_max"]), Some(314.0));
    assert_eq!(process["memory_limit"], 512 * 1_048_576);
    // A fortieth of a processor: a second and a half of its time in every minute.
    assert_eq!(process["cpu"], 0.025);

    // The readings, one per slot of the chart.
    let series: Vec<u64> = process["memory_series"]
        .as_array()
        .map(|slots| slots.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    assert_eq!(series.len(), 58, "{process}");
    assert!(series.windows(2).all(|pair| pair[1] > pair[0]));

    Ok(())
}

/// A console command runs and ends, and a scheduler starts one every minute. It is no
/// instance of its service: it is not listed, not counted, and neither up nor silent. What
/// it ran still knows where it ran.
#[laravel::test]
async fn a_command_that_ran_is_no_instance_and_what_it_ran_knows_where() -> laravel::Result<()> {
    let app = configure()
        .with_env("OBSERVE_POD", "ledger-cron-28911")
        .with_env("OBSERVE_NAMESPACE", "payments")
        .create();
    // Laravel knows a test as a command that runs once: nothing more needs saying.
    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/ping").await.assert_ok();
    app.tick("observe:flush").await?;

    let listed = json_of(&app, "/observe/api/instances").await;
    assert_eq!(
        listed["summary"],
        serde_json::json!({ "instances": 0, "up": 0, "growing": 0 }),
        "{listed}"
    );
    assert_eq!(listed["rows"], serde_json::json!([]));

    let services = json_of(&app, "/observe/api/services").await;
    assert_eq!(services["rows"][0]["name"], "Ledger");
    assert_eq!(services["rows"][0]["instances"], 0, "{services}");
    assert_eq!(services["rows"][0]["up"], 0, "{services}");

    let found = json_of(
        &app,
        "/observe/api/entries?q=role%3A%20command%20and%20pod%3A%20ledger-cron-28911",
    )
    .await;
    assert_eq!(found["rows"].as_array().map(Vec::len), Some(1), "{found}");

    let id = found["rows"][0]["id"].as_str().expect("an execution");
    let entry = json_of(&app, &format!("/observe/api/entries/{id}")).await;
    assert_eq!(entry["place"]["role"], "command", "{entry}");
    assert_eq!(entry["place"]["pod"], "ledger-cron-28911");
    assert_eq!(entry["place"]["namespace"], "payments");

    // It has its row, and no figures by the minute.
    let (processes, figures) = app
        .scope(async || {
            let processes: u64 = db::table("observe_instances").count().await?;
            let figures: u64 = db::table("observe_instance_rollups").count().await?;

            Ok::<_, laravel::Error>((processes, figures))
        })
        .await?;
    assert_eq!((processes, figures), (1, 0));

    Ok(())
}

/// Where `OBSERVE_INSTANCE` is set for a whole container, a command that runs in it has the
/// server's name. The row stays the server's.
#[laravel::test]
async fn a_command_under_the_name_of_a_server_leaves_the_row_to_the_server() -> laravel::Result<()>
{
    let app = configure().with_env("OBSERVE_INSTANCE", "web-1").create();
    let _recording = laravel_observe::testing::record(&app).await?;

    laravel_observe::testing::act_as(&app, "server").await?;
    app.get("/ping").await.assert_ok();
    app.tick("observe:flush").await?;

    laravel_observe::testing::act_as(&app, "command").await?;
    app.get("/ping").await.assert_ok();
    app.tick("observe:flush").await?;

    let listed = json_of(&app, "/observe/api/instances").await;
    assert_eq!(listed["summary"]["instances"], 1, "{listed}");
    assert_eq!(listed["rows"][0]["instance"], "web-1");
    assert_eq!(listed["rows"][0]["role"], "server");

    Ok(())
}

/// A command that keeps running, which Laravel gives ticks to, stays: it is an instance.
#[laravel::test]
async fn a_command_that_keeps_running_is_an_instance() -> laravel::Result<()> {
    let app = configure().create();
    let _recording = laravel_observe::testing::record(&app).await?;
    laravel_observe::testing::act_as(&app, "daemon").await?;

    app.get("/ping").await.assert_ok();
    app.tick("observe:flush").await?;

    let listed = json_of(&app, "/observe/api/instances").await;
    assert_eq!(listed["summary"]["instances"], 1, "{listed}");
    assert_eq!(listed["rows"][0]["role"], "daemon");

    let found = json_of(&app, "/observe/api/entries?q=role%3A%20daemon").await;
    assert_eq!(found["rows"].as_array().map(Vec::len), Some(1), "{found}");

    Ok(())
}
