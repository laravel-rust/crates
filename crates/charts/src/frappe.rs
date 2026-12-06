//! Charts drawn with [Frappe Charts](https://frappe.io/charts) 2.
//!
//! Load the library before the chart's script. Its script defines `window["frappe-charts"]`:
//!
//! ```html
//! <script src="/js/frappe-charts.umd.js"></script>
//! ```
//!
//! ```
//! use laravel_charts::frappe::{Chart, Dataset};
//!
//! let chart = Chart::new()
//!     .id("tickets")
//!     .title("Support tickets")
//!     .labels(["Mon", "Tue", "Wed", "Thu", "Fri"])
//!     .dataset(Dataset::new("Opened", "bar", [14, 9, 17, 11, 6]).color("#3490DC"))
//!     .dataset(Dataset::new("Closed", "line", [10, 12, 15, 13, 8]).color("#38C172"));
//!
//! assert!(chart.script()?.as_str().contains(r##""colors":["#3490DC","#38C172"]"##));
//! # Ok::<(), laravel_charts::Error>(())
//! ```
//!
//! A dataset type is `line`, `bar`, `pie` or `percentage`. A chart with a `pie` or
//! `percentage` dataset is of that type. Any other chart is an `axis-mixed` chart, in which
//! each dataset is a line or a set of bars. Call [`kind`](crate::Chart::kind) for another
//! Frappe type, such as `donut` or `heatmap`. Each dataset takes its color from
//! [`color`](crate::Dataset::color), or the next one of the chart's default colors.

use serde_json::{Value, json};

use crate::Frappe;
use crate::adapters::{Resolved, padded};
use crate::chart::State;

/// The colors given, in turn, to datasets without a color of their own.
pub(crate) const COLORS: [&str; 9] = [
    "#E3342F", "#F6993F", "#FFED4A", "#38C172", "#4DC0B5", "#3490DC", "#6574CD", "#9561E2",
    "#F66D9B",
];

/// A Frappe Charts chart.
pub type Chart = crate::Chart<Frappe>;

/// A dataset of a Frappe Charts chart.
pub type Dataset = crate::Dataset<Frappe>;

impl crate::Chart<Frappe> {
    /// Shows a title above the chart (`title`).
    #[must_use]
    pub fn title(self, title: impl Into<String>) -> Self {
        self.with(json!({ "title": title.into() }))
    }

    /// Sets how much of the room between two bars stays empty, from `0.0` to `1.0`
    /// (`barOptions.spaceRatio`). A chart starts with `0.75`. Frappe's own default is `0.5`.
    #[must_use]
    pub fn space_ratio(self, ratio: f64) -> Self {
        self.with(json!({ "barOptions": { "spaceRatio": ratio } }))
    }

    /// Stacks the bars of the datasets on top of each other (`barOptions.stacked`).
    #[must_use]
    pub fn stacked(self, stacked: bool) -> Self {
        self.with(json!({ "barOptions": { "stacked": stacked } }))
    }

    /// Lets the arrow keys move from one data point to the next (`isNavigable`).
    #[must_use]
    pub fn navigable(self, navigable: bool) -> Self {
        self.with(json!({ "isNavigable": navigable }))
    }

    /// Prints each value above its bar or dot (`valuesOverPoints`).
    #[must_use]
    pub fn values_over_points(self, values: bool) -> Self {
        self.with(json!({ "valuesOverPoints": values }))
    }

    /// Hides the dots on the points of a line when `true`. Frappe Charts 2 names the option
    /// the other way round, so this writes `lineOptions.showDots`.
    #[must_use]
    pub fn hide_dots(self, hide: bool) -> Self {
        self.with(json!({ "lineOptions": { "showDots": !hide } }))
    }

    /// Hides the line and keeps the dots when `true` (`lineOptions.hideLine`).
    #[must_use]
    pub fn hide_line(self, hide: bool) -> Self {
        self.with(json!({ "lineOptions": { "hideLine": hide } }))
    }

    /// Colors the line with a gradient that follows the values (`lineOptions.heatline`).
    #[must_use]
    pub fn heatline(self, heatline: bool) -> Self {
        self.with(json!({ "lineOptions": { "heatline": heatline } }))
    }

    /// Sets the colors given, in turn, to the datasets that have no color of their own.
    #[must_use]
    pub fn default_colors<I, C>(self, colors: I) -> Self
    where
        I: IntoIterator<Item = C>,
        C: Into<String>,
    {
        let colors = colors
            .into_iter()
            .map(|color| Value::String(color.into()))
            .collect();

        self.extra("colors", Value::Array(colors))
    }
}

impl crate::Dataset<Frappe> {
    /// Sets the color of the dataset. Frappe takes its colors from the chart, so the color
    /// ends up in the chart's `colors`, at the position of this dataset.
    #[must_use]
    pub fn color(self, color: impl Into<String>) -> Self {
        self.with(json!({ "color": color.into() }))
    }
}

pub(crate) fn resolve(state: &State) -> Resolved {
    let defaults: Vec<Value> = match state.extra.get("colors") {
        Some(Value::Array(colors)) if !colors.is_empty() => colors.clone(),
        _ => COLORS.iter().map(|color| json!(color)).collect(),
    };

    let mut colors = Vec::with_capacity(state.datasets.len());
    let mut next = 0;

    let datasets = state
        .datasets
        .iter()
        .map(|dataset| {
            let mut formatted = dataset.options.clone();

            colors.push(formatted.remove("color").unwrap_or_else(|| {
                let color = defaults[next % defaults.len()].clone();
                next += 1;
                color
            }));

            formatted.insert(
                "values".to_owned(),
                Value::Array(padded(&dataset.values, state.labels.len())),
            );
            formatted.insert("name".to_owned(), Value::String(dataset.name.clone()));
            formatted.insert("chartType".to_owned(), Value::String(dataset.kind.clone()));

            Value::Object(formatted)
        })
        .collect();

    // Colors that were set as an option are the developer's own choice and stay.
    let mut options = state.options.clone();
    if !options.contains_key("colors") && !colors.is_empty() {
        options.insert("colors".to_owned(), Value::Array(colors));
    }

    let mut extra = serde_json::Map::new();
    if let Some(special) = state.extra.get("special") {
        extra.insert("special".to_owned(), special.clone());
    }

    Resolved {
        datasets,
        options,
        extra,
    }
}
