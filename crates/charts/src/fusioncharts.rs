//! Charts drawn with [FusionCharts](https://www.fusioncharts.com) 4.
//!
//! FusionCharts is a commercial product and draws a watermark until a license is applied.
//! Load its core and its charts module before the chart's script:
//!
//! ```html
//! <script src="/js/fusioncharts.js"></script>
//! <script src="/js/fusioncharts.charts.js"></script>
//! ```
//!
//! ```
//! use laravel_charts::fusioncharts::{Chart, Dataset};
//!
//! let chart = Chart::new()
//!     .id("orders")
//!     .title("Orders")
//!     .subtitle("Last four weeks")
//!     .label("Orders")
//!     .labels(["W1", "W2", "W3", "W4"])
//!     .dataset(Dataset::new("Web", "column2d", [320, 410, 380, 450]).color("#3490DC"))
//!     .dataset(Dataset::new("Shops", "line", [210, 190, 240, 260]).color("#E3342F"));
//!
//! assert!(chart.script()?.as_str().contains(r#""renderAs":"column2d""#));
//! # Ok::<(), laravel_charts::Error>(())
//! ```
//!
//! A dataset type is what FusionCharts can render a series as: `column2d`, `line`, `area` and
//! so on. The chart itself is a combination chart, `mscombi2d`, in which every dataset is
//! drawn as its own type. The exceptions are the types the chart keeps: when the type of the
//! chart, or of its first dataset, is `pie2d` or `doughnut2d`, the chart is of that type.
//! The options are the attributes of the `chart` object of FusionCharts' data source.

use serde_json::{Value, json};

use crate::FusionCharts;
use crate::adapters::{FONT_FAMILY, Resolved, colors, padded};
use crate::chart::State;

/// A FusionCharts chart.
pub type Chart = crate::Chart<FusionCharts>;

/// A dataset of a FusionCharts chart.
pub type Dataset = crate::Dataset<FusionCharts>;

/// The dataset types whose values are sent with their labels.
const SLICED: [&str; 2] = ["pie2d", "doughnut2d"];

pub(crate) fn defaults() -> Value {
    json!({
        "bgColor": "#ffffff",
        "borderAlpha": 0,
        "canvasBorderAlpha": 0,
        "usePlotGradientColor": false,
        "plotBorderAlpha": 0,
        "divlineColor": "#22292F",
        "divLineIsDashed": true,
        "showAlternateHGridColor": false,
        "captionFontBold": true,
        "captionFontSize": 14,
        "subcaptionFontBold": false,
        "subcaptionFontSize": 14,
        "legendBorderAlpha": 0,
        "legendShadow": 0,
        "hoverfillcolor": "#CCCCCC",
        "piebordercolor": "#FFFFFF",
        "use3DLighting": false,
        "showShadow": false,
    })
}

impl crate::Chart<FusionCharts> {
    /// Names the y axis (`yAxisName`).
    #[must_use]
    pub fn label(self, label: impl Into<String>) -> Self {
        self.with(json!({ "yAxisName": label.into() }))
    }

    /// Shows a title (`caption`), bold, 16 pixels high and in `#3D4852`.
    #[must_use]
    pub fn title(self, title: impl Into<String>) -> Self {
        self.with(json!({
            "caption": title.into(),
            "captionFontSize": 16,
            "captionFontColor": "#3D4852",
            "captionFontBold": true,
            "captionFont": FONT_FAMILY,
        }))
    }

    /// Shows a subtitle under the title (`subCaption`), bold, 12 pixels high and in `#3D4852`.
    #[must_use]
    pub fn subtitle(self, subtitle: impl Into<String>) -> Self {
        self.with(json!({
            "subCaption": subtitle.into(),
            "subCaptionFontSize": 12,
            "subCaptionFontColor": "#3D4852",
            "subCaptionFontBold": true,
            "subCaptionFont": FONT_FAMILY,
        }))
    }

    /// Shows or hides the export menu, with the export made in the browser (`exportenabled`
    /// and `exportatclient`).
    #[must_use]
    pub fn export(self, export: bool) -> Self {
        self.with(json!({ "exportenabled": export, "exportatclient": true }))
    }

    /// Adds a type the chart keeps as its own instead of becoming a combination chart, such
    /// as `pie3d`. `pie2d` and `doughnut2d` are kept from the start.
    #[must_use]
    pub fn keep_type(mut self, kind: impl Into<String>) -> Self {
        let kind = Value::String(kind.into());

        match self.state.extra.get_mut("keep") {
            Some(Value::Array(kept)) if !kept.contains(&kind) => kept.push(kind),
            Some(Value::Array(_)) => {}
            _ => {
                self.state
                    .extra
                    .insert("keep".to_owned(), Value::Array(vec![kind]));
            }
        }

        self
    }

    /// Sets the combination chart that draws the datasets, in place of `mscombi2d`. For a
    /// second y axis that is `mscombidy2d`.
    #[must_use]
    pub fn combo_type(self, kind: impl Into<String>) -> Self {
        self.extra("combo", Value::String(kind.into()))
    }
}

impl crate::Dataset<FusionCharts> {
    /// Sets the color of the series (`color`). For a `pie2d` or `doughnut2d`, give a list
    /// with one color per slice. Slices without a color keep the colors of FusionCharts.
    #[must_use]
    pub fn color(self, color: impl Into<Value>) -> Self {
        self.with(json!({ "color": color.into() }))
    }
}

pub(crate) fn resolve(state: &State) -> Resolved {
    let datasets = state
        .datasets
        .iter()
        .map(|dataset| {
            let kind = dataset.kind.to_lowercase();
            let values = padded(&dataset.values, state.labels.len());
            let mut formatted = dataset.options.clone();

            let data: Vec<Value> = if SLICED.contains(&kind.as_str()) {
                let colors = colors(&formatted);
                formatted.remove("color");

                values
                    .into_iter()
                    .enumerate()
                    .map(|(index, value)| {
                        let mut point = json!({ "label": state.labels.get(index), "value": value });
                        if let Some(color) = colors.get(index) {
                            point["color"] = color.clone();
                        }
                        point
                    })
                    .collect()
            } else {
                values
                    .into_iter()
                    .map(|value| json!({ "value": value }))
                    .collect()
            };

            formatted.insert("data".to_owned(), Value::Array(data));
            formatted.insert("seriesName".to_owned(), Value::String(dataset.name.clone()));
            formatted.insert("renderAs".to_owned(), Value::String(kind));

            Value::Object(formatted)
        })
        .collect();

    let mut extra = serde_json::Map::new();
    for name in ["keep", "combo"] {
        if let Some(value) = state.extra.get(name) {
            extra.insert(name.to_owned(), value.clone());
        }
    }

    Resolved {
        datasets,
        options: state.options.clone(),
        extra,
    }
}
