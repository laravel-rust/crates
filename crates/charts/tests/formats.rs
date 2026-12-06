//! What a chart turns into for each library: the datasets and options that library expects,
//! and what the builder reports when it can't make them.

use laravel_charts::{
    Error, Library, Raw, apexcharts, billboard, chartjs, echarts, frappe, fusioncharts, highcharts,
    lightweightcharts,
};
use serde_json::{Value, json};

const FONT: &str = "'Helvetica Neue', 'Helvetica', 'Arial', sans-serif";

fn props(chart: &impl Props) -> Value {
    chart.props()
}

/// The properties of a chart of any library, as JSON.
trait Props {
    fn props(&self) -> Value;
}

impl<A: laravel_charts::Adapter> Props for laravel_charts::Chart<A> {
    fn props(&self) -> Value {
        serde_json::to_value(
            laravel_charts::Chart::props(self).expect("the chart has no raw JavaScript"),
        )
        .unwrap()
    }
}

#[test]
fn chartjs_gets_its_datasets_with_labels_and_types() {
    let chart = chartjs::Chart::new()
        .id("c")
        .labels(["A", "B", "C"])
        .dataset(
            chartjs::Dataset::new("Users", "line", [1, 2])
                .color("#111")
                .fill(false)
                .line_tension(0.4)
                .dashed([5, 2])
                .label("People"),
        )
        .dataset(
            chartjs::Dataset::new("Orders", "bar", [3, 4, 5]).background_color(["#a", "#b", "#c"]),
        )
        .title("Sales")
        .legend_position("bottom")
        .bar_width(0.5)
        .horizontal(true);

    assert_eq!(chart.library(), Library::ChartJs);
    assert_eq!(
        props(&chart),
        json!({
            "library": "chartjs",
            "type": "line",
            "id": "c",
            "labels": ["A", "B", "C"],
            "datasets": [
                {
                    "borderWidth": 2,
                    "borderColor": "#111",
                    "fill": false,
                    "tension": 0.4,
                    "borderDash": [5, 2],
                    // The second value's missing third is a zero, and the label wins over the name.
                    "data": [1, 2, 0],
                    "label": "People",
                    "type": "line",
                },
                {
                    "borderWidth": 2,
                    "backgroundColor": ["#a", "#b", "#c"],
                    "data": [3, 4, 5],
                    "label": "Orders",
                    "type": "bar",
                },
            ],
            "options": {
                "maintainAspectRatio": false,
                "scales": { "y": { "beginAtZero": true } },
                "plugins": {
                    "title": {
                        "display": true,
                        "text": "Sales",
                        "color": "#666",
                        "font": { "family": FONT, "size": 14, "weight": "bold" },
                    },
                    "legend": { "position": "bottom" },
                },
                "datasets": { "bar": { "barPercentage": 0.5 } },
                "indexAxis": "y",
            },
            "extra": {},
            "height": "400px",
            "width": null,
        })
    );
}

#[test]
fn chartjs_helpers_write_the_options_of_chartjs_4() {
    let options = |chart: chartjs::Chart| props(&chart)["options"].clone();

    assert_eq!(
        options(chartjs::Chart::new().reset().minimalist(true)),
        json!({
            "plugins": { "legend": { "display": false } },
            "scales": { "x": { "display": false }, "y": { "display": false } },
        })
    );
    assert_eq!(
        options(
            chartjs::Chart::new()
                .reset()
                .display_radial_axis(false)
                .horizontal(false)
        ),
        json!({ "scales": { "r": { "display": false } }, "indexAxis": "x" })
    );

    // Plugins are the names of variables, so they are code and not part of the properties.
    let chart = chartjs::Chart::new()
        .id("c")
        .dataset(chartjs::Dataset::new("A", "bar", [1]))
        .plugins([Raw::new("ChartDataLabels"), Raw::new("window.myPlugin")]);

    assert_eq!(
        chart.props(),
        Err(Error::RawJavaScript("extra.plugins.0".to_owned()))
    );
    assert!(
        chart
            .script()
            .unwrap()
            .as_str()
            .contains("\"extra\":{\"plugins\":[ChartDataLabels\n,window.myPlugin\n]}")
    );
}

