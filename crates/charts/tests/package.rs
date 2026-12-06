//! Charts inside a booted application: drawn by the view functions and by Rust, answered as
//! data for the charts that load it, kept harmless whatever the data holds, and scaffolded by
//! `make:chart`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::foundation::ApplicationBuilder;
use laravel::http::{Json, Next, Request, Response, middleware};
use laravel::routing::Params;
use laravel::testing::prelude::*;
use laravel::view::{self, View, data, view};
use laravel_charts::chartjs::{Chart, Dataset};
use laravel_charts::{
    ChartData, ChartProps, ChartUpdate, ChartsConfig, ChartsServiceProvider, Library, Raw,
    apexcharts, billboard, echarts, frappe, fusioncharts, highcharts, lightweightcharts,
};
use serde_json::{Value, json};

/// The chart most pages show.
fn sales() -> Chart {
    Chart::new()
        .id("sales")
        .title("Sales")
        .labels(["Jan", "Feb", "Mar"])
        .dataset(Dataset::new("Users", "line", [10, 20, 30]).color("#4f46e5"))
        .dataset(Dataset::new("Orders", "bar", [3, 8, 12]))
}

async fn dashboard() -> View {
    view(
        "dashboard",
        data! { title => "Dashboard", chart => sales() },
    )
}

async fn attributes() -> View {
    view(
        "attributes",
        data! { title => "Attributes", chart => sales(), label => "Sales \"per\" <month>" },
    )
}

async fn parts() -> View {
    view("parts", data! { title => "Parts", chart => sales() })
}

async fn rust() -> laravel::Result<View> {
    let chart = sales();

    Ok(view("rust", data! { title => "Rust", chart })
        .with_html("whole", chart.render()?)
        .with_html("element", chart.container()?)
        .with_html("script", chart.script()?))
}

/// One chart of every library, as the README shows them.
async fn libraries() -> laravel::Result<View> {
    let labels = ["Jan", "Feb", "Mar"];
    let charts: Vec<Value> = vec![
        serde_json::to_value(
            apexcharts::Chart::new()
                .id("with_apexcharts")
                .labels(labels)
                .dataset(apexcharts::Dataset::new("Users", "area", [1, 2, 3])),
        )?,
        serde_json::to_value(
            billboard::Chart::new()
                .id("with_billboard")
                .labels(labels)
                .dataset(billboard::Dataset::new("Users", "bar", [1, 2, 3])),
        )?,
        serde_json::to_value(
            Chart::new()
                .id("with_chartjs")
                .labels(labels)
                .dataset(Dataset::new("Users", "line", [1, 2, 3])),
        )?,
        serde_json::to_value(
            echarts::Chart::new()
                .id("with_echarts")
                .labels(labels)
                .dataset(echarts::Dataset::new("Users", "line", [1, 2, 3])),
        )?,
        serde_json::to_value(
            frappe::Chart::new()
                .id("with_frappe")
                .labels(labels)
                .dataset(frappe::Dataset::new("Users", "bar", [1, 2, 3])),
        )?,
        serde_json::to_value(
            fusioncharts::Chart::new()
                .id("with_fusioncharts")
                .labels(labels)
                .dataset(fusioncharts::Dataset::new("Users", "column2d", [1, 2, 3])),
        )?,
        serde_json::to_value(
            highcharts::Chart::new()
                .id("with_highcharts")
                .labels(labels)
                .dataset(highcharts::Dataset::new("Users", "column", [1, 2, 3])),
        )?,
        serde_json::to_value(
            lightweightcharts::Chart::new()
                .id("with_lightweightcharts")
                .labels(["2026-01-05", "2026-01-06", "2026-01-07"])
                .dataset(lightweightcharts::Dataset::new("Users", "line", [1, 2, 3])),
        )?,
    ];

    Ok(view("charts", data! { title => "Libraries", charts }))
}

