//! Observe's tables on a database of their own, and the three modes: record and serve,
//! record only, serve only.

mod common;

use laravel::config::database::ConnectionConfig;
use laravel::db::{self, col, values};
use laravel::foundation::ApplicationBuilder;
use laravel::routing::Params;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_observe::{ObserveConfig, ObserveServiceProvider};
use serde_json::Value;

laravel::db::migrations!(fn migrations = "tests/fixtures/store/migrations");

/// On a database server every test of this file keeps Observe's tables in one database, so
/// they take turns at creating them.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn hello(Params(name): Params<String>) -> laravel::Result<String> {
    let visits = db::table("visits").count().await?;

    db::table("visits")
        .insert(values! { name: name.as_str(), visited_at: Timestamp::now() })
        .await?;
    tracing::info!(name = %name, "Saying hello");

    Ok(format!("Hello {name}, visitor {}", visits + 1))
}

fn service(of: &str) -> String {
    common::service(of)
}

/// A database beside the application's, for Observe alone.
fn store_url() -> String {
    common::store_url()
}

async fn migrate_store(url: &str) {
    common::migrate_store(url).await;
}

fn application(name: &str) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_migrations(migrations())
        .with_providers(|providers| {
            providers.add(ObserveServiceProvider);
        })
        .with_routing(|routing, _config| {
            routing.web(|route| {
                route.get("/hello/{name}", hello);
            });
        })
        .with_env("APP_NAME", name)
        .with_env("DB_CONNECTION", common::connection())
        .with_env("DATABASE_URL", common::database_url("observe-app"))
        .refresh_database()
}

/// Let every visitor in who is on the application's list of visits, which is kept in the
/// application's own database.
fn open_to_visitors(builder: ApplicationBuilder) -> ApplicationBuilder {
    builder.with_config(|config, _env| {
        config
            .section_mut::<ObserveConfig>()
            .allow(|request| async move {
                let Some(name) = request.header("x-visitor").map(str::to_owned) else {
                    return Ok(false);
                };

                db::table("visits")
                    .filter(col("name").eq(name.as_str()))
                    .exists()
                    .await
            });
    })
}

async fn json_of(app: &Application, path: &str) -> Value {
    let response = app.get(path).header("X-Visitor", "taylor").await;
    response.assert_ok();

    serde_json::from_str(&response.text())
        .unwrap_or_else(|error| panic!("{path} did not answer with JSON: {error}"))
}

fn requests(body: &Value) -> u64 {
    body["rows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["name"] == "GET /hello/{name}"))
        .and_then(|row| row["count"].as_u64())
        .unwrap_or_default()
}

/// Whether each of the two databases has a table.
async fn has(app: &Application, connection: &'static str, table: &'static str) -> (bool, bool) {
    app.scope(async || {
        Ok::<_, laravel::Error>((
            db::default_connection()?.schema().has_table(table).await?,
            db::connection(connection)?
                .schema()
                .has_table(table)
                .await?,
        ))
    })
    .await
    .expect("both databases answer")
}

#[laravel::test]
async fn a_database_of_its_own_holds_the_tables_and_what_is_recorded() -> laravel::Result<()> {
    let _turn = TURN.lock().await;
    let name = service("Store");
    let store = store_url();

    migrate_store(&store).await;

    let app = open_to_visitors(application(&name).with_env("OBSERVE_DATABASE_URL", store.as_str()))
        .create();

    // The application's own migrations ran, and they brought none of Observe's tables.
    let (own, _) = has(&app, "observe", "visits").await;
    assert!(own, "the application's table is in its own database");
    let (own, store) = has(&app, "observe", "observe_edges").await;
    assert!(
        !own && store,
        "Observe's tables are on the `observe` connection alone"
    );

    // A second run finds nothing to do.
    app.command("observe:migrate")
        .await
        .assert_successful()
        .assert_error_output_contains("up to date");

    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/hello/taylor")
        .await
        .assert_ok()
        .assert_see("visitor 1");
    app.get("/hello/abigail")
        .await
        .assert_ok()
        .assert_see("visitor 2");
    app.tick("observe:flush").await?;

    // The application's rule for who may open the dashboard reads the application's own
    // table, while the dashboard reads Observe's.
    app.get("/observe/api/operations?kind=request")
        .await
        .assert_status(403);
    app.get("/observe/api/operations?kind=request")
        .header("X-Visitor", "nobody")
        .await
        .assert_status(403);

    let listed = json_of(&app, "/observe/api/operations?kind=request").await;
    assert_eq!(requests(&listed), 2, "{listed}");

    let queries = json_of(&app, "/observe/api/operations?kind=query").await;
    assert!(
        queries["rows"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["name"] == "INSERT visits")),
        "the application's statements are recorded: {queries}"
    );
    assert!(
        queries["rows"]
            .as_array()
            .is_some_and(|rows| rows.iter().all(|row| !row["name"]
                .as_str()
                .unwrap_or_default()
                .contains("observe_"))),
        "Observe's own statements are not: {queries}"
    );

    let lines = json_of(&app, "/observe/api/logs").await;
    assert_eq!(lines["rows"].as_array().map(Vec::len), Some(2), "{lines}");

    // What was recorded is in the store, under this application's name.
    let kept = app
        .scope(async || {
            db::connection("observe")?
                .table("observe_entries")
                .filter(col("application").eq(name.as_str()))
                .count()
                .await
        })
        .await?;
    assert_eq!(kept, 2);

    app.command("observe:prune").await.assert_successful();
    app.tick("observe:prune").await?;

    Ok(())
}