#[test]
fn echarts_gets_the_labels_on_its_x_axis_and_pies_with_names() {
    let chart = echarts::Chart::new()
        .id("c")
        .labels(["A", "B"])
        .theme("dark")
        .dataset(echarts::Dataset::new("Line", "LINE", [1.5]).color("#111"))
        .dataset(echarts::Dataset::new("Share", "pie", [3, 4]))
        .title("T")
        .label("Y")
        .tooltip(false)
        .export(true);

    assert_eq!(
        props(&chart),
        json!({
            "library": "echarts",
            "type": "LINE",
            "id": "c",
            "labels": ["A", "B"],
            "datasets": [
                { "color": "#111", "data": [1.5, 0], "name": "Line", "type": "line" },
                {
                    "data": [{ "name": "A", "value": 3 }, { "name": "B", "value": 4 }],
                    "name": "Share",
                    "type": "pie",
                },
            ],
            "options": {
                "legend": { "show": true },
                "tooltip": { "show": false },
                "xAxis": { "show": true, "data": ["A", "B"] },
                "yAxis": { "show": true, "name": "Y", "nameLocation": "middle" },
                "title": {
                    "show": true,
                    "text": "T",
                    "textStyle": { "fontFamily": FONT, "fontSize": 14, "color": "#666", "fontWeight": "bold" },
                },
                "toolbox": { "show": true, "feature": { "saveAsImage": { "title": " " } } },
            },
            "extra": { "theme": "dark" },
            "height": "400px",
            "width": null,
        })
    );

    let hidden = props(&echarts::Chart::new().reset().minimalist(true))["options"].clone();
    assert_eq!(
        hidden,
        json!({
            "xAxis": {
                "show": false,
                "axisLine": { "show": false },
                "axisTick": { "show": false },
                "axisLabel": { "show": false },
                "splitLine": { "show": false },
            },
            "yAxis": {
                "show": false,
                "axisLine": { "show": false },
                "axisTick": { "show": false },
                "axisLabel": { "show": false },
                "splitLine": { "show": false },
            },
            "legend": { "show": false },
        })
    );

    // Several x axes are the developer's own business: the labels aren't forced into them.
    let axes = echarts::Chart::new()
        .labels(["A"])
        .options(json!({ "xAxis": [{ "type": "category" }, { "type": "value" }] }));
    assert_eq!(
        props(&axes)["options"]["xAxis"],
        json!([{ "type": "category" }, { "type": "value" }])
    );
    assert_eq!(
        props(&echarts::Chart::new())["extra"],
        json!({ "theme": "default" })
    );
}

#[test]
fn highcharts_gets_categories_and_pie_points_with_their_colors() {
    let chart = highcharts::Chart::new()
        .id("c")
        .labels(["A", "B", "C"])
        .dataset(highcharts::Dataset::new("Cols", "Column", [1, 2, 3]).color("#111"))
        .dataset(highcharts::Dataset::new("Share", "pie", [4, 5, 6]).color(["#a", "#b"]))
        .title("T")
        .label("Y")
        .labels_rotation(45.0)
        .doughnut(60)
        .display_legend(false);

    assert_eq!(
        props(&chart),
        json!({
            "library": "highcharts",
            "type": "Column",
            "id": "c",
            "labels": ["A", "B", "C"],
            "datasets": [
                { "color": "#111", "data": [1, 2, 3], "name": "Cols", "type": "column" },
                {
                    // A slice without a color of its own keeps the color Highcharts gives it.
                    "data": [
                        { "name": "A", "y": 4, "color": "#a" },
                        { "name": "B", "y": 5, "color": "#b" },
                        { "name": "C", "y": 6 },
                    ],
                    "name": "Share",
                    "type": "pie",
                },
            ],
            "options": {
                "credits": { "enabled": false },
                "title": { "text": "T" },
                "xAxis": { "categories": ["A", "B", "C"], "labels": { "rotation": 45.0 } },
                "yAxis": { "title": { "text": "Y" } },
                "plotOptions": { "pie": { "innerSize": "60%" } },
                "legend": { "enabled": false },
            },
            "extra": {},
            "height": "400px",
            "width": null,
        })
    );

    assert_eq!(
        props(&highcharts::Chart::new().reset().minimalist(true))["options"],
        json!({ "legend": { "enabled": false }, "xAxis": { "visible": false }, "yAxis": { "visible": false } })
    );
}