const SCRIPT_END: &str = "</script><script>alert('label')</script>";
const MARKUP: &str = "\"><img src=x onerror=\"alert('label')\">";
const QUOTES: &str = "'; alert('label'); '";
const COMMENT: &str = "<!-- <script> \u{2028}";

/// Labels, names, options and settings that try to leave the script and the markup.
async fn hostile() -> View {
    let chart = Chart::new()
        .id("hostile")
        .title(SCRIPT_END)
        .height("300px;background:url(javascript:alert('height'))")
        .width("100%\"><script>alert('width')</script>")
        .loader_color("red\" onload=\"alert('color')")
        .labels([SCRIPT_END, MARKUP, QUOTES, COMMENT])
        .dataset(Dataset::new(SCRIPT_END, "bar", [1, 2, 3, 4]).background_color(MARKUP))
        .options(json!({
            "onClick": { "$js": "alert('forged')", "$seal": "0".repeat(64) },
            MARKUP: QUOTES,
        }))
        .load("/data/sales?q=</script><script>alert('url')</script>")
        .script_attribute("data-note", "\"><script>alert('attribute')</script>");

    view("dashboard", data! { title => "Hostile", chart })
}

/// A chart that fetches its data.
async fn loaded() -> View {
    let chart = Chart::new().id("loaded").title("Sales").load("/data/sales");

    view("dashboard", data! { title => "Loaded", chart })
}

async fn sales_data() -> laravel::Result<ChartData> {
    Ok(sales().data()?)
}

async fn sales_update() -> laravel::Result<ChartUpdate> {
    Ok(sales().update()?)
}

async fn sales_props() -> laravel::Result<Json<ChartProps>> {
    Ok(Json(sales().props()?))
}

/// A callback, given to the view as data like any other chart.
async fn callback() -> View {
    let chart = sales().option(
        "plugins.tooltip.callbacks.label",
        Raw::new("(item) => item.formattedValue + ' orders' // per month"),
    );

    view("dashboard", data! { title => "Callback", chart })
}

/// What a chart that can't be drawn does to its page.
async fn broken(Params(what): Params<String>) -> View {
    let chart = match what.as_str() {
        "empty" => Chart::new().id("empty"),
        "id" => sales().id("not an id"),
        "options" => sales().options(json!(["not", "an", "object"])),
        _ => sales().option("onClick", Raw::new("() => '</script>'")),
    };

    view("dashboard", data! { title => "Broken", chart })
}

async fn wrong(Params(what): Params<String>) -> View {
    view("wrong", data! { title => "Wrong", what, chart => sales() })
}

/// A policy that allows only the scripts and styles that carry the nonce of the request.
#[middleware]
async fn content_security_policy(request: Request, next: Next) -> Response {
    view::use_csp_nonce("n0nce-of-this-request");

    next.run(request).await.with_header(
        "content-security-policy",
        "script-src 'nonce-n0nce-of-this-request' 'strict-dynamic'; style-src 'nonce-n0nce-of-this-request'",
    )
}

async fn own_nonce() -> View {
    let chart = sales().script_attribute("nonce", "the-charts-own");

    view("dashboard", data! { title => "Own nonce", chart })
}

fn configure_in(directory: &str) -> ApplicationBuilder {
    Application::configure()
        .for_testing(directory)
        .with_providers(|providers| {
            providers.add(ChartsServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/dashboard", dashboard);
                route.get("/attributes", attributes);
                route.get("/parts", parts);
                route.get("/rust", rust);
                route.get("/libraries", libraries);
                route.get("/hostile", hostile);
                route.get("/loaded", loaded);
                route.get("/data/sales", sales_data);
                route.get("/data/sales/update", sales_update);
                route.get("/data/sales/props", sales_props);
                route.get("/callback", callback);
                route.get("/broken/{what}", broken);
                route.get("/wrong/{what}", wrong);
                route.middleware(content_security_policy).group(|route| {
                    route.get("/strict", dashboard);
                    route.get("/strict/parts", parts);
                    route.get("/strict/rust", rust);
                    route.get("/strict/own", own_nonce);
                });
            });
        })
}