#[laravel::test]
async fn before_its_own_tables_exist_the_dashboard_names_the_command_that_makes_them()
-> laravel::Result<()> {
    // A store no test has migrated: a file of its own on SQLite. On a server the tests
    // share one store, which another test may have filled already.
    if common::connection() != "sqlite" {
        return Ok(());
    }

    let app = open_to_visitors(
        application(&service("Unmigrated")).with_env("OBSERVE_DATABASE_URL", store_url()),
    )
    .create();

    app.get("/hello/taylor").await.assert_ok();
    app.get("/observe/api/overview")
        .header("X-Visitor", "taylor")
        .await
        .assert_status(503)
        .assert_see("observe:migrate");
    app.command("observe:prune")
        .await
        .assert_error_output_contains("observe:migrate");

    Ok(())
}

#[laravel::test]
async fn a_connection_the_application_defined_can_hold_the_tables() -> laravel::Result<()> {
    let _turn = TURN.lock().await;
    let name = service("Reporting");
    let store = store_url();

    migrate_store(&store).await;

    let app = open_to_visitors(
        application(&name)
            .with_env("OBSERVE_DB_CONNECTION", "reporting")
            .with_config(move |config, _env| {
                config
                    .database
                    .add_connection("reporting", ConnectionConfig::new(store.clone()));
            }),
    )
    .create();

    app.command("observe:migrate")
        .await
        .assert_successful()
        .assert_error_output_contains("on the `reporting` connection are up to date");

    let (own, store) = has(&app, "reporting", "observe_edges").await;
    assert!(
        !own && store,
        "the tables are on the `reporting` connection alone"
    );

    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/hello/taylor").await.assert_ok();
    app.tick("observe:flush").await?;

    let listed = json_of(&app, "/observe/api/operations?kind=request").await;
    assert_eq!(requests(&listed), 1, "{listed}");

    Ok(())
}

#[laravel::test]
async fn an_application_that_only_records_serves_no_dashboard() -> laravel::Result<()> {
    let app = application(&service("Recorder"))
        .with_env("OBSERVE_MODE", "record")
        .create();
    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/hello/taylor").await.assert_ok();
    app.tick("observe:flush").await?;

    app.get("/observe").await.assert_not_found();
    app.get("/observe/login").await.assert_not_found();
    app.get("/observe/api/meta").await.assert_not_found();

    let kept = app
        .scope(async || db::table("observe_entries").count().await)
        .await?;
    assert_eq!(kept, 1, "what the application did is recorded all the same");

    Ok(())
}

