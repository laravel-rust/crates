//! Charts drawn with [TradingView Lightweight Charts](https://www.tradingview.com/lightweight-charts/) 5.
//!
//! The license of the library asks for a visible attribution to TradingView. The logo in the
//! corner of the chart is that attribution, so a chart starts with it and there is no helper
//! that removes it. Load the standalone build before the chart's script:
//!
//! ```html
//! <script src="/js/lightweight-charts.standalone.production.js"></script>
//! ```
//!
//! ```
//! use laravel_charts::lightweightcharts::{Chart, Dataset};
//!
//! let chart = Chart::new()
//!     .id("price")
//!     .display_grid(false)
//!     .labels(["2026-01-05", "2026-01-06", "2026-01-07"])
//!     .dataset(
//!         Dataset::new("Price", "candlestick", [
//!             [100.0, 104.0, 99.0, 101.5],
//!             [101.5, 105.0, 101.0, 103.2],
//!             [103.2, 104.0, 102.0, 102.8],
//!         ])
//!         .candle_colors("#26a69a", "#ef5350"),
//!     )
//!     .dataset(Dataset::new("Volume", "histogram", [1200, 1850, 900]).color("#94a3b8").pane(1));
//!
//! assert!(chart.script()?.as_str().contains(
//!     r#"{"time":"2026-01-05","open":100.0,"high":104.0,"low":99.0,"close":101.5}"#
//! ));
//! # Ok::<(), laravel_charts::Error>(())
//! ```
//!
//! The labels are the times: `YYYY-MM-DD` texts or UTC timestamps in seconds, in rising
//! order. A dataset type is a series type: `line`, `area`, `bar`, `candlestick`, `histogram`
//! or `baseline`. A value is a number, the `[open, high, low, close]` of a `bar` or
//! `candlestick`, or an object with the fields of the point. A chart starts with `autoSize`
//! on, so it fills its element.

use serde_json::{Map, Value, json};

use crate::LightweightCharts;
use crate::adapters::Resolved;
use crate::chart::State;

/// A Lightweight Charts chart.
pub type Chart = crate::Chart<LightweightCharts>;

/// A dataset of a Lightweight Charts chart.
pub type Dataset = crate::Dataset<LightweightCharts>;

/// The names of the four values of a bar or candle, in the order they are given.
const OHLC: [&str; 4] = ["open", "high", "low", "close"];

impl crate::Chart<LightweightCharts> {
    /// Shows or hides the price scale and the time scale (`rightPriceScale.visible` and
    /// `timeScale.visible`).
    #[must_use]
    pub fn display_axes(self, axes: bool) -> Self {
        self.with(
            json!({ "rightPriceScale": { "visible": axes }, "timeScale": { "visible": axes } }),
        )
    }

    /// Shows or hides the grid lines (`grid.vertLines.visible` and `grid.horzLines.visible`).
    #[must_use]
    pub fn display_grid(self, grid: bool) -> Self {
        self.with(json!({ "grid": { "vertLines": { "visible": grid }, "horzLines": { "visible": grid } } }))
    }

    /// Shows the time of day on the time scale, for data closer together than a day
    /// (`timeScale.timeVisible`).
    #[must_use]
    pub fn time_visible(self, visible: bool) -> Self {
        self.with(json!({ "timeScale": { "timeVisible": visible } }))
    }

    /// Sets the background and the color of the texts, which is how a dark chart is made
    /// (`layout.background` and `layout.textColor`).
    #[must_use]
    pub fn layout_colors(self, background: impl Into<String>, text: impl Into<String>) -> Self {
        self.with(json!({
            "layout": { "background": { "type": "solid", "color": background.into() }, "textColor": text.into() },
        }))
    }
}

impl crate::Dataset<LightweightCharts> {
    /// Sets the main color of the series: the line of an `area`, the upper line of a
    /// `baseline`, and the `color` of every other type.
    #[must_use]
    pub fn color(self, color: impl Into<String>) -> Self {
        let option = match self.state.kind.to_lowercase().as_str() {
            "area" => "lineColor",
            "baseline" => "topLineColor",
            _ => "color",
        };

        self.option(option, color.into())
    }

    /// Sets the colors of rising and falling bars and candles, wicks and borders included.
    #[must_use]
    pub fn candle_colors(self, up: impl Into<String>, down: impl Into<String>) -> Self {
        let (up, down) = (up.into(), down.into());

        self.with(json!({
            "upColor": up,
            "downColor": down,
            "wickUpColor": up,
            "wickDownColor": down,
            "borderUpColor": up,
            "borderDownColor": down,
        }))
    }

    /// Draws the series in another pane of the chart, counted from `0`: a volume histogram
    /// under the price, for instance.
    #[must_use]
    pub fn pane(self, pane: u32) -> Self {
        self.with(json!({ "pane": pane }))
    }
}

pub(crate) fn resolve(state: &State) -> Resolved {
    let datasets = state
        .datasets
        .iter()
        .map(|dataset| {
            let mut options = dataset.options.clone();
            let pane = options.remove("pane");

            // A point needs a time, so the values stop where the labels do.
            let points: Vec<Value> = dataset
                .values
                .iter()
                .zip(&state.labels)
                .map(|(value, time)| {
                    let mut point = Map::new();
                    point.insert("time".to_owned(), time.clone());

                    match value {
                        Value::Null => {}
                        Value::Array(values) if values.len() == OHLC.len() => {
                            for (name, value) in OHLC.iter().zip(values) {
                                point.insert((*name).to_owned(), value.clone());
                            }
                        }
                        Value::Object(fields) if !crate::raw::has_shape(fields) => {
                            for (name, value) in fields {
                                point.insert(name.clone(), value.clone());
                            }
                        }
                        value => {
                            point.insert("value".to_owned(), value.clone());
                        }
                    }

                    Value::Object(point)
                })
                .collect();

            let mut formatted = Map::new();
            formatted.insert(
                "type".to_owned(),
                Value::String(dataset.kind.to_lowercase()),
            );
            formatted.insert("name".to_owned(), Value::String(dataset.name.clone()));
            formatted.insert("options".to_owned(), Value::Object(options));
            formatted.insert("data".to_owned(), Value::Array(points));
            if let Some(pane) = pane {
                formatted.insert("pane".to_owned(), pane);
            }

            Value::Object(formatted)
        })
        .collect();

    Resolved {
        datasets,
        options: state.options.clone(),
        extra: Map::new(),
    }
}
