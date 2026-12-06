//! The chart and dataset builders that every library shares.

use std::marker::PhantomData;

use laravel::view::Html;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use crate::spec::{Need, Spec};
use crate::{Adapter, ChartData, ChartProps, ChartUpdate, Error, Library, Size, adapters, json};

/// The loader color a chart starts with.
pub(crate) const LOADER_COLOR: &str = "#22292F";

/// The height a chart starts with, in pixels.
const HEIGHT: u32 = 400;

/// Everything a chart was told, before it is turned into what its library expects.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct State {
    pub library: Library,
    pub id: String,
    pub kind: Option<String>,
    pub labels: Vec<Value>,
    pub datasets: Vec<DatasetState>,
    pub options: Map<String, Value>,
    pub extra: Map<String, Value>,
    pub height: Size,
    pub width: Option<Size>,
    pub loader: bool,
    pub loader_color: String,
    pub url: Option<String>,
    pub attributes: Vec<(String, String)>,
    pub problem: Option<Error>,
}

/// One dataset as it was given.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DatasetState {
    pub name: String,
    pub kind: String,
    pub values: Vec<Value>,
    pub options: Map<String, Value>,
    pub problem: Option<Error>,
}

/// A chart for one JavaScript library.
///
/// You rarely name this type: each library has a module with a `Chart` of its own, such as
/// [`chartjs::Chart`](crate::chartjs::Chart), which is this type with the library filled in.
/// The methods here work for every library. Each library adds helpers of its own that write
/// the options it expects.
///
/// A chart is built by chaining, and no call in the chain fails. A problem, such as an id
/// that isn't valid, is reported by the call that produces output: [`container`](Self::container),
/// [`script`](Self::script), [`render`](Self::render), [`data`](Self::data),
/// [`update`](Self::update) and [`props`](Self::props).
///
/// ```
/// use laravel_charts::chartjs::{Chart, Dataset};
///
/// let chart = Chart::new()
///     .id("signups")
///     .title("Sign-ups")
///     .labels(["Mon", "Tue", "Wed"])
///     .dataset(Dataset::new("This week", "line", [12, 19, 7]).color("#4f46e5"))
///     .dataset(Dataset::new("Last week", "line", [9, 14, 11]).dashed([5]));
///
/// let html = chart.render()?;
/// assert!(html.as_str().contains(r#"<div id="signups""#));
/// # Ok::<(), laravel_charts::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Chart<A: Adapter> {
    pub(crate) state: State,
    adapter: PhantomData<fn() -> A>,
}

impl<A: Adapter> Default for Chart<A> {
    fn default() -> Self {
        Self::new()
    }
}