#[laravel::test]
async fn an_application_that_only_serves_the_dashboard_records_nothing() -> laravel::Result<()> {
    let app = application(&service("Viewer"))
        .with_env("OBSERVE_MODE", "dashboard")
        .with_env("APP_ENV", "testing")
        .with_config(|config, _env| {
            config
                .section_mut::<ObserveConfig>()
                .allow(|_request| async { Ok(true) });
        })
        .create();

    assert!(
        laravel_observe::testing::record(&app).await.is_err(),
        "there is no recorder to install"
    );

    app.get("/hello/taylor").await.assert_ok();
    app.get("/observe").await.assert_ok();
    app.get("/observe/api/meta").await.assert_ok();

    let kept = app
        .scope(async || db::table("observe_entries").count().await)
        .await?;
    assert_eq!(kept, 0);

    Ok(())
}

#[laravel::test]
#[should_panic(
    expected = "`OBSERVE_MODE` is `both`: it must be `standalone`, `record` or `dashboard`"
)]
async fn a_mode_that_does_not_exist_stops_the_application_from_booting() {
    let app = application(&service("Mode"))
        .with_env("OBSERVE_MODE", "both")
        .create();

    app.get("/hello/taylor").await;
}

#[laravel::test]
#[should_panic(expected = "both say where the data is kept")]
async fn two_places_for_the_data_stop_the_application_from_booting() {
    let app = application(&service("Two"))
        .with_env("OBSERVE_DATABASE_URL", store_url())
        .with_env("OBSERVE_DB_CONNECTION", "reporting")
        .create();

    app.get("/hello/taylor").await;
}

#[laravel::test]
#[should_panic(expected = "`OBSERVE_DATABASE_URL` isn't the address of a database Laravel opens")]
async fn an_address_of_no_database_stops_the_application_from_booting() {
    let app = application(&service("Nowhere"))
        .with_env("OBSERVE_DATABASE_URL", "redis://cache:6379/0")
        .create();

    app.get("/hello/taylor").await;
}

#[laravel::test]
async fn a_connection_the_application_does_not_define_is_named_as_the_reason() -> laravel::Result<()>
{
    let app = open_to_visitors(
        application(&service("Typo")).with_env("OBSERVE_DB_CONNECTION", "reportnig"),
    )
    .create();

    // The application runs, and records nothing.
    app.get("/hello/taylor").await.assert_ok();
    app.tick("observe:flush").await?;

    let answer = app
        .get("/observe/api/meta")
        .header("X-Visitor", "taylor")
        .await;
    answer.assert_status(503);
    let said = serde_json::from_str::<Value>(&answer.text()).unwrap_or_default()["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned();

    assert!(
        said.contains("`reportnig`") && said.contains("`OBSERVE_DB_CONNECTION`"),
        "the dashboard says which connection is missing and which setting names it: {said}"
    );
    assert!(
        !said.contains("migrate"),
        "no migration helps when there is no connection to run it on: {said}"
    );

    app.command("observe:prune")
        .await
        .assert_error_output_contains("`reportnig`");
    app.command("observe:migrate")
        .await
        .assert_failed()
        .assert_error_output_contains("`OBSERVE_DB_CONNECTION` must name a connection");

    Ok(())
}

async fn ping() -> &'static str {
    tracing::info!("Answering a ping");

    "pong"
}

/// An application with no database of its own in play: what it records is committed to the
/// store like a deployment's, where a test's own transaction would hide it from the others.
fn service_application(name: &str, store: &str) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ObserveServiceProvider);
        })
        .with_routing(|routing, _config| {
            routing.web(|route| {
                route.get("/ping", ping);
            });
        })
        .with_env("APP_NAME", name)
        .with_env("DB_CONNECTION", common::connection())
        .with_env("DATABASE_URL", common::database_url("observe-app"))
        .with_env("OBSERVE_DATABASE_URL", store)
        .with_config(|config, _env| {
            config
                .section_mut::<ObserveConfig>()
                .allow(|_request| async { Ok(true) });
        })
}