#[test]
fn frappe_gets_its_colors_in_the_options_of_the_chart() {
    let chart = frappe::Chart::new()
        .id("c")
        .labels(["A", "B"])
        .dataset(frappe::Dataset::new("One", "bar", [1, 2]).color("#111"))
        .dataset(frappe::Dataset::new("Two", "line", [3]))
        .dataset(frappe::Dataset::new("Three", "line", [5, 6]))
        .title("T")
        .space_ratio(0.5)
        .stacked(true)
        .navigable(true)
        .values_over_points(true)
        .hide_dots(true)
        .hide_line(false)
        .heatline(true);

    assert_eq!(
        props(&chart),
        json!({
            "library": "frappe",
            "type": "bar",
            "id": "c",
            "labels": ["A", "B"],
            "datasets": [
                { "values": [1, 2], "name": "One", "chartType": "bar" },
                { "values": [3, 0], "name": "Two", "chartType": "line" },
                { "values": [5, 6], "name": "Three", "chartType": "line" },
            ],
            "options": {
                "barOptions": { "spaceRatio": 0.5, "stacked": true },
                "title": "T",
                "isNavigable": true,
                "valuesOverPoints": true,
                "lineOptions": { "showDots": false, "hideLine": false, "heatline": true },
                // The dataset's own color, then the default colors in turn.
                "colors": ["#111", "#E3342F", "#F6993F"],
            },
            "extra": { "special": ["pie", "percentage"] },
            "height": "400px",
            "width": null,
        })
    );

    let own = frappe::Chart::new()
        .default_colors(["#1", "#2"])
        .dataset(frappe::Dataset::new("A", "bar", [1]))
        .dataset(frappe::Dataset::new("B", "bar", [1]))
        .dataset(frappe::Dataset::new("C", "bar", [1]));
    assert_eq!(props(&own)["options"]["colors"], json!(["#1", "#2", "#1"]));

    let chosen = own.options(json!({ "colors": ["red"] }));
    assert_eq!(props(&chosen)["options"]["colors"], json!(["red"]));
    assert_eq!(
        props(&frappe::Chart::new())["options"],
        json!({ "barOptions": { "spaceRatio": 0.75 } })
    );
}

#[test]
fn fusioncharts_gets_series_to_render_and_slices_with_labels() {
    let chart = fusioncharts::Chart::new()
        .id("c")
        .labels(["A", "B"])
        .dataset(fusioncharts::Dataset::new("Cols", "Column2D", [1, 2]).color("#111"))
        .dataset(fusioncharts::Dataset::new("Line", "line", [3]))
        .title("T")
        .subtitle("S")
        .label("Y")
        .export(true)
        .keep_type("pie3d")
        .keep_type("pie3d")
        .combo_type("mscombidy2d");
    let props_of_chart = props(&chart);

    assert_eq!(
        props_of_chart["datasets"],
        json!([
            { "color": "#111", "data": [{ "value": 1 }, { "value": 2 }], "seriesName": "Cols", "renderAs": "column2d" },
            { "data": [{ "value": 3 }, { "value": 0 }], "seriesName": "Line", "renderAs": "line" },
        ])
    );
    assert_eq!(
        props_of_chart["extra"],
        json!({ "keep": ["pie2d", "doughnut2d", "pie3d"], "combo": "mscombidy2d" })
    );

    let options = &props_of_chart["options"];
    for (name, value) in [
        ("caption", json!("T")),
        ("captionFontSize", json!(16)),
        ("captionFontColor", json!("#3D4852")),
        ("captionFontBold", json!(true)),
        ("captionFont", json!(FONT)),
        ("subCaption", json!("S")),
        ("subCaptionFontSize", json!(12)),
        ("subCaptionFontColor", json!("#3D4852")),
        ("subCaptionFontBold", json!(true)),
        ("subCaptionFont", json!(FONT)),
        ("yAxisName", json!("Y")),
        ("exportenabled", json!(true)),
        ("exportatclient", json!(true)),
        // The look every chart starts with.
        ("bgColor", json!("#ffffff")),
        ("borderAlpha", json!(0)),
        ("divLineIsDashed", json!(true)),
        ("use3DLighting", json!(false)),
        ("showShadow", json!(false)),
    ] {
        assert_eq!(options[name], value, "{name}");
    }
    assert_eq!(options.as_object().unwrap().len(), 29);

    let pie = fusioncharts::Chart::new()
        .labels(["A", "B"])
        .dataset(fusioncharts::Dataset::new("Share", "pie2d", [4, 5, 6]).color(["#a"]));
    assert_eq!(
        props(&pie)["datasets"],
        json!([{
            "data": [
                { "label": "A", "value": 4, "color": "#a" },
                { "label": "B", "value": 5 },
                { "label": null, "value": 6 },
            ],
            "seriesName": "Share",
            "renderAs": "pie2d",
        }])
    );
    assert_eq!(
        props(&pie)["extra"],
        json!({ "keep": ["pie2d", "doughnut2d"], "combo": "mscombi2d" })
    );
}

