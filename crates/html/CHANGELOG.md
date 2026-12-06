# Changelog

All notable changes to `laravel-html` are documented here.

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
