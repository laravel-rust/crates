//! What stands out: statements that are slow or run once per row, the indexes that would
//! serve them, and functions that are slow or keep a thread. Inside a booted application
//! with a database, through the routes the dashboard reads.

mod common;

use std::time::Duration;

use laravel::db::{self, col, values};
use laravel::foundation::ApplicationBuilder;
use laravel::routing::Params;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use laravel_observe::{ObserveConfig, ObserveServiceProvider};
use serde_json::Value;

/// Create the application's own tables: notes with an index on their owner only, and tasks
/// with an index on owner and creation time.
async fn setup() -> laravel::Result<&'static str> {
    let connection = db::default_connection()?;

    connection
        .schema()
        .create("notes", |table| {
            table.id();
            table.string("owner").index();
            table.string("title");
            table.timestamp("created_at");
        })
        .await?;
    connection
        .schema()
        .create("tasks", |table| {
            table.id();
            table.string("owner");
            table.string("title");
            table.timestamp("created_at");
            table.index(["owner", "created_at"]);
        })
        .await?;

    for n in 0..6_i64 {
        let owner = if n % 2 == 0 { "taylor" } else { "abigail" };

        db::table("notes")
            .insert(
                values! { owner: owner, title: format!("Note {n}"), created_at: Timestamp::now() },
            )
            .await?;
        db::table("tasks")
            .insert(
                values! { owner: owner, title: format!("Task {n}"), created_at: Timestamp::now() },
            )
            .await?;
    }

    Ok("ready")
}

/// One statement for the list, then one per note: a query per row.
async fn notes() -> laravel::Result<String> {
    let ids: Vec<i64> = db::table("notes")
        .order_by("id")
        .limit(10)
        .pluck("id")
        .await?;
    let mut titles = Vec::new();

    for id in ids {
        let title: Option<String> = db::table("notes")
            .filter(col("id").eq(id))
            .value("title")
            .await?;
        titles.extend(title);
    }

    Ok(titles.join(", "))
}

/// Filters by a column that has an index, and sorts by one that the index doesn't cover.
async fn notes_of(Params(owner): Params<String>) -> laravel::Result<String> {
    let titles: Vec<String> = db::table("notes")
        .filter(col("owner").eq(owner.as_str()))
        .order_by(col("created_at").desc())
        .limit(5)
        .pluck("title")
        .await?;

    Ok(titles.join(", "))
}

/// The same question to a table whose index covers it.
async fn tasks_of(Params(owner): Params<String>) -> laravel::Result<String> {
    let titles: Vec<String> = db::table("tasks")
        .filter(col("owner").eq(owner.as_str()))
        .order_by(col("created_at").desc())
        .limit(5)
        .pluck("title")
        .await?;

    Ok(titles.join(", "))
}

/// A pattern match, which no ordinary index serves.
async fn search(Params(term): Params<String>) -> laravel::Result<String> {
    let found = db::table("notes")
        .filter(col("title").contains(term.as_str()))
        .count()
        .await?;

    Ok(format!("{found} notes"))
}

/// One function that waits, and one that keeps the thread.
async fn render() -> laravel::Result<String> {
    let lines = laravel_observe::measure("load_lines", async {
        laravel::task::sleep(40.milliseconds()).await;
        3
    })
    .await;
    let bytes = laravel_observe::measure_sync("render_pdf", || {
        std::thread::sleep(Duration::from_millis(40));
        lines * 1_000
    });

    Ok(format!("{bytes} bytes"))
}

/// A handler whose own code keeps the thread, with no span around it.
async fn crunch() -> &'static str {
    std::thread::sleep(Duration::from_millis(40));

    "crunched"
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ObserveServiceProvider);
        })
        .with_routing(|routing, _config| {
            routing.web(|route| {
                route.get("/setup", setup);
                route.get("/notes", notes);
                route.get("/notes/of/{owner}", notes_of);
                route.get("/tasks/of/{owner}", tasks_of);
                route.get("/search/{term}", search);
                route.get("/render", render);
                route.get("/crunch", crunch);
            });
        })
        .with_env("APP_NAME", "Notebook")
        .with_env("DB_CONNECTION", common::connection())
        .with_env("DATABASE_URL", common::database_url("findings"))
        .refresh_database()
}

