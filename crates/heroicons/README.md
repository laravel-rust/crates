# Heroicons for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-heroicons.svg)](https://crates.io/crates/laravel-heroicons)
[![Documentation](https://docs.rs/laravel-heroicons/badge.svg)](https://docs.rs/laravel-heroicons)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Use [Heroicons](https://heroicons.com) in your [Laravel Rust](https://laravel.com/rust) views. All 1,288 icons are compiled into your application, and one function writes any of them into a page as inline SVG:

```html
<a href="/orders">
    {{ svg("heroicon-o-arrow-left", "w-6 h-6 text-gray-500") }} Back to orders
</a>
```

This is a community package. It isn't affiliated with, or endorsed by, Laravel or Tailwind Labs, who make Heroicons.

It is the Laravel Rust counterpart of [Blade Heroicons](https://github.com/blade-ui-kit/blade-heroicons) for PHP and uses the same icon names. It builds on [laravel-icons](https://crates.io/crates/laravel-icons), which does the rendering.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Default classes and fallback](#default-classes-and-fallback)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [The four styles](#the-four-styles)
    - [Classes and attributes](#classes-and-attributes)
    - [Icons that mean something](#icons-that-mean-something)
    - [Icons in Rust](#icons-in-rust)
- [Coming from Blade Heroicons](#coming-from-blade-heroicons)
- [Testing your application](#testing-your-application)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with its built-in template engine
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-heroicons@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later

## Installation

Add the crate to your application:

```shell
cargo add laravel-heroicons
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_heroicons::HeroiconsServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(HeroiconsServiceProvider);
        })
}
```

The provider adds the `svg(...)` function to your templates and registers the Heroicons under the prefix `heroicon`. It sets up laravel-icons as well, so this one provider is all you register. Your own icons in `resources/svg` work alongside, as [laravel-icons describes](https://crates.io/crates/laravel-icons).

The icons add about 0.7 MB to your binary. Nothing is read from disk, so there are no icon files to deploy.

## Configuration

Heroicons need no configuration.

### Default classes and fallback

The settings of laravel-icons apply to every icon, Heroicons included. Set them in your `.env` file:

```ini
ICONS_CLASS="inline-block"
ICONS_FALLBACK=heroicon-o-question-mark-circle
```

| Variable | Default | What it sets |
| --- | --- | --- |
| `ICONS_CLASS` | *none* | Classes that every icon gets |
| `ICONS_FALLBACK` | *none* | The icon to show in place of one that can't be found |

Without a fallback, an icon that doesn't exist is an error and the page fails to render, which is how a typo in a name gets noticed.

### Changing the configuration in code

To give Heroicons their own defaults, apart from your other icons, take the set this package registers, change it, and add it again in `with_config`. A set with the same name replaces the one that is there:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_heroicons::{HeroiconsServiceProvider, IconsConfig};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(HeroiconsServiceProvider);
        })
        .with_config(|config, _| {
            config.section_mut::<IconsConfig>().add(
                laravel_heroicons::set()
                    .class("size-6")
                    .attribute("focusable", "false")
                    .fallback("o-question-mark-circle"),
            );
        })
}
```

| Method | What it does |
| --- | --- |
| `class("size-6")` | Classes for every Heroicon, after the ones every icon gets |
| `attribute("focusable", "false")` | An attribute for every Heroicon |
| `fallback("o-question-mark-circle")` | The Heroicon to show in place of one that doesn't exist, named without the prefix |
| `prefix("hero")` | Another prefix, so icons are asked for as `hero-o-arrow-left` |

## Usage

Call `svg` in a template with an icon's name. A name is the prefix `heroicon`, a letter for the style, and the icon's name as [heroicons.com](https://heroicons.com) shows it:

```html
{{ svg("heroicon-o-arrow-left") }}
```

### The four styles

| Letter | Style | Drawn at | Example |
| --- | --- | --- | --- |
| `o` | Outline | 24 × 24, with a 1.5px stroke | `heroicon-o-arrow-left` |
| `s` | Solid | 24 × 24 | `heroicon-s-arrow-left` |
| `m` | Mini | 20 × 20, solid | `heroicon-m-arrow-left` |
| `c` | Micro | 16 × 16, solid | `heroicon-c-arrow-left` |

Outline, solid and mini have 324 icons each. Micro has 316: eight icons of the other styles, such as `arrow-small-left` and `plus-small`, have no micro version.

The icons take their color from the text around them, so a text color class colors an icon.

### Classes and attributes

Pass classes as the second argument and attributes as keywords, where an underscore stands for a dash:

```html
{{ svg("heroicon-o-arrow-left", "w-6 h-6 text-gray-500") }}
{{ svg("heroicon-o-check", class="size-5", id="saved", stroke_width=2) }}
{{ svg("heroicon-m-x-mark", "size-5", {"x-on:click": "open = false"}) }}
```

The [laravel-icons README](https://crates.io/crates/laravel-icons) covers every form `svg` takes.

### Icons that mean something

Every Heroicon comes with `aria-hidden="true"`, which is right for an icon that sits next to text saying the same thing. When the icon is the only content of a link or a button, give it a label and take `aria-hidden` off:

```html
<a href="/orders">
    {{ svg("heroicon-o-arrow-left", "w-6 h-6", aria_hidden=false, aria_label="Back to orders", role="img") }}
</a>
```

### Icons in Rust

`svg` is also a Rust function, re-exported from laravel-icons, for markup you build in a handler:

```rust,no_run
use laravel_heroicons::svg;

fn saved_badge() -> laravel::Result<String> {
    let icon = svg("heroicon-s-check-circle")?.class("size-5 text-green-600");

    Ok(format!("<span>{icon} Saved</span>"))
}
```

`laravel_heroicons::HEROICONS_VERSION` holds the Heroicons release the icons come from, which is 2.2.0.

## Coming from Blade Heroicons

The icon names are the same, so a search and replace covers most of a migration:

| Blade Heroicons | Laravel Rust |
| --- | --- |
| `<x-heroicon-o-arrow-left/>` | `{{ svg("heroicon-o-arrow-left") }}` |
| `<x-heroicon-o-arrow-left class="w-6 h-6 text-gray-500"/>` | `{{ svg("heroicon-o-arrow-left", "w-6 h-6 text-gray-500") }}` |
| `<x-heroicon-o-arrow-left style="color: #555"/>` | `{{ svg("heroicon-o-arrow-left", style="color: #555") }}` |
| `@svg('heroicon-o-arrow-left', 'w-6 h-6', ['style' => 'color: #555'])` | `{{ svg("heroicon-o-arrow-left", "w-6 h-6", {"style": "color: #555"}) }}` |
| `config/blade-heroicons.php` | `laravel_heroicons::set()`, changed and added in `with_config` |
| `php artisan icons:cache` | Not needed. The icons are part of the binary |

## Testing your application

Icons render in tests as they do in a request:

```rust,ignore
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_back_link_has_its_arrow(app: Application) {
    app.get("/orders/1")
        .await
        .assert_ok()
        .assert_see_html(r#"data-slot="icon" class="w-6 h-6 text-gray-500""#);
}
```

A page that asks for an icon that doesn't exist fails with a `500`, so a test that loads the page catches a misspelled name.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests render every icon inside a booted Laravel Rust application:

```shell
cargo test -p laravel-heroicons
cargo clippy -p laravel-heroicons --all-targets -- -D warnings
```

The SVG files in `resources/svg` are the optimized icons of the [heroicons](https://www.npmjs.com/package/heroicons) npm package, renamed with their style's letter in front.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

The package is MIT licensed. See [LICENSE.md](LICENSE.md). The icons are MIT licensed by Tailwind Labs. See [LICENSE-HEROICONS.md](LICENSE-HEROICONS.md).
