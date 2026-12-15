//! Searching the dashboard's lists with Kibana Query Language, through its API and against
//! a database.

mod common;

use laravel::foundation::ApplicationBuilder;
use laravel::routing::Params;
use laravel::testing::prelude::*;
use laravel_observe::{ObserveConfig, ObserveServiceProvider};
use serde_json::Value;

async fn hello(Params(name): Params<String>) -> laravel::Result<String> {
    let known = laravel::db::table("observe_operations").count().await?;

    tracing::info!(name = %name, order = 349, total = 129.5, gift = false, "Saying hello");
    laravel_observe::identify(&name);

    Ok(format!("Hello {name}, {known} operations so far"))
}

async fn settings() -> laravel::Result<String> {
    tracing::warn!(target: "app::handlers", key = "user_settings", "Settings are 100% default");

    Ok("Settings".to_owned())
}

async fn broken() -> laravel::Result<String> {
    Err(laravel::Error::msg("the payment gateway timed out"))
}

async fn missing() -> laravel::Result<String> {
    laravel::abort!(404)
}

fn create() -> Application {
    configure().create()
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
                route.get("/user_settings", settings);
                route.get("/broken", broken);
                route.get("/missing", missing);
            });
        })
        .with_config(|config, _env| {
            config
                .section_mut::<ObserveConfig>()
                .allow(|_request| async { Ok(true) });
        })
        .with_env("APP_NAME", "Storefront")
        .with_env("DB_CONNECTION", common::connection())
        .with_env("DATABASE_URL", common::database_url("observe-search"))
        .refresh_database()
}

/// A query as an address carries it.
fn encoded(text: &str) -> String {
    let mut encoded = String::new();

    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }

    encoded
}

async fn json_of(app: &Application, path: &str) -> Value {
    let response = app.get(path).await;
    response.assert_ok();

    serde_json::from_str(&response.text())
        .unwrap_or_else(|error| panic!("{path} did not answer with JSON: {error}"))
}

/// What a list answers to a query.
async fn search(app: &Application, list: &str, query: &str) -> Value {
    let joint = if list.contains('?') { '&' } else { '?' };

    json_of(
        app,
        &format!("/observe/api/{list}{joint}q={}", encoded(query)),
    )
    .await
}

/// The paths of the executions a query finds, in the order of the alphabet.
async fn paths(app: &Application, query: &str) -> Vec<String> {
    let found = search(app, "entries", query).await;
    let mut paths: Vec<String> = found["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["path"].as_str().unwrap_or("-").to_owned())
        .collect();
    paths.sort();

    paths
}

/// The messages of the log lines a query finds, newest first.
async fn messages(app: &Application, query: &str) -> Vec<String> {
    search(app, "logs", query).await["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            format!(
                "{}:{}",
                row["message"].as_str().unwrap_or("-"),
                row["fields"]["name"].as_str().unwrap_or("-")
            )
        })
        .collect()
}

/// The requests the tests ask about, recorded and written to the database. What this returns
/// keeps the recorder on the test's thread.
async fn recorded(app: &Application) -> laravel::Result<laravel_observe::testing::Recording> {
    let recording = laravel_observe::testing::record(app).await?;

    app.get("/hello/taylor").await.assert_ok();
    app.get("/hello/abigail").await.assert_ok();
    app.get("/user_settings").await.assert_ok();
    app.get("/broken").await.assert_status(500);
    app.get("/missing").await.assert_not_found();
    app.tick("observe:flush").await?;

    Ok(recording)
}

const ALL: [&str; 5] = [
    "/broken",
    "/hello/abigail",
    "/hello/taylor",
    "/missing",
    "/user_settings",
];

