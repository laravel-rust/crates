# Charts for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-charts.svg)](https://crates.io/crates/laravel-charts)
[![Documentation](https://docs.rs/laravel-charts/badge.svg)](https://docs.rs/laravel-charts)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Charts for your [Laravel Rust](https://laravel.com/rust) application. Build a chart in a handler:

```rust,no_run
use laravel::view::{View, data, view};
use laravel_charts::chartjs::{Chart, Dataset};

pub async fn dashboard() -> View {
    let chart = Chart::new()
        .title("Sign-ups")
        .labels(["Jan", "Feb", "Mar", "Apr"])
        .dataset(Dataset::new("This year", "line", [120, 190, 170, 220]).color("#4f46e5"))
        .dataset(Dataset::new("Last year", "bar", [90, 140, 160, 150]).background_color("#c7d2fe"));

    view("dashboard", data! { chart })
}
```

And print it in the view:

```html
{{ render_chart(chart) }}
```

The chart is drawn in the browser by the JavaScript library you choose. Eight are supported, each with a chart type of its own in Rust: [Chart.js](#chartjs), [ECharts](#echarts), [Highcharts](#highcharts), [ApexCharts](#apexcharts), [Billboard.js](#billboardjs), [Frappe Charts](#frappe-charts), [FusionCharts](#fusioncharts) and [Lightweight Charts](#lightweight-charts). A chart can also [load its data from an endpoint](#loading-data-from-an-endpoint) and be [updated while it is on the page](#updating-a-chart-on-the-page).

This is a community package. It isn't affiliated with, or endorsed by, Laravel.

It is the Laravel Rust counterpart of [consoletvs/charts](https://github.com/ConsoleTVs/Charts) for PHP, version 8. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what.

The JavaScript libraries are not part of the package, and each has a license of its own. Highcharts and FusionCharts are commercial products, ApexCharts is free only for some uses, and Lightweight Charts asks for a visible attribution. Check that the license of your library covers your use.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
- [Usage](#usage)
    - [Building a chart](#building-a-chart)
    - [Printing a chart in a view](#printing-a-chart-in-a-view)
    - [Rendering a chart in Rust](#rendering-a-chart-in-rust)
    - [Loading the library](#loading-the-library)
    - [Chart.js](#chartjs)
    - [ECharts](#echarts)
    - [Highcharts](#highcharts)
    - [ApexCharts](#apexcharts)
    - [Billboard.js](#billboardjs)
    - [Frappe Charts](#frappe-charts)
    - [FusionCharts](#fusioncharts)
    - [Lightweight Charts](#lightweight-charts)
    - [Options and callbacks](#options-and-callbacks)
    - [Loading data from an endpoint](#loading-data-from-an-endpoint)
    - [Updating a chart on the page](#updating-a-chart-on-the-page)
    - [The chart in the page's JavaScript](#the-chart-in-the-pages-javascript)
    - [Front-end components](#front-end-components)
    - [Content Security Policy](#content-security-policy)
    - [Scaffolding a chart](#scaffolding-a-chart)
- [What is escaped](#what-is-escaped)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)
- [Changelog](#changelog)
- [Security vulnerabilities](#security-vulnerabilities)
- [License](#license)

## Requirements

- Laravel Rust 0.7, with [views](https://laravel.com/rust/docs/views)
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-charts@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- The JavaScript library you draw with, loaded by your pages. The package is tested with these versions:

| Library | Tested with | Module | License |
| --- | --- | --- | --- |
| Chart.js | 4.6 | `laravel_charts::chartjs` | MIT |
| ECharts | 6.1 | `laravel_charts::echarts` | Apache-2.0 |
| Highcharts | 13.1 | `laravel_charts::highcharts` | Commercial |
| ApexCharts | 8.10 | `laravel_charts::apexcharts` | Free for some uses, otherwise commercial |
| Billboard.js | 4.1 | `laravel_charts::billboard` | MIT |
| Frappe Charts | 2.3 | `laravel_charts::frappe` | MIT |
| FusionCharts | 4.2 | `laravel_charts::fusioncharts` | Commercial |
| Lightweight Charts | 5.3 | `laravel_charts::lightweightcharts` | Apache-2.0, with attribution to TradingView |

## Installation

Add the crate to your application:

```shell
cargo add laravel-charts
```

The options of a chart are JSON, written with the `json!` macro of `serde_json`. The examples below use it, so add `serde_json` as well if your application doesn't depend on it yet:

```shell
cargo add serde_json
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_charts::ChartsServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ChartsServiceProvider);
        })
}
```

And load the JavaScript library in your layout, before the charts. For Chart.js that is one file from its npm package, copied to your `public` directory:

```html
<head>
    <script src="/js/chart.umd.min.js"></script>
</head>
```

[Loading the library](#loading-the-library) has the file of every library.

The provider adds three things to your application:

- The view functions `render_chart(..)`, `chart_container(..)` and `chart_script(..)`
- The `make:chart` command
- The package's one setting, `CHARTS_DEFAULT_LIBRARY`

Building a chart and rendering it in Rust needs no provider. The package adds no route, no asset and no view of its own.

## Configuration

There is one setting. It names the library that [`make:chart`](#scaffolding-a-chart) uses when you give it none:

```ini
CHARTS_DEFAULT_LIBRARY=chartjs
```

The value is one of `apexcharts`, `billboard`, `chartjs`, `echarts`, `frappe`, `fusioncharts`, `highcharts` and `lightweightcharts`. A value that is none of them stops the application from starting, with a message that lists them.

To set it in code, change the configuration in `with_config`, which runs after the environment was read:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_charts::{ChartsConfig, ChartsServiceProvider, Library};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ChartsServiceProvider);
        })
        .with_config(|config, _env| {
            config.section_mut::<ChartsConfig>().default_library = Library::ECharts.key().to_owned();
        })
}
```

## Usage

### Building a chart

Every library has a module with a `Chart` and a `Dataset`. A chart is built by chaining, and the same calls work for every library:

```rust
use laravel_charts::chartjs::{Chart, Dataset};
use serde_json::json;

let chart = Chart::new()
    .id("sales")
    .labels(["Jan", "Feb", "Mar"])
    .dataset(Dataset::new("Users", "line", [10, 20, 30]))
    .dataset(Dataset::new("Orders", "bar", vec![3, 8, 12]))
    .options(json!({ "scales": { "y": { "max": 50 } } }))
    .option("plugins.legend.position", "bottom")
    .height(300)
    .width("100%")
    .loader_color("#4f46e5");
```

| Call | What it does |
| --- | --- |
| `id("sales")` | Gives the chart an id of your own in place of the random one. It is the `id` of the chart's element and the name [the page's JavaScript](#the-chart-in-the-pages-javascript) finds the chart by. It starts with a letter and holds letters, digits, `_` and `-`. |
| `labels([..])` | Sets the labels the datasets share: the categories of the x axis, the names of the slices of a pie, or the times of Lightweight Charts. |
| `dataset(Dataset::new(name, kind, values))` | Adds a dataset. `kind` is the type of the series as the library names it, and `values` holds one value per label. A dataset with fewer values than there are labels is filled up with zeros. |
| `options(json!({..}))` | Merges options in the naming of the library. See [Options and callbacks](#options-and-callbacks). |
| `option("a.b.c", value)` | Sets one option by its path. |
| `kind("bar")` | Sets the type of the whole chart, where the library has one. Without it the first dataset decides. |
| `height(300)`, `width("50%")` | Sets the size: a number of pixels or a CSS size. A chart starts 400 pixels high and as wide as the element it sits in. |
| `loader(false)`, `loader_color("#4f46e5")` | Hides or colors the spinner shown until the chart is drawn. The chart keeps its space either way, so the page doesn't move when it appears. |
| `load("/charts/sales")` | Lets the browser [fetch the data](#loading-data-from-an-endpoint). |

Labels and values take anything that can be iterated: an array, a `Vec`, or an iterator over the rows of a query.

On top of these, each library has helpers that write its options for you, such as `title(..)` and `display_legend(..)`. They are listed with [each library](#chartjs). The helpers of one library can't be called on a chart of another, because the chart's type knows its library.

No call in the chain fails. A problem, such as an id that isn't valid, is reported by the call that produces output, as a [`laravel_charts::Error`](https://docs.rs/laravel-charts/latest/laravel_charts/enum.Error.html).

### Printing a chart in a view

Give the chart to the view as data, and print it with `render_chart`:

```html
{{ render_chart(chart) }}
```

That prints the chart's element and the script that draws into it, inside a `<div data-charts>`. Arguments after the chart are attributes of that `<div>`:

```html
{{ render_chart(chart, class="rounded border p-4") }}
{{ render_chart(chart, class=["card", "card--wide"], aria_label="Sign-ups per month") }}
{{ render_chart(chart, attrs={"x-show": "open", "data-turbo-permanent": true}) }}
```

An underscore in the name of an argument is written as a dash, so `aria_label` is `aria-label`. `attrs` takes names as they are. `true` writes an attribute without a value, and `false` or `none` leaves it out.

To print the two parts in different places, with the scripts at the end of the page for instance, use `chart_container` and `chart_script`. Here the layout has a `scripts` block before its `</body>`:

```html
{% extends "layout" %}

{% block content %}
    <div class="grid">
        {{ chart_container(chart) }}
    </div>
{% endblock %}

{% block scripts %}
    {{ chart_script(chart) }}
{% endblock %}
```

Don't name the data of a view `render_chart`, `chart_container` or `chart_script`, because data hides a view function of the same name. `chart` is fine.

A list of charts of one library is a `Vec` of that library's `Chart`. Charts of different libraries have different types, so serialize them to put them into one list:

```rust
use laravel_charts::{chartjs, echarts};
use serde_json::Value;

fn charts() -> serde_json::Result<Vec<Value>> {
    let visitors = chartjs::Chart::new()
        .id("visitors")
        .labels(["Mon", "Tue"])
        .dataset(chartjs::Dataset::new("Visitors", "line", [120, 190]));
    let weather = echarts::Chart::new()
        .id("weather")
        .labels(["Mon", "Tue"])
        .dataset(echarts::Dataset::new("Lisbon", "bar", [11.6, 12.7]));

    Ok(vec![serde_json::to_value(visitors)?, serde_json::to_value(weather)?])
}

assert_eq!(charts().unwrap().len(), 2);
```

```html
{% for chart in charts %}
    {{ render_chart(chart) }}
{% endfor %}
```

A chart that can't be drawn fails the page. The error says what is wrong, for example that the chart has no datasets and no URL to load them from.

### Rendering a chart in Rust

The same HTML is available in Rust. `render()` returns the element and the script together, and `container()` and `script()` return them apart. Hand the result to a view with `with_html`, which prints it without escaping:

```rust,no_run
use laravel::view::{View, data, view};
use laravel_charts::chartjs::{Chart, Dataset};

pub async fn report() -> laravel::Result<View> {
    let chart = Chart::new()
        .labels(["Jan", "Feb", "Mar"])
        .dataset(Dataset::new("Users", "line", [10, 20, 30]));

    Ok(view("report", data! { title => "Report" }).with_html("chart", chart.render()?))
}
```

The view, `resources/views/report.html` here, prints it as it is. There is no `render_chart`, because what the view was given is HTML and not a chart:

```html
{{ chart }}
```

### Loading the library

The package prints the script that draws a chart. It doesn't ship the library that script calls: your page loads it, before the chart's script runs. The simplest way is to install the library from npm and serve its browser build from your `public` directory:

```shell
npm install chart.js
mkdir -p public/js
cp node_modules/chart.js/dist/chart.umd.min.js public/js/
```

```html
<script src="/js/chart.umd.min.js"></script>
```

| Library | npm package | Files of the browser build | Global it defines |
| --- | --- | --- | --- |
| Chart.js | `chart.js` | `dist/chart.umd.min.js` | `Chart` |
| ECharts | `echarts` | `dist/echarts.min.js` | `echarts` |
| Highcharts | `highcharts` | `highcharts.js` | `Highcharts` |
| ApexCharts | `apexcharts` | `dist/apexcharts.min.js` | `ApexCharts` |
| Billboard.js | `billboard.js` | `dist/billboard.pkgd.min.js` and `dist/billboard.min.css` | `bb` |
| Frappe Charts | `frappe-charts` | `dist/frappe-charts.umd.js` and `dist/frappe-charts.min.css` | `window["frappe-charts"]` |
| FusionCharts | `fusioncharts` | `fusioncharts.js` and `fusioncharts.charts.js` | `FusionCharts` |
| Lightweight Charts | `lightweight-charts` | `dist/lightweight-charts.standalone.production.js` | `LightweightCharts` |

A CDN serves the same files, if you prefer one. With a bundler such as Vite, import the library in your entry point and assign it to the global of the table, because that is where the chart's script looks for it:

```js
import Chart from 'chart.js/auto';

window.Chart = Chart;
```

The script tag can be anywhere before the end of the page, and it can be deferred. A chart whose library hasn't arrived when the page has finished loading shows no chart, sets `data-chart-state="error"` on its element and says which library is missing in the browser's console.

### Chart.js

```html
<script src="/js/chart.umd.min.js"></script>
```

```rust
use laravel_charts::chartjs::{Chart, Dataset};

let chart = Chart::new()
    .id("visitors")
    .title("Visitors")
    .legend_position("bottom")
    .labels(["Mon", "Tue", "Wed", "Thu", "Fri"])
    .dataset(
        Dataset::new("Visitors", "line", [120, 190, 170, 220, 260])
            .color("#4f46e5")
            .fill(false)
            .line_tension(0.3),
    )
    .dataset(Dataset::new("Sign-ups", "bar", [12, 19, 7, 15, 22]).background_color("#a5b4fc"));
```

A dataset type is a Chart.js chart type: `line`, `bar`, `pie`, `doughnut`, `radar`, `polarArea`, `scatter` or `bubble`. Datasets of different types make a mixed chart. A chart starts with `maintainAspectRatio: false`, so it fills its element, and with a y axis that begins at zero. For a pie or a doughnut, hide the axes with `minimalist(true)` and give the dataset one color per slice:

```rust
use laravel_charts::chartjs::{Chart, Dataset};

let chart = Chart::new()
    .minimalist(true)
    .display_legend(true)
    .labels(["Chrome", "Safari", "Firefox"])
    .dataset(Dataset::new("Share", "doughnut", [62, 24, 14]).background_color(["#4f46e5", "#22c55e", "#f59e0b"]));
```

| Chart helper | Option it writes |
| --- | --- |
| `title(text)` | `plugins.title`, shown, bold, 14 pixels, `#666` |
| `display_legend(bool)` | `plugins.legend.display` |
| `legend_position(position)` | `plugins.legend.position` |
| `display_axes(bool)` | `scales.x.display` and `scales.y.display` |
| `display_radial_axis(bool)` | `scales.r.display` |
| `minimalist(bool)` | Hides the legend and the axes when `true` |
| `bar_width(fraction)` | `datasets.bar.barPercentage` |
| `horizontal(bool)` | `indexAxis` |
| `plugins([Raw::new("ChartDataLabels")])` | The `plugins` of the chart: names of variables the page defines |

| Dataset helper | Option it writes |
| --- | --- |
| `color(color)` | `borderColor`: one color, or a list with one per value |
| `background_color(color)` | `backgroundColor` |
| `fill(bool)` | `fill` |
| `line_tension(tension)` | `tension` |
| `dashed([5])` | `borderDash` |
| `label(text)` | `label`, shown in the legend in place of the name |

### ECharts

```html
<script src="/js/echarts.min.js"></script>
```

```rust
use laravel_charts::echarts::{Chart, Dataset};

let chart = Chart::new()
    .id("temperature")
    .title("Temperature")
    .label("°C")
    .labels(["Jan", "Feb", "Mar", "Apr"])
    .dataset(Dataset::new("Lisbon", "line", [11.6, 12.7, 14.9, 15.9]).color("#f97316"))
    .dataset(Dataset::new("Oslo", "bar", [-4.3, -4.0, -0.2, 4.5]).color("#0ea5e9"));
```

A dataset type is an ECharts series type: `line`, `bar`, `pie`, `scatter`, `radar` and the rest. The labels become the data of the x axis. The values of a `pie` are sent with their labels, as `{name, value}`. A chart starts with its legend, tooltip and both axes shown, and follows the size of its element when that changes.

| Chart helper | Option it writes |
| --- | --- |
| `title(text)` | `title`, shown, bold, 14 pixels, `#666` |
| `label(text)` | `yAxis.name`, beside the middle of the axis |
| `display_legend(bool)` | `legend.show` |
| `tooltip(bool)` | `tooltip.show` |
| `display_axes(bool)` | `xAxis.show` and `yAxis.show`, with their lines and ticks |
| `minimalist(bool)` | Hides the legend, the axes, their labels and the grid lines when `true` |
| `export(bool)` | `toolbox.show`, with the button that saves the chart as an image |
| `theme(name)` | The theme the chart is created with: `dark`, or one the page registered |

| Dataset helper | Option it writes |
| --- | --- |
| `color(color)` | `color` |

### Highcharts

```html
<script src="/js/highcharts.js"></script>
```

```rust
use laravel_charts::highcharts::{Chart, Dataset};

let chart = Chart::new()
    .id("revenue")
    .title("Revenue")
    .label("EUR")
    .labels(["Q1", "Q2", "Q3", "Q4"])
    .dataset(Dataset::new("2025", "column", [42_000, 51_500, 48_250, 63_900]).color("#0ea5e9"))
    .dataset(Dataset::new("2026", "spline", [47_300, 58_100, 55_750, 71_200]).color("#f43f5e"));
```

A dataset type is a Highcharts series type: `line`, `spline`, `area`, `column`, `bar`, `pie`, `scatter` and the rest. The labels become the categories of the x axis. The values of a `pie` are sent with their labels, as `{name, y}`, and a list given to the dataset's `color` holds one color per slice. A chart starts without the Highcharts credits link and without a title.

| Chart helper | Option it writes |
| --- | --- |
| `title(text)` | `title.text` |
| `label(text)` | `yAxis.title.text` |
| `display_legend(bool)` | `legend.enabled` |
| `display_axes(bool)` | `xAxis.visible` and `yAxis.visible` |
| `minimalist(bool)` | Hides the legend and the axes when `true` |
| `labels_rotation(degrees)` | `xAxis.labels.rotation` |
| `doughnut(50)` | `plotOptions.pie.innerSize`, in percent |

| Dataset helper | Option it writes |
| --- | --- |
| `color(color)` | `color`: one color, or for a `pie` a list with one per slice |

### ApexCharts

```html
<script src="/js/apexcharts.min.js"></script>
```

```rust
use laravel_charts::apexcharts::{Chart, Dataset};

let chart = Chart::new()
    .id("sessions")
    .title("Sessions")
    .curve("smooth")
    .toolbar(false)
    .labels(["Mon", "Tue", "Wed", "Thu", "Fri"])
    .dataset(Dataset::new("Desktop", "area", [440, 505, 414, 671, 227]).color("#6366f1"))
    .dataset(Dataset::new("Mobile", "column", [230, 310, 280, 405, 190]).color("#22c55e"));
```

A dataset type is an ApexCharts series type: `line`, `area`, `column`, `bar`, `scatter` and the rest. Datasets of different types make a mixed chart, and the chart itself is a `line` chart unless you call `kind(..)`. Options that belong to one type of chart need that call: horizontal bars, for example, need `kind("bar")` as well as `horizontal(true)`.

A chart whose first dataset is a `pie`, `donut`, `radialBar` or `polarArea` is of that type, with the labels as the names of the slices:

```rust
use laravel_charts::apexcharts::{Chart, Dataset};

let chart = Chart::new()
    .colors(["#4f46e5", "#22c55e", "#f59e0b"])
    .legend_position("bottom")
    .labels(["Chrome", "Safari", "Firefox"])
    .dataset(Dataset::new("Share", "donut", [62, 24, 14]));
```

| Chart helper | Option it writes |
| --- | --- |
| `title(text)` | `title.text` |
| `label(text)` | `yaxis.title.text` |
| `display_legend(bool)` | `legend.show` |
| `legend_position(position)` | `legend.position` |
| `display_axes(bool)` | The labels, border and ticks of `xaxis`, and `yaxis.show` |
| `stacked(bool)` | `chart.stacked` |
| `horizontal(bool)` | `plotOptions.bar.horizontal` |
| `toolbar(bool)` | `chart.toolbar.show` |
| `curve(curve)` | `stroke.curve` |
| `colors([..])` | `colors` |

| Dataset helper | Option it writes |
| --- | --- |
| `color(color)` | `color` |

### Billboard.js

```html
<link rel="stylesheet" href="/css/billboard.min.css">
<script src="/js/billboard.pkgd.min.js"></script>
```

```rust
use laravel_charts::billboard::{Chart, Dataset};

let chart = Chart::new()
    .id("traffic")
    .title("Traffic")
    .label("Visits")
    .labels(["Mon", "Tue", "Wed", "Thu"])
    .dataset(Dataset::new("Organic", "bar", [300, 350, 320, 410]).color("#2563eb"))
    .dataset(Dataset::new("Paid", "spline", [120, 90, 150, 170]).color("#f59e0b"));
```

A dataset type is a Billboard.js chart type: `line`, `spline`, `area`, `bar`, `scatter`, `pie`, `donut`, `gauge`, `polar` and the rest. The labels become the categories of the x axis. For `pie`, `donut`, `gauge` and `polar`, each value is a slice named by its label, and a list given to the dataset's `color` holds one color per slice. The `pkgd` build includes D3, and the charts need the stylesheet.

| Chart helper | Option it writes |
| --- | --- |
| `title(text)` | `title.text` |
| `label(text)` | `axis.y.label`, beside the middle of the axis |
| `display_legend(bool)` | `legend.show` |
| `legend_position(position)` | `legend.position` |
| `tooltip(bool)` | `tooltip.show` |
| `display_axes(bool)` | `axis.x.show` and `axis.y.show` |
| `colors([..])` | `color.pattern` |
| `donut(text)` | `donut.title` |

| Dataset helper | Option it writes |
| --- | --- |
| `color(color)` | The color of the series, or a list with one color per slice |
| `axis("y2")` | The y axis the series is drawn against |

### Frappe Charts

```html
<link rel="stylesheet" href="/css/frappe-charts.min.css">
<script src="/js/frappe-charts.umd.js"></script>
```

```rust
use laravel_charts::frappe::{Chart, Dataset};

let chart = Chart::new()
    .id("tickets")
    .title("Support tickets")
    .labels(["Mon", "Tue", "Wed", "Thu", "Fri"])
    .dataset(Dataset::new("Opened", "bar", [14, 9, 17, 11, 6]).color("#3490DC"))
    .dataset(Dataset::new("Closed", "line", [10, 12, 15, 13, 8]).color("#38C172"));
```

A dataset type is `line`, `bar`, `pie` or `percentage`. A chart with a `pie` or `percentage` dataset is of that type. Any other chart is an `axis-mixed` chart, in which each dataset is a line or a set of bars. Call `kind(..)` for another Frappe type, such as `donut`. Frappe takes its colors from the chart, so each dataset's `color` ends up in the chart's `colors`, and a dataset without one gets the next of the chart's default colors.

| Chart helper | Option it writes |
| --- | --- |
| `title(text)` | `title` |
| `space_ratio(ratio)` | `barOptions.spaceRatio`. A chart starts with `0.75` |
| `stacked(bool)` | `barOptions.stacked` |
| `navigable(bool)` | `isNavigable` |
| `values_over_points(bool)` | `valuesOverPoints` |
| `hide_dots(bool)` | `lineOptions.showDots`, the other way round |
| `hide_line(bool)` | `lineOptions.hideLine` |
| `heatline(bool)` | `lineOptions.heatline` |
| `default_colors([..])` | The colors for datasets without one of their own |

| Dataset helper | Option it writes |
| --- | --- |
| `color(color)` | The dataset's place in the chart's `colors` |

### FusionCharts

```html
<script src="/js/fusioncharts.js"></script>
<script src="/js/fusioncharts.charts.js"></script>
```

```rust
use laravel_charts::fusioncharts::{Chart, Dataset};

let chart = Chart::new()
    .id("orders")
    .title("Orders")
    .subtitle("Last four weeks")
    .label("Orders")
    .labels(["W1", "W2", "W3", "W4"])
    .dataset(Dataset::new("Web", "column2d", [320, 410, 380, 450]).color("#3490DC"))
    .dataset(Dataset::new("Shops", "line", [210, 190, 240, 260]).color("#E3342F"));
```

A dataset type is what FusionCharts can render a series as: `column2d`, `line`, `area` and so on. The chart itself is a combination chart, `mscombi2d`, in which every dataset is drawn as its own type. The exceptions are the types the chart keeps: when the type of the chart, or of its first dataset, is `pie2d` or `doughnut2d`, the chart is of that type. `keep_type(..)` adds a type to keep, and `combo_type(..)` sets another combination chart. The options are the attributes of the `chart` object of FusionCharts' data source. FusionCharts draws a watermark until a license is applied.

```rust
use laravel_charts::fusioncharts::{Chart, Dataset};

let chart = Chart::new()
    .labels(["Chrome", "Safari", "Firefox"])
    .dataset(Dataset::new("Share", "doughnut2d", [62, 24, 14]).color(["#4f46e5", "#22c55e", "#f59e0b"]));
```

| Chart helper | Option it writes |
| --- | --- |
| `title(text)` | `caption`, bold, 16 pixels, `#3D4852` |
| `subtitle(text)` | `subCaption`, bold, 12 pixels, `#3D4852` |
| `label(text)` | `yAxisName` |
| `export(bool)` | `exportenabled`, with the export made in the browser |
| `keep_type(kind)` | One more type the chart keeps as its own |
| `combo_type(kind)` | The combination chart that draws the datasets |

| Dataset helper | Option it writes |
| --- | --- |
| `color(color)` | `color`: one color, or for a kept type a list with one per slice |

### Lightweight Charts

```html
<script src="/js/lightweight-charts.standalone.production.js"></script>
```

```rust
use laravel_charts::lightweightcharts::{Chart, Dataset};

let chart = Chart::new()
    .id("price")
    .display_grid(false)
    .labels(["2026-01-05", "2026-01-06", "2026-01-07"])
    .dataset(
        Dataset::new("Price", "candlestick", [
            [100.0, 104.0, 99.0, 101.5],
            [101.5, 105.0, 101.0, 103.2],
            [103.2, 104.0, 102.0, 102.8],
        ])
        .candle_colors("#26a69a", "#ef5350"),
    )
    .dataset(Dataset::new("Volume", "histogram", [1200, 1850, 900]).color("#94a3b8").pane(1));
```

The labels are the times: `YYYY-MM-DD` texts or UTC timestamps in seconds, in rising order. A dataset type is a series type: `line`, `area`, `bar`, `candlestick`, `histogram` or `baseline`. A value is a number, the `[open, high, low, close]` of a `bar` or `candlestick`, or a `json!` object with the fields of the point. Values without a label are left out, because a point needs a time.

The license of the library asks for a visible attribution to TradingView. The logo in the corner of the chart is that attribution, so a chart starts with it and there is no helper that removes it. Turn it off with `option("layout.attributionLogo", false)` only when your page carries the notice and the link the license asks for.

| Chart helper | Option it writes |
| --- | --- |
| `display_axes(bool)` | `rightPriceScale.visible` and `timeScale.visible` |
| `display_grid(bool)` | `grid.vertLines.visible` and `grid.horzLines.visible` |
| `time_visible(bool)` | `timeScale.timeVisible` |
| `layout_colors(background, text)` | `layout.background` and `layout.textColor` |

| Dataset helper | Option it writes |
| --- | --- |
| `color(color)` | `lineColor` of an `area`, `topLineColor` of a `baseline`, `color` of the others |
| `candle_colors(up, down)` | The colors of rising and falling bars and candles, wicks and borders included |
| `pane(1)` | The pane the series is drawn in, counted from `0` |

### Options and callbacks

`options` takes the options of the library, in the library's own naming, so whatever the library can do is within reach:

```rust
use laravel_charts::echarts::{Chart, Dataset};
use serde_json::json;

let chart = Chart::new()
    .labels(["Mon", "Tue", "Wed"])
    .dataset(Dataset::new("Visits", "line", [320, 410, 380]))
    .options(json!({
        "tooltip": { "trigger": "axis" },
        "grid": { "left": 48, "right": 16 },
    }));
```

Options merge into the ones the chart already has. Objects merge key by key at any depth, so the defaults and what earlier calls set stay unless you name them. Everything else replaces what was there, lists included. `replace_options(..)` replaces every option, `reset()` removes them all, and both take the defaults of the library with them. A `Dataset` has the same `options`, `replace_options` and `option` for the options of its series.

Options are data, and data can't hold a function. Where a library wants a callback, such as a tooltip formatter or a click handler, wrap the JavaScript in `Raw`. It is printed as code:

```rust
use laravel_charts::Raw;
use laravel_charts::chartjs::{Chart, Dataset};
use serde_json::json;

let chart = Chart::new()
    .labels(["Coffee", "Tea"])
    .dataset(Dataset::new("Revenue", "bar", [320, 140]))
    .options(json!({
        "plugins": { "tooltip": { "callbacks": {
            "label": Raw::new("(item) => item.formattedValue + ' EUR'"),
        } } },
    }))
    .option("onClick", Raw::new("function (event, items) { window.location = '/orders'; }"));
```

A raw value runs in your visitors' browsers with the page's privileges. Keep it a constant you wrote, and never build it from a request, from a database value or from anything else that somebody outside your team can change. Pass such values as normal options, which are escaped.

Three more things about raw values:

- A raw value works wherever a chart is printed, in a view or in Rust. It is sealed with a key that only the running application has, so no data can pass for one. A JSON object that merely looks like a raw value is printed as data.
- Code can't travel as JSON. [`data()`](#loading-data-from-an-endpoint) and [`update()`](#updating-a-chart-on-the-page) fail for a chart with a raw value in a dataset, and [`props()`](#front-end-components) fails for one with a raw value anywhere.
- A raw value that contains `</script` or `<!--` is refused, because it would end the script it is printed in.

### Loading data from an endpoint

For a slow query, or for data that changes while the page is open, let the browser fetch the data. The page is sent at once with the spinner, and the chart is drawn when the answer arrives. Here the dashboard from the top of this page gets a chart that loads its data, and a second handler answers with that data:

```rust,no_run
use laravel::view::{View, data, view};
use laravel_charts::ChartData;
use laravel_charts::chartjs::{Chart, Dataset};

/// The page: a chart with a URL, and no datasets of its own.
pub async fn dashboard() -> View {
    let chart = Chart::new().id("sales").title("Sales").load("/charts/sales");

    view("dashboard", data! { chart })
}

/// The endpoint: a chart of the same library, answered as its data.
pub async fn sales() -> laravel::Result<ChartData> {
    let chart = Chart::new()
        .labels(["Jan", "Feb", "Mar"])
        .dataset(Dataset::new("Users", "line", [10, 20, 30]));

    Ok(chart.data()?)
}
```

```rust,ignore
route.get("/dashboard", dashboard);
route.get("/charts/sales", sales);
```

`data()` returns the labels and the datasets in the format of the library, and the result is a response that is sent as JSON:

```json
{"labels":["Jan","Feb","Mar"],"datasets":[{"borderWidth":2,"data":[10,20,30],"label":"Users","type":"line"}]}
```

Build the chart of the endpoint with the same library as the chart of the page, so the datasets are in the format the page expects. The options stay with the page. Labels set on the chart of the page are used until the endpoint sends others.

To fetch again, call `refresh` in the page. With a URL it fetches from there, and keeps that URL for the next time:

```html
<button onclick="LaravelCharts.refresh('sales')">Reload</button>
<button onclick="LaravelCharts.refresh('sales', '/charts/sales?year=2025')">2025</button>
```

While a request is running, the chart is hidden behind its spinner. A request that fails leaves `data-chart-state="error"` on the chart's element and a message in the browser's console.

### Updating a chart on the page

A chart that is on the page can take new labels and datasets without being drawn again. The page listens for a `charts:update` event on `window`, whose detail names the chart and carries the data:

```js
window.dispatchEvent(new CustomEvent('charts:update', {
    detail: { id: 'sales', labels: ['Jan', 'Feb'], datasets: [/* in the format of the library */] },
}));
```

`update()` builds that detail in Rust, so the datasets are in the right format. The result serializes to JSON, and a handler can return it as it is. Send it to the page over whatever reaches it, a broadcast channel for instance:

```rust
use laravel_charts::chartjs::{Chart, Dataset};
use laravel_charts::{ChartUpdate, Error};

fn sales_update() -> Result<ChartUpdate, Error> {
    Chart::new()
        .id("sales")
        .labels(["Jan", "Feb"])
        .dataset(Dataset::new("Users", "line", [12, 31]))
        .update()
}

let update = sales_update().unwrap();

assert_eq!(update.id, "sales");
assert_eq!(update.labels, ["Jan", "Feb"]);
```

```json
{"id":"sales","labels":["Jan","Feb"],"datasets":[{"borderWidth":2,"data":[12,31],"label":"Users","type":"line"}]}
```

The id is how the event finds its chart, so give the chart an id of your own with `id(..)`. `labels` may be left out of the detail to keep the labels the chart has. Series that are not in the new datasets are removed. The options are not part of an update.

### The chart in the page's JavaScript

The script of the first chart on a page defines `window.LaravelCharts`. Every chart of the page is known to it by its id:

| Call | What it does |
| --- | --- |
| `LaravelCharts.get('sales')` | The chart's record, or `null` when the page has no such chart. Its `chart` is the object of the library, such as a Chart.js `Chart` or an ECharts instance, once the chart is drawn. It also has `update(payload)` and `refresh(url)` for this chart. |
| `LaravelCharts.update('sales', payload)` | Gives the chart new data. `payload` is `{labels, datasets}` or the datasets alone. Returns `false` for a chart that isn't drawn. |
| `LaravelCharts.refresh('sales', url)` | Fetches the chart's data again, from `url` when one is given. Returns a promise. |

```js
const record = LaravelCharts.get('sales');

record.chart.data.datasets[0].hidden = true;
record.chart.update();
```

The chart's element carries `data-chart-state`, which is `loading`, `ready` or `error`, and receives three events that bubble: `charts:ready` when the chart is drawn, `charts:updated` after an update, and `charts:error` when the library is missing or the data can't be fetched. Each has the chart's id and the object of the library in its `detail`:

```js
document.addEventListener('charts:ready', (event) => {
    console.log(event.detail.id, event.detail.chart);
});
```

A script that runs twice for an element that is still there draws nothing twice. When the element was replaced by a new one with the same id, as Turbo does when it restores a page, the chart is drawn again into the new element on `turbo:load`, `turbolinks:load` and `livewire:navigated`, and the chart of an element that is gone is destroyed.

### Front-end components

For a component that draws the chart itself, in an Inertia page for instance, `props()` returns the whole chart as plain data: the library, the type, the id, the labels, the datasets and options in the format of the library, and the size.

```rust
use laravel_charts::highcharts::{Chart, Dataset};
use laravel_charts::{ChartProps, Error};

fn revenue() -> Result<ChartProps, Error> {
    Chart::new()
        .id("revenue")
        .labels(["Q1", "Q2"])
        .dataset(Dataset::new("2026", "column", [47_300, 58_100]))
        .props()
}

let props = revenue().unwrap();

assert_eq!(props.id, "revenue");
assert_eq!(props.options["xAxis"]["categories"], serde_json::json!(["Q1", "Q2"]));
```

```json
{
    "library": "highcharts",
    "type": "column",
    "id": "revenue",
    "labels": ["Q1", "Q2"],
    "datasets": [{ "data": [47300, 58100], "name": "2026", "type": "column" }],
    "options": {
        "credits": { "enabled": false },
        "title": { "text": null },
        "xAxis": { "categories": ["Q1", "Q2"] }
    },
    "extra": {},
    "height": "400px",
    "width": null
}
```

`props()` fails for a chart with a raw value, because code can't be sent as JSON without the front end evaluating it. Set callbacks in the component.

Serializing the chart itself is something else: that is what a view takes, for `render_chart`. Don't send it to a browser.

### Content Security Policy

The chart's script is inline, and its element has inline styles. A policy that only allows scripts and styles carrying a nonce needs that nonce on both. When your application sets one for the request with `laravel::view::use_csp_nonce`, as the [framework's documentation](https://laravel.com/rust/docs/templates) shows, the charts pick it up by themselves:

- The `<script>` gets the nonce.
- The styles of the element move from `style` attributes, which a nonce can't allow, into a `<style>` with the nonce.

```html
<div id="sales" class="laravel-chart" data-chart="chartjs" data-chart-state="loading">
    <style nonce="...">#sales{position:relative;height:400px}...</style>
    ...
</div>
<script nonce="...">...</script>
```

To use another nonce for one chart, set it with `script_attribute("nonce", ..)`. Remember the tag that loads the library, which needs the nonce too:

```html
<script src="/js/chart.umd.min.js" nonce="{{ csp_nonce() }}"></script>
```

What the library does with styles is up to the library. Chart.js, ECharts and Lightweight Charts draw on a canvas and work under such a policy. Libraries that write inline styles into their own markup may need `style-src` to allow them.

### Scaffolding a chart

`make:chart` writes a module with a chart to start from:

```shell
laravel make:chart SalesChart highcharts
```

```text
[Charts] Creating chart...
[Charts] Chart created! - Location: src/charts/sales_chart.rs
Add `pub mod charts;` to src/lib.rs to use it.
```

The last line is printed until `src/lib.rs` declares the module.

The file holds a function that returns a chart of the library. Put there what every use of the chart shares: its title, size and colors. The labels and the datasets usually come from the handler that shows the chart:

```rust
use laravel_charts::highcharts::{Chart, Dataset};

/// Builds the chart. This is what `make:chart` wrote.
#[must_use]
pub fn sales_chart() -> Chart {
    Chart::new().id("sales_chart")
}

// In a handler:
let chart = sales_chart()
    .labels(["Jan", "Feb", "Mar"])
    .dataset(Dataset::new("Users", "column", [10, 20, 30]));
```

The command also adds `pub mod sales_chart;` to `src/charts/mod.rs`, or to `src/charts.rs` when your application has that file. `pub mod charts;` in `src/lib.rs` is yours to add, once. The library is optional and defaults to [`CHARTS_DEFAULT_LIBRARY`](#configuration). An existing file is kept unless you pass `--force`.

## What is escaped

Everything that comes from your data is printed so that it stays data:

- Labels, names, values, options and URLs are written into the script as JSON in which `<`, `>`, `&`, both quotes, the backtick and the line separators are `\uXXXX` escapes. Nothing in them can end the script or a string, and only a [`Raw`](#options-and-callbacks) value is printed as code. A label of `</script><script>alert(1)</script>` arrives in the page as `"\u003C/script\u003E\u003Cscript\u003Ealert(1)\u003C/script\u003E"`.
- The id of a chart must start with a letter and hold only letters, digits, `_` and `-`. Any other id is an error.
- Sizes and the color of the spinner keep only the characters that sizes and colors are written with, so they can't end the style they are printed in.
- Attribute values are escaped, and attribute names must be names.

That covers the page as it is sent. What a library does with a text once it has it is up to the library, and they differ:

- Chart.js, ECharts, Frappe Charts and Lightweight Charts show labels and names as text.
- ApexCharts writes the label of a category into its tooltip as HTML, and Billboard.js reads labels and names as HTML in its tooltip. The package gives both a formatter that escapes them first, so they are shown as text. A formatter of your own replaces it.
- Highcharts and FusionCharts read a small set of HTML tags in texts, such as `<b>`, and remove scripts and event handlers themselves.

Before this release, every library was given labels, names and titles made of script tags and event handlers in a real browser, and the charts were hovered over. No code ran in any of the eight, in the versions listed under [Requirements](#requirements). Markup is another matter: Highcharts and FusionCharts do show the tags they allow, so escape a text yourself where it must appear exactly as it was typed.

## Testing your application

The examples here test the two routes of [Loading data from an endpoint](#loading-data-from-an-endpoint).

A page with a chart holds the chart's element and its script, so a test can look for the library, the id and what the script was given. For a chart that loads its data, that is the URL:

```rust,ignore
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_dashboard_shows_the_sales_chart(app: Application) {
    app.get("/dashboard")
        .await
        .assert_ok()
        .assert_see_html(r#"<div id="sales" class="laravel-chart" data-chart="chartjs""#)
        .assert_see_html(r#""url":"/charts/sales""#);
}
```

A chart with datasets of its own has them in the page instead, so look for those: `assert_see_html(r#""labels":["Jan","Feb","Mar"]"#)`.

An endpoint that answers with `data()` is JSON:

```rust,ignore
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn the_sales_endpoint_answers_with_the_datasets(app: Application) {
    app.get("/charts/sales")
        .await
        .assert_ok()
        .assert_json_path("labels", json!(["Jan", "Feb", "Mar"]))
        .assert_json_path("datasets.0.label", "Users")
        .assert_json_path("datasets.0.data", json!([10, 20, 30]));
}
```

The datasets and options a chart turns into can be checked without a request, because `props()` returns them as data:

```rust
use laravel_charts::chartjs::{Chart, Dataset};
use serde_json::json;

let chart = Chart::new()
    .labels(["Jan", "Feb", "Mar"])
    .dataset(Dataset::new("Users", "line", [10, 20]).color("#4f46e5"));

let props = chart.props().unwrap();

assert_eq!(
    props.datasets,
    [json!({ "borderWidth": 2, "borderColor": "#4f46e5", "data": [10, 20, 0], "label": "Users", "type": "line" })]
);
```

Give a chart an id in tests. A chart without one gets a random id each time it is built.

## Coming from the PHP package

| consoletvs/charts 8 | laravel-charts |
| --- | --- |
| `new \ConsoleTVs\Charts\Classes\Chartjs\Chart` | `laravel_charts::chartjs::Chart::new()` |
| `php artisan make:chart SalesChart highcharts`, a class in `app/Charts` | `make:chart SalesChart highcharts`, a function in `src/charts/sales_chart.rs` |
| `$chart->labels([..])` | `.labels([..])` |
| `$chart->dataset($name, $type, $data)->color(..)` | `.dataset(Dataset::new(name, kind, values).color(..))` |
| `$chart->options([..])` | `.options(json!({..}))`, and `.option("a.b", value)` for one option |
| `$chart->options([..], true)`, `reset()` | `.replace_options(..)`, `.reset()` |
| `$chart->type('bar')` | `.kind("bar")` |
| `id()`, `height()`, `width()`, `loader()`, `loaderColor()` | `id`, `height`, `width`, `loader`, `loader_color` |
| `<x-charts::chart :chart="$chart" class=".." />` | `{{ render_chart(chart, class="..") }}` |
| `{!! $chart->container() !!}`, `{!! $chart->script() !!}` | `{{ chart_container(chart) }}`, `{{ chart_script(chart) }}`, or `chart.container()?` and `chart.script()?` in Rust |
| `$chart->load($url)` | `.load(url)` |
| `$chart->api()`, `apiWithLabels()` | `chart.data()?`, which is a response |
| `$chart->updatePayload()` | `chart.update()?` |
| `$chart->toArray()`, `json_encode($chart)` | `chart.props()?` |
| `$chart->rawObject('..')`, `new Raw('..')` | `Raw::new("..")` |
| `$chart->plugins(['ChartDataLabels'])` | `.plugins([Raw::new("ChartDataLabels")])` |
| `setScriptAttribute('nonce', $nonce)` | Nothing: the nonce of the request is used. `.script_attribute(name, value)` for other attributes |
| `window.<id>` | `LaravelCharts.get(id).chart` |
| `<id>_refresh(url)`, `<id>_update(payload)` | `LaravelCharts.refresh(id, url)`, `LaravelCharts.update(id, payload)` |
| The `charts:update` event | The same event, with the same detail |
| `default_library` in `config/charts.php` | `CHARTS_DEFAULT_LIBRARY` |

The helpers have the names they have in PHP, written the way Rust writes names: `displayLegend` is `display_legend`, `lineTension` is `line_tension`, `labelsRotation` is `labels_rotation`. Three are named differently: `isNavigable` is `navigable`, `displayAxes($axes, true)` of Chart.js is `display_radial_axis`, and the public properties `$keepType`, `$comboType`, `$theme` and `$default_colors` are the calls `keep_type`, `combo_type`, `theme` and `default_colors`.

Some things work differently, and here is why:

- **A chart is a value that is built by chaining.** `dataset` takes a `Dataset` and returns the chart, where PHP returns the dataset. A chain that keeps returning the chart is how builders read in Rust, and it leaves no mutable dataset to hold on to.
- **Each library has its own type.** `chartjs::Chart` and `echarts::Chart` are different types, so calling the helper of another library doesn't compile. PHP gets the same from one class per library.
- **Helpers take the value and nothing else.** `title("Sales")` writes the title with the same defaults as PHP's `title('Sales')`. PHP's optional arguments for size, color and font are set with `option(..)` afterwards. Rust has no optional arguments, and a second way to write an option isn't worth a second set of helpers.
- **A builder never fails. The output does.** PHP throws from `id()` and from `script()`. Here every problem is the `Err` of the call that produces output, so a chain needs no `?` in the middle.
- **Lists replace when options merge.** PHP merges lists position by position, which keeps the end of a longer list. Replacing is what people expect of `colors: [..]`.
- **A view takes the chart as data.** A Blade view gets the PHP object and calls its methods. The data of a Laravel Rust view is JSON, so the chart is serialized and the view functions print it. Raw JavaScript survives that because it is sealed.
- **One object in the page instead of globals per chart.** PHP defines `window.<id>`, `<id>_refresh` and eight more names for every chart, which is why its ids must be JavaScript identifiers. Here the page has `window.LaravelCharts`, charts are found by id, and an id may hold a dash.
- **The element is always a `<div>`.** The script creates what the library draws on inside it, a canvas for Chart.js for instance. The markup is the same for every library, and the size is on one element.
- **The nonce of a Content Security Policy is applied by itself**, to the script and to the styles. In PHP the nonce is set per chart and the element keeps its inline styles.
- **A library that isn't loaded is reported.** The chart's element gets `data-chart-state="error"` and the console says which library is missing, where PHP's script stops with a `ReferenceError`.
- **Slices without a color keep the library's colors.** For a Highcharts pie and a FusionCharts pie with fewer colors than slices, PHP paints the rest `#22292F`.
- **ApexCharts and Billboard.js tooltips show labels as text**, where the libraries alone would read them as HTML. See [What is escaped](#what-is-escaped).
- **Labels reach every library as a plain list.** PHP sends FusionCharts its labels as `[{label}]` from the server. Here the page's script does that, so an endpoint answers in one shape for every library.

Not in this package:

- **Views you can publish and replace per library**, and `container('view')` and `script('view')`. The markup and the script are made in Rust, which is what lets every value be escaped in one place. The wrapper's attributes, the library's options and `Raw` cover what the views were changed for.
- **The Livewire integration** and the `livewire.inject` setting. Livewire is a PHP library. The `charts:update` event it used is there for any JavaScript.
- **The `cdn` entry of `toArray()`.** The package names no host to load a library from.
- **C3**, from version 6 of the PHP package. C3 is no longer maintained, and Billboard.js is its successor.
- **Version 7**, built around Chartisan. It was withdrawn in 2022, and the PHP package goes from 6 to 8.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests check the format of every library and render charts inside a booted Laravel Rust application:

```shell
cargo test -p laravel-charts
cargo clippy -p laravel-charts --all-targets -- -D warnings
```

The JavaScript of the page is in `resources/js`: `core.js` is shared by every chart, and each library has a file with the object that draws, updates and destroys its charts.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md). The JavaScript libraries the charts are drawn with are not part of the package and have licenses of their own.