/// An application whose dashboard is open to the tests. Every statement counts as slow, so
/// that the tests don't depend on how fast the machine is, and a stretch of ten milliseconds
/// on a thread is a stall.
fn create() -> Application {
    configure()
        .with_config(|config, _env| {
            let observe = config.section_mut::<ObserveConfig>();
            observe.allow(|_request| async { Ok(true) });
            observe.slow_query_ms = 0;
            observe.slow_function_ms = 20;
            observe.blocking_ms = 10;
        })
        .create()
}

/// The same, with the thresholds an application has when it sets nothing.
fn with_defaults() -> Application {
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

fn rows<'body>(body: &'body Value, list: &str) -> &'body Vec<Value> {
    body[list]
        .as_array()
        .unwrap_or_else(|| panic!("no list {list} in {body}"))
}

/// A statement without the quotes around its names, which each database writes its own way.
fn unquoted(text: &str) -> String {
    text.replace(['`', '"'], "")
}

/// The row whose statement contains every one of some pieces of text.
fn statement<'body>(body: &'body Value, pieces: &[&str]) -> &'body Value {
    rows(body, "rows")
        .iter()
        .find(|row| {
            row["statement"].as_str().is_some_and(|text| {
                let text = unquoted(text);

                pieces.iter().all(|piece| text.contains(&unquoted(piece)))
            })
        })
        .unwrap_or_else(|| panic!("no statement with {pieces:?} in {body}"))
}

fn named<'body>(body: &'body Value, list: &str, name: &str) -> &'body Value {
    rows(body, list)
        .iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("nothing named {name} in {list} of {body}"))
}