impl<A: Adapter> Chart<A> {
    /// Creates a chart with the default options of its library, a random id, a height of 400
    /// pixels and a loading spinner.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: State {
                library: A::LIBRARY,
                id: format!("chart_{}", laravel::str::random(16)),
                kind: None,
                labels: Vec::new(),
                datasets: Vec::new(),
                options: adapters::defaults(A::LIBRARY),
                extra: adapters::extra(A::LIBRARY),
                height: Size::from(HEIGHT),
                width: None,
                loader: true,
                loader_color: LOADER_COLOR.to_owned(),
                url: None,
                attributes: Vec::new(),
                problem: None,
            },
            adapter: PhantomData,
        }
    }

    /// The library the chart is drawn with.
    #[must_use]
    pub const fn library(&self) -> Library {
        self.state.library
    }

    /// Gives the chart an id of your own, in place of the random one.
    ///
    /// The id becomes the `id` of the chart's element and the name the page's JavaScript finds
    /// the chart by, so it is what `LaravelCharts.get("sales")` and the `charts:update` event
    /// take. Set one whenever something outside the page refers to the chart. Two charts on a
    /// page need different ids.
    ///
    /// An id starts with a letter and holds up to 64 letters, digits, `_` and `-`. Any other
    /// id is reported as [`Error::InvalidId`] when the chart is rendered.
    #[must_use]
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.state.id = id.into();
        self
    }

    /// The chart's id: yours, or the random one it was created with.
    #[must_use]
    pub fn element_id(&self) -> &str {
        &self.state.id
    }

    /// Sets the labels, replacing any earlier ones.
    ///
    /// Labels are shared by every dataset: the categories of the x axis, the names of the
    /// slices of a pie or, for Lightweight Charts, the times. Give one label per value. A
    /// dataset with fewer values than there are labels is filled up with zeros.
    #[must_use]
    pub fn labels<I, V>(mut self, labels: I) -> Self
    where
        I: IntoIterator<Item = V>,
        V: Into<Value>,
    {
        self.state.labels = labels.into_iter().map(Into::into).collect();
        self
    }

    /// Adds a dataset. Datasets are drawn in the order they are added.
    #[must_use]
    pub fn dataset(mut self, dataset: Dataset<A>) -> Self {
        if self.state.problem.is_none() {
            self.state.problem.clone_from(&dataset.state.problem);
        }
        self.state.datasets.push(dataset.state);
        self
    }

    /// Adds several datasets.
    #[must_use]
    pub fn datasets(mut self, datasets: impl IntoIterator<Item = Dataset<A>>) -> Self {
        for dataset in datasets {
            self = self.dataset(dataset);
        }
        self
    }

    /// Merges options into the chart's options, in the naming of its library.
    ///
    /// Objects merge key by key at any depth, so the defaults and what earlier calls set stay
    /// unless you name them. Everything else replaces what was there, lists included.
    ///
    /// ```
    /// use laravel_charts::echarts::Chart;
    /// use serde_json::json;
    ///
    /// let chart = Chart::new().options(json!({ "tooltip": { "trigger": "axis" } }));
    /// # let _ = chart;
    /// ```
    ///
    /// Options are a JSON object. Anything else is reported as [`Error::OptionsNotAnObject`]
    /// when the chart is rendered.
    #[must_use]
    pub fn options(mut self, options: Value) -> Self {
        match options {
            Value::Object(options) => json::merge(&mut self.state.options, options),
            other => self.problem(Error::OptionsNotAnObject(json::describe(&other))),
        }
        self
    }

    /// Replaces every option, the defaults of the library included.
    #[must_use]
    pub fn replace_options(mut self, options: Value) -> Self {
        match options {
            Value::Object(options) => self.state.options = options,
            other => self.problem(Error::OptionsNotAnObject(json::describe(&other))),
        }
        self
    }

    /// Sets one option by its path, with dots between the names: `plugins.legend.position`.
    ///
    /// ```
    /// use laravel_charts::chartjs::Chart;
    ///
    /// let chart = Chart::new()
    ///     .option("plugins.legend.position", "bottom")
    ///     .option("scales.y.max", 100);
    /// # let _ = chart;
    /// ```
    ///
    /// An option whose own name holds a dot can't be reached this way. Set it with
    /// [`options`](Self::options).
    #[must_use]
    pub fn option(mut self, path: &str, value: impl Into<Value>) -> Self {
        json::set(&mut self.state.options, path, value.into());
        self
    }

    /// Removes every option, the defaults of the library included.
    #[must_use]
    pub fn reset(mut self) -> Self {
        self.state.options.clear();
        self
    }

    /// Sets the type of the whole chart, as the library names it: `bar`, `pie`, `mscombi2d`.
    ///
    /// Without it, the type of the first dataset decides, where the library has a type for
    /// the whole chart at all.
    #[must_use]
    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.state.kind = Some(kind.into());
        self
    }

    /// Sets the height: a number of pixels, or a CSS size such as `"50vh"`. The default is 400
    /// pixels. `0` and `""` print no height at all.
    #[must_use]
    pub fn height(mut self, height: impl Into<Size>) -> Self {
        self.state.height = height.into();
        self
    }

    /// Sets the width: a number of pixels, or a CSS size. Without one the chart is as wide
    /// as the element it sits in.
    #[must_use]
    pub fn width(mut self, width: impl Into<Size>) -> Self {
        self.state.width = Some(width.into());
        self
    }

    /// Shows or hides the spinner that is displayed until the chart is drawn. The chart keeps
    /// its space either way, so the page doesn't move when the chart appears.
    #[must_use]
    pub fn loader(mut self, loader: bool) -> Self {
        self.state.loader = loader;
        self
    }

    /// Sets the color of the spinner, as any CSS color.
    #[must_use]
    pub fn loader_color(mut self, color: impl Into<String>) -> Self {
        self.state.loader_color = color.into();
        self
    }

    /// Lets the browser fetch the chart's data from a URL. The page is sent at once with the
    /// spinner, and the chart is drawn when the data arrives.
    ///
    /// A chart that loads its data needs no datasets of its own. The endpoint answers with
    /// what [`data`](Self::data) returns for a chart of the same library.
    #[must_use]
    pub fn load(mut self, url: impl Into<String>) -> Self {
        self.state.url = Some(url.into());
        self
    }

    /// Adds an attribute to the chart's `<script>` tag, such as `data-turbo-eval`.
    ///
    /// The nonce of a Content Security Policy needs no call: a nonce set for the request with
    /// `laravel::view::use_csp_nonce` is added by itself. A `nonce` set here wins over it.
    ///
    /// The name must be an attribute name, or the chart reports [`Error::InvalidAttribute`]
    /// when it is rendered. The value is escaped.
    #[must_use]
    pub fn script_attribute(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let name = name.into();
        self.state
            .attributes
            .retain(|(existing, _)| *existing != name);
        self.state.attributes.push((name, value.into()));
        self
    }

    /// The chart's element: a `<div>` with the chart's id and size that holds the spinner. The
    /// script draws the chart into it.
    ///
    /// # Errors
    ///
    /// Fails when the chart's id isn't valid, or when the builder met another problem.
    pub fn container(&self) -> Result<Html, Error> {
        Spec::of(&self.state, Need::Element)?
            .container()
            .map(Html::raw)
    }

    /// The `<script>` that draws the chart. Print it after the tag that loads the library.
    ///
    /// Everything that comes from your data is escaped, so no label, name, value or option
    /// can end the script or run as code. Only [`Raw`](crate::Raw) values are printed as code.
    ///
    /// # Errors
    ///
    /// Fails when the chart has no dataset and no URL to load its data from, when its id
    /// isn't valid, or when the builder met another problem.
    pub fn script(&self) -> Result<Html, Error> {
        Spec::of(&self.state, Need::Data)?.script().map(Html::raw)
    }

    /// The element and the script together, inside a `<div data-charts>`.
    ///
    /// Give the result to a view with `View::with_html` and print it with `{{ name }}`:
    ///
    /// ```no_run
    /// use laravel::view::{View, data, view};
    /// use laravel_charts::chartjs::{Chart, Dataset};
    ///
    /// async fn dashboard() -> laravel::Result<View> {
    ///     let chart = Chart::new()
    ///         .labels(["Jan", "Feb", "Mar"])
    ///         .dataset(Dataset::new("Users", "line", [10, 20, 30]));
    ///
    ///     Ok(view("dashboard", data! {}).with_html("chart", chart.render()?))
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails as [`script`](Self::script) does.
    pub fn render(&self) -> Result<Html, Error> {
        Spec::of(&self.state, Need::Data)?
            .render(&[])
            .map(Html::raw)
    }

    /// The labels and the datasets in the format of the library: what the endpoint behind
    /// [`load`](Self::load) answers with.
    ///
    /// Build the chart of the endpoint with the same library as the chart of the page. The
    /// result is a response, so a handler can return it as it is:
    ///
    /// ```no_run
    /// use laravel_charts::ChartData;
    /// use laravel_charts::chartjs::{Chart, Dataset};
    ///
    /// async fn sales() -> laravel::Result<ChartData> {
    ///     let chart = Chart::new()
    ///         .labels(["Jan", "Feb", "Mar"])
    ///         .dataset(Dataset::new("Users", "line", [10, 20, 30]));
    ///
    ///     Ok(chart.data()?)
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when a dataset holds raw JavaScript, which can't travel as JSON, or when the
    /// builder met a problem.
    pub fn data(&self) -> Result<ChartData, Error> {
        let spec = Spec::of(&self.state, Need::Json)?;

        Ok(ChartData {
            labels: spec.labels,
            datasets: spec.datasets,
        })
    }

    /// The chart's id with its labels and datasets: what the `charts:update` event of the
    /// page takes to redraw a chart that is already there.
    ///
    /// Send it over whatever reaches the page, a broadcast channel for instance, and hand it
    /// to `LaravelCharts.update(id, payload)` or dispatch it as the event's detail.
    ///
    /// # Errors
    ///
    /// Fails as [`data`](Self::data) does, and when the chart's id isn't valid.
    pub fn update(&self) -> Result<ChartUpdate, Error> {
        let spec = Spec::of(&self.state, Need::Json)?;

        Ok(ChartUpdate {
            id: spec.id,
            labels: spec.labels,
            datasets: spec.datasets,
        })
    }

    /// The whole chart as plain data, for a front-end component that draws it itself, such
    /// as an Inertia page.
    ///
    /// # Errors
    ///
    /// Fails when the chart holds raw JavaScript anywhere, or when the builder met a problem.
    /// Set callbacks in the component instead.
    pub fn props(&self) -> Result<ChartProps, Error> {
        let spec = Spec::of(&self.state, Need::Json)?;

        if let Some(path) = json::find_raw(&Value::Object(spec.options.clone()), "options")
            .or_else(|| json::find_raw(&Value::Object(spec.extra.clone()), "extra"))
        {
            return Err(Error::RawJavaScript(path));
        }

        Ok(ChartProps {
            library: spec.library,
            kind: spec.kind.or_else(|| {
                self.state
                    .datasets
                    .first()
                    .map(|dataset| dataset.kind.clone())
            }),
            id: spec.id,
            labels: spec.labels,
            datasets: spec.datasets,
            options: spec.options,
            extra: spec.extra,
            height: spec.height,
            width: spec.width,
        })
    }

    /// Merges options given as a `json!` object. The helpers of the libraries are written with it.
    pub(crate) fn with(mut self, options: Value) -> Self {
        if let Value::Object(options) = options {
            json::merge(&mut self.state.options, options);
        }
        self
    }

    /// Sets something the library needs besides its options, such as the theme of ECharts.
    pub(crate) fn extra(mut self, name: &str, value: Value) -> Self {
        self.state.extra.insert(name.to_owned(), value);
        self
    }

    fn problem(&mut self, problem: Error) {
        self.state.problem.get_or_insert(problem);
    }
}