#[test]
fn billboard_gets_columns_and_one_slice_per_value() {
    let chart = billboard::Chart::new()
        .id("c")
        .labels(["A", "B"])
        .dataset(
            billboard::Dataset::new("Bars", "BAR", [1, 2])
                .color("#111")
                .axis("y2"),
        )
        .dataset(billboard::Dataset::new("Share", "donut", [3, 4, 5]).color(["#a", "#b", "#c"]))
        .title("T")
        .label("Y")
        .colors(["#1", "#2"])
        .donut("D")
        .tooltip(false)
        .legend_position("right")
        .display_legend(true)
        .display_axes(true);

    assert_eq!(
        props(&chart),
        json!({
            "library": "billboard",
            "type": "BAR",
            "id": "c",
            "labels": ["A", "B"],
            "datasets": [
                { "color": "#111", "axis": "y2", "columns": [["Bars", 1, 2]], "type": "bar" },
                {
                    "color": ["#a", "#b", "#c"],
                    // A slice is named by its label, or by its position when there is none.
                    "columns": [["A", 3], ["B", 4], ["#2", 5]],
                    "type": "donut",
                },
            ],
            "options": {
                "axis": {
                    "x": { "type": "category", "categories": ["A", "B"], "show": true },
                    "y": { "label": { "text": "Y", "position": "outer-middle" }, "show": true },
                },
                "title": { "text": "T" },
                "color": { "pattern": ["#1", "#2"] },
                "donut": { "title": "D" },
                "tooltip": { "show": false },
                "legend": { "position": "right", "show": true },
            },
            "extra": {},
            "height": "400px",
            "width": null,
        })
    );
}

#[test]
fn apexcharts_gets_a_chart_type_and_the_labels_where_that_type_reads_them() {
    let mixed = apexcharts::Chart::new()
        .id("c")
        .labels(["A", "B"])
        .dataset(apexcharts::Dataset::new("Area", "area", [1, 2]).color("#111"))
        .dataset(apexcharts::Dataset::new("Cols", "column", [3]))
        .title("T")
        .label("Y")
        .stacked(true)
        .toolbar(false)
        .curve("smooth")
        .colors(["#1"])
        .legend_position("top")
        .display_legend(true);

    assert_eq!(
        props(&mixed),
        json!({
            "library": "apexcharts",
            "type": "area",
            "id": "c",
            "labels": ["A", "B"],
            "datasets": [
                { "color": "#111", "data": [1, 2], "name": "Area", "type": "area" },
                { "data": [3, 0], "name": "Cols", "type": "column" },
            ],
            "options": {
                // Series of several types are drawn on a line chart.
                "chart": {
                    "type": "line",
                    "height": "100%",
                    "width": "100%",
                    "stacked": true,
                    "toolbar": { "show": false },
                },
                "title": { "text": "T" },
                "yaxis": { "title": { "text": "Y" } },
                "stroke": { "curve": "smooth" },
                "colors": ["#1"],
                "legend": { "position": "top", "show": true },
                "xaxis": { "categories": ["A", "B"] },
            },
            "extra": {},
            "height": "400px",
            "width": null,
        })
    );

    let donut = apexcharts::Chart::new()
        .labels(["A", "B"])
        .dataset(apexcharts::Dataset::new("Share", "donut", [3, 4]));
    let options = props(&donut)["options"].clone();
    assert_eq!(options["chart"]["type"], "donut");
    assert_eq!(options["labels"], json!(["A", "B"]));
    assert_eq!(options.get("xaxis"), None);

    let bars = apexcharts::Chart::new()
        .kind("bar")
        .horizontal(true)
        .display_axes(false)
        .labels(["A"])
        .dataset(apexcharts::Dataset::new("Bars", "bar", [3]));
    let options = props(&bars)["options"].clone();
    assert_eq!(options["chart"]["type"], "bar");
    assert_eq!(
        options["plotOptions"],
        json!({ "bar": { "horizontal": true } })
    );
    assert_eq!(
        options["xaxis"],
        json!({
            "labels": { "show": false },
            "axisBorder": { "show": false },
            "axisTicks": { "show": false },
            "categories": ["A"],
        })
    );
    assert_eq!(options["yaxis"], json!({ "show": false }));

    // A type set as an option is the developer's and wins over everything.
    let radial = apexcharts::Chart::new()
        .kind("bar")
        .option("chart.type", "radialBar")
        .labels(["A"])
        .dataset(apexcharts::Dataset::new("Share", "bar", [70]));
    assert_eq!(props(&radial)["options"]["chart"]["type"], "radialBar");
    assert_eq!(props(&radial)["options"]["labels"], json!(["A"]));

    // A chart that loads its data has no dataset to take a type from.
    assert_eq!(
        props(&apexcharts::Chart::new())["options"]["chart"]["type"],
        "line"
    );
}

