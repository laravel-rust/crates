//! Charts drawn with [Highcharts](https://www.highcharts.com) 13.
//!
//! Highcharts is a commercial product. Check that its license covers your use before you
//! ship it. Load the library before the chart's script:
//!
//! ```html
//! <script src="/js/highcharts.js"></script>
//! ```
//!
//! ```
//! use laravel_charts::highcharts::{Chart, Dataset};
//!
//! let chart = Chart::new()
//!     .id("revenue")
//!     .title("Revenue")
//!     .label("EUR")
//!     .labels(["Q1", "Q2", "Q3", "Q4"])
//!     .dataset(Dataset::new("2025", "column", [42_000, 51_500, 48_250, 63_900]).color("#0ea5e9"))
//!     .dataset(Dataset::new("2026", "spline", [47_300, 58_100, 55_750, 71_200]).color("#f43f5e"));
//!
//! assert!(chart.script()?.as_str().contains(r#""categories":["Q1","Q2","Q3","Q4"]"#));
//! # Ok::<(), laravel_charts::Error>(())
//! ```
//!
//! A dataset type is a Highcharts series type: `line`, `spline`, `area`, `column`, `bar`,
//! `pie`, `scatter` and the rest. The labels become the categories of the x axis. The values
//! of a `pie` are sent with their labels as `{name, y}`. A chart starts without the
//! Highcharts credits link and without a title.

use serde_json::{Value, json};

use crate::Highcharts;
use crate::adapters::{Resolved, colors, padded, place_labels};
use crate::chart::State;

/// A Highcharts chart.
pub type Chart = crate::Chart<Highcharts>;

/// A dataset of a Highcharts chart.
pub type Dataset = crate::Dataset<Highcharts>;

impl crate::Chart<Highcharts> {
    /// Shows or hides both axes (`xAxis.visible` and `yAxis.visible`).
    #[must_use]
    pub fn display_axes(self, axes: bool) -> Self {
        self.with(json!({ "xAxis": { "visible": axes }, "yAxis": { "visible": axes } }))
    }

    /// Shows or hides the legend (`legend.enabled`).
    #[must_use]
    pub fn display_legend(self, legend: bool) -> Self {
        self.with(json!({ "legend": { "enabled": legend } }))
    }

    /// Turns the labels of the x axis by a number of degrees (`xAxis.labels.rotation`).
    #[must_use]
    pub fn labels_rotation(self, degrees: f64) -> Self {
        self.with(json!({ "xAxis": { "labels": { "rotation": degrees } } }))
    }

    /// Hides the legend and the axes when `true`, and shows them when `false`.
    #[must_use]
    pub fn minimalist(self, minimalist: bool) -> Self {
        self.display_legend(!minimalist).display_axes(!minimalist)
    }

    /// Names the y axis (`yAxis.title.text`).
    #[must_use]
    pub fn label(self, label: impl Into<String>) -> Self {
        self.with(json!({ "yAxis": { "title": { "text": label.into() } } }))
    }

    /// Shows a title above the chart (`title.text`).
    #[must_use]
    pub fn title(self, title: impl Into<String>) -> Self {
        self.with(json!({ "title": { "text": title.into() } }))
    }

    /// Turns a pie into a doughnut whose hole takes this share of the width, in percent
    /// (`plotOptions.pie.innerSize`). `50` is a common choice.
    #[must_use]
    pub fn doughnut(self, hole: u32) -> Self {
        self.with(json!({ "plotOptions": { "pie": { "innerSize": format!("{hole}%") } } }))
    }
}

impl crate::Dataset<Highcharts> {
    /// Sets the color of the series (`color`). For a `pie`, give a list with one color per
    /// slice. Slices without a color of their own keep the colors of Highcharts.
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

            let data = if kind == "pie" {
                let colors = colors(&formatted);
                formatted.remove("color");

                values
                    .into_iter()
                    .enumerate()
                    .map(|(index, value)| {
                        let mut point = json!({ "name": state.labels.get(index), "y": value });
                        if let Some(color) = colors.get(index) {
                            point["color"] = color.clone();
                        }
                        point
                    })
                    .collect()
            } else {
                values
            };

            formatted.insert("data".to_owned(), Value::Array(data));
            formatted.insert("name".to_owned(), Value::String(dataset.name.clone()));
            formatted.insert("type".to_owned(), Value::String(kind));

            Value::Object(formatted)
        })
        .collect();

    let mut options = state.options.clone();
    place_labels(&mut options, "xAxis", "categories", &state.labels);

    Resolved {
        datasets,
        options,
        extra: serde_json::Map::new(),
    }
}
