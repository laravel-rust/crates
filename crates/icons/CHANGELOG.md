# Changelog

All notable changes to `laravel-icons` are documented here.

## 0.1.1

- README changes only. The code is the same as 0.1.0.

## 0.1.0

- The `svg(...)` template function, which writes an icon into a page as inline SVG with classes and attributes.
- `svg` and `Svg` for building icons in Rust.
- Icon sets read from a folder or embedded in the binary, each with its own prefix, default classes, default attributes and fallback.
- Your application's icons in `resources/svg` as the `default` set, asked for with or without the `icon-` prefix.
- `IconsServiceProvider`, which reads `ICONS_PATH`, `ICONS_PREFIX`, `ICONS_CLASS` and `ICONS_FALLBACK` and checks the icon sets when the application starts.