#[test]
fn lightweight_charts_gets_points_with_the_labels_as_their_times() {
    let chart = lightweightcharts::Chart::new()
        .id("c")
        .labels(["2026-01-05", "2026-01-06"])
        .dataset(
            lightweightcharts::Dataset::new(
                "Price",
                "Candlestick",
                [
                    [1.0, 2.0, 0.5, 1.5],
                    [1.5, 2.5, 1.0, 2.0],
                    [9.0, 9.0, 9.0, 9.0],
                ],
            )
            .candle_colors("#0f0", "#f00"),
        )
        .dataset(
            lightweightcharts::Dataset::new("Volume", "histogram", [json!(10), json!(null)])
                .color("#999")
                .pane(1),
        )
        .dataset(
            lightweightcharts::Dataset::new(
                "Area",
                "area",
                [json!({ "value": 3, "color": "#abc" })],
            )
            .color("#00f"),
        )
        .dataset(lightweightcharts::Dataset::new("Base", "baseline", [1]).color("#0a0"))
        .display_axes(false)
        .display_grid(false)
        .time_visible(true)
        .layout_colors("#131722", "#d1d4dc");

    assert_eq!(
        props(&chart),
        json!({
            "library": "lightweightcharts",
            "type": "Candlestick",
            "id": "c",
            "labels": ["2026-01-05", "2026-01-06"],
            "datasets": [
                {
                    "type": "candlestick",
                    "name": "Price",
                    "options": {
                        "upColor": "#0f0",
                        "downColor": "#f00",
                        "wickUpColor": "#0f0",
                        "wickDownColor": "#f00",
                        "borderUpColor": "#0f0",
                        "borderDownColor": "#f00",
                    },
                    // The third candle has no time, so it isn't a point.
                    "data": [
                        { "time": "2026-01-05", "open": 1.0, "high": 2.0, "low": 0.5, "close": 1.5 },
                        { "time": "2026-01-06", "open": 1.5, "high": 2.5, "low": 1.0, "close": 2.0 },
                    ],
                },
                {
                    "type": "histogram",
                    "name": "Volume",
                    "options": { "color": "#999" },
                    "data": [{ "time": "2026-01-05", "value": 10 }, { "time": "2026-01-06" }],
                    "pane": 1,
                },
                {
                    "type": "area",
                    "name": "Area",
                    "options": { "lineColor": "#00f" },
                    "data": [{ "time": "2026-01-05", "value": 3, "color": "#abc" }],
                },
                {
                    "type": "baseline",
                    "name": "Base",
                    "options": { "topLineColor": "#0a0" },
                    "data": [{ "time": "2026-01-05", "value": 1 }],
                },
            ],
            "options": {
                "autoSize": true,
                "layout": {
                    "attributionLogo": true,
                    "background": { "type": "solid", "color": "#131722" },
                    "textColor": "#d1d4dc",
                },
                "rightPriceScale": { "visible": false },
                "timeScale": { "visible": false, "timeVisible": true },
                "grid": { "vertLines": { "visible": false }, "horzLines": { "visible": false } },
            },
            "extra": {},
            "height": "400px",
            "width": null,
        })
    );
}