fn configure() -> ApplicationBuilder {
    configure_in(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
}

fn create() -> Application {
    configure().create()
}

/// An empty directory for an application that `make:chart` writes into.
fn base_path(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "charts-{}-{name}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(path.join("src")).unwrap();

    path
}

/// The text between two markers of a page.
fn between<'a>(html: &'a str, start: &str, end: &str) -> &'a str {
    let from = html
        .find(start)
        .unwrap_or_else(|| panic!("`{start}` is not in the page"))
        + start.len();
    let to = html[from..]
        .find(end)
        .unwrap_or_else(|| panic!("`{end}` is not after `{start}`"));

    &html[from..from + to]
}

#[laravel::test(app = create)]
async fn a_chart_given_to_a_view_is_drawn_by_render_chart(app: Application) {
    let page = app.get("/dashboard").await;
    // What the README tells an application's own tests to look for.
    page.assert_ok()
        .assert_see_html(r#"data-chart="chartjs""#)
        .assert_see_html(r#""labels":["Jan","Feb","Mar"]"#);
    let html = page.text();

    // The element, with the chart's id, library, size and spinner.
    assert!(html.contains(concat!(
        r#"<div data-charts><div id="sales" class="laravel-chart" data-chart="chartjs" data-chart-state="loading" "#,
        r#"style="position:relative;height:400px"><div data-chart-loader style="position:absolute;inset:0;display:flex;"#,
        r#"align-items:center;justify-content:center"><svg width="38" height="38""#,
    )));

    // One script: what every chart shares, the adapter of the library, then the chart.
    let script = between(&html, "</svg></div></div><script>\n", "\n</script></div>");
    assert!(script.starts_with(
        "(function (window, document) {\n'use strict';\nif (window.LaravelCharts) {\nreturn;\n}"
    ));
    assert!(script.contains(
        "\nLaravelCharts.adapters.chartjs||LaravelCharts.adapter(\"chartjs\",{\nname: 'Chart.js',"
    ));
    assert!(script.ends_with(concat!(
        r##"LaravelCharts.mount(function(){return {"id":"sales","library":"chartjs","type":null,"##,
        r##""labels":["Jan","Feb","Mar"],"datasets":["##,
        r##"{"borderWidth":2,"borderColor":"#4f46e5","data":[10,20,30],"label":"Users","type":"line"},"##,
        r##"{"borderWidth":2,"data":[3,8,12],"label":"Orders","type":"bar"}],"##,
        r##""options":{"maintainAspectRatio":false,"scales":{"y":{"beginAtZero":true}},"##,
        r##""plugins":{"title":{"display":true,"text":"Sales","color":"#666","##,
        r##""font":{"family":"\u0027Helvetica Neue\u0027, \u0027Helvetica\u0027, \u0027Arial\u0027, sans-serif","size":14,"weight":"bold"}}}},"##,
        r##""extra":{},"url":null};});"##,
    )), "{script}");

    // Without a Content Security Policy there is no nonce and no <style>.
    assert!(!html.contains("nonce="));
    assert!(!html.contains("<style"));

    // The chart sits where the view printed it, after the library the layout loads.
    assert!(html.find("/js/chart.umd.min.js").unwrap() < html.find("<h1>Dashboard</h1>").unwrap());
    assert!(html.find("<h1>Dashboard</h1>").unwrap() < html.find("data-charts").unwrap());
    assert_eq!(html.matches("LaravelCharts.mount(").count(), 1);
}

#[laravel::test(app = create)]
async fn the_wrapper_takes_classes_and_attributes(app: Application) {
    let html = app.get("/attributes").await.assert_ok().text();

    assert!(html.contains(concat!(
        r#"<section id="classes"><div data-charts class="rounded border p-4" "#,
        r#"aria-label="Sales &quot;per&quot; &lt;month&gt;" data-turbo-permanent tabindex="0"><div id="sales""#,
    )), "{}", between(&html, r#"<section id="classes">"#, "<div id"));
    assert!(
        html.contains(
            r#"<section id="list"><div data-charts class="card card--wide extra" x-show="open" @click="pick()"><div id="sales""#
        ),
        "{}",
        between(&html, r#"<section id="list">"#, "<div id")
    );
    // `false` leaves an attribute out.
    assert!(!between(&html, r#"<section id="classes">"#, "<div id").contains("hidden"));
}

#[laravel::test(app = create)]
async fn the_element_and_the_script_can_be_printed_apart(app: Application) {
    let html = app.get("/parts").await.assert_ok().text();

    assert!(html.contains(
        r#"<div class="grid"><div id="sales" class="laravel-chart" data-chart="chartjs""#
    ));
    assert!(html.contains("</svg></div></div></div>\n<p>Between the element and its script.</p>\n<script>\n(function (window, document) {"));
    assert!(!html.contains("data-charts"));
    assert_eq!(html.matches(r#"id="sales""#).count(), 1);
    assert_eq!(html.matches("LaravelCharts.mount(").count(), 1);
}

#[laravel::test(app = create)]
async fn rust_and_the_view_functions_print_the_same_chart(app: Application) {
    let html = app.get("/rust").await.assert_ok().text();
    let chart = sales();
    let whole = chart.render().unwrap().into_string();

    assert_eq!(
        between(&html, r#"<section id="whole">"#, "</section>"),
        whole
    );
    assert_eq!(
        between(&html, r#"<section id="element">"#, "</section>"),
        chart.container().unwrap().as_str()
    );
    assert_eq!(
        between(&html, r#"<section id="script">"#, "</section>"),
        chart.script().unwrap().as_str()
    );

    // A chart that went through the data of the view comes out exactly as Rust prints it.
    assert_eq!(
        between(&html, r#"<section id="view">"#, "</section>"),
        whole
    );
}

#[laravel::test(app = create)]
async fn every_library_brings_its_own_adapter(app: Application) {
    let html = app.get("/libraries").await.assert_ok().text();

    assert_eq!(html.matches("<div data-charts>").count(), 8);
    assert_eq!(html.matches("LaravelCharts.mount(").count(), 8);

    for library in Library::ALL {
        let key = library.key();
        let section = between(&html, &format!(r#"<div id="with_{key}""#), "</section>");

        assert!(
            section.starts_with(&format!(r#" class="laravel-chart" data-chart="{key}""#)),
            "{key}"
        );
        assert!(
            section.contains(&format!(
                "LaravelCharts.adapters.{key}||LaravelCharts.adapter(\"{key}\",{{\nname: '{}',",
                library.name()
            )),
            "{key}"
        );
        assert!(
            section.contains(&format!(
                r#"LaravelCharts.mount(function(){{return {{"id":"with_{key}","library":"{key}","#
            )),
            "{key}"
        );
        // No other adapter is printed with the chart.
        assert_eq!(
            section.matches("LaravelCharts.adapter(").count(),
            1,
            "{key}"
        );
    }

    // The datasets are in the format of each library.
    for expected in [
        r#""datasets":[{"data":[1,2,3],"name":"Users","type":"area"}],"options":{"chart":{"type":"line","height":"100%","width":"100%"},"xaxis":{"categories":["Jan","Feb","Mar"]}}"#,
        r#""datasets":[{"columns":[["Users",1,2,3]],"type":"bar"}],"options":{"axis":{"x":{"type":"category","categories":["Jan","Feb","Mar"]}}}"#,
        r#""datasets":[{"borderWidth":2,"data":[1,2,3],"label":"Users","type":"line"}]"#,
        r#""datasets":[{"data":[1,2,3],"name":"Users","type":"line"}],"options":{"legend":{"show":true},"tooltip":{"show":true},"xAxis":{"show":true,"data":["Jan","Feb","Mar"]},"yAxis":{"show":true}},"extra":{"theme":"default"}"#,
        r##""datasets":[{"values":[1,2,3],"name":"Users","chartType":"bar"}],"options":{"barOptions":{"spaceRatio":0.75},"colors":["#E3342F"]},"extra":{"special":["pie","percentage"]}"##,
        r#""datasets":[{"data":[{"value":1},{"value":2},{"value":3}],"seriesName":"Users","renderAs":"column2d"}]"#,
        r#""datasets":[{"data":[1,2,3],"name":"Users","type":"column"}],"options":{"credits":{"enabled":false},"title":{"text":null},"xAxis":{"categories":["Jan","Feb","Mar"]}}"#,
        r#""datasets":[{"type":"line","name":"Users","options":{},"data":[{"time":"2026-01-05","value":1},{"time":"2026-01-06","value":2},{"time":"2026-01-07","value":3}]}],"options":{"autoSize":true,"layout":{"attributionLogo":true}}"#,
    ] {
        assert!(html.contains(expected), "{expected}");
    }

    // No library is loaded from another host by the package.
    assert!(!html.contains("http://") && !html.contains("https://") && !html.contains("src=\"//"));
}

#[laravel::test(app = create)]
async fn nothing_in_the_data_can_leave_the_script_or_the_markup(app: Application) {
    let html = app.get("/hostile").await.assert_ok().text();
    let chart = between(&html, "<div data-charts>", "</div>\n</main>");

    // The page has the tags it should have and no others: the layout's script and the chart's.
    assert_eq!(html.matches("<script").count(), 2);
    assert_eq!(html.matches("</script>").count(), 2);
    assert_eq!(html.matches("<img").count(), 0);
    assert_eq!(chart.matches("<!--").count(), 0);
    assert!(!chart.contains("alert('label')"));
    assert!(!chart.contains('\u{2028}'));

    // Labels, names and options are strings of the script, with what could end them escaped.
    for escaped in [
        r#""labels":["\u003C/script\u003E\u003Cscript\u003Ealert(\u0027label\u0027)\u003C/script\u003E","#,
        r#""\u0022\u003E\u003Cimg src=x onerror=\u0022alert(\u0027label\u0027)\u0022\u003E","#,
        r#""\u0027; alert(\u0027label\u0027); \u0027","#,
        r#""\u003C!-- \u003Cscript\u003E \u2028"]"#,
        r#""backgroundColor":"\u0022\u003E\u003Cimg src=x onerror=\u0022alert(\u0027label\u0027)\u0022\u003E""#,
        r#""label":"\u003C/script\u003E\u003Cscript\u003Ealert(\u0027label\u0027)\u003C/script\u003E""#,
        r#""text":"\u003C/script\u003E\u003Cscript\u003Ealert(\u0027label\u0027)\u003C/script\u003E""#,
        r#""\u0022\u003E\u003Cimg src=x onerror=\u0022alert(\u0027label\u0027)\u0022\u003E":"\u0027; alert(\u0027label\u0027); \u0027""#,
        r#""url":"/data/sales?q=\u003C/script\u003E\u003Cscript\u003Ealert(\u0027url\u0027)\u003C/script\u003E""#,
        // An object that looks like raw JavaScript, without the seal of this application, is data.
        r#""onClick":{"$js":"alert(\u0027forged\u0027)","$seal":"0000"#,
    ] {
        assert!(chart.contains(escaped), "{escaped}");
    }

    // Sizes and colors lose what could end their attribute, and attributes are escaped.
    assert!(chart.starts_with(concat!(
        r#"<div id="hostile" class="laravel-chart" data-chart="chartjs" data-chart-state="loading" "#,
        r#"style="position:relative;height:300pxbackgroundurl(javascriptalert(height));width:100%scriptalert(width)/script">"#,
    )), "{}", &chart[..300]);
    assert!(chart.contains(r#"stroke="red onloadalert(color)""#));
    assert!(chart.contains(
        r#"<script data-note="&quot;&gt;&lt;script&gt;alert(&#39;attribute&#39;)&lt;/script&gt;">"#
    ));
}

#[laravel::test(app = create)]
async fn a_chart_can_load_its_data_from_an_endpoint(app: Application) {
    // The page is sent without datasets and with the URL to fetch them from.
    let html = app.get("/loaded").await.assert_ok().text();
    assert!(
        html.contains(
            r#""id":"loaded","library":"chartjs","type":null,"labels":[],"datasets":[],"#
        )
    );
    assert!(html.contains(r#""extra":{},"url":"/data/sales"};});"#));

    // The endpoint answers with the labels and the datasets in the format of the library.
    let answer = app.get("/data/sales").await;
    answer
        .assert_ok()
        .assert_header_contains("content-type", "application/json")
        .assert_exact_json(json!({
            "labels": ["Jan", "Feb", "Mar"],
            "datasets": [
                { "borderWidth": 2, "borderColor": "#4f46e5", "data": [10, 20, 30], "label": "Users", "type": "line" },
                { "borderWidth": 2, "data": [3, 8, 12], "label": "Orders", "type": "bar" },
            ],
        }));

    app.get("/data/sales")
        .await
        .assert_json_path("labels", json!(["Jan", "Feb", "Mar"]))
        .assert_json_path("datasets.0.label", "Users")
        .assert_json_path("datasets.0.data", json!([10, 20, 30]));

    // An update names the chart it is for.
    app.get("/data/sales/update")
        .await
        .assert_ok()
        .assert_json_path("id", "sales")
        .assert_json_path("labels", json!(["Jan", "Feb", "Mar"]))
        .assert_json_count_at("datasets", 2);

    // The properties for a front-end component hold the whole chart.
    app.get("/data/sales/props")
        .await
        .assert_ok()
        .assert_json_path("library", "chartjs")
        .assert_json_path("type", "line")
        .assert_json_path("id", "sales")
        .assert_json_path("height", "400px")
        .assert_json_path("options.plugins.title.text", "Sales")
        .assert_json_path("datasets.1.label", "Orders");
}

#[laravel::test(app = create)]
async fn a_callback_survives_the_data_of_the_view_as_code(app: Application) {
    let html = app.get("/callback").await.assert_ok().text();

    assert!(html.contains(
        "\"callbacks\":{\"label\":(item) => item.formattedValue + ' orders' // per month\n}"
    ));
    // The seal that marked it as code never reaches the page.
    assert!(!html.contains("$seal"));
    assert!(!html.contains("$js"));
}

#[laravel::test(app = create)]
async fn the_nonce_of_the_request_is_put_on_the_script_and_the_styles(app: Application) {
    let page = app.get("/strict").await;
    page.assert_ok()
        .assert_header_contains("content-security-policy", "'nonce-n0nce-of-this-request'");
    let html = page.text();

    // An inline style attribute would be refused by the policy, so the styles are in a <style>.
    assert!(html.contains(concat!(
        r#"<div id="sales" class="laravel-chart" data-chart="chartjs" data-chart-state="loading">"#,
        r#"<style nonce="n0nce-of-this-request">#sales{position:relative;height:400px}"#,
        r#"#sales>[data-chart-loader]{position:absolute;inset:0;display:flex;align-items:center;justify-content:center}</style>"#,
        r#"<div data-chart-loader><svg "#,
    )));
    assert!(html.contains(
        "</svg></div></div><script nonce=\"n0nce-of-this-request\">\n(function (window, document) {"
    ));
    assert!(!html.contains("style=\""));

    // The same holds for the parts printed apart, and for a chart rendered in Rust.
    for path in ["/strict/parts", "/strict/rust"] {
        let html = app.get(path).await.assert_ok().text();

        assert!(
            html.contains(
                r#"<style nonce="n0nce-of-this-request">#sales{position:relative;height:400px}"#
            ),
            "{path}"
        );
        assert!(
            html.contains(r#"<script nonce="n0nce-of-this-request">"#),
            "{path}"
        );
        assert!(!html.contains("style=\""), "{path}");
        assert_eq!(
            html.matches("<script").count(),
            html.matches("<script nonce=\"").count() + html.matches("<script src=").count(),
            "{path}"
        );
    }

    // A nonce given to the chart itself wins over the request's.
    let html = app.get("/strict/own").await.assert_ok().text();
    assert!(html.contains(r#"<style nonce="the-charts-own">"#));
    assert!(html.contains(r#"<script nonce="the-charts-own">"#));
    assert_eq!(html.matches("n0nce-of-this-request").count(), 1);
}

#[laravel::test(app = create)]
async fn a_chart_that_cannot_be_drawn_fails_its_page(app: Application) {
    for what in ["empty", "id", "options", "raw"] {
        app.get(format!("/broken/{what}")).await.assert_status(500);
    }

    for what in ["text", "map", "attribute", "value", "container", "script"] {
        app.get(format!("/wrong/{what}")).await.assert_status(500);
    }

    // The same view is fine when it is asked for nothing wrong.
    app.get("/wrong/nothing").await.assert_ok();
}

#[laravel::test]
async fn make_chart_writes_a_module_for_the_library() {
    let base = base_path("make");
    let app = configure_in(base.to_str().unwrap()).create();

    let output = app.command("make:chart SalesChart highcharts").await;
    output
        .assert_successful()
        .assert_output_contains("[Charts] Creating chart...")
        .assert_error_output_contains(
            "[Charts] Chart created! - Location: src/charts/sales_chart.rs",
        )
        .assert_output_contains("Add `pub mod charts;` to src/lib.rs to use it.");

    let module = fs::read_to_string(base.join("src/charts/sales_chart.rs")).unwrap();
    assert!(module.starts_with("//! The `sales_chart` chart, drawn with Highcharts.\n\nuse laravel_charts::highcharts::Chart;\n"));
    assert!(module.ends_with(
        "#[must_use]\npub fn sales_chart() -> Chart {\n    Chart::new().id(\"sales_chart\")\n}\n"
    ));
    assert!(
        module.contains("///     .dataset(Dataset::new(\"Users\", \"column\", [10, 20, 30]));")
    );
    assert_eq!(
        fs::read_to_string(base.join("src/charts/mod.rs")).unwrap(),
        "//! The application's charts.\n\npub mod sales_chart;\n"
    );

    // A second chart is added to the same module, and the library can be written in any case.
    fs::write(base.join("src/lib.rs"), "mod app;\npub mod charts;\n").unwrap();
    let output = app.command("make:chart latest_users ECharts").await;
    output
        .assert_successful()
        .assert_error_output_contains("Location: src/charts/latest_users.rs")
        .assert_output_missing("Add `pub mod charts;`");

    assert!(
        fs::read_to_string(base.join("src/charts/latest_users.rs"))
            .unwrap()
            .contains("use laravel_charts::echarts::Chart;")
    );
    assert_eq!(
        fs::read_to_string(base.join("src/charts/mod.rs")).unwrap(),
        "//! The application's charts.\n\npub mod sales_chart;\npub mod latest_users;\n"
    );

    // An existing chart is kept unless it is forced.
    fs::write(base.join("src/charts/sales_chart.rs"), "// mine\n").unwrap();
    let output = app.command("make:chart SalesChart frappe").await;
    output.assert_failed();
    assert!(
        output
            .error_output()
            .contains("src/charts/sales_chart.rs already exists. Pass --force to replace it.")
    );
    assert_eq!(
        fs::read_to_string(base.join("src/charts/sales_chart.rs")).unwrap(),
        "// mine\n"
    );

    app.command("make:chart SalesChart frappe --force")
        .await
        .assert_successful();
    assert!(
        fs::read_to_string(base.join("src/charts/sales_chart.rs"))
            .unwrap()
            .contains("use laravel_charts::frappe::Chart;")
    );
    assert_eq!(
        fs::read_to_string(base.join("src/charts/mod.rs"))
            .unwrap()
            .matches("pub mod sales_chart;")
            .count(),
        1
    );

    let _ = fs::remove_dir_all(&base);
}

#[laravel::test]
async fn make_chart_refuses_what_it_cannot_make() {
    let base = base_path("refuse");
    let app = configure_in(base.to_str().unwrap()).create();

    let output = app.command("make:chart SalesChart c3").await;
    output
        .assert_failed()
        .assert_output_contains("[Charts] Creating chart...");
    assert!(output.error_output().contains(
        "Unknown library \"c3\". Available libraries: apexcharts, billboard, chartjs, echarts, frappe, fusioncharts, \
         highcharts, lightweightcharts."
    ));

    for name in ["9lives", "sales-chart", "../escape", "mod"] {
        let output = app.command_args(["make:chart", name]).await;

        output.assert_failed();
        assert!(
            output
                .error_output()
                .contains(&format!("`{name}` is not a valid chart name")),
            "{name}"
        );
    }

    assert!(!base.join("src/charts").exists());
    assert!(!base.parent().unwrap().join("escape.rs").exists());

    let _ = fs::remove_dir_all(&base);
}

#[laravel::test]
async fn the_default_library_comes_from_the_settings() {
    // Chart.js unless something else is set.
    let base = base_path("default");
    let app = configure_in(base.to_str().unwrap()).create();
    app.command("make:chart Visits").await.assert_successful();
    assert!(
        fs::read_to_string(base.join("src/charts/visits.rs"))
            .unwrap()
            .contains("use laravel_charts::chartjs::Chart;")
    );
    let _ = fs::remove_dir_all(&base);

    // From the environment.
    let base = base_path("environment");
    let app = configure_in(base.to_str().unwrap())
        .with_env("CHARTS_DEFAULT_LIBRARY", " ApexCharts ")
        .create();
    app.command("make:chart Visits").await.assert_successful();
    assert!(
        fs::read_to_string(base.join("src/charts/visits.rs"))
            .unwrap()
            .contains("use laravel_charts::apexcharts::Chart;")
    );
    let _ = fs::remove_dir_all(&base);

    // From the application's own configuration, which is read last.
    let base = base_path("configured");
    let app = configure_in(base.to_str().unwrap())
        .with_env("CHARTS_DEFAULT_LIBRARY", "apexcharts")
        .with_config(|config, _| {
            config.section_mut::<ChartsConfig>().default_library =
                Library::LightweightCharts.key().to_owned();
        })
        .create();
    app.command("make:chart Visits").await.assert_successful();
    let module = fs::read_to_string(base.join("src/charts/visits.rs")).unwrap();
    assert!(module.contains("use laravel_charts::lightweightcharts::Chart;"));
    assert!(module.contains(r#"///     .labels(["2026-01-05", "2026-01-06", "2026-01-07"])"#));
    let _ = fs::remove_dir_all(&base);
}

#[laravel::test]
async fn a_default_library_that_does_not_exist_stops_the_application_from_booting() {
    let app = configure()
        .with_env("CHARTS_DEFAULT_LIBRARY", "c3")
        .create();
    let error = app.boot().await.unwrap_err().to_string();

    assert!(
        error.contains("Unknown library \"c3\". Available libraries: apexcharts,"),
        "{error}"
    );
}
