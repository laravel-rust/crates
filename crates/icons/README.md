# SVG icons for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-icons.svg)](https://crates.io/crates/laravel-icons)
[![Documentation](https://docs.rs/laravel-icons/badge.svg)](https://docs.rs/laravel-icons)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Use SVG icons in your [Laravel Rust](https://laravel.com/rust) views. Keep the files in `resources/svg`, and one function writes any of them into a page as inline SVG, with the classes and attributes you give it:

```html
<a href="/photos">
    {{ svg("camera", "w-6 h-6") }} Photos
</a>
```

```html
<a href="/photos">
    <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" class="w-6 h-6">...</svg> Photos
</a>
```

This is a community package. It isn't affiliated with, or endorsed by, Laravel.

It is the Laravel Rust counterpart of [Blade Icons](https://github.com/blade-ui-kit/blade-icons) for PHP. [Coming from Blade Icons](#coming-from-blade-icons) lists what maps to what. For a ready-made icon set, see [laravel-heroicons](https://crates.io/crates/laravel-heroicons), which builds on this package.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Your own icons](#your-own-icons)
    - [Default classes](#default-classes)
    - [Fallback icon](#fallback-icon)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Classes](#classes)
    - [Attributes](#attributes)
    - [Icons in subfolders](#icons-in-subfolders)
    - [More icon sets](#more-icon-sets)
    - [Fallback icons](#fallback-icons)
    - [Icons in Rust](#icons-in-rust)
- [Deploying](#deploying)
- [Errors](#errors)
- [Testing your application](#testing-your-application)
- [Building an icon set package](#building-an-icon-set-package)
- [Coming from Blade Icons](#coming-from-blade-icons)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with its built-in template engine
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-icons@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later

## Installation

Add the crate to your application:

```shell
cargo add laravel-icons
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_icons::IconsServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(IconsServiceProvider);
        })
}
```

The provider adds the `svg(...)` function to your templates and registers the icons in `resources/svg`, if you have that folder. When your application starts, it checks that every icon set's folder exists and that no two sets share a prefix, so a wrong path stops a deploy instead of breaking a page.

Now put an SVG file in `resources/svg`, say `camera.svg`, and use it in a view with `{{ svg("camera") }}`.

## Configuration

Icons work without any configuration. These settings change where your icons are and what every icon gets.

### Your own icons

Your application's icons are the `.svg` files in `resources/svg`. They form the icon set named `default`, with the prefix `icon`, so `camera.svg` is both `icon-camera` and plain `camera`. To keep them somewhere else, or under another prefix, set these in your `.env` file:

```ini
ICONS_PATH=resources/icons
ICONS_PREFIX=ui
```

| Variable | Default | What it sets |
| --- | --- | --- |
| `ICONS_PATH` | `resources/svg` | The folder your icons are in, from your application's base path |
| `ICONS_PREFIX` | `icon` | The prefix your icons can be asked for by, as in `icon-camera` |
| `ICONS_CLASS` | *none* | Classes that every icon gets |
| `ICONS_FALLBACK` | *none* | The icon to show in place of one that can't be found |

If you set `ICONS_PATH` and the folder doesn't exist, the application refuses to start. If you leave it unset and have no `resources/svg`, there is simply no set of your own.

### Default classes

Give every icon the same classes, so you don't repeat them at each use:

```ini
ICONS_CLASS="icon inline-block"
```

Classes you pass at a use are added after these. They don't replace them.

### Fallback icon

An icon that can't be found is an error, and the page fails to render. To show a stand-in instead, name one:

```ini
ICONS_FALLBACK=icon-missing
```

The name is a full one, with its prefix, and can point into any icon set.

### Changing the configuration in code

`IconsConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. This is where default attributes and extra icon sets go, since neither fits in an environment variable. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_icons::{IconSet, IconsConfig, IconsServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(IconsServiceProvider);
        })
        .with_config(|config, _| {
            let icons = config.section_mut::<IconsConfig>();

            // What every icon gets.
            icons.class = "icon".into();
            icons.attributes.insert("aria-hidden".into(), "true".into());
            icons.fallback = Some("icon-missing".into());

            // A second folder of icons, asked for as `brand-github`.
            icons.add(
                IconSet::directory("brands", "brand", "resources/brands")
                    .class("brand-icon")
                    .attribute("width", "20")
                    .fallback("unknown"),
            );
        })
}
```

A set's classes come after the ones every icon gets. A set's attributes override them.

## Usage

Call `svg` in a template with the icon's name:

```html
{{ svg("camera") }}
```

The file's `<svg>` element is written into the page, without any XML declaration or comments that come before it. The function's output is already HTML, so you don't need the `safe` filter.

The name can be a variable, which is handy in a loop or a macro:

```html
{% for link in links %}
    <a href="{{ link.url }}">{{ svg(link.icon, "w-5 h-5") }} {{ link.label }}</a>
{% endfor %}
```

### Classes

Pass classes as the second argument, or as `class`. A list works too, and `none` in a list is skipped:

```html
{{ svg("camera", "w-6 h-6") }}
{{ svg("camera", class="w-6 h-6 text-gray-500") }}
{{ svg("camera", ["w-6 h-6", "text-red-600" if failed else none]) }}
```

An icon's classes are, in order: the ones every icon gets, its set's, any the file itself has, and the ones you pass.

### Attributes

Pass attributes as keywords. An underscore in a keyword stands for a dash, so `aria_label` sets `aria-label`:

```html
{{ svg("camera", class="w-6 h-6", id="settings-icon", width=20, aria_label="Camera") }}
```

For names a keyword can't spell, pass a map as `attrs`, or as the third argument. Its names are used as written:

```html
{{ svg("camera", attrs={"x-on:click": "open = true", "data-id": photo.id}) }}
{{ svg("camera", "w-6 h-6", {"id": "settings-icon"}) }}
```

What a value does depends on its type:

| Value | Result |
| --- | --- |
| Text or a number | The attribute with that value, escaped: `width="20"` |
| `true` | The attribute on its own: `data-active` |
| `false` or `none` | The attribute is left out, even if the file or a default has it |

An attribute you pass replaces the same attribute in the file, so `width=16` works on an icon drawn at 24. That makes `false` useful for removing one: `aria_hidden=false` drops an `aria-hidden` that the file came with.

### Icons in subfolders

An icon in a subfolder is named with a dot. `resources/svg/solid/camera.svg` is:

```html
{{ svg("solid.camera") }}
```

### More icon sets

An application can have several icon sets, each with its own prefix. An icon is asked for as `<prefix>-<name>`:

```html
{{ svg("brand-github") }}
{{ svg("heroicon-o-arrow-left") }}
```

Add a folder of your own as a set in [`with_config`](#changing-the-configuration-in-code), or install a package that brings one, such as [laravel-heroicons](https://crates.io/crates/laravel-heroicons). Only your own icons, the `default` set, can be asked for without a prefix.

### Fallback icons

When an icon can't be found, its set's fallback is used if it has one, then the fallback for all sets. With neither, rendering fails. A set's fallback is named without the prefix:

```rust,no_run
use laravel_icons::IconSet;

let brands = IconSet::directory("brands", "brand", "resources/brands").fallback("unknown");
```

### Icons in Rust

`svg` is also a Rust function, for markup you build in a handler, a mail, or a component of your own. It returns an `Svg` that takes classes and attributes the same way:

```rust,no_run
use laravel::prelude::*;
use laravel::view::View;
use laravel_icons::svg;

pub async fn show() -> laravel::Result<View> {
    let badge = svg("heroicon-s-check-badge")?
        .class("w-5 h-5 text-blue-600")
        .attr("aria-label", "Verified")
        .without("aria-hidden");

    Ok(view("profile", data! { name => "Taylor" }).with_html("badge", badge.into()))
}
```

| Method | What it does |
| --- | --- |
| `class("w-6 h-6")` | Adds classes |
| `attr("width", 20)` | Sets an attribute, replacing one the file has |
| `attrs([("width", "20"), ("height", "20")])` | Sets several attributes |
| `id("settings-icon")` | Sets the `id` |
| `flag("data-active")` | Adds an attribute without a value |
| `without("aria-hidden")` | Leaves an attribute out |
| `to_html()` | The icon as a `String`. `Svg` also implements `Display` and converts into `Html` |

## Deploying

A folder of icons is read at runtime, like your views. Ship `resources/svg` next to your binary, under your application's base path, the same way you ship `resources/views`.

Each file is read the first time its icon is used and kept in memory after that. With `APP_DEBUG=true`, a file is read at every use instead, so an icon you edit shows up on the next request.

To compile your icons into the binary instead, register them as an embedded set. The path is relative to your `Cargo.toml`:

```rust,ignore
use laravel_icons::{DEFAULT_SET, IconSet, IconsConfig};

.with_config(|config, _| {
    config
        .section_mut::<IconsConfig>()
        .add(IconSet::embedded(DEFAULT_SET, "icon", laravel::embed!("resources/svg")));
})
```

## Errors

Finding or rendering an icon fails with `laravel_icons::Error`. In a template the error fails the view, and Laravel's error page shows the message.

| Error | When |
| --- | --- |
| `NotFound` | The icon isn't in its set, and there is no fallback |
| `UnknownSet` | The name starts with no set's prefix, and you have no icons of your own |
| `InvalidName` | The name holds something other than letters, digits, dashes, underscores and dots |
| `NotSvg` | The icon's file doesn't start with an `<svg>` element |
| `InvalidAttribute` | An attribute's name holds a space, a quote or another character a name can't have |
| `NoSets` | The provider is registered, but there is no icon set |
| `NotRegistered` | The provider isn't registered |
| `MissingFolder`, `InvalidPrefix`, `DuplicatePrefix` | An icon set is set up wrongly. These stop the application at startup |

Icon names are turned into file paths, so a name is checked before any file is opened. A name from a query string or a database can't reach a file outside its set's folder.

## Testing your application

Icons render in tests as they do in a request, so check a page for the markup you expect:

```rust,ignore
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_photos_link_has_its_icon(app: Application) {
    app.get("/")
        .await
        .assert_ok()
        .assert_see_html(r#"class="w-6 h-6""#);
}
```

A test that boots the application also catches a missing icon folder or a clashing prefix, because the provider checks both at startup.

## Building an icon set package

A package brings an icon set by embedding its SVG files and adding them as a set in its service provider. `IconsConfig::of` returns the icons configuration whether or not this package's provider has run yet, so the order of providers doesn't matter:

```rust,ignore
use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel_icons::{IconSet, IconsConfig, IconsServiceProvider};

pub struct FeatherServiceProvider;

impl ServiceProvider for FeatherServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        IconsServiceProvider.config(config, env);

        IconsConfig::of(config).add(IconSet::embedded(
            "feather",
            "feather",
            laravel::embed!("resources/svg"),
        ));
    }

    fn register(&self, app: &mut Registrar) {
        IconsServiceProvider.register(app);
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        IconsServiceProvider.boot(app).await
    }
}
```

Calling `IconsServiceProvider`'s methods from your own means an application registers one provider, yours. Registering both does no harm. An application changes your set by adding one with the same name, so expose a function that returns your `IconSet` for it to start from.

## Coming from Blade Icons

| Blade Icons | Laravel Rust |
| --- | --- |
| `<x-icon-camera class="w-6 h-6"/>` | `{{ svg("icon-camera", "w-6 h-6") }}` |
| `<x-icon-solid.camera/>` | `{{ svg("icon-solid.camera") }}` |
| `<x-icon name="camera"/>` | `{{ svg(name) }}` |
| `@svg('camera', 'w-6 h-6', ['id' => 'settings-icon'])` | `{{ svg("camera", "w-6 h-6", {"id": "settings-icon"}) }}` |
| `svg('camera')->id('settings-icon')->dataFoo('bar')` | `svg("camera")?.id("settings-icon").attr("data-foo", "bar")` in Rust |
| `sets` in `config/blade-icons.php` | `IconSet::directory(name, prefix, path)` added in `with_config` |
| `class`, `attributes`, `fallback` in the config file | The `class`, `attributes` and `fallback` fields of `IconsConfig`, or `ICONS_CLASS` and `ICONS_FALLBACK` |
| `$factory->add('heroicons', [...])` in a package | `IconsConfig::of(config).add(IconSet::embedded(...))` |
| `php artisan icons:cache` | Not needed. Icons are kept in memory once read |

Some things work differently:

- There are no components, so every icon goes through `svg`. Laravel Rust views are Jinja templates, where a function call does the job of a component tag.
- An attribute you pass replaces the same attribute in the SVG file. Blade Icons can't override an attribute a file already has.
- A fallback applies everywhere. In Blade Icons it doesn't apply to components.
- Deferred icons, the `defer` attribute, aren't in this version.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests render icons inside a booted Laravel Rust application, from templates and from Rust:

```shell
cargo test -p laravel-icons
cargo clippy -p laravel-icons --all-targets -- -D warnings
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
