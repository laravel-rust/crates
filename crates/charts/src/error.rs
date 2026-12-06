/// What can go wrong when a chart is rendered, answered as data or scaffolded.
///
/// A builder never fails while you chain it. A problem it met, such as an id that isn't valid,
/// is kept and reported by the call that produces output.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The chart's id can't be used as an element id.
    #[error(
        "The chart id `{0}` is not valid: an id starts with a letter and holds up to 64 letters, digits, `_` and `-`."
    )]
    InvalidId(String),

    /// There is nothing to draw: no dataset and no URL to load datasets from.
    #[error(
        "The chart has no datasets and no URL to load them from: add a dataset, or call `load` with the URL of its data."
    )]
    NoData,

    /// Options were given as something other than a JSON object.
    #[error("A chart's options are a JSON object, and {0} was given.")]
    OptionsNotAnObject(&'static str),

    /// The chart holds raw JavaScript where only data can go: in an answer for an endpoint,
    /// in an update or in the properties for a front-end component.
    #[error(
        "The chart has raw JavaScript at `{0}`. Code can't travel as JSON: set it in the page instead."
    )]
    RawJavaScript(String),

    /// A raw JavaScript value would end the script it is printed in.
    #[error(
        "The raw JavaScript at `{0}` contains `</script` or `<!--`, which would end the script it is printed in."
    )]
    UnsafeRawJavaScript(String),

    /// An attribute was given a name that isn't an attribute name.
    #[error("`{0}` is not a valid attribute name.")]
    InvalidAttribute(String),

    /// The name isn't one of the supported libraries.
    #[error(
        "Unknown library \"{0}\". Available libraries: apexcharts, billboard, chartjs, echarts, frappe, fusioncharts, highcharts, lightweightcharts."
    )]
    UnknownLibrary(String),

    /// The name given to `make:chart` can't be the name of a Rust module.
    #[error(
        "`{0}` is not a valid chart name: use letters, digits and `_`, starting with a letter, such as `SalesChart`."
    )]
    InvalidName(String),

    /// `make:chart` would overwrite a file.
    #[error("{0} already exists. Pass --force to replace it.")]
    AlreadyExists(String),

    /// `make:chart` couldn't write the chart's file.
    #[error("Couldn't write {path}: {reason}.")]
    Write {
        /// The file that couldn't be written.
        path: String,
        /// What the operating system reported.
        reason: String,
    },
}
