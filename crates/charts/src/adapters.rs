//! What differs from one library to the next: the options a chart starts with, the format of
//! the datasets, and the JavaScript that draws them.

use serde_json::{Map, Value, json};

use crate::Library;
use crate::chart::State;
use crate::{
    apexcharts, billboard, chartjs, echarts, frappe, fusioncharts, highcharts, lightweightcharts,
};

/// The font the title helpers of Chart.js, ECharts and FusionCharts write.
pub(crate) const FONT_FAMILY: &str = "'Helvetica Neue', 'Helvetica', 'Arial', sans-serif";

/// A chart in the format of its library.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Resolved {
    pub datasets: Vec<Value>,
    pub options: Map<String, Value>,
    pub extra: Map<String, Value>,
}

/// The options a chart of the library starts with.
pub(crate) fn defaults(library: Library) -> Map<String, Value> {
    object(match library {
        Library::ApexCharts => json!({ "chart": { "height": "100%", "width": "100%" } }),
        Library::Billboard => json!({ "axis": { "x": { "type": "category" } } }),
        Library::ChartJs => {
            json!({ "maintainAspectRatio": false, "scales": { "y": { "beginAtZero": true } } })
        }
        Library::ECharts => json!({
            "legend": { "show": true },
            "tooltip": { "show": true },
            "xAxis": { "show": true },
            "yAxis": { "show": true },
        }),
        Library::Frappe => json!({ "barOptions": { "spaceRatio": 0.75 } }),
        Library::FusionCharts => fusioncharts::defaults(),
        Library::Highcharts => {
            json!({ "credits": { "enabled": false }, "title": { "text": null } })
        }
        Library::LightweightCharts => {
            json!({ "autoSize": true, "layout": { "attributionLogo": true } })
        }
    })
}

/// The options a dataset of the library starts with.
pub(crate) fn dataset_defaults(library: Library) -> Map<String, Value> {
    object(match library {
        Library::ChartJs => json!({ "borderWidth": 2 }),
        _ => json!({}),
    })
}

/// What a chart of the library starts with besides its options.
pub(crate) fn extra(library: Library) -> Map<String, Value> {
    object(match library {
        Library::ECharts => json!({ "theme": "default" }),
        Library::Frappe => json!({ "colors": frappe::COLORS, "special": ["pie", "percentage"] }),
        Library::FusionCharts => json!({ "keep": ["pie2d", "doughnut2d"], "combo": "mscombi2d" }),
        _ => json!({}),
    })
}

/// Turns what a chart was told into the datasets and options its library expects.
pub(crate) fn resolve(state: &State) -> Resolved {
    match state.library {
        Library::ApexCharts => apexcharts::resolve(state),
        Library::Billboard => billboard::resolve(state),
        Library::ChartJs => chartjs::resolve(state),
        Library::ECharts => echarts::resolve(state),
        Library::Frappe => frappe::resolve(state),
        Library::FusionCharts => fusioncharts::resolve(state),
        Library::Highcharts => highcharts::resolve(state),
        Library::LightweightCharts => lightweightcharts::resolve(state),
    }
}

/// The JavaScript object that draws, updates and destroys a chart of the library.
pub(crate) const fn javascript(library: Library) -> &'static str {
    match library {
        Library::ApexCharts => include_str!("../resources/js/apexcharts.js"),
        Library::Billboard => include_str!("../resources/js/billboard.js"),
        Library::ChartJs => include_str!("../resources/js/chartjs.js"),
        Library::ECharts => include_str!("../resources/js/echarts.js"),
        Library::Frappe => include_str!("../resources/js/frappe.js"),
        Library::FusionCharts => include_str!("../resources/js/fusioncharts.js"),
        Library::Highcharts => include_str!("../resources/js/highcharts.js"),
        Library::LightweightCharts => include_str!("../resources/js/lightweightcharts.js"),
    }
}

/// The map of a `json!` object.
pub(crate) fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// The values, filled up with zeros until there is one per label.
pub(crate) fn padded(values: &[Value], labels: usize) -> Vec<Value> {
    let mut values = values.to_vec();
    while values.len() < labels {
        values.push(json!(0));
    }
    values
}

/// The colors of a dataset as a list: the `color` option itself when it is a list, or a list
/// of that one color.
pub(crate) fn colors(options: &Map<String, Value>) -> Vec<Value> {
    match options.get("color") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(colors)) => colors.clone(),
        Some(color) => vec![color.clone()],
    }
}

/// Puts the labels at `path` in the options, unless what is on the way there isn't an object,
/// such as a list of several axes.
pub(crate) fn place_labels(
    options: &mut Map<String, Value>,
    axis: &str,
    name: &str,
    labels: &[Value],
) {
    if labels.is_empty() {
        return;
    }

    match crate::json::get(options, axis) {
        None | Some(Value::Object(_)) => {
            crate::json::set(
                options,
                &format!("{axis}.{name}"),
                Value::Array(labels.to_vec()),
            );
        }
        Some(_) => {}
    }
}
