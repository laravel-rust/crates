//! The JavaScript libraries a chart can be drawn with.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::Error;

/// A JavaScript charting library this package can draw with.
///
/// ```
/// use laravel_charts::Library;
///
/// assert_eq!(Library::ChartJs.key(), "chartjs");
/// assert_eq!(Library::ChartJs.name(), "Chart.js");
/// assert_eq!("ECharts".parse::<Library>()?, Library::ECharts);
/// assert_eq!(Library::ALL.len(), 8);
/// # Ok::<(), laravel_charts::Error>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Library {
    /// [ApexCharts](https://apexcharts.com), version 8.
    ApexCharts,
    /// [Billboard.js](https://naver.github.io/billboard.js/), version 4.
    Billboard,
    /// [Chart.js](https://www.chartjs.org), version 4.
    ChartJs,
    /// [Apache ECharts](https://echarts.apache.org), version 6.
    ECharts,
    /// [Frappe Charts](https://frappe.io/charts), version 2.
    Frappe,
    /// [FusionCharts](https://www.fusioncharts.com), version 4.
    FusionCharts,
    /// [Highcharts](https://www.highcharts.com), version 13.
    Highcharts,
    /// [TradingView Lightweight Charts](https://www.tradingview.com/lightweight-charts/), version 5.
    LightweightCharts,
}

impl Library {
    /// Every supported library, in alphabetical order.
    pub const ALL: [Self; 8] = [
        Self::ApexCharts,
        Self::Billboard,
        Self::ChartJs,
        Self::ECharts,
        Self::Frappe,
        Self::FusionCharts,
        Self::Highcharts,
        Self::LightweightCharts,
    ];

    /// The short name used in configuration, by `make:chart` and for the module of the
    /// library, such as `chartjs`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::ApexCharts => "apexcharts",
            Self::Billboard => "billboard",
            Self::ChartJs => "chartjs",
            Self::ECharts => "echarts",
            Self::Frappe => "frappe",
            Self::FusionCharts => "fusioncharts",
            Self::Highcharts => "highcharts",
            Self::LightweightCharts => "lightweightcharts",
        }
    }

    /// The name the library goes by, such as `Chart.js`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::ApexCharts => "ApexCharts",
            Self::Billboard => "Billboard.js",
            Self::ChartJs => "Chart.js",
            Self::ECharts => "ECharts",
            Self::Frappe => "Frappe Charts",
            Self::FusionCharts => "FusionCharts",
            Self::Highcharts => "Highcharts",
            Self::LightweightCharts => "Lightweight Charts",
        }
    }
}

impl fmt::Display for Library {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.key())
    }
}

/// A library is read from its key, in any case: `chartjs`, `ChartJS`, `Highcharts`.
impl FromStr for Library {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let wanted = name.trim();

        Self::ALL
            .into_iter()
            .find(|library| library.key().eq_ignore_ascii_case(wanted))
            .ok_or_else(|| Error::UnknownLibrary(name.to_owned()))
    }
}

/// Ties a [`Chart`](crate::Chart) and its [`Dataset`](crate::Dataset)s to one library, so
/// that only the helpers of that library can be called on them.
///
/// The types that implement it are the eight markers of this crate, one per [`Library`]. It
/// can't be implemented outside the crate.
pub trait Adapter: sealed::Sealed + Send + Sync + 'static {
    /// The library the marker stands for.
    const LIBRARY: Library;
}

mod sealed {
    pub trait Sealed {}
}

macro_rules! adapters {
    ($($(#[$doc:meta])* $marker:ident => $library:ident,)*) => {
        $(
            $(#[$doc])*
            #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
            pub struct $marker;

            impl sealed::Sealed for $marker {}

            impl Adapter for $marker {
                const LIBRARY: Library = Library::$library;
            }
        )*
    };
}

adapters! {
    /// Marks a chart drawn with ApexCharts. Use it through [`apexcharts::Chart`](crate::apexcharts::Chart).
    ApexCharts => ApexCharts,
    /// Marks a chart drawn with Billboard.js. Use it through [`billboard::Chart`](crate::billboard::Chart).
    Billboard => Billboard,
    /// Marks a chart drawn with Chart.js. Use it through [`chartjs::Chart`](crate::chartjs::Chart).
    ChartJs => ChartJs,
    /// Marks a chart drawn with ECharts. Use it through [`echarts::Chart`](crate::echarts::Chart).
    ECharts => ECharts,
    /// Marks a chart drawn with Frappe Charts. Use it through [`frappe::Chart`](crate::frappe::Chart).
    Frappe => Frappe,
    /// Marks a chart drawn with FusionCharts. Use it through [`fusioncharts::Chart`](crate::fusioncharts::Chart).
    FusionCharts => FusionCharts,
    /// Marks a chart drawn with Highcharts. Use it through [`highcharts::Chart`](crate::highcharts::Chart).
    Highcharts => Highcharts,
    /// Marks a chart drawn with Lightweight Charts. Use it through
    /// [`lightweightcharts::Chart`](crate::lightweightcharts::Chart).
    LightweightCharts => LightweightCharts,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_library_is_found_by_its_key_in_any_case() {
        for library in Library::ALL {
            assert_eq!(library.key().parse::<Library>(), Ok(library));
            assert_eq!(library.key().to_uppercase().parse::<Library>(), Ok(library));
            assert_eq!(format!(" {library} ").parse::<Library>(), Ok(library));
            assert_eq!(serde_json::to_value(library).unwrap(), library.key());
        }

        assert_eq!(
            "c3".parse::<Library>(),
            Err(Error::UnknownLibrary("c3".to_owned()))
        );
        assert_eq!(
            Error::UnknownLibrary("c3".to_owned()).to_string(),
            "Unknown library \"c3\". Available libraries: apexcharts, billboard, chartjs, echarts, frappe, \
             fusioncharts, highcharts, lightweightcharts."
        );
    }

    #[test]
    fn the_keys_are_in_alphabetical_order() {
        let keys: Vec<_> = Library::ALL.iter().map(|library| library.key()).collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();

        assert_eq!(keys, sorted);
    }
}
