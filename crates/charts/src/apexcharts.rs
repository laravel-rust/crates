//! Charts drawn with [ApexCharts](https://apexcharts.com) 8.
//!
//! ApexCharts is free for some uses and needs a commercial license for others. Check that its
//! license covers yours. Load the library before the chart's script:
//!
//! ```html
//! <script src="/js/apexcharts.min.js"></script>
//! ```
//!
//! ```
//! use laravel_charts::apexcharts::{Chart, Dataset};
//!
//! let chart = Chart::new()
//!     .id("sessions")
//!     .title("Sessions")
//!     .curve("smooth")
//!     .toolbar(false)
//!     .labels(["Mon", "Tue", "Wed", "Thu", "Fri"])
//!     .dataset(Dataset::new("Desktop", "area", [440, 505, 414, 671, 227]).color("#6366f1"))
//!     .dataset(Dataset::new("Mobile", "column", [230, 310, 280, 405, 190]).color("#22c55e"));
//!
//! assert!(chart.script()?.as_str().contains(r#""xaxis":{"categories":["Mon","Tue","Wed","Thu","Fri"]}"#));
//! # Ok::<(), laravel_charts::Error>(())
//! ```
//!
//! A dataset type is an ApexCharts series type: `line`, `area`, `column`, `bar`, `scatter`
//! and the rest. Datasets of different types make a mixed chart, and the chart itself is a
//! `line` chart unless you call [`kind`](crate::Chart::kind). A chart whose first dataset is a
//! `pie`, `donut`, `radialBar` or `polarArea` is of that type, with the labels as the names
//! of the slices. A chart starts as high and as wide as its element.

use serde_json::{Value, json};

use crate::ApexCharts;
use crate::adapters::{Resolved, object, padded};
use crate::chart::State;
use crate::json::{get, merge};

/// An ApexCharts chart.
pub type Chart = crate::Chart<ApexCharts>;

/// A dataset of an ApexCharts chart.
pub type Dataset = crate::Dataset<ApexCharts>;

/// The chart types whose values are slices named by the labels.
const CIRCULAR: [&str; 4] = ["pie", "donut", "radialBar", "polarArea"];

impl crate::Chart<ApexCharts> {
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

    /// Places the legend: `top`, `right`, `bottom` or `left` (`legend.position`).
    #[must_use]
    pub fn legend_position(self, position: impl Into<String>) -> Self {
        self.with(json!({ "legend": { "position": position.into() } }))
    }

    /// Shows or hides both axes: the labels, border and ticks of the x axis, and the y axis.
    #[must_use]
    pub fn display_axes(self, axes: bool) -> Self {
        self.with(json!({
            "xaxis": { "labels": { "show": axes }, "axisBorder": { "show": axes }, "axisTicks": { "show": axes } },
            "yaxis": { "show": axes },
        }))
    }

    /// Names the y axis (`yaxis.title.text`).
    #[must_use]
    pub fn label(self, label: impl Into<String>) -> Self {
        self.with(json!({ "yaxis": { "title": { "text": label.into() } } }))
    }

    /// Stacks the series on top of each other (`chart.stacked`).
    #[must_use]
    pub fn stacked(self, stacked: bool) -> Self {
        self.with(json!({ "chart": { "stacked": stacked } }))
    }

    /// Draws the bars from left to right when `true` (`plotOptions.bar.horizontal`). The
    /// chart must be a bar chart for that: call `kind("bar")` too.
    #[must_use]
    pub fn horizontal(self, horizontal: bool) -> Self {
        self.with(json!({ "plotOptions": { "bar": { "horizontal": horizontal } } }))
    }

    /// Shows or hides the toolbar with the zoom and download buttons (`chart.toolbar.show`).
    #[must_use]
    pub fn toolbar(self, toolbar: bool) -> Self {
        self.with(json!({ "chart": { "toolbar": { "show": toolbar } } }))
    }

    /// Sets how lines are drawn: `smooth`, `straight`, `stepline` or `monotoneCubic`
    /// (`stroke.curve`).
    #[must_use]
    pub fn curve(self, curve: impl Into<String>) -> Self {
        self.with(json!({ "stroke": { "curve": curve.into() } }))
    }

    /// Sets the colors the series, or the slices, take in turn (`colors`).
    #[must_use]
    pub fn colors<I, C>(self, colors: I) -> Self
    where
        I: IntoIterator<Item = C>,
        C: Into<String>,
    {
        let colors: Vec<String> = colors.into_iter().map(Into::into).collect();

        self.option("colors", colors)
    }
}

impl crate::Dataset<ApexCharts> {
    /// Sets the color of the series (`color`).
    #[must_use]
    pub fn color(self, color: impl Into<String>) -> Self {
        self.with(json!({ "color": color.into() }))
    }
}

pub(crate) fn resolve(state: &State) -> Resolved {
    let datasets = state
        .datasets
        .iter()
        .map(|dataset| {
            let mut formatted = dataset.options.clone();
            formatted.insert(
                "data".to_owned(),
                Value::Array(padded(&dataset.values, state.labels.len())),
            );
            formatted.insert("name".to_owned(), Value::String(dataset.name.clone()));
            formatted.insert("type".to_owned(), Value::String(dataset.kind.clone()));

            Value::Object(formatted)
        })
        .collect();

    // The chart's own type wins. Without one, a first dataset that is drawn as slices decides,
    // and everything else is a line chart whose series each bring their type.
    let kind = state.kind.clone().unwrap_or_else(|| {
        state
            .datasets
            .first()
            .map(|dataset| dataset.kind.as_str())
            .filter(|kind| CIRCULAR.contains(kind))
            .unwrap_or("line")
            .to_owned()
    });

    let mut options = object(json!({ "chart": { "type": kind } }));
    merge(&mut options, state.options.clone());

    if !state.labels.is_empty() {
        let circular = matches!(get(&options, "chart.type"), Some(Value::String(kind)) if CIRCULAR.contains(&kind.as_str()));
        let labels = Value::Array(state.labels.clone());

        if circular {
            options.insert("labels".to_owned(), labels);
        } else if matches!(options.get("xaxis"), None | Some(Value::Object(_))) {
            crate::json::set(&mut options, "xaxis.categories", labels);
        }
    }

    Resolved {
        datasets,
        options,
        extra: serde_json::Map::new(),
    }
}