/// A chart can be given to a view as data and drawn there with `{{ render_chart(chart) }}`.
///
/// What is serialized is for the view functions of this crate, in the application that
/// serialized it. For a front-end component, serialize [`Chart::props`] instead.
impl<A: Adapter> Serialize for Chart<A> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Spec::of(&self.state, Need::Data)
            .map_err(serde::ser::Error::custom)?
            .serialize(serializer)
    }
}

/// One series of values in a chart.
///
/// As with [`Chart`], each library has a `Dataset` of its own in its module, such as
/// [`chartjs::Dataset`](crate::chartjs::Dataset), with helpers that write the options that
/// library expects for a series.
///
/// ```
/// use laravel_charts::highcharts::Dataset;
/// use serde_json::json;
///
/// let dataset = Dataset::new("Revenue", "column", [120.5, 98.0, 143.25])
///     .color("#0ea5e9")
///     .options(json!({ "dataLabels": { "enabled": true } }));
/// # let _ = dataset;
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Dataset<A: Adapter> {
    pub(crate) state: DatasetState,
    adapter: PhantomData<fn() -> A>,
}

impl<A: Adapter> Dataset<A> {
    /// Creates a dataset.
    ///
    /// `name` is what the legend shows. `kind` is the type of the series as the library names
    /// it: `line` and `bar` in Chart.js, `column` in Highcharts, `candlestick` in Lightweight
    /// Charts. `values` holds one value per label. A value is a number most of the time, and
    /// can be anything that turns into JSON, such as the `[open, high, low, close]` of a
    /// candle.
    pub fn new<I, V>(name: impl Into<String>, kind: impl Into<String>, values: I) -> Self
    where
        I: IntoIterator<Item = V>,
        V: Into<Value>,
    {
        Self {
            state: DatasetState {
                name: name.into(),
                kind: kind.into(),
                values: values.into_iter().map(Into::into).collect(),
                options: adapters::dataset_defaults(A::LIBRARY),
                problem: None,
            },
            adapter: PhantomData,
        }
    }