async fn body_of(app: &Application, path: &str) -> Value {
    let response = app.get(path).await;
    response.assert_ok();

    serde_json::from_str(&response.text())
        .unwrap_or_else(|error| panic!("{path} did not answer with JSON: {error}"))
}

fn pings(body: &Value) -> u64 {
    body["rows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["name"] == "GET /ping"))
        .and_then(|row| row["count"].as_u64())
        .unwrap_or_default()
}

#[laravel::test]
async fn one_dashboard_shows_every_service_that_records_into_the_store() -> laravel::Result<()> {
    let _turn = TURN.lock().await;
    let run = service("run").replace(' ', "-");
    let (orders, billing) = (format!("{run} Orders"), format!("{run} Billing"));
    let store = store_url();

    migrate_store(&store).await;

    // Two services record, each under its own name, and neither serves a dashboard.
    for (name, requests) in [(&orders, 3), (&billing, 1)] {
        let app = service_application(name, &store)
            .with_env("OBSERVE_MODE", "record")
            .create();
        let _recording = laravel_observe::testing::record(&app).await?;

        for _ in 0..requests {
            app.get("/ping").await.assert_ok().assert_see("pong");
        }

        app.tick("observe:flush").await?;
        app.get("/observe").await.assert_not_found();
    }

    // A third application serves the dashboard for both, and records nothing of its own.
    let dashboard = service_application(&format!("{run} Dashboard"), &store)
        .with_env("OBSERVE_MODE", "dashboard")
        .with_env("OBSERVE_SERVICES", format!("{run}*"))
        .create();

    dashboard.get("/ping").await.assert_ok();

    let meta = body_of(&dashboard, "/observe/api/meta").await;
    assert_eq!(
        meta["services"],
        serde_json::json!([billing, orders]),
        "the services are listed by name, and the dashboard is not one of them: {meta}"
    );
    assert_eq!(
        meta["app"],
        billing.as_str(),
        "the first is shown until one is chosen"
    );

    let of = |name: &str| {
        format!(
            "/observe/api/operations?kind=request&service={}",
            name.replace(' ', "%20")
        )
    };
    assert_eq!(pings(&body_of(&dashboard, &of(&orders)).await), 3);
    assert_eq!(pings(&body_of(&dashboard, &of(&billing)).await), 1);
    assert_eq!(
        pings(&body_of(&dashboard, "/observe/api/operations?kind=request").await),
        1,
        "with no service named, the first one is shown"
    );

    let lines = body_of(
        &dashboard,
        &format!("/observe/api/logs?service={}", orders.replace(' ', "%20")),
    )
    .await;
    assert_eq!(lines["rows"].as_array().map(Vec::len), Some(3), "{lines}");

    // A service the dashboard was not told to show stays out of reach, by name too.
    dashboard
        .get("/observe/api/operations?kind=request&service=Somebody%20else")
        .await
        .assert_not_found()
        .assert_see("doesn't show a service of that name");

    // An application that records and serves shows its own data, and no other's, until it
    // is told to.
    let standalone = service_application(&orders, &store).create();
    let own = body_of(&standalone, "/observe/api/meta").await;
    assert_eq!(own["app"], orders.as_str());
    assert_eq!(own["services"], serde_json::json!([]), "{own}");
    assert_eq!(
        pings(&body_of(&standalone, "/observe/api/operations?kind=request").await),
        3
    );
    standalone.get(of(&billing)).await.assert_not_found();

    let widened = service_application(&orders, &store)
        .with_env("OBSERVE_SERVICES", format!("{run}*"))
        .create();
    let both = body_of(&widened, "/observe/api/meta").await;
    assert_eq!(both["app"], orders.as_str(), "its own data is shown first");
    assert_eq!(both["services"], serde_json::json!([billing, orders]));
    assert_eq!(pings(&body_of(&widened, &of(&billing)).await), 1);

    // Leave the store as it was found: nothing here ran in a transaction to roll back.
    common::forget(&dashboard, &[orders.as_str(), billing.as_str()]).await?;

    Ok(())
}

#[laravel::test]
async fn a_search_finds_what_ran_in_a_pod_a_namespace_or_a_cluster() -> laravel::Result<()> {
    let _turn = TURN.lock().await;
    let orders = service("Orders");
    let store = store_url();

    migrate_store(&store).await;

    // Three processes of one service: two pods in one namespace, a third in another cluster.
    let pods = [
        ("orders-a", "shop", "eu-1", 2),
        ("orders-b", "shop", "eu-1", 1),
        ("orders-c", "shop-canary", "us-1", 4),
    ];

    for (pod, namespace, cluster, requests) in pods {
        let app = service_application(&orders, &store)
            .with_env("OBSERVE_MODE", "record")
            .with_env("OBSERVE_INSTANCE", format!("{pod}:1"))
            .with_env("OBSERVE_POD", pod)
            .with_env("OBSERVE_NAMESPACE", namespace)
            .with_env("OBSERVE_CLUSTER", cluster)
            .with_env("OBSERVE_CONTAINER", "app")
            .create();
        let _recording = laravel_observe::testing::record(&app).await?;
        laravel_observe::testing::act_as(&app, "server").await?;

        for _ in 0..requests {
            app.get("/ping").await.assert_ok();
        }

        app.tick("observe:flush").await?;
    }

    let dashboard = service_application("Dashboard", &store)
        .with_env("OBSERVE_MODE", "dashboard")
        .with_env("OBSERVE_SERVICES", orders.as_str())
        .create();
    let found = async |list: &str, query: &str| -> Value {
        let service = orders.replace(' ', "%20");
        let query: String = query.bytes().map(|byte| format!("%{byte:02X}")).collect();

        body_of(
            &dashboard,
            &format!("/observe/api/{list}?service={service}&total=1&q={query}"),
        )
        .await
    };
    let executions = async |query: &str| found("entries", query).await["total"].clone();
    let lines = async |query: &str| {
        found("logs", query).await["rows"]
            .as_array()
            .map(Vec::len)
            .unwrap_or_default()
    };

    assert_eq!(executions("kind: request").await, 7);
    assert_eq!(executions("namespace: shop").await, 3);
    assert_eq!(executions("namespace: shop*").await, 7);
    assert_eq!(executions("pod: orders-c").await, 4);
    assert_eq!(executions("pod: (orders-a or orders-b)").await, 3);
    assert_eq!(executions("cluster: us-1 and status: 200").await, 4);
    assert_eq!(executions("not cluster: us-1").await, 3);
    assert_eq!(executions("container: app and not pod: orders-a").await, 5);
    assert_eq!(executions("namespace: staging").await, 0);
    assert_eq!(executions("namespace: staging or pod: orders-b").await, 1);
    assert_eq!(executions("role: server").await, 7);
    assert_eq!(executions("role: (worker or command)").await, 0);
    assert_eq!(executions("instance: orders-a:1").await, 2);

    assert_eq!(lines("namespace: shop").await, 3);
    assert_eq!(lines("cluster: us-1 and message: ping").await, 4);
    assert_eq!(lines("not pod: orders-c").await, 3);

    // The three are listed as instances of the service, each with what it ran.
    let listed = body_of(
        &dashboard,
        &format!(
            "/observe/api/instances?service={}",
            orders.replace(' ', "%20")
        ),
    )
    .await;
    assert_eq!(listed["summary"]["instances"], 3, "{listed}");
    let ran: Vec<(String, u64)> = listed["rows"]
        .as_array()
        .map(|rows| {
            let mut ran: Vec<(String, u64)> = rows
                .iter()
                .map(|row| {
                    (
                        row["pod"].as_str().unwrap_or_default().to_owned(),
                        row["requests"]["count"].as_u64().unwrap_or_default(),
                    )
                })
                .collect();
            ran.sort();
            ran
        })
        .unwrap_or_default();
    assert_eq!(
        ran,
        [
            ("orders-a".to_owned(), 2),
            ("orders-b".to_owned(), 1),
            ("orders-c".to_owned(), 4)
        ]
    );

    let services = body_of(&dashboard, "/observe/api/services").await;
    assert_eq!(
        services["rows"].as_array().map(Vec::len),
        Some(1),
        "{services}"
    );
    assert_eq!(services["rows"][0]["name"], orders.as_str());
    assert_eq!(services["rows"][0]["own"], false);
    assert_eq!(services["rows"][0]["instances"], 3);
    assert_eq!(services["rows"][0]["requests"]["count"], 7);

    common::forget(&dashboard, &[orders.as_str()]).await?;

    Ok(())
}

#[laravel::test]
async fn a_dashboard_clears_out_what_a_service_that_is_gone_left_behind() -> laravel::Result<()> {
    let _turn = TURN.lock().await;
    let run = service("run").replace(' ', "-");
    let (gone, alive) = (format!("{run} Gone"), format!("{run} Alive"));
    let store = store_url();

    migrate_store(&store).await;

    for name in [&gone, &alive] {
        let app = service_application(name, &store)
            .with_env("OBSERVE_MODE", "record")
            .create();
        let _recording = laravel_observe::testing::record(&app).await?;
        // A server clears its own data once an hour, which a command that ran once does not.
        laravel_observe::testing::act_as(&app, "server").await?;

        app.get("/ping").await.assert_ok();
        app.get("/ping").await.assert_ok();
        app.tick("observe:flush").await?;
    }

    let dashboard = service_application(&format!("{run} Dashboard"), &store)
        .with_env("OBSERVE_MODE", "dashboard")
        .with_env("OBSERVE_SERVICES", format!("{run}*"))
        .create();
    let kept = async |name: &str| {
        let name = name.to_owned();

        dashboard
            .scope(async || {
                let of = |table: &'static str| {
                    let name = name.clone();

                    async move {
                        db::connection("observe")?
                            .table(table)
                            .filter(col("application").eq(name.as_str()))
                            .count()
                            .await
                    }
                };

                laravel::Result::<(u64, u64, u64)>::Ok((
                    of("observe_entries").await?,
                    of("observe_logs").await?,
                    of("observe_instances").await?,
                ))
            })
            .await
    };

    // Ten days pass for what both recorded. One of the two was last heard from then, the
    // other a moment ago.
    let now = Timestamp::now();
    let long_ago = Timestamp::from_second(now.as_second() - 10 * 86_400).expect("a moment");
    dashboard
        .scope(async || {
            let store = db::connection("observe")?;
            let both = || col("application").is_in([gone.as_str(), alive.as_str()]);

            store
                .table("observe_entries")
                .filter(both())
                .update(values! { started_at: long_ago })
                .await?;
            store
                .table("observe_entry_details")
                .filter(both())
                .update(values! { started_at: long_ago })
                .await?;
            store
                .table("observe_logs")
                .filter(both())
                .update(values! { logged_at: long_ago })
                .await?;

            for (name, seen) in [(&gone, long_ago), (&alive, now)] {
                store
                    .table("observe_instances")
                    .filter(col("application").eq(name.as_str()))
                    .update(values! { seen_at: seen })
                    .await?;
            }

            laravel::Result::<()>::Ok(())
        })
        .await?;

    assert_eq!(kept(&gone).await?, (2, 2, 1));
    assert_eq!(kept(&alive).await?, (2, 2, 1));

    let cleared = dashboard.command("observe:prune").await;
    cleared.assert_successful();
    cleared.assert_output_contains("Cleared 2 executions, 2 log lines");

    assert_eq!(
        kept(&gone).await?,
        (0, 0, 0),
        "nobody else clears for a service that records no more"
    );
    assert_eq!(
        kept(&alive).await?,
        (2, 2, 1),
        "a service that records clears its own, by its own settings"
    );

    // The hourly tick does the same as the command.
    dashboard.tick("observe:prune").await?;
    assert_eq!(kept(&alive).await?, (2, 2, 1));

    common::forget(&dashboard, &[gone.as_str(), alive.as_str()]).await?;

    Ok(())
}