#[laravel::test(app = create)]
async fn executions_are_found_by_their_fields(app: Application) -> laravel::Result<()> {
    let _recording = recorded(&app).await?;

    for (query, expected) in [
        ("status >= 500", vec!["/broken"]),
        ("status: 5xx", vec!["/broken"]),
        ("status: 4xx", vec!["/missing"]),
        ("status: (404 or 500)", vec!["/broken", "/missing"]),
        (
            "status < 400",
            vec!["/hello/abigail", "/hello/taylor", "/user_settings"],
        ),
        ("not status: 200", vec!["/broken", "/missing"]),
        ("failed: true", vec!["/broken"]),
        ("failed: false and status >= 400", vec!["/missing"]),
        ("kind: request", ALL.to_vec()),
        ("kind: job", vec![]),
        ("method: get", ALL.to_vec()),
        ("method: post", vec![]),
        // A route is found by its name with the method and without.
        (
            "name: /hello/{name}",
            vec!["/hello/abigail", "/hello/taylor"],
        ),
        (
            "name: \"GET /hello/{name}\"",
            vec!["/hello/abigail", "/hello/taylor"],
        ),
        ("name: /hello/*", vec!["/hello/abigail", "/hello/taylor"]),
        ("name: /hello", vec![]),
        ("name: *hello*", vec!["/hello/abigail", "/hello/taylor"]),
        ("route: /BROKEN", vec!["/broken"]),
        ("path: /hello/taylor", vec!["/hello/taylor"]),
        ("path: /hello/tay*", vec!["/hello/taylor"]),
        ("path: */taylor", vec!["/hello/taylor"]),
        ("path: /h*o/*l*", vec!["/hello/abigail", "/hello/taylor"]),
        // An underscore is an underscore, not any character.
        ("path: /user_settings", vec!["/user_settings"]),
        ("path: /hello/tay_or", vec![]),
        ("path: /user?settings", vec![]),
        ("path: *_*", vec!["/user_settings"]),
        ("path: *%*", vec![]),
        ("user: taylor", vec!["/hello/taylor"]),
        ("user: TAYLOR", vec!["/hello/taylor"]),
        ("user: tay*", vec!["/hello/taylor"]),
        ("user: *", vec!["/hello/abigail", "/hello/taylor"]),
        // A request without a user is among those whose user isn't Taylor.
        (
            "not user: taylor",
            vec!["/broken", "/hello/abigail", "/missing", "/user_settings"],
        ),
        ("not user: *", vec!["/broken", "/missing", "/user_settings"]),
        ("error: gateway", vec!["/broken"]),
        ("error: timed payment", vec!["/broken"]),
        ("error: \"payment gateway\"", vec!["/broken"]),
        ("error: \"gateway payment\"", vec![]),
        ("error: *", vec!["/broken"]),
        (
            "not error: *",
            vec![
                "/hello/abigail",
                "/hello/taylor",
                "/missing",
                "/user_settings",
            ],
        ),
        // Words without a field are looked for in names, paths, users and errors.
        ("hello", vec!["/hello/abigail", "/hello/taylor"]),
        ("taylor", vec!["/hello/taylor"]),
        ("hello taylor", vec!["/hello/taylor"]),
        ("gateway", vec!["/broken"]),
        ("\"gateway timed out\"", vec!["/broken"]),
        (
            "hello or gateway",
            vec!["/broken", "/hello/abigail", "/hello/taylor"],
        ),
        ("hello and not abigail", vec!["/hello/taylor"]),
        ("user_settings", vec!["/user_settings"]),
        ("*", ALL.to_vec()),
        ("started > now-5m", ALL.to_vec()),
        ("started < now-5m", vec![]),
        ("started >= now-1h and started <= now+1m", ALL.to_vec()),
        ("duration < 30s", ALL.to_vec()),
        ("duration > 30s", vec![]),
        ("spans >= 1", vec!["/hello/abigail", "/hello/taylor"]),
        // The failed request logged its error, the others what their handlers say.
        (
            "logs: 1",
            vec![
                "/broken",
                "/hello/abigail",
                "/hello/taylor",
                "/user_settings",
            ],
        ),
        ("logs: 0", vec!["/missing"]),
        (
            "(status: 500 or status: 404) and not failed: true",
            vec!["/missing"],
        ),
        (
            "status: 500 or user: taylor and path: /hello/*",
            vec!["/broken", "/hello/taylor"],
        ),
    ] {
        assert_eq!(paths(&app, query).await, expected, "`{query}`");
    }

    // A trace and an execution are found by their identifiers, in any case.
    let all = search(&app, "entries", "path: /hello/taylor").await;
    let (trace, id) = (
        all["rows"][0]["trace_id"].as_str().expect("a trace"),
        all["rows"][0]["id"].as_str().expect("an identifier"),
    );
    assert_eq!(
        paths(&app, &format!("trace: {trace}")).await,
        ["/hello/taylor"]
    );
    assert_eq!(
        paths(&app, &format!("trace: {}", trace.to_uppercase())).await,
        ["/hello/taylor"]
    );
    assert_eq!(
        paths(&app, &format!("id: {}", id.to_lowercase())).await,
        ["/hello/taylor"]
    );
    assert_eq!(paths(&app, trace).await, ["/hello/taylor"]);
    assert_eq!(
        paths(&app, &format!("trace: {}*", &trace[..8])).await,
        ["/hello/taylor"]
    );

    // The other filters of a list still narrow it down, together with the search.
    let failed = search(&app, "entries?order=failed", "kind: request").await;
    assert_eq!(failed["rows"].as_array().map(Vec::len), Some(1));
    let none = search(&app, "entries?kind=job", "status: 200").await;
    assert_eq!(none["rows"].as_array().map(Vec::len), Some(0));

    // A link from before the lists took queries still finds what it found.
    let old = json_of(&app, "/observe/api/entries?search=payment%20gateway").await;
    assert_eq!(old["rows"].as_array().map(Vec::len), Some(1));
    let old = json_of(&app, "/observe/api/entries?search=status%3A%20500%20(").await;
    assert_eq!(old["rows"].as_array().map(Vec::len), Some(0));

    Ok(())
}