#[test]
fn options_merge_by_key_replace_as_a_whole_and_are_set_by_path() {
    let chart = chartjs::Chart::new()
        .options(json!({ "scales": { "y": { "max": 10 }, "x": { "ticks": [1, 2, 3] } } }))
        .options(json!({ "scales": { "x": { "ticks": [9] } }, "animation": false }))
        .option("plugins.legend.position", "left")
        .option("scales.y.max", 20);

    assert_eq!(
        props(&chart)["options"],
        json!({
            "maintainAspectRatio": false,
            "scales": { "y": { "beginAtZero": true, "max": 20 }, "x": { "ticks": [9] } },
            "animation": false,
            "plugins": { "legend": { "position": "left" } },
        })
    );
    assert_eq!(
        props(&chart.clone().replace_options(json!({ "only": true })))["options"],
        json!({ "only": true })
    );
    assert_eq!(props(&chart.reset())["options"], json!({}));

    let dataset = chartjs::Dataset::new("A", "line", [1])
        .options(json!({ "pointStyle": "rect", "segment": { "borderColor": "red" } }))
        .option("segment.borderDash", json!([6, 6]))
        .values([7, 8])
        .kind("bar");
    assert_eq!(
        props(&chartjs::Chart::new().dataset(dataset.clone()))["datasets"][0],
        json!({
            "borderWidth": 2,
            "pointStyle": "rect",
            "segment": { "borderColor": "red", "borderDash": [6, 6] },
            "data": [7, 8],
            "label": "A",
            "type": "bar",
        })
    );
    assert_eq!(
        props(&chartjs::Chart::new().dataset(dataset.replace_options(json!({ "order": 1 }))))["datasets"]
            [0],
        json!({ "order": 1, "data": [7, 8], "label": "A", "type": "bar" })
    );
}

#[test]
fn a_chart_reports_what_stops_it_when_it_is_asked_for_output() {
    let dataset = || chartjs::Dataset::new("A", "bar", [1]);

    // An id that can't be an element id.
    for id in ["", "9lives", "my chart", "a\"b", "<script>", "sales.chart"] {
        let chart = chartjs::Chart::new().id(id).dataset(dataset());
        let invalid = Error::InvalidId(id.to_owned());

        assert_eq!(chart.container().unwrap_err(), invalid, "{id}");
        assert_eq!(chart.script().unwrap_err(), invalid, "{id}");
        assert_eq!(chart.render().unwrap_err(), invalid, "{id}");
        assert_eq!(chart.update().unwrap_err(), invalid, "{id}");
        assert_eq!(
            serde_json::to_value(&chart).unwrap_err().to_string(),
            invalid.to_string()
        );
    }

    // Nothing to draw. The element alone needs no data, and neither does an answer in JSON.
    let empty = chartjs::Chart::new().id("empty");
    assert_eq!(empty.script().unwrap_err(), Error::NoData);
    assert_eq!(empty.render().unwrap_err(), Error::NoData);
    assert!(empty.container().is_ok());
    assert_eq!(empty.data().unwrap().datasets, Vec::<Value>::new());
    assert!(empty.clone().load("/data").script().is_ok());
    assert!(empty.clone().dataset(dataset()).script().is_ok());

    // Options that aren't an object, on the chart and on a dataset.
    for chart in [
        chartjs::Chart::new()
            .options(json!([1, 2]))
            .dataset(dataset()),
        chartjs::Chart::new()
            .replace_options(json!([1, 2]))
            .dataset(dataset()),
        chartjs::Chart::new().dataset(dataset().options(json!([1, 2]))),
        chartjs::Chart::new().dataset(dataset().replace_options(json!([1, 2]))),
    ] {
        assert_eq!(
            chart.script().unwrap_err(),
            Error::OptionsNotAnObject("a list")
        );
        assert_eq!(
            chart.container().unwrap_err(),
            Error::OptionsNotAnObject("a list")
        );
        assert_eq!(
            chart.data().unwrap_err(),
            Error::OptionsNotAnObject("a list")
        );
    }
    assert_eq!(
        chartjs::Chart::new()
            .options(json!("x"))
            .script()
            .unwrap_err(),
        Error::OptionsNotAnObject("a string")
    );

    // A script attribute that isn't a name.
    let chart = chartjs::Chart::new()
        .dataset(dataset())
        .script_attribute("on load=x", "1");
    assert_eq!(
        chart.script().unwrap_err(),
        Error::InvalidAttribute("on load=x".to_owned())
    );
}

