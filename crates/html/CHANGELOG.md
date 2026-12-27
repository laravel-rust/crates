# Changelog

All notable changes to `laravel-html` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-html@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-html@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-html@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-html@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-html@0.1`.

Nothing changes in the forms and elements this crate writes. A form still carries the session's CSRF token; when the token is wrong, Laravel Rust 0.3 answers with a `403` and the header `X-CSRF-Error: token-mismatch`, where 0.2 answered with a `419`.

## 0.1.1

- `form(..)` takes text you own as its address, so what `route!` and `format!` return goes in as it is, which is what the README said. In 0.1.0 it took a `&str` alone, and `html.form("DELETE", route!(posts::destroy, post)?)` didn't build. The new `IntoAction` trait names what it takes: `&str`, `String`, `&String`, `Cow<str>` and `Option<&str>`.
- In templates, `number(..)` and `range(..)` write a starting value before `min`, `max` and `step`, where the value also is when the form comes back. In 0.1.0 the `value` attribute changed places between the first view and the form that came back.
- The README shows a form that takes its address from `route!`.

## 0.1.0

- `html()` in templates: a method for every element and form field, with keyword arguments as attributes, which returns finished markup.
- The builder in Rust, `html()` and `HtmlBuilder::for_request(&request)`, with a type for each element: `A`, `Button`, `Div`, `Element`, `Fieldset`, `File`, `Form`, `I`, `Img`, `Input`, `Label`, `Legend`, `Optgroup`, `OptionElement`, `P`, `Select`, `Span` and `Textarea`.
- Form fields that fill themselves in from what a form that came back had sent, a starting value or a bound model, with names in brackets read as paths. A field the visitor emptied stays empty, and a checkbox the visitor unchecked stays unchecked.
- Named forms, which keep the input of several forms on one page apart with the `_form` field Laravel uses for their errors.
- Forms that carry the CSRF token, and the hidden `_method` field for `PUT`, `PATCH` and `DELETE`.
- Selects with options from maps, pairs and lists of models, groups, a placeholder and several values.
- Checkboxes, groups of checkboxes that send a list, and radio buttons, checked from old input or the model.
- Date, date and time, and time fields that write timestamps in the format a browser reads.
- Text and attribute values escaped everywhere, with `raw(..)` and `|safe` for markup you trust.
- `HtmlServiceProvider::with_macro` and `Builder::for_template` for methods and template functions of your own.
