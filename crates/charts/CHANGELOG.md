# Changelog

All notable changes to `laravel-charts` are documented here.

## 0.1.0

- Charts built in Rust for eight JavaScript libraries, each with a `Chart` and a `Dataset` of its own: Chart.js 4, ECharts 6, Highcharts 13, ApexCharts 8, Billboard.js 4, Frappe Charts 2, FusionCharts 4 and Lightweight Charts 5.
- The builder every library shares: labels, datasets, options that merge, options by path, the type and size of the chart, the spinner, and helpers that write the options of each library.
- The view functions `render_chart(..)`, `chart_container(..)` and `chart_script(..)`, and `render()`, `container()` and `script()` in Rust.
- `Raw`, for callbacks and other JavaScript in options, sealed so that data can't pass for code.
- Charts that load their data from an endpoint with `load(..)`, and `data()` for the endpoint's answer.
- Updates of a chart that is on the page through the `charts:update` event, with `update()` for the payload, and `window.LaravelCharts` for the page's own JavaScript.
- `props()`, the whole chart as plain data for a front-end component.
- The nonce of the request's Content Security Policy on the chart's script and styles.
- The `make:chart` command and the `CHARTS_DEFAULT_LIBRARY` setting.
- `ChartsServiceProvider`, which adds the view functions, the command and the setting, and checks the setting when the application starts.
