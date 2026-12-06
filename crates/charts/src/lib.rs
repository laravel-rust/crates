#![doc = include_str!("../README.md")]

mod adapters;
mod chart;
mod command;
mod config;
mod data;
mod error;
mod json;
mod library;
mod provider;
mod raw;
mod size;
mod spec;
mod template;

pub mod apexcharts;
pub mod billboard;
pub mod chartjs;
pub mod echarts;
pub mod frappe;
pub mod fusioncharts;
pub mod highcharts;
pub mod lightweightcharts;

pub use chart::{Chart, Dataset};
pub use config::ChartsConfig;
pub use data::{ChartData, ChartProps, ChartUpdate};
pub use error::Error;
pub use library::{
    Adapter, ApexCharts, Billboard, ChartJs, ECharts, Frappe, FusionCharts, Highcharts, Library,
    LightweightCharts,
};
pub use provider::ChartsServiceProvider;
pub use raw::Raw;
pub use size::Size;
