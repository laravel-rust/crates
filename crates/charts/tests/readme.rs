//! What the README prints, checked against what the package does: the application of
//! "Loading data from an endpoint" with the tests of "Testing your application" as they are
//! printed, the JSON the README shows, and the output of `make:chart`.

use std::fs;
use std::path::Path;

use laravel::testing::prelude::*;
use laravel::view::{View, data, view};
use laravel_charts::chartjs::{Chart, Dataset};
use laravel_charts::{
    ChartData, ChartProps, ChartUpdate, ChartsServiceProvider, Error, highcharts,
};
use serde_json::{Value, json};

const README: &str = include_str!("../README.md");

/// The text of the fenced blocks of one language under a heading of the README.
fn blocks(heading: &str, language: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut in_section = false;
    let mut block: Option<Vec<&str>> = None;

    for line in README.lines() {
        if let Some(lines) = block.as_mut() {
            if line.starts_with("```") {
                found.push(lines.join("\n"));
                block = None;
            } else {
                lines.push(line);
            }
        } else if line.starts_with('#') {
            in_section = line.trim_start_matches('#').trim() == heading;
        } else if in_section && line.trim_end() == format!("```{language}") {
            block = Some(Vec::new());
        }
    }

    assert!(
        !found.is_empty(),
        "the README has no `{language}` block under `{heading}`"
    );
    found
}

// README, Loading data from an endpoint.

/// The page: a chart with a URL, and no datasets of its own.
pub async fn dashboard() -> View {
    let chart = Chart::new()
        .id("sales")
        .title("Sales")
        .load("/charts/sales");

    view("dashboard", data! { chart })
}

/// The endpoint: a chart of the same library, answered as its data.
pub async fn sales() -> laravel::Result<ChartData> {
    let chart = Chart::new()
        .labels(["Jan", "Feb", "Mar"])
        .dataset(Dataset::new("Users", "line", [10, 20, 30]));

    Ok(chart.data()?)
}

fn create() -> Application {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_providers(|providers| {
            providers.add(ChartsServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/dashboard", dashboard);
                route.get("/charts/sales", sales);
            });
        })
        .create()
}

// README, Testing your application.