    /// Replaces the values.
    #[must_use]
    pub fn values<I, V>(mut self, values: I) -> Self
    where
        I: IntoIterator<Item = V>,
        V: Into<Value>,
    {
        self.state.values = values.into_iter().map(Into::into).collect();
        self
    }

    /// Changes the type of the series.
    #[must_use]
    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.state.kind = kind.into();
        self
    }

    /// Merges options into the options of this series, in the naming of the library. They
    /// merge as the options of a [`Chart`] do.
    #[must_use]
    pub fn options(mut self, options: Value) -> Self {
        match options {
            Value::Object(options) => json::merge(&mut self.state.options, options),
            other => {
                self.state
                    .problem
                    .get_or_insert(Error::OptionsNotAnObject(json::describe(&other)));
            }
        }
        self
    }

    /// Replaces every option of this series, the defaults of the library included.
    #[must_use]
    pub fn replace_options(mut self, options: Value) -> Self {
        match options {
            Value::Object(options) => self.state.options = options,
            other => {
                self.state
                    .problem
                    .get_or_insert(Error::OptionsNotAnObject(json::describe(&other)));
            }
        }
        self
    }

    /// Sets one option of this series by its path, with dots between the names.
    #[must_use]
    pub fn option(mut self, path: &str, value: impl Into<Value>) -> Self {
        json::set(&mut self.state.options, path, value.into());
        self
    }

    /// Merges options given as a `json!` object. The helpers of the libraries are written with it.
    pub(crate) fn with(mut self, options: Value) -> Self {
        if let Value::Object(options) = options {
            json::merge(&mut self.state.options, options);
        }
        self
    }
}
