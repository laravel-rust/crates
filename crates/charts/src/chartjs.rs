//! Charts drawn with [Chart.js](https://www.chartjs.org) 4.
//!
//! Load the library before the chart's script, for example from your own `public` directory:
//!
//! ```html
//! <script src="/js/chart.umd.min.js"></script>
//! ```
//!
//! ```
//! use laravel_charts::chartjs::{Chart, Dataset};
//!
//! let chart = Chart::new()
//!     .id("visitors")
//!     .title("Visitors")
//!     .legend_position("bottom")
//!     .labels(["Mon", "Tue", "Wed", "Thu", "Fri"])
//!     .dataset(Dataset::new("Visitors", "line", [120, 190, 170, 220, 260]).color("#4f46e5").fill(false))
//!     .dataset(Dataset::new("Sign-ups", "bar", [12, 19, 7, 15, 22]).background_color("#a5b4fc"));
//!
//! assert!(chart.script()?.as_str().contains("LaravelCharts.mount("));
//! # Ok::<(), laravel_charts::Error>(())
//! ```
//!
//! A dataset type is a Chart.js chart type: `line`, `bar`, `pie`, `doughnut`, `radar`,
//! `polarArea`, `scatter`, `bubble`. Datasets of different types make a mixed chart. A chart
//! starts with `maintainAspectRatio: false`, so it fills its element, and with a y axis that
//! begins at zero.

use serde_json::{Value, json};

use crate::adapters::{FONT_FAMILY, Resolved, padded};
use crate::chart::State;
use crate::{ChartJs, Raw};

/// A Chart.js chart.
pub type Chart = crate::Chart<ChartJs>;

/// A dataset of a Chart.js chart.
pub type Dataset = crate::Dataset<ChartJs>;

impl crate::Chart<ChartJs> {
    /// Hides the legend and the axes when `true`, and shows them when `false`.
    #[must_use]
    pub fn minimalist(self, minimalist: bool) -> Self {
        self.display_legend(!minimalist).display_axes(!minimalist)
    }

    /// Shows or hides the legend (`plugins.legend.display`).
    #[must_use]
    pub fn display_legend(self, legend: bool) -> Self {
        self.with(json!({ "plugins": { "legend": { "display": legend } } }))
    }

    /// Places the legend: `top`, `left`, `bottom`, `right` or `chartArea`
    /// (`plugins.legend.position`).
    #[must_use]
    pub fn legend_position(self, position: impl Into<String>) -> Self {
        self.with(json!({ "plugins": { "legend": { "position": position.into() } } }))
    }

    /// Shows or hides the x and y axes (`scales.x.display` and `scales.y.display`).
    #[must_use]
    pub fn display_axes(self, axes: bool) -> Self {
        self.with(json!({ "scales": { "x": { "display": axes }, "y": { "display": axes } } }))
    }

    /// Shows or hides the radial axis of a radar or polar area chart (`scales.r.display`).
    #[must_use]
    pub fn display_radial_axis(self, axis: bool) -> Self {
        self.with(json!({ "scales": { "r": { "display": axis } } }))
    }

    /// Sets how much of its slot a bar fills, from `0.0` to `1.0`
    /// (`datasets.bar.barPercentage`).
    #[must_use]
    pub fn bar_width(self, width: f64) -> Self {
        self.with(json!({ "datasets": { "bar": { "barPercentage": width } } }))
    }

    /// Draws the bars from left to right when `true` (`indexAxis`).
    #[must_use]
    pub fn horizontal(self, horizontal: bool) -> Self {
        self.with(json!({ "indexAxis": if horizontal { "y" } else { "x" } }))
    }

    /// Shows a title above the chart (`plugins.title`), bold, 14 pixels high and in `#666`.
    /// Change the look afterwards with [`option`](crate::Chart::option), for instance
    /// `option("plugins.title.font.size", 18)`.
    #[must_use]
    pub fn title(self, title: impl Into<String>) -> Self {
        self.with(json!({
            "plugins": { "title": {
                "display": true,
                "text": title.into(),
                "color": "#666",
                "font": { "family": FONT_FAMILY, "size": 14, "weight": "bold" },
            } },
        }))
    }

    /// Registers Chart.js plugins for this chart: the names of JavaScript variables that the
    /// page defines, such as `Raw::new("ChartDataLabels")`. Replaces any earlier ones.
    #[must_use]
    pub fn plugins(self, plugins: impl IntoIterator<Item = Raw>) -> Self {
        let plugins = plugins.into_iter().map(Value::from).collect();

        self.extra("plugins", Value::Array(plugins))
    }
}

impl crate::Dataset<ChartJs> {
    /// Sets the color of the line or of the border of the bars (`borderColor`): one color, or
    /// a list with one color per value.
    #[must_use]
    pub fn color(self, color: impl Into<Value>) -> Self {
        self.with(json!({ "borderColor": color.into() }))
    }

    /// Sets the fill color (`backgroundColor`): one color, or a list with one color per
    /// value, as the slices of a pie need.
    #[must_use]
    pub fn background_color(self, color: impl Into<Value>) -> Self {
        self.with(json!({ "backgroundColor": color.into() }))
    }

    /// Fills the area under a line, or leaves it empty (`fill`).
    #[must_use]
    pub fn fill(self, fill: bool) -> Self {
        self.with(json!({ "fill": fill }))
    }

    /// Rounds a line: `0.0` is straight, `0.4` is gently curved (`tension`).
    #[must_use]
    pub fn line_tension(self, tension: f64) -> Self {
        self.with(json!({ "tension": tension }))
    }

    /// Draws the line dashed, with the given lengths of dash and gap in pixels (`borderDash`).
    /// `[5]` is a common choice.
    #[must_use]
    pub fn dashed(self, dashes: impl IntoIterator<Item = u32>) -> Self {
        self.with(json!({ "borderDash": dashes.into_iter().collect::<Vec<_>>() }))
    }

    /// Shows this text in the legend in place of the dataset's name (`label`).
    #[must_use]
    pub fn label(self, label: impl Into<String>) -> Self {
        self.with(json!({ "label": label.into() }))
    }
}

pub(crate) fn resolve(state: &State) -> Resolved {
    let datasets = state
        .datasets
        .iter()
        .map(|dataset| {
            let mut formatted = dataset.options.clone();
            let label = formatted
                .get("label")
                .cloned()
                .unwrap_or_else(|| Value::String(dataset.name.clone()));

            formatted.insert(
                "data".to_owned(),
                Value::Array(padded(&dataset.values, state.labels.len())),
            );
            formatted.insert("label".to_owned(), label);
            formatted.insert("type".to_owned(), Value::String(dataset.kind.clone()));

            Value::Object(formatted)
        })
        .collect();

    let mut extra = serde_json::Map::new();
    if let Some(plugins) = state.extra.get("plugins") {
        extra.insert("plugins".to_owned(), plugins.clone());
    }

    Resolved {
        datasets,
        options: state.options.clone(),
        extra,
    }
}