#[laravel::test(app = create)]
async fn the_dashboard_shows_the_sales_chart(app: Application) {
    app.get("/dashboard")
        .await
        .assert_ok()
        .assert_see_html(r#"<div id="sales" class="laravel-chart" data-chart="chartjs""#)
        .assert_see_html(r#""url":"/charts/sales""#);
}

#[laravel::test(app = create)]
async fn the_sales_endpoint_answers_with_the_datasets(app: Application) {
    app.get("/charts/sales")
        .await
        .assert_ok()
        .assert_json_path("labels", json!(["Jan", "Feb", "Mar"]))
        .assert_json_path("datasets.0.label", "Users")
        .assert_json_path("datasets.0.data", json!([10, 20, 30]));
}

/// The handlers and tests above are the ones the README prints.
#[test]
fn the_readme_prints_the_application_these_tests_run() {
    let handlers = &blocks("Loading data from an endpoint", "rust,no_run")[0];
    for line in [
        "pub async fn dashboard() -> View {",
        r#"    let chart = Chart::new().id("sales").title("Sales").load("/charts/sales");"#,
        r#"    view("dashboard", data! { chart })"#,
        "pub async fn sales() -> laravel::Result<ChartData> {",
        r#"        .labels(["Jan", "Feb", "Mar"])"#,
        r#"        .dataset(Dataset::new("Users", "line", [10, 20, 30]));"#,
        "    Ok(chart.data()?)",
    ] {
        assert!(handlers.lines().any(|printed| printed == line), "{line}");
    }

    let routes = &blocks("Loading data from an endpoint", "rust,ignore")[0];
    assert_eq!(
        routes,
        "route.get(\"/dashboard\", dashboard);\nroute.get(\"/charts/sales\", sales);"
    );

    let tests = blocks("Testing your application", "rust,ignore");
    assert_eq!(tests.len(), 2);
    for line in [
        r#"    app.get("/dashboard")"#,
        r##"        .assert_see_html(r#"<div id="sales" class="laravel-chart" data-chart="chartjs""#)"##,
        r##"        .assert_see_html(r#""url":"/charts/sales""#);"##,
    ] {
        assert!(tests[0].lines().any(|printed| printed == line), "{line}");
    }
    for line in [
        r#"    app.get("/charts/sales")"#,
        r#"        .assert_json_path("labels", json!(["Jan", "Feb", "Mar"]))"#,
        r#"        .assert_json_path("datasets.0.label", "Users")"#,
        r#"        .assert_json_path("datasets.0.data", json!([10, 20, 30]));"#,
    ] {
        assert!(tests[1].lines().any(|printed| printed == line), "{line}");
    }
}

/// The JSON the README shows is the JSON the package sends.
#[laravel::test(app = create)]
async fn the_json_in_the_readme_is_what_is_sent(app: Application) {
    // The answer of the endpoint.
    let printed = &blocks("Loading data from an endpoint", "json")[0];
    assert_eq!(&app.get("/charts/sales").await.assert_ok().text(), printed);

    // An update, built as the README builds it.
    fn sales_update() -> Result<ChartUpdate, Error> {
        Chart::new()
            .id("sales")
            .labels(["Jan", "Feb"])
            .dataset(Dataset::new("Users", "line", [12, 31]))
            .update()
    }
    let printed = &blocks("Updating a chart on the page", "json")[0];
    assert_eq!(
        &serde_json::to_string(&sales_update().unwrap()).unwrap(),
        printed
    );

    // The properties for a front-end component.
    fn revenue() -> Result<ChartProps, Error> {
        highcharts::Chart::new()
            .id("revenue")
            .labels(["Q1", "Q2"])
            .dataset(highcharts::Dataset::new("2026", "column", [47_300, 58_100]))
            .props()
    }
    let printed: Value = serde_json::from_str(&blocks("Front-end components", "json")[0]).unwrap();
    assert_eq!(serde_json::to_value(revenue().unwrap()).unwrap(), printed);
}

/// The label the README names under "What is escaped" arrives the way it says.
#[test]
fn the_escaped_label_in_the_readme_is_what_is_printed() {
    let sentence = README
        .lines()
        .find(|line| line.contains("arrives in the page as"))
        .expect("the README says how a label arrives in the page");
    let label = sentence
        .split("A label of `")
        .nth(1)
        .and_then(|rest| rest.split('`').next())
        .expect("the README names the label");
    let printed = sentence
        .split("arrives in the page as `")
        .nth(1)
        .and_then(|rest| rest.split('`').next())
        .expect("the README shows the label as it is printed");

    let script = Chart::new()
        .labels([label])
        .dataset(Dataset::new("Users", "line", [1]))
        .script()
        .unwrap()
        .into_string();

    assert_eq!(label, "</script><script>alert(1)</script>");
    assert!(
        script.contains(&format!(r#""labels":[{printed}]"#)),
        "{printed}"
    );
}

/// `make:chart` prints what the README shows, the first time it is run in an application.
#[laravel::test]
async fn make_chart_prints_what_the_readme_shows() {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("charts-readme-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("src")).unwrap();

    let command = &blocks("Scaffolding a chart", "shell")[0];
    let command = command
        .strip_prefix("laravel ")
        .expect("the README runs the command with `laravel`");
    let printed = &blocks("Scaffolding a chart", "text")[0];
    let printed: Vec<&str> = printed.lines().collect();
    assert_eq!(printed.len(), 3);

    let app = Application::configure()
        .for_testing(base.to_str().unwrap())
        .with_providers(|providers| {
            providers.add(ChartsServiceProvider);
        })
        .create();
    let output = app.command(command).await;

    output
        .assert_successful()
        .assert_output_contains(printed[0])
        .assert_error_output_contains(printed[1])
        .assert_output_contains(printed[2]);
    assert!(base.join("src/charts/sales_chart.rs").is_file());

    let _ = fs::remove_dir_all(&base);
}
