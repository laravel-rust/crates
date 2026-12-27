# Changelog

All notable changes to `laravel-charts` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-charts@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-charts@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-charts@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-charts@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-charts@0.1`.

Nothing changes in how the package is used.

## 0.1.1

- README corrections, found by installing 0.1.0 from crates.io into a new application and following the README alone. The code is the same as 0.1.0.
- Installation now says that the examples need `serde_json`. A new application doesn't depend on it, and the examples didn't compile there.
- The first test under "Testing your application" looked for labels on a page that loads its data, and failed. It now looks for what that page holds.
- The example of rendering in Rust has a view of its own, the view that prints the element and the script apart is shown whole, the options example can be drawn as it is printed, and the output of `make:chart` shows the line it prints the first time.
- Tests that hold the README's examples, its JSON and the output of `make:chart` against the package.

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
