//! Charts drawn with [Apache ECharts](https://echarts.apache.org) 6.
//!
//! Load the library before the chart's script:
//!
//! ```html
//! <script src="/js/echarts.min.js"></script>
//! ```
//!
//! ```
//! use laravel_charts::echarts::{Chart, Dataset};
//!
//! let chart = Chart::new()
//!     .id("temperature")
//!     .title("Temperature")
//!     .label("°C")
//!     .labels(["Jan", "Feb", "Mar", "Apr"])
//!     .dataset(Dataset::new("Lisbon", "line", [11.6, 12.7, 14.9, 15.9]).color("#f97316"))
//!     .dataset(Dataset::new("Oslo", "bar", [-4.3, -4.0, -0.2, 4.5]).color("#0ea5e9"));
//!
//! assert!(chart.script()?.as_str().contains(r#""xAxis":{"show":true,"data":["Jan","Feb","Mar","Apr"]}"#));
//! # Ok::<(), laravel_charts::Error>(())
//! ```
//!
//! A dataset type is an ECharts series type: `line`, `bar`, `pie`, `scatter`, `radar` and the
//! rest. The labels become the data of the x axis. The values of a `pie` are sent with their
//! labels as `{name, value}`. A chart starts with its legend, tooltip and both axes shown.

use serde_json::{Value, json};

use crate::ECharts;
use crate::adapters::{FONT_FAMILY, Resolved, padded, place_labels};
use crate::chart::State;

/// An ECharts chart.
pub type Chart = crate::Chart<ECharts>;

/// A dataset of an ECharts chart.
pub type Dataset = crate::Dataset<ECharts>;

impl crate::Chart<ECharts> {
    /// Shows or hides the legend (`legend.show`).
    #[must_use]
    pub fn display_legend(self, legend: bool) -> Self {
        self.with(json!({ "legend": { "show": legend } }))
    }

    /// Shows or hides the tooltip (`tooltip.show`).
    #[must_use]
    pub fn tooltip(self, tooltip: bool) -> Self {
        self.with(json!({ "tooltip": { "show": tooltip } }))
    }

    /// Names the y axis, with the name beside the middle of the axis (`yAxis.name`).
    #[must_use]
    pub fn label(self, label: impl Into<String>) -> Self {
        self.with(json!({ "yAxis": { "name": label.into(), "nameLocation": "middle" } }))
    }

    /// Hides the legend, the axes, their labels and the grid lines when `true`, and shows
    /// them when `false`.
    #[must_use]
    pub fn minimalist(self, minimalist: bool) -> Self {
        let show = !minimalist;

        self.display_axes(show).display_legend(show).with(json!({
            "xAxis": { "axisLabel": { "show": show }, "splitLine": { "show": show } },
            "yAxis": { "axisLabel": { "show": show }, "splitLine": { "show": show } },
        }))
    }

    /// Shows or hides both axes with their lines and ticks (`xAxis.show`, `yAxis.show`).
    #[must_use]
    pub fn display_axes(self, axes: bool) -> Self {
        self.with(json!({
            "xAxis": { "show": axes, "axisLine": { "show": axes }, "axisTick": { "show": axes } },
            "yAxis": { "show": axes, "axisLine": { "show": axes }, "axisTick": { "show": axes } },
        }))
    }

    /// Shows or hides the button that saves the chart as an image (`toolbox.show`).
    #[must_use]
    pub fn export(self, export: bool) -> Self {
        self.with(json!({ "toolbox": { "show": export, "feature": { "saveAsImage": { "title": " " } } } }))
    }

    /// Shows a title (`title.text`), bold, 14 pixels high and in `#666`.
    #[must_use]
    pub fn title(self, title: impl Into<String>) -> Self {
        self.with(json!({
            "title": {
                "show": true,
                "text": title.into(),
                "textStyle": { "fontFamily": FONT_FAMILY, "fontSize": 14, "color": "#666", "fontWeight": "bold" },
            },
        }))
    }

    /// Draws the chart with a theme that the page registered with `echarts.registerTheme`, or
    /// with the built-in `dark` theme.
    #[must_use]
    pub fn theme(self, theme: impl Into<String>) -> Self {
        self.extra("theme", Value::String(theme.into()))
    }
}

impl crate::Dataset<ECharts> {
    /// Sets the color of the series (`color`).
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
            let data = if kind == "pie" {
                values
                    .into_iter()
                    .enumerate()
                    .map(
                        |(index, value)| json!({ "name": state.labels.get(index), "value": value }),
                    )
                    .collect()
            } else {
                values
            };

            let mut formatted = dataset.options.clone();
            formatted.insert("data".to_owned(), Value::Array(data));
            formatted.insert("name".to_owned(), Value::String(dataset.name.clone()));
            formatted.insert("type".to_owned(), Value::String(kind));

            Value::Object(formatted)
        })
        .collect();

    let mut options = state.options.clone();
    place_labels(&mut options, "xAxis", "data", &state.labels);

    let mut extra = serde_json::Map::new();
    if let Some(theme) = state.extra.get("theme") {
        extra.insert("theme".to_owned(), theme.clone());
    }

    Resolved {
        datasets,
        options,
        extra,
    }
}
