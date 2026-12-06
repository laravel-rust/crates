//! Charts drawn with [Billboard.js](https://naver.github.io/billboard.js/) 4.
//!
//! Load the library and its stylesheet before the chart's script. The `pkgd` build includes
//! D3:
//!
//! ```html
//! <link rel="stylesheet" href="/css/billboard.min.css">
//! <script src="/js/billboard.pkgd.min.js"></script>
//! ```
//!
//! ```
//! use laravel_charts::billboard::{Chart, Dataset};
//!
//! let chart = Chart::new()
//!     .id("traffic")
//!     .title("Traffic")
//!     .label("Visits")
//!     .labels(["Mon", "Tue", "Wed", "Thu"])
//!     .dataset(Dataset::new("Organic", "bar", [300, 350, 320, 410]).color("#2563eb"))
//!     .dataset(Dataset::new("Paid", "spline", [120, 90, 150, 170]).color("#f59e0b"));
//!
//! assert!(chart.script()?.as_str().contains(r#""columns":[["Organic",300,350,320,410]]"#));
//! # Ok::<(), laravel_charts::Error>(())
//! ```
//!
//! A dataset type is a Billboard.js chart type: `line`, `spline`, `area`, `bar`, `scatter`,
//! `pie`, `donut`, `gauge`, `polar` and the rest. The labels become the categories of the x
//! axis. For `pie`, `donut`, `gauge` and `polar` each value is a slice named by its label. A
//! chart starts with an x axis of categories.

use serde_json::{Value, json};

use crate::Billboard;
use crate::adapters::{Resolved, padded, place_labels};
use crate::chart::State;

/// A Billboard.js chart.
pub type Chart = crate::Chart<Billboard>;

/// A dataset of a Billboard.js chart.
pub type Dataset = crate::Dataset<Billboard>;

/// The dataset types in which every value is a slice of its own.
const SLICED: [&str; 4] = ["pie", "donut", "gauge", "polar"];

impl crate::Chart<Billboard> {
    /// Shows a title above the chart (`title.text`).
    #[must_use]
    pub fn title(self, title: impl Into<String>) -> Self {
        self.with(json!({ "title": { "text": title.into() } }))
    }

    /// Shows or hides the legend (`legend.show`).
    #[must_use]
    pub fn display_legend(self, legend: bool) -> Self {
        self.with(json!({ "legend": { "show": legend } }))
    }

    /// Places the legend: `bottom`, `right` or `inset` (`legend.position`).
    #[must_use]
    pub fn legend_position(self, position: impl Into<String>) -> Self {
        self.with(json!({ "legend": { "position": position.into() } }))
    }

    /// Shows or hides the tooltip (`tooltip.show`).
    #[must_use]
    pub fn tooltip(self, tooltip: bool) -> Self {
        self.with(json!({ "tooltip": { "show": tooltip } }))
    }

    /// Shows or hides both axes (`axis.x.show` and `axis.y.show`).
    #[must_use]
    pub fn display_axes(self, axes: bool) -> Self {
        self.with(json!({ "axis": { "x": { "show": axes }, "y": { "show": axes } } }))
    }

    /// Names the y axis, with the name beside the middle of the axis (`axis.y.label`).
    #[must_use]
    pub fn label(self, label: impl Into<String>) -> Self {
        self.with(json!({ "axis": { "y": { "label": { "text": label.into(), "position": "outer-middle" } } } }))
    }

    /// Sets the colors the series take in turn (`color.pattern`).
    #[must_use]
    pub fn colors<I, C>(self, colors: I) -> Self
    where
        I: IntoIterator<Item = C>,
        C: Into<String>,
    {
        let colors: Vec<String> = colors.into_iter().map(Into::into).collect();

        self.option("color.pattern", colors)
    }

    /// Writes a text in the hole of a donut (`donut.title`).
    #[must_use]
    pub fn donut(self, title: impl Into<String>) -> Self {
        self.with(json!({ "donut": { "title": title.into() } }))
    }
}

impl crate::Dataset<Billboard> {
    /// Sets the color of the series. For `pie`, `donut`, `gauge` and `polar`, give a list with
    /// one color per slice.
    #[must_use]
    pub fn color(self, color: impl Into<Value>) -> Self {
        self.with(json!({ "color": color.into() }))
    }

    /// Draws the series against another y axis: `y` or `y2`.
    #[must_use]
    pub fn axis(self, axis: impl Into<String>) -> Self {
        self.with(json!({ "axis": axis.into() }))
    }
}

pub(crate) fn resolve(state: &State) -> Resolved {
    let datasets = state
        .datasets
        .iter()
        .map(|dataset| {
            let kind = dataset.kind.to_lowercase();
            let values = padded(&dataset.values, state.labels.len());

            let columns: Vec<Value> = if SLICED.contains(&kind.as_str()) {
                values
                    .into_iter()
                    .enumerate()
                    .map(|(index, value)| {
                        let name = state
                            .labels
                            .get(index)
                            .cloned()
                            .unwrap_or_else(|| json!(format!("#{index}")));

                        json!([name, value])
                    })
                    .collect()
            } else {
                let mut column = vec![Value::String(dataset.name.clone())];
                column.extend(values);

                vec![Value::Array(column)]
            };

            let mut formatted = dataset.options.clone();
            formatted.insert("columns".to_owned(), Value::Array(columns));
            formatted.insert("type".to_owned(), Value::String(kind));

            Value::Object(formatted)
        })
        .collect();

    let mut options = state.options.clone();
    place_labels(&mut options, "axis.x", "categories", &state.labels);

    Resolved {
        datasets,
        options,
        extra: serde_json::Map::new(),
    }
}