#[test]
fn raw_javascript_goes_into_the_script_and_nowhere_else() {
    let chart = chartjs::Chart::new()
        .id("c")
        .labels(["A"])
        .dataset(
            chartjs::Dataset::new("Users", "bar", [1])
                .background_color(Raw::new("(context) => context.raw > 0 ? 'green' : 'red'")),
        )
        .option("onClick", Raw::new("function () { track('click'); }"));

    let script = chart.script().unwrap().into_string();
    assert!(script.contains(
        "\"backgroundColor\":(context) => context.raw > 0 ? 'green' : 'red'\n,\"data\":[1]"
    ));
    assert!(script.contains("\"onClick\":function () { track('click'); }\n}"));

    // The data for an endpoint and for an update is JSON, where code can't go.
    let in_dataset = Error::RawJavaScript("datasets.0.backgroundColor".to_owned());
    assert_eq!(chart.data().unwrap_err(), in_dataset);
    assert_eq!(chart.update().unwrap_err(), in_dataset);
    assert_eq!(chart.props().unwrap_err(), in_dataset);
    assert_eq!(
        in_dataset.to_string(),
        "The chart has raw JavaScript at `datasets.0.backgroundColor`. Code can't travel as JSON: set it in the page instead."
    );

    // A callback in the options doesn't stop the data, which holds no options.
    let callbacks = chartjs::Chart::new()
        .id("c")
        .dataset(chartjs::Dataset::new("Users", "bar", [1]))
        .option(
            "plugins.tooltip.callbacks.label",
            Raw::new("(item) => item.label"),
        );
    assert!(callbacks.data().is_ok());
    assert!(callbacks.update().is_ok());
    assert_eq!(
        callbacks.props().unwrap_err(),
        Error::RawJavaScript("options.plugins.tooltip.callbacks.label".to_owned())
    );

    // Code that would end the script is refused.
    let ending = chartjs::Chart::new()
        .dataset(chartjs::Dataset::new("Users", "bar", [1]))
        .option("onClick", Raw::new("() => '</script>'"));
    assert_eq!(
        ending.script().unwrap_err(),
        Error::UnsafeRawJavaScript("options.onClick".to_owned())
    );

    // Data that only looks like code stays data.
    let forged = chartjs::Chart::new()
        .id("c")
        .dataset(chartjs::Dataset::new("Users", "bar", [1]))
        .option(
            "onClick",
            json!({ "$js": "alert(1)", "$seal": "f".repeat(64) }),
        );
    assert!(
        forged
            .script()
            .unwrap()
            .as_str()
            .contains(r#""onClick":{"$js":"alert(1)","$seal":"ffff"#)
    );
    assert!(forged.props().is_ok());
}

#[test]
fn every_chart_gets_an_id_a_size_and_a_spinner() {
    let first = chartjs::Chart::new();
    let second = chartjs::Chart::default();

    assert!(first.element_id().starts_with("chart_"));
    assert_eq!(first.element_id().len(), 22);
    assert_ne!(first.element_id(), second.element_id());

    let chart = first.id("sized");
    assert_eq!(
        chart.container().unwrap().as_str(),
        concat!(
            r#"<div id="sized" class="laravel-chart" data-chart="chartjs" data-chart-state="loading" style="position:relative;height:400px">"#,
            r#"<div data-chart-loader style="position:absolute;inset:0;display:flex;align-items:center;justify-content:center">"#,
            r##"<svg width="38" height="38" viewBox="0 0 38 38" fill="none" stroke="#22292F" stroke-width="3" aria-hidden="true">"##,
            r#"<circle cx="19" cy="19" r="16" stroke-opacity=".2"/>"#,
            r#"<path d="M35 19a16 16 0 0 0-16-16" stroke-linecap="round">"#,
            r#"<animateTransform attributeName="transform" type="rotate" from="0 19 19" to="360 19 19" dur="0.9s" repeatCount="indefinite"/>"#,
            r#"</path></svg></div></div>"#,
        )
    );

    let plain = chart.clone().loader(false).height("50vh").width(640);
    assert_eq!(
        plain.container().unwrap().as_str(),
        r#"<div id="sized" class="laravel-chart" data-chart="chartjs" data-chart-state="loading" style="position:relative;height:50vh;width:640px"></div>"#
    );
    assert_eq!(props(&plain)["height"], "50vh");
    assert_eq!(props(&plain)["width"], "640px");

    // No height at all, and a color and sizes that try to leave their attribute.
    let hostile = chart
        .height(0)
        .width("100%\" onmouseover=\"alert(1)")
        .loader_color("red\"><script>alert(1)</script>");
    let container = hostile.container().unwrap().into_string();
    assert!(
        container.contains(r#"style="position:relative;width:100% onmouseoveralert(1)">"#),
        "{container}"
    );
    assert!(
        container.contains(r#"stroke="redscriptalert(1)/script""#),
        "{container}"
    );
    assert_eq!(
        container.matches('<').count(),
        container.matches('>').count()
    );
    assert!(!container.contains("<script"));
    assert_eq!(props(&hostile)["height"], Value::Null);
}

#[test]
fn the_script_carries_its_attributes_and_the_chart_in_one_call() {
    let chart = echarts::Chart::new()
        .id("visits")
        .kind("bar")
        .labels(["A"])
        .dataset(echarts::Dataset::new("Visits", "bar", [1]))
        .load("/data/visits?year=2026&detail=<full>")
        .script_attribute("data-turbo-eval", "false")
        .script_attribute("nonce", "first")
        .script_attribute("nonce", "r4nd\"om");

    let script = chart.script().unwrap().into_string();

    assert!(script.starts_with(
        "<script data-turbo-eval=\"false\" nonce=\"r4nd&quot;om\">\n(function (window, document) {"
    ));
    assert!(
        script.contains("\nLaravelCharts.adapters.echarts||LaravelCharts.adapter(\"echarts\",{")
    );
    assert!(script.ends_with(concat!(
        "LaravelCharts.mount(function(){return {\"id\":\"visits\",\"library\":\"echarts\",\"type\":\"bar\",",
        "\"labels\":[\"A\"],\"datasets\":[{\"data\":[1],\"name\":\"Visits\",\"type\":\"bar\"}],",
        "\"options\":{\"legend\":{\"show\":true},\"tooltip\":{\"show\":true},\"xAxis\":{\"show\":true,\"data\":[\"A\"]},",
        "\"yAxis\":{\"show\":true}},\"extra\":{\"theme\":\"default\"},",
        "\"url\":\"/data/visits?year=2026\\u0026detail=\\u003Cfull\\u003E\"};});\n</script>",
    )));
    assert_eq!(script.matches("<script").count(), 1);
    assert_eq!(script.matches("</script>").count(), 1);

    // The nonce of the script is the nonce of the styles too.
    let container = chart.container().unwrap().into_string();
    assert!(
        container.contains("<style nonce=\"r4nd&quot;om\">#visits{position:relative;height:400px}")
    );
    assert!(!container.contains("style=\""));

    let rendered = chart.render().unwrap().into_string();
    assert_eq!(
        rendered,
        format!("<div data-charts>{container}{script}</div>")
    );
}

#[test]
fn the_data_for_an_endpoint_and_for_an_update_is_plain_json() {
    let chart = highcharts::Chart::new()
        .id("revenue")
        .labels(["Q1", "Q2"])
        .dataset(highcharts::Dataset::new("2026", "column", [1, 2]).color("#0ea5e9"));

    assert_eq!(
        serde_json::to_value(chart.data().unwrap()).unwrap(),
        json!({
            "labels": ["Q1", "Q2"],
            "datasets": [{ "color": "#0ea5e9", "data": [1, 2], "name": "2026", "type": "column" }],
        })
    );
    assert_eq!(
        serde_json::to_value(chart.update().unwrap()).unwrap(),
        json!({
            "id": "revenue",
            "labels": ["Q1", "Q2"],
            "datasets": [{ "color": "#0ea5e9", "data": [1, 2], "name": "2026", "type": "column" }],
        })
    );
}