#[laravel::test(app = create)]
async fn a_list_of_executions_is_counted_and_read_page_by_page(
    app: Application,
) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    for round in 0..3 {
        for name in [
            "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q",
            "r", "s", "t",
        ] {
            app.get(format!("/hello/{name}{round}")).await.assert_ok();
        }
    }
    app.get("/broken").await.assert_status(500);
    app.tick("observe:flush").await?;

    let first = json_of(&app, "/observe/api/entries?total=true").await;
    assert_eq!(first["rows"].as_array().map(Vec::len), Some(50));
    assert_eq!(first["more"], true);
    assert_eq!(first["total"], 61);

    let second = json_of(&app, "/observe/api/entries?offset=50").await;
    assert_eq!(second["rows"].as_array().map(Vec::len), Some(11));
    assert_eq!(second["more"], false);
    assert_eq!(second["total"], Value::Null);

    // No execution is on both pages, and none is left out.
    let mut seen: Vec<&str> = first["rows"]
        .as_array()
        .into_iter()
        .chain(second["rows"].as_array())
        .flatten()
        .filter_map(|row| row["id"].as_str())
        .collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 61);

    let counted = search(&app, "entries?total=true", "name: /hello/* and user: *1").await;
    assert_eq!(counted["total"], 20);
    assert_eq!(counted["more"], false);

    // A list shows more of its rows when it is asked to, up to a limit.
    let longer = json_of(&app, "/observe/api/entries?limit=60").await;
    assert_eq!(longer["rows"].as_array().map(Vec::len), Some(60));
    assert_eq!(longer["more"], true);
    let all = json_of(&app, "/observe/api/entries?limit=100000").await;
    assert_eq!(all["rows"].as_array().map(Vec::len), Some(61));
    assert_eq!(all["more"], false);
    let few = json_of(&app, "/observe/api/operations?kind=request&limit=1").await;
    assert_eq!(few["rows"].as_array().map(Vec::len), Some(1));
    assert_eq!(few["total"], 2);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_trace_or_an_execution_named_in_full_is_found_whenever_it_ran(
    app: Application,
) -> laravel::Result<()> {
    let _recording = recorded(&app).await?;

    let all = json_of(&app, "/observe/api/entries").await;
    let taylor = all["rows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["path"] == "/hello/taylor"))
        .expect("the request of taylor")
        .clone();
    let trace = taylor["trace_id"].as_str().expect("a trace");
    let id = taylor["id"].as_str().expect("an id");
    assert_eq!(all["anytime"], false);

    // A window that ended a day ago holds none of them.
    let now = laravel::time::Timestamp::now().as_millisecond();
    let yesterday = format!(
        "entries?total=true&from={}&to={}",
        now - 2 * 86_400_000,
        now - 86_400_000
    );
    let found = |answer: &Value| -> Vec<String> {
        answer["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row["path"].as_str().unwrap_or("-").to_owned())
            .collect()
    };

    for query in ["kind: request", "user: taylor", "path: /hello/taylor"] {
        let answer = search(&app, &yesterday, query).await;
        assert_eq!(found(&answer), Vec::<String>::new(), "`{query}`");
        assert_eq!(answer["anytime"], false, "`{query}`");
        assert_eq!(answer["total"], 0, "`{query}`");
    }

    // Named in full, the trace and the execution are found whatever the window.
    for query in [
        format!("trace: {trace}"),
        format!("trace: {}", trace.to_uppercase()),
        format!("trace: {trace} and kind: request"),
        format!("trace: ({trace} or 00000000000000000000000000000000)"),
        format!("id: {id}"),
        format!("execution: {id} and status: 200"),
    ] {
        let answer = search(&app, &yesterday, &query).await;
        assert_eq!(found(&answer), vec!["/hello/taylor"], "`{query}`");
        assert_eq!(answer["anytime"], true, "`{query}`");
        assert_eq!(answer["total"], 1, "`{query}`");
    }

    // What narrows it down still does, and a part of a name is not the name in full.
    for query in [
        format!("trace: {trace} and kind: job"),
        format!("trace: {}*", &trace[..8]),
        format!("not trace: {trace}"),
        format!("trace: {trace} or kind: request"),
    ] {
        let answer = search(&app, &yesterday, &query).await;
        assert_eq!(found(&answer), Vec::<String>::new(), "`{query}`");
    }

    // The old way of asking for a trace does the same.
    let old = json_of(&app, &format!("/observe/api/{yesterday}&trace={trace}")).await;
    assert_eq!(found(&old), vec!["/hello/taylor"]);
    assert_eq!(old["anytime"], true);

    Ok(())
}

#[laravel::test(app = create)]
async fn log_lines_are_found_by_their_fields_and_their_own(
    app: Application,
) -> laravel::Result<()> {
    let _recording = recorded(&app).await?;

    // Newest first: the failed request logged its error after the others had run.
    const ERROR: &str = "the payment gateway timed out:-";
    const WARNING: &str = "Settings are 100% default:-";
    const ABIGAIL: &str = "Saying hello:abigail";
    const TAYLOR: &str = "Saying hello:taylor";

    for (query, expected) in [
        ("level: info", vec![ABIGAIL, TAYLOR]),
        ("level: warn", vec![WARNING]),
        ("level: error", vec![ERROR]),
        ("level >= warn", vec![ERROR, WARNING]),
        ("level > warn", vec![ERROR]),
        ("level < warn", vec![ABIGAIL, TAYLOR]),
        ("level <= warn", vec![WARNING, ABIGAIL, TAYLOR]),
        ("level: (error or info)", vec![ERROR, ABIGAIL, TAYLOR]),
        ("level: debug", vec![]),
        ("message: hello", vec![ABIGAIL, TAYLOR]),
        ("message: \"saying hello\"", vec![ABIGAIL, TAYLOR]),
        ("message: hello saying", vec![ABIGAIL, TAYLOR]),
        ("message: \"hello saying\"", vec![]),
        // A percent sign is a percent sign.
        ("message: 100%", vec![WARNING]),
        ("message: 1%0", vec![]),
        ("message: \"100% default\"", vec![WARNING]),
        ("target: app::handlers", vec![WARNING]),
        ("target: app::*", vec![WARNING]),
        ("target: APP::HANDLERS", vec![WARNING]),
        ("not target: app::* and level < warn", vec![ABIGAIL, TAYLOR]),
        // A line's own fields: text, numbers, true and false.
        ("fields.name: taylor", vec![TAYLOR]),
        ("fields.name: TAY*", vec![TAYLOR]),
        ("fields.name: tay", vec![]),
        ("fields.order: 349", vec![ABIGAIL, TAYLOR]),
        ("fields.order: 34", vec![]),
        (
            "fields.order > 300 and fields.order < 350",
            vec![ABIGAIL, TAYLOR],
        ),
        ("fields.total >= 129.5", vec![ABIGAIL, TAYLOR]),
        ("fields.total > 129.5", vec![]),
        ("fields.gift: false", vec![ABIGAIL, TAYLOR]),
        ("fields.gift: true", vec![]),
        ("fields.key: user_settings", vec![WARNING]),
        ("fields.key: user?settings", vec![]),
        ("fields.key: *", vec![WARNING]),
        ("not fields.key: * and level: info", vec![ABIGAIL, TAYLOR]),
        ("fields.name: * and not fields.name: abigail", vec![TAYLOR]),
        ("fields.*: taylor", vec![TAYLOR]),
        (
            "level: info and (fields.name: taylor or fields.key: *)",
            vec![TAYLOR],
        ),
        // Words without a field are looked for in the message, the target and the fields.
        ("taylor", vec![TAYLOR]),
        ("app::handlers", vec![WARNING]),
        ("saying abigail", vec![ABIGAIL]),
        ("gateway", vec![ERROR]),
        ("time > now-5m", vec![ERROR, WARNING, ABIGAIL, TAYLOR]),
        ("time < now-5m", vec![]),
    ] {
        assert_eq!(messages(&app, query).await, expected, "`{query}`");
    }

    // The chart above the list counts what the search finds.
    let found = search(&app, "logs", "message: hello").await;
    assert_eq!(found["searched"], true);
    assert_eq!(found["matched"], 2);
    assert_eq!(found["partial"], false);
    assert_eq!(found["totals"]["info"], 2);
    assert_eq!(found["totals"]["warning"], 0);
    assert_eq!(
        found["series"]["info"]
            .as_array()
            .map(|slots| slots.iter().filter_map(Value::as_u64).sum::<u64>()),
        Some(2)
    );

    // So it does when each line has to be matched one by one.
    let found = search(&app, "logs", "fields.name: taylor").await;
    assert_eq!(found["matched"], 1);
    assert_eq!(found["totals"]["info"], 1);
    assert_eq!(found["more"], false);

    // Without a search it counts every line, as before.
    let all = json_of(&app, "/observe/api/logs").await;
    assert_eq!(all["searched"], false);
    assert_eq!(all["totals"]["info"], 2);
    assert_eq!(all["totals"]["warning"], 1);
    assert_eq!(all["totals"]["error"], 1);
    assert_eq!(all["rows"].as_array().map(Vec::len), Some(4));

    // The level that is chosen beside the search narrows it down too.
    let warnings = search(&app, "logs?level=warn", "time > now-5m").await;
    assert_eq!(warnings["rows"].as_array().map(Vec::len), Some(2));
    assert_eq!(warnings["totals"]["info"], 0);
    assert_eq!(warnings["matched"], 2);

    Ok(())
}

#[laravel::test(app = create)]
async fn older_lines_follow_wherever_the_search_stopped(app: Application) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    // More lines than one answer shows, every other one with a field of its own.
    for round in 0..230 {
        app.get(format!("/hello/n{round}")).await.assert_ok();
        app.get("/user_settings").await.assert_ok();
    }
    app.tick("observe:flush").await?;

    let mut seen = Vec::new();
    let mut before: Option<i64> = None;

    for _ in 0..4 {
        let cursor = before.map_or_else(String::new, |id| format!("?before={id}"));
        let page = search(&app, &format!("logs{cursor}"), "fields.name: n*").await;
        let rows = page["rows"].as_array().expect("rows");
        seen.extend(rows.iter().filter_map(|row| row["id"].as_i64()));

        if page["more"] != true {
            break;
        }

        before = page["next"].as_i64();
        assert!(before.is_some(), "more lines need a line to carry on after");
    }

    let found = seen.len();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), found, "no line is listed twice");
    assert_eq!(found, 230);

    Ok(())
}

