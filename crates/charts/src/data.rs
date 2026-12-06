//! A chart as plain data: for the endpoint a chart loads from, for an update of a chart that
//! is on the page, and for a front-end component.

use laravel::http::{IntoResponse, Json, Response};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::Library;

/// The labels and datasets of a chart, in the format of its library: what the endpoint behind
/// [`Chart::load`](crate::Chart::load) answers with.
///
/// It is made by [`Chart::data`](crate::Chart::data). Return it from a handler and it is sent
/// as JSON:
///
/// ```json
/// {"labels":["Jan","Feb"],"datasets":[{"borderWidth":2,"data":[10,20],"label":"Users","type":"line"}]}
/// ```
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChartData {
    /// The labels the datasets share.
    pub labels: Vec<Value>,
    /// The datasets, as the library expects them.
    pub datasets: Vec<Value>,
}

impl IntoResponse for ChartData {
    fn into_response(self) -> Response {
        Json(self).into_response()
    }
}

/// New labels and datasets for a chart that is already on the page, addressed by its id.
///
/// It is made by [`Chart::update`](crate::Chart::update). In the page, pass it to
/// `LaravelCharts.update(payload.id, payload)`, or dispatch it:
///
/// ```js
/// window.dispatchEvent(new CustomEvent('charts:update', { detail: payload }));
/// ```
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChartUpdate {
    /// The id of the chart to update.
    pub id: String,
    /// The labels the datasets share.
    pub labels: Vec<Value>,
    /// The datasets, as the library expects them.
    pub datasets: Vec<Value>,
}

impl IntoResponse for ChartUpdate {
    fn into_response(self) -> Response {
        Json(self).into_response()
    }
}

/// A whole chart as plain data, for a front-end component that draws it itself.
///
/// It is made by [`Chart::props`](crate::Chart::props) and holds no JavaScript.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChartProps {
    /// The library the chart is meant for.
    pub library: Library,
    /// The type of the chart: its own, or the type of its first dataset.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// The chart's id.
    pub id: String,
    /// The labels the datasets share.
    pub labels: Vec<Value>,
    /// The datasets, as the library expects them.
    pub datasets: Vec<Value>,
    /// The options, as the library expects them, with the labels where the library wants them.
    pub options: Map<String, Value>,
    /// What the library needs besides its options, such as the theme of ECharts.
    pub extra: Map<String, Value>,
    /// The height as a CSS size, or `None` for a chart without a height.
    pub height: Option<String>,
    /// The width as a CSS size, or `None` for a chart as wide as its element.
    pub width: Option<String>,
}