fn flags(row: &Value) -> Vec<&str> {
    row["flags"]
        .as_array()
        .map(|flags| flags.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

#[laravel::test(app = with_defaults)]
async fn a_statement_that_runs_once_per_row_is_found_with_where_it_runs(
    app: Application,
) -> laravel::Result<()> {
    app.get("/setup").await.assert_ok();
    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/notes").await.assert_ok().assert_see("Note 5");
    app.get("/notes").await.assert_ok();
    written(&app).await?;

    let found = json_of(&app, "/observe/api/slow-queries").await;
    let per_row = statement(&found, &["`title`", "`id` = ?"]);

    assert!(flags(per_row).contains(&"repeated"), "{per_row}");
    assert!(!flags(per_row).contains(&"slow"), "{per_row}");
    assert_eq!(per_row["count"], 12);
    assert_eq!(per_row["repeated"]["executions"], 2);
    assert_eq!(per_row["repeated"]["of"], 2);
    assert_eq!(per_row["repeated"]["average"], 6.0);
    assert_eq!(per_row["callers"][0]["name"], "GET /notes");
    assert_eq!(per_row["callers"][0]["kind"], "request");
    assert_eq!(per_row["callers"][0]["count"], 12);
    assert_eq!(per_row["callers"][0]["per_execution"], 6.0);
    assert_eq!(found["summary"]["repeated"], 1);
    assert_eq!(found["slow_ms"], 100);

    // The statement that ran once per request is not on the list.
    assert!(
        rows(&found, "rows").iter().all(|row| !row["statement"]
            .as_str()
            .unwrap_or("")
            .contains("limit ?")
            || flags(row).contains(&"repeated")),
        "{found}"
    );

    // A name as this database's statements write it, inside the quotes of a phrase.
    let id = if common::connection() == "pgsql" {
        "\\\"id\\\""
    } else {
        "`id`"
    };
    let phrase = format!("statement: \"where {id} = ?\"");

    // The list is searched by what stands out, by table and by the statement's text.
    for (query, expected) in [
        ("why: repeated", 1),
        ("why: slow", 0),
        ("why: (repeated or heavy) and table: notes", 1),
        ("table: tasks", 0),
        ("table: NOTES and calls: 12", 1),
        ("statement: title and not statement: owner", 1),
        (phrase.as_str(), 1),
        ("name: SELECT*", 1),
        ("name: INSERT*", 0),
        ("share > 0 and total < 30s", 1),
        ("title", 1),
    ] {
        let searched = json_of(
            &app,
            &format!("/observe/api/slow-queries?q={}", encoded(query)),
        )
        .await;

        assert_eq!(
            rows(&searched, "rows").len(),
            expected,
            "`{query}`: {searched}"
        );
        assert_eq!(searched["searched"], true);
        assert_eq!(searched["matched"], expected, "`{query}`");
        // What stands out in the window is counted whatever the search finds.
        assert_eq!(searched["summary"]["repeated"], 1);
    }

    // The statement's own page says the same, and names the index that serves it.
    let id = per_row["id"].as_i64().expect("an operation id");
    let page = json_of(&app, &format!("/observe/api/operations/{id}")).await;
    assert_eq!(page["repeated"]["average"], 6.0);
    assert_eq!(page["callers"][0]["name"], "GET /notes");
    assert_eq!(page["advice"][0]["verdict"], "served", "{page}");
    assert_eq!(page["advice"][0]["table"], "notes");

    // The route's page lists what it runs, the costliest first, and marks the repeated one.
    let route = named(
        &json_of(&app, "/observe/api/operations?kind=request").await,
        "rows",
        "GET /notes",
    )["id"]
        .as_i64()
        .expect("a route id");
    let page = json_of(&app, &format!("/observe/api/operations/{route}")).await;
    let children = rows(&page, "children");
    assert_eq!(children.len(), 2, "{page}");
    let repeated: Vec<&Value> = children
        .iter()
        .filter(|child| child["repeated_executions"].as_u64() > Some(0))
        .collect();
    assert_eq!(repeated.len(), 1);
    assert_eq!(repeated[0]["count"], 12);
    assert_eq!(repeated[0]["executions"], 2);
    assert_eq!(repeated[0]["kind"], "query");

    // And the overview's tally counts it.
    let tally = json_of(&app, "/observe/api/findings").await;
    assert_eq!(tally["queries"]["repeated"], 1);
    assert_eq!(tally["queries"]["flagged"], 1);
    assert_eq!(tally["queries"]["slow"], 0);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_slow_statement_gets_the_index_that_would_serve_it(
    app: Application,
) -> laravel::Result<()> {
    app.get("/setup").await.assert_ok();
    let _recording = laravel_observe::testing::record(&app).await?;

    app.get("/notes/of/taylor")
        .await
        .assert_ok()
        .assert_see("Note 4");
    app.get("/tasks/of/taylor")
        .await
        .assert_ok()
        .assert_see("Task 4");
    app.get("/search/Note")
        .await
        .assert_ok()
        .assert_see("6 notes");
    written(&app).await?;

    let found = json_of(&app, "/observe/api/slow-queries").await;
    assert_eq!(found["slow_ms"], 0);
    assert_eq!(found["summary"]["slow"], 3, "{found}");

    // The notes have an index on their owner, which serves the filter but not the order.
    let notes = statement(&found, &["from `notes`", "`owner` = ?", "order by"]);
    assert!(flags(notes).contains(&"slow"));
    let advice = &notes["advice"][0];
    assert_eq!(advice["verdict"], "suggest", "{notes}");
    assert_eq!(advice["table"], "notes");
    assert_eq!(
        advice["columns"],
        serde_json::json!(["owner", "created_at"])
    );
    assert_eq!(advice["roles"], serde_json::json!(["filter", "sort"]));
    assert_eq!(advice["extends"], "notes_owner_index");
    assert_eq!(advice["certain"], true);
    assert_eq!(advice["name"], "notes_owner_created_at_index");
    assert_eq!(
        unquoted(advice["sql"].as_str().unwrap_or_default()),
        "create index notes_owner_created_at_index on notes (owner, created_at)"
    );
    assert!(
        advice["migration"]
            .as_str()
            .is_some_and(|code| code.contains("alter(\"notes\"")
                && code.contains("table.index([\"owner\", \"created_at\"])")),
        "{advice}"
    );

    // The tasks have exactly that index already.
    let tasks = statement(&found, &["from `tasks`", "`owner` = ?"]);
    assert_eq!(tasks["advice"][0]["verdict"], "served", "{tasks}");
    assert_eq!(tasks["advice"][0]["index"], "tasks_owner_created_at_index");

    // A pattern match can't be served by an index.
    let search = statement(&found, &["from `notes`", "like"]);
    assert_eq!(search["advice"][0]["verdict"], "nothing", "{search}");
    assert_eq!(search["advice"][0]["why"], "only_unusable");

    // The one index that would help is listed once, with the statement it would serve.
    let indexes = rows(&found, "indexes");
    assert_eq!(indexes.len(), 1, "{found}");
    assert_eq!(indexes[0]["name"], "notes_owner_created_at_index");
    assert_eq!(indexes[0]["statements"][0]["id"], notes["id"]);
    assert_eq!(found["summary"]["indexes"], 1);

    // The index the migration snippet describes can be created, and is then what the
    // database reports for the table.
    let indexes = app
        .scope(async || {
            let connection = db::default_connection()?;

            connection
                .schema()
                .alter("notes", |table| {
                    table.index(["owner", "created_at"]);
                })
                .await?;

            connection.schema().indexes("notes").await
        })
        .await?;
    assert!(
        indexes.iter().any(|index| {
            index.name == "notes_owner_created_at_index" && index.columns == ["owner", "created_at"]
        }),
        "{indexes:?}"
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn functions_that_are_slow_or_keep_a_thread_are_found(
    app: Application,
) -> laravel::Result<()> {
    let _recording = laravel_observe::testing::record(&app).await?;

    for _ in 0..3 {
        app.get("/render")
            .await
            .assert_ok()
            .assert_see("3000 bytes");
        app.get("/crunch").await.assert_ok();
    }
    written(&app).await?;

    let found = json_of(&app, "/observe/api/functions").await;
    assert_eq!(found["slow_ms"], 20);
    assert_eq!(found["blocking_ms"], 10);
    assert_eq!(found["summary"]["functions"], 2);

    // The function that waits is slow, and was hardly ever on a thread.
    let waits = named(&found, "functions", "load_lines");
    assert_eq!(flags(waits), ["slow"], "{waits}");
    assert_eq!(waits["count"], 3);
    assert_eq!(waits["stalls"], 0);
    assert!(waits["p95"].as_u64() >= Some(30_000), "{waits}");
    assert!(waits["busy"].as_u64() < Some(30_000), "{waits}");
    assert_eq!(waits["callers"][0]["name"], "GET /render");
    assert_eq!(waits["module"], Value::Null);
    assert!(
        waits["location"]
            .as_str()
            .is_some_and(|place| place.contains("findings.rs:")),
        "{waits}"
    );

    // The function that computes kept the thread every time it ran.
    let blocks = named(&found, "functions", "render_pdf");
    assert_eq!(flags(blocks), ["slow", "blocking"], "{blocks}");
    assert_eq!(blocks["stalls"], 3);
    assert!(blocks["busy"].as_u64() >= Some(3 * 40_000), "{blocks}");
    assert!(blocks["own"].as_u64() >= Some(3 * 40_000), "{blocks}");

    // So did the handler that has no span around its own code.
    let handler = named(&found, "handlers", "GET /crunch");
    assert_eq!(handler["kind"], "request");
    assert!(flags(handler).contains(&"blocking"), "{handler}");
    assert_eq!(handler["stalls"], 3);
    assert!(handler["own_average"].as_u64() >= Some(40_000), "{handler}");

    // The route that calls the blocking function is not blamed for it: that function is
    // the finding, and the route's own code is quick.
    assert!(
        rows(&found, "handlers")
            .iter()
            .all(|row| row["name"] != "GET /render"),
        "{found}"
    );

    // Functions and handlers are searched together, by name, by place and by what stands out.
    for (query, functions, handlers) in [
        ("why: blocking", vec!["render_pdf"], vec!["GET /crunch"]),
        (
            "why: slow and not why: blocking",
            vec!["load_lines"],
            vec![],
        ),
        ("function: render_*", vec!["render_pdf"], vec![]),
        ("function: render?pdf", vec![], vec![]),
        ("function: /crunch", vec![], vec!["GET /crunch"]),
        ("kind: function", vec!["load_lines", "render_pdf"], vec![]),
        ("kind: request", vec![], vec!["GET /crunch"]),
        (
            "location: *findings.rs*",
            vec!["load_lines", "render_pdf"],
            vec![],
        ),
        (
            "blocked >= 3 and calls: 3",
            vec!["render_pdf"],
            vec!["GET /crunch"],
        ),
        (
            "p95 > 30ms and kind: function",
            vec!["load_lines", "render_pdf"],
            vec![],
        ),
        ("crunch", vec![], vec!["GET /crunch"]),
        ("nothing_like_it", vec![], vec![]),
    ] {
        let searched = json_of(
            &app,
            &format!("/observe/api/functions?q={}", encoded(query)),
        )
        .await;
        let names = |list: &str| -> Vec<String> {
            let mut names: Vec<String> = rows(&searched, list)
                .iter()
                .filter_map(|row| row["name"].as_str().map(str::to_owned))
                .collect();
            names.sort();
            names
        };

        assert_eq!(names("functions"), functions, "`{query}`");
        assert_eq!(names("handlers"), handlers, "`{query}`");
        assert_eq!(searched["summary"]["functions"], 2);
    }

    // A single run says where the thread was kept.
    let runs = json_of(&app, "/observe/api/entries?kind=request&order=slowest").await;
    let run = rows(&runs, "rows")
        .iter()
        .find(|row| row["name"] == "GET /render")
        .expect("a run of /render");
    let one = json_of(
        &app,
        &format!(
            "/observe/api/entries/{}",
            run["id"].as_str().expect("an id")
        ),
    )
    .await;
    let spans = rows(&one, "spans");
    let culprit = spans
        .iter()
        .find(|span| span["name"] == "render_pdf")
        .expect("the span of render_pdf");
    assert_eq!(one["stall_span"], culprit["id"], "{one}");
    assert!(one["stall"].as_u64() >= Some(40_000));
    assert!(one["busy"].as_u64() >= Some(40_000));
    assert!(one["busy"].as_u64() < one["duration"].as_u64());
    assert_eq!(one["blocking_ms"], 10);
    assert!(culprit["stall"].as_u64() >= Some(40_000));

    // The function's own page: its figures, and where it is called from.
    let id = blocks["id"].as_i64().expect("an id");
    let page = json_of(&app, &format!("/observe/api/operations/{id}")).await;
    assert_eq!(page["totals"]["stalls"], 3);
    assert_eq!(page["callers"][0]["name"], "GET /render");
    assert_eq!(page["callers"][0]["per_execution"], 1.0);

    // The tally counts functions and handlers together: two slow functions and the handler
    // whose own code is slow; one blocking function and the route whose own code blocks.
    let tally = json_of(&app, "/observe/api/findings").await;
    assert_eq!(tally["functions"]["slow"], 3, "{tally}");
    assert_eq!(tally["functions"]["blocking"], 2, "{tally}");

    Ok(())
}

#[laravel::test(app = with_defaults)]
async fn nothing_stands_out_in_an_application_that_does_nothing_unusual(
    app: Application,
) -> laravel::Result<()> {
    app.get("/setup").await.assert_ok();
    let _recording = laravel_observe::testing::record(&app).await?;

    // Before anything was recorded, the lists are empty and say so in their figures.
    let found = json_of(&app, "/observe/api/slow-queries").await;
    assert_eq!(found["summary"]["statements"], 0);
    assert_eq!(rows(&found, "rows").len(), 0);
    assert_eq!(rows(&found, "indexes").len(), 0);
    let found = json_of(&app, "/observe/api/functions").await;
    assert_eq!(rows(&found, "functions").len(), 0);
    assert_eq!(rows(&found, "handlers").len(), 0);

    app.get("/tasks/of/abigail").await.assert_ok();
    written(&app).await?;

    let found = json_of(&app, "/observe/api/slow-queries").await;
    assert_eq!(found["summary"]["statements"], 1);
    assert_eq!(rows(&found, "rows").len(), 0, "{found}");

    let tally = json_of(&app, "/observe/api/findings").await;
    assert_eq!(tally["queries"]["flagged"], 0);
    assert_eq!(tally["functions"]["flagged"], 0);

    Ok(())
}