#[laravel::test(app = create)]
async fn operations_and_errors_are_found_and_their_charts_follow(
    app: Application,
) -> laravel::Result<()> {
    let _recording = recorded(&app).await?;

    let names = |body: &Value| -> Vec<String> {
        let mut names: Vec<String> = body["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row["name"].as_str().unwrap_or("-").to_owned())
            .collect();
        names.sort();
        names
    };

    for (query, expected) in [
        ("name: /hello/{name}", vec!["GET /hello/{name}"]),
        ("name: \"GET /hello/{name}\"", vec!["GET /hello/{name}"]),
        ("name: /h*", vec!["GET /hello/{name}"]),
        ("calls: 2", vec!["GET /hello/{name}"]),
        (
            "calls >= 2 or failure > 50",
            vec!["GET /broken", "GET /hello/{name}"],
        ),
        ("failed: 1", vec!["GET /broken"]),
        ("failure: 100", vec!["GET /broken"]),
        ("client_errors > 0", vec!["GET /missing"]),
        (
            "p95 < 30s and not name: /hello*",
            vec!["GET /broken", "GET /missing", "GET /user_settings"],
        ),
        (
            "last_seen > now-5m and method: get",
            vec![
                "GET /broken",
                "GET /hello/{name}",
                "GET /missing",
                "GET /user_settings",
            ],
        ),
        ("hello", vec!["GET /hello/{name}"]),
        ("total > 1h", vec![]),
    ] {
        let found = search(&app, "operations?kind=request", query).await;
        assert_eq!(names(&found), expected, "`{query}`");
        assert_eq!(found["searched"], true);
        assert_eq!(
            found["total"].as_u64(),
            Some(expected.len() as u64),
            "`{query}`"
        );
    }

    // The figures above the list are those of what was found.
    let hello = search(&app, "operations?kind=request", "name: /hello/*").await;
    assert_eq!(hello["summary"]["totals"]["count"], 2);
    assert_eq!(hello["summary"]["totals"]["failed"], 0);
    let all = json_of(&app, "/observe/api/operations?kind=request").await;
    assert_eq!(all["summary"]["totals"]["count"], 5);
    assert_eq!(all["searched"], false);

    // Statements are searched by their text.
    let statements = search(
        &app,
        "operations?kind=query",
        "statement: observe_operations and name: SELECT*",
    )
    .await;
    assert_eq!(names(&statements), ["SELECT observe_operations"]);
    let none = search(
        &app,
        "operations?kind=query",
        "statement: \"no such table\"",
    )
    .await;
    assert_eq!(none["total"], 0);
    assert_eq!(none["summary"]["totals"]["count"], 0);

    // A link from before still finds by a part of the name.
    let old = json_of(&app, "/observe/api/operations?kind=request&search=hello").await;
    assert_eq!(names(&old), ["GET /hello/{name}"]);

    // Errors, by what they say and by how often they happened.
    for (query, expected) in [
        ("message: gateway", 1),
        ("message: \"payment gateway timed out\"", 1),
        ("message: refused", 0),
        ("type: *Message", 1),
        ("type: Message", 0),
        ("count: 1", 1),
        ("count > 1", 0),
        ("occurrences >= 1 and last_seen > now-5m", 1),
        ("state: open", 1),
        ("state: resolved", 0),
        ("gateway", 1),
    ] {
        let found = search(&app, "errors", query).await;
        assert_eq!(
            found["rows"].as_array().map(Vec::len),
            Some(expected),
            "`{query}`"
        );
        assert_eq!(
            found["matched"].as_u64(),
            Some(expected as u64),
            "`{query}`"
        );
        assert_eq!(
            found["total"].as_u64(),
            Some(expected as u64),
            "`{query}`: the chart's total"
        );
    }

    // A search that names a state looks in every state, whichever is selected.
    let resolved = search(&app, "errors?state=resolved", "state: open").await;
    assert_eq!(resolved["rows"].as_array().map(Vec::len), Some(1));
    assert_eq!(resolved["state"], "all");
    let resolved = search(&app, "errors?state=resolved", "message: gateway").await;
    assert_eq!(resolved["rows"].as_array().map(Vec::len), Some(0));

    Ok(())
}

#[laravel::test(app = create)]
async fn the_spans_of_one_execution_are_found(app: Application) -> laravel::Result<()> {
    let _recording = recorded(&app).await?;

    let found = search(&app, "entries", "path: /hello/taylor").await;
    let uid = found["rows"][0]["id"].as_str().expect("an identifier");
    let one = json_of(&app, &format!("/observe/api/entries/{uid}")).await;
    let statement = one["spans"]
        .as_array()
        .and_then(|spans| spans.iter().find(|span| span["kind"] == "query"))
        .and_then(|span| span["id"].as_u64())
        .expect("a statement among the spans");

    let matched = |body: &Value| -> Vec<u64> {
        body["matched"]
            .as_array()
            .expect("the spans that match")
            .iter()
            .filter_map(Value::as_u64)
            .collect()
    };

    let system = format!("db.system.name: {}", common::system());
    let prefixed = format!("attrs.{system}");
    // The microsecond of the execution in which the statement started.
    let began = one["spans"]
        .as_array()
        .and_then(|spans| spans.iter().find(|span| span["kind"] == "query"))
        .and_then(|span| span["start"].as_u64())
        .expect("when the statement started");
    let started_within = |microseconds: u64| {
        if began < microseconds {
            vec![0, statement]
        } else {
            vec![0]
        }
    };
    let at_its_start = format!("start <= {began}us");
    let after_its_start = format!("start > {began}us");

    for (query, expected) in [
        ("kind: query", vec![statement]),
        ("kind: request", vec![0]),
        ("statement: observe_operations", vec![statement]),
        ("statement: \"no such table\"", vec![]),
        ("name: SELECT*", vec![statement]),
        ("observe_operations", vec![statement]),
        (system.as_str(), vec![statement]),
        (prefixed.as_str(), vec![statement]),
        ("db.system.name: nosuchdatabase", vec![]),
        ("db.system.name: *", vec![statement]),
        ("duration < 30s", vec![0, statement]),
        ("failed: true", vec![]),
        ("kind: query or kind: request", vec![0, statement]),
        ("not kind: query", vec![0]),
        // Down to the last digit that is written: `0us` is the first microsecond of the
        // execution and `0` its first millisecond. When the statement started is up to the
        // machine, so what is expected is read from the execution itself.
        ("start: 0us", started_within(1)),
        ("start: 0", started_within(1_000)),
        (at_its_start.as_str(), started_within(began + 1)),
        (after_its_start.as_str(), vec![]),
    ] {
        let found = search(&app, &format!("entries/{uid}/spans"), query).await;
        assert_eq!(matched(&found), expected, "`{query}`");
        assert_eq!(found["of"], 2);
    }

    // Without a query nothing is said to match or not.
    let none = json_of(&app, &format!("/observe/api/entries/{uid}/spans")).await;
    assert_eq!(none["matched"], Value::Null);

    app.get(format!(
        "/observe/api/entries/01ARZ3NDEKTSV4RRFFQ69G5FAV/spans?q={}",
        encoded("kind: query")
    ))
    .await
    .assert_not_found();

    Ok(())
}

#[laravel::test(app = create)]
async fn a_query_that_cannot_be_read_is_answered_with_what_is_wrong(
    app: Application,
) -> laravel::Result<()> {
    let _recording = recorded(&app).await?;

    for (list, query, sentence, start, end) in [
        ("entries", "stauts: 500", "Did you mean `status`?", 0, 6),
        ("entries", "status: abc", "is an HTTP status", 8, 11),
        (
            "entries",
            "status: 500 and",
            "`and` needs something after it",
            12,
            15,
        ),
        ("entries", "(status: 500", "never closed", 0, 1),
        ("logs", "level: loud", "is one of error, warn", 7, 11),
        ("logs", "message: \"hello", "never closed", 9, 10),
        (
            "operations?kind=request",
            "p95 > fast",
            "is a duration",
            6,
            10,
        ),
        ("errors", "count: many", "is a number", 7, 11),
        ("slow-queries", "why > 1", "can't be compared", 0, 7),
        ("functions", "nope: 1", "There is no field `nope`", 0, 4),
    ] {
        let joint = if list.contains('?') { '&' } else { '?' };
        let response = app
            .get(format!("/observe/api/{list}{joint}q={}", encoded(query)))
            .await;
        response.assert_status(422);

        let body: Value = serde_json::from_str(&response.text()).expect("JSON");
        assert!(
            body["message"]
                .as_str()
                .is_some_and(|message| message.contains(sentence)),
            "`{query}` on {list}: {body}"
        );
        assert_eq!(body["error"]["start"], start, "`{query}`: {body}");
        assert_eq!(body["error"]["end"], end, "`{query}`: {body}");
    }

    // A date without a zone is read in the zone the reader says they are in.
    let today = search(&app, "entries?tz=240", "started >= now-1h").await;
    assert_eq!(today["rows"].as_array().map(Vec::len), Some(5));
    let nonsense = search(&app, "entries?tz=999999", "started >= now-1h").await;
    assert_eq!(nonsense["rows"].as_array().map(Vec::len), Some(5));

    // The fields of every list, for the search bar.
    let fields = json_of(&app, "/observe/api/fields").await;
    for list in [
        "executions",
        "logs",
        "errors",
        "operations",
        "statements",
        "functions",
        "spans",
    ] {
        assert!(
            fields["lists"][list]["fields"]
                .as_array()
                .is_some_and(|fields| !fields.is_empty()),
            "{list}"
        );
        assert!(
            fields["lists"][list]["examples"]
                .as_array()
                .is_some_and(|examples| !examples.is_empty())
        );
    }
    assert_eq!(fields["lists"]["logs"]["dynamic"]["prefix"], "fields.");

    Ok(())
}

/// The searches the README and the guide give as examples, with the list each is for.
const EXAMPLES: [(&str, &[&str]); 9] = [
    (
        "entries",
        &[
            "status >= 500 and duration > 1s",
            "kind: job and failed: true",
            "user: taylor@example.com and path: /checkout/*",
            "trace: 4bf92f3577b34da6a3ce929d0e0e4736",
            "id: 01M9WQNZ7K00560R1NBN75P6GV",
            "user: taylor@example.com and duration > 1s",
            "status: 500",
            "status >= 500",
            "duration > 1.5s",
            "status: 404 or status: 500",
            "not user: taylor",
            "kind: job and (failed: true or duration > 30s)",
            "status: (404 or 500)",
            "path: /checkout/*",
            "path: /checkout",
            "error: \"timed out\"",
            "user: *",
            "not user: *",
            "checkout timeout",
            "name: /orders",
            "name: \"GET /orders\"",
            "error: gateway timed",
            "status: 5xx",
            "duration > 200ms",
            "started: 2026-12-15",
            "started > \"2026-12-15 10:30\"",
            "started > 10:30",
            "started > now-15m",
            "started > 2026-12-15T10:30:00Z",
            "failed: true",
            "name: /products/{slug}",
        ],
    ),
    (
        "logs",
        &[
            "level >= warn and target: app::jobs",
            "level >= warn and fields.order: 349",
            "fields.order: 349",
            "fields.order: *",
            "level >= warn",
            "message: \"payment declined\"",
            "target: app::jobs",
        ],
    ),
    (
        "operations?kind=request",
        &["name: /checkout/* and p95 > 200ms", "p95 > 200ms"],
    ),
    (
        "operations?kind=query",
        &["statement: orders and calls > 100"],
    ),
    (
        "operations?kind=outgoing",
        &["name: *stripe* and failed > 0"],
    ),
    (
        "errors",
        &[
            "type: *HttpError and count > 10",
            "type: *HttpError",
            "message: timeout and count > 10",
            "state: resolved",
            "location: src/handlers.rs:61",
        ],
    ),
    (
        "slow-queries",
        &[
            "why: repeated",
            "table: orders",
            "share > 20 or calls > 1000",
        ],
    ),
    (
        "functions",
        &[
            "why: blocking",
            "module: app::jobs*",
            "location: src/handlers.rs* and p95 > 100ms",
        ],
    ),
    (
        "spans",
        &[
            "kind: query and duration > 10ms",
            "statement: orders",
            "failed: true or blocked: true",
            "cache.hit: false",
            "url: https://api.example.com/v1",
        ],
    ),
];

/// An example that a list can't read is worse than none. Each one here is put to its list,
/// and must still stand in the README or the guide: one that was reworded there is to be
/// reworded here. Without those pages, in the published crate, the lists still read them.
#[laravel::test(app = create)]
async fn the_examples_of_the_readme_and_the_guide_are_searches_the_lists_read(
    app: Application,
) -> laravel::Result<()> {
    let _recording = recorded(&app).await?;
    let pages: String = [
        "README.md",
        "docs/search.md",
        "docs/traces.md",
        "docs/logs.md",
        "docs/activity.md",
        "docs/errors.md",
        "docs/time-spent.md",
        "docs/slow-queries.md",
        "docs/slow-functions.md",
        "docs/tour.md",
    ]
    .iter()
    .filter_map(|page| {
        std::fs::read_to_string(format!("{}/{page}", env!("CARGO_MANIFEST_DIR"))).ok()
    })
    .collect();
    // The guide is not part of the published crate. There the lists still read every example.
    let guide = std::fs::metadata(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/search.md")).is_ok();
    let all = json_of(&app, "/observe/api/entries").await;
    let id = all["rows"][0]["id"].as_str().expect("an execution");

    for (list, queries) in EXAMPLES {
        let list = if list == "spans" {
            format!("entries/{id}/spans")
        } else {
            list.to_owned()
        };

        for query in queries {
            let joint = if list.contains('?') { '&' } else { '?' };
            let response = app
                .get(format!("/observe/api/{list}{joint}q={}", encoded(query)))
                .await;
            let answer: Value = serde_json::from_str(&response.text()).unwrap_or(Value::Null);

            assert!(
                answer["error"]["start"].is_null(),
                "`{query}` is not a search of {list}: {}",
                answer["message"]
            );
            response.assert_ok();
            assert!(
                !guide || pages.contains(query),
                "`{query}` is in neither the README nor the guide any more"
            );
        }
    }

    Ok(())
}

/// The guide's table of what a list is searched by, as `docs/search.md` writes it.
fn guide_table(list: &Value) -> String {
    let escape = |text: &str| text.replace('|', "\\|").replace('*', "\\*");
    let mut lines = vec![
        "| Field | Holds | What it is | Other names |".to_owned(),
        "| --- | --- | --- | --- |".to_owned(),
    ];

    for field in list["fields"].as_array().expect("fields") {
        let holds = match field["type"].as_str().expect("a type") {
            "date" => "time",
            "boolean" => "true or false",
            other => other,
        };
        let names: Vec<String> = field["aliases"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|alias| format!("`{alias}`"))
            .collect();
        lines.push(format!(
            "| `{}` | {holds} | {} | {} |",
            field["name"].as_str().expect("a name"),
            escape(field["about"].as_str().expect("what it is")),
            names.join(", ")
        ));
    }

    if let Some(prefix) = list["dynamic"]["prefix"].as_str() {
        lines.push(format!(
            "| `{prefix}…` | any | {} | |",
            escape(list["dynamic"]["about"].as_str().expect("what they are"))
        ));
    }

    lines.join("\n")
}

/// The guide is written by hand, and its tables of fields by `guide_table`. A field that is
/// added, renamed or described anew fails here until the guide says the same. The guide is
/// not part of the published crate: without it there is nothing to compare.
#[laravel::test(app = create)]
async fn the_guide_lists_the_fields_as_the_api_gives_them(app: Application) -> laravel::Result<()> {
    let Ok(guide) = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/search.md"))
    else {
        return Ok(());
    };
    let fields = json_of(&app, "/observe/api/fields").await;
    let lists = fields["lists"].as_object().expect("lists");
    assert_eq!(lists.len(), 7);

    for (name, list) in lists {
        let table = format!(
            "<!-- fields:{name} -->\n{}\n<!-- /fields:{name} -->",
            guide_table(list)
        );

        assert!(
            guide.contains(&table),
            "docs/search.md is behind the fields of `{name}`. Its table should read:\n\n{table}\n"
        );
    }

    Ok(())
}

#[laravel::test(app = configure_closed)]
async fn the_fields_are_for_those_who_may_open_the_dashboard(
    app: Application,
) -> laravel::Result<()> {
    app.get("/observe/api/fields").await.assert_status(403);
    app.get("/observe/api/entries/01ARZ3NDEKTSV4RRFFQ69G5FAV/spans")
        .await
        .assert_status(403);

    Ok(())
}

fn configure_closed() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ObserveServiceProvider);
        })
        .with_config(|config, _env| {
            config
                .section_mut::<ObserveConfig>()
                .allow(|_request| async { Ok(false) });
        })
        .with_env("APP_NAME", "Storefront")
        .with_env("DB_CONNECTION", common::connection())
        .with_env("DATABASE_URL", common::database_url("observe-search"))
        .refresh_database()
        .create()
}
