# HTML for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-html.svg)](https://crates.io/crates/laravel-html)
[![Documentation](https://docs.rs/laravel-html/badge.svg)](https://docs.rs/laravel-html)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Painless HTML for your [Laravel Rust](https://laravel.com/rust) application. `html()` writes elements for you, and its form fields fill themselves in:

```html
{{ html().form_open("PUT", "/profile") }}
    {{ html().label("E-mail", "email") }}
    {{ html().email("email", placeholder="you@example.com", required=true) }}
    {{ html().submit("Save") }}
{{ html().form_close() }}
```

```html
<form method="POST" action="/profile"><input type="hidden" name="_method" value="PUT"><input type="hidden" name="_token" value="..." autocomplete="off">
    <label for="email">E-mail</label>
    <input type="email" name="email" id="email" placeholder="you@example.com" required>
    <button type="submit">Save</button>
</form>
```

The form carries the hidden fields a `PUT` needs, so the CSRF token can't be forgotten. When the form comes back with errors, the e-mail field shows what the visitor typed. When you bind a model, the field starts with the model's e-mail.

The same builder works in Rust, where every element is a value you can keep changing:

```rust
use laravel_html::html;

let html = html();
let link = html.a("/docs", "Read the docs").class("btn").target("_blank");

assert_eq!(
    link.to_string(),
    r#"<a class="btn" href="/docs" target="_blank">Read the docs</a>"#
);
```

This is a community package. It isn't affiliated with, or endorsed by, Laravel.

It is the Laravel Rust counterpart of [spatie/laravel-html](https://github.com/spatie/laravel-html) for PHP. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what.

- [Requirements](#requirements)
- [Installation](#installation)
- [Usage in templates](#usage-in-templates)
    - [Elements](#elements)
    - [What an element holds](#what-an-element-holds)
    - [Attributes](#attributes)
    - [Forms](#forms)
    - [Fields](#fields)
    - [How a field is filled in](#how-a-field-is-filled-in)
    - [Checkboxes and radio buttons](#checkboxes-and-radio-buttons)
    - [Selects](#selects)
    - [Binding a model](#binding-a-model)
    - [Pages with several forms](#pages-with-several-forms)
    - [Showing a form again without a redirect](#showing-a-form-again-without-a-redirect)
- [Usage in Rust](#usage-in-rust)
    - [The builder](#the-builder)
    - [Elements are values](#elements-are-values)
    - [Contents](#contents)
    - [Forms in a handler](#forms-in-a-handler)
    - [Old input and the model](#old-input-and-the-model)
    - [Conditions](#conditions)
- [Extending](#extending)
    - [Methods of your own on `html()`](#methods-of-your-own-on-html)
    - [Functions of your own](#functions-of-your-own)
    - [Methods of your own in Rust](#methods-of-your-own-in-rust)
- [Escaping](#escaping)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with [views](https://laravel.com/rust/docs/views)
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-html@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later

## Installation

Add the crate to your application:

```shell
cargo add laravel-html
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_html::HtmlServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(HtmlServiceProvider::new());
        })
}
```

The provider adds `html()` to your templates, and that is all it does: there is nothing to configure, and no route, middleware or migration comes with it. The builder you use in Rust works without the provider.

## Usage in templates

### Elements

Each method of `html()` writes one element. What the element holds comes first, and keyword arguments are its attributes:

```html
{{ html().span("Hello world!", class="fa fa-eye") }}
{{ html().a("/docs", "Read the docs", target="_blank") }}
{{ html().img("/logo.svg", "Acme", loading="lazy") }}
{{ html().element("section", "Any tag works", id="intro") }}
```

```html
<span class="fa fa-eye">Hello world!</span>
<a href="/docs" target="_blank">Read the docs</a>
<img src="/logo.svg" alt="Acme" loading="lazy">
<section id="intro">Any tag works</section>
```

Every method returns finished markup, so there is nothing to mark as safe. These are the methods for elements, and the ones for forms follow further down:

| Method | Writes |
| --- | --- |
| `a(href, contents)` | A link |
| `mailto(email, text)` | A link that writes an e-mail. Without a text, it shows the address |
| `tel(number, text)` | A link that calls a number. Without a text, it shows the number |
| `div(contents)`, `span(contents)`, `p(contents)`, `i(contents)` | The element of that name |
| `element(tag, contents)` | An element with any tag |
| `img(src, alt)` | An image |
| `button(contents, type, name)` | A button |
| `submit(text)`, `reset(text)` | A button that sends its form, or puts it back to how it was shown |
| `label(contents, for)` | A label for the field with that name |
| `fieldset(legend, contents)`, `legend(contents)` | A group of fields and its caption |
| `open(tag, contents)`, `close(tag)` | Only the start tag or only the end tag, for markup of your own in between |
| `class(classes)` | A `class` attribute for a tag you type yourself |

Apart from the tag of `element`, `open` and `close`, and the address of `mailto` and `tel`, every argument may be left out.

`open` and `close` wrap markup you write yourself:

```html
{{ html().open("div", class=["card", {"card-active": active}]) }}
    <h2>{{ title }}</h2>
{{ html().close("div") }}
```

And `class` writes only the attribute, from the same classes the `class` keyword takes:

```html
<body {{ html().class(["app", {"dark": dark_mode, "wide": false}]) }}>
```

```html
<body class="app dark">
```

### What an element holds

Text is escaped, so it's safe to show what a visitor typed:

```html
{{ html().p(comment.body) }}
```

```html
<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>
```

To put an element inside another, pass the result of one method to the next. A list holds several things:

```html
{{ html().div([
    html().label("Name", "name"),
    html().text("name"),
], class="field") }}
```

```html
<div class="field"><label for="name">Name</label><input type="text" name="name" id="name"></div>
```

The result of a method can be kept in a variable and used more than once:

```html
{% set icon = html().i(class="fa fa-eye") %}

{{ html().button([icon, " Show"]) }}
```

Markup from somewhere else is text until you mark it with `safe`, as anywhere in a template. Do that only for markup you trust:

```html
{{ html().div(post.body_html|safe, class="prose") }}
```

### Attributes

A keyword argument is an attribute:

```html
{{ html().text("name", placeholder="Your name", maxlength=40) }}
```

```html
<input type="text" name="name" id="name" placeholder="Your name" maxlength="40">
```

These are the rules:

- **`true` writes the attribute, and `false` or `none` leaves it out.** So `required=true` writes `required`, and `disabled=user.locked` disables the field only for a locked user. This also takes an attribute away that the method would write: `id=false` drops the `id`.
- **`class` takes text, a list, or classes with a switch.** `class="btn btn-primary"`, `class=["btn", size]` and `class=["btn", {"btn-primary": primary, "disabled": not ready}]` all work.
- **`style` takes text or a map.** `style={"color": "red", "margin": 0}` writes `style="color: red; margin: 0"`.
- **An underscore stands for a dash**, because a keyword can't hold one: `aria_label="Close"` writes `aria-label="Close"`, and `data_id=7` writes `data-id="7"`. An underscore at the end is dropped, for names the template language keeps for itself, though `for="email"` and `class="x"` work as they are.
- **`data` and `aria` take a map** of what comes after the dash: `data={"id": 7, "role": "card"}`.
- **`attrs` takes a map of names as they are written**, for attributes that aren't a word: `attrs={"x-on:click": "open = true", "@keyup.enter": "save()"}`.
- **`autocomplete` takes `true`, `false` or a token**: `on`, `off`, or what you give, such as `"new-password"`.

Values are escaped. A name that can't be an attribute's name is an error, so a name can never open a second attribute.

### Forms

`form_open` writes the start of a form, and `form_close` its end:

```html
{{ html().form_open("PUT", "/posts/1", class="stack") }}
    ...
{{ html().form_close() }}
```

```html
<form class="stack" method="POST" action="/posts/1"><input type="hidden" name="_method" value="PUT"><input type="hidden" name="_token" value="..." autocomplete="off">
    ...
</form>
```

The method may be `GET`, `POST`, `PUT`, `PATCH` or `DELETE`, and is `POST` when you leave it out. A browser only sends `GET` and `POST`, so for the other three the form posts and carries the method in a hidden `_method` field, which [Laravel reads](https://laravel.com/rust/docs/routing#form-method-spoofing). Every form but a `GET` one carries the session's [CSRF token](https://laravel.com/rust/docs/csrf) in a hidden `_token` field.

The token lives in the session, which views of routes in the `web` group have. Anywhere else, a form other than a `GET` one is an error that says so.

For the address of a named route, use Laravel's `route(..)`:

```html
{{ html().form_open("DELETE", route("posts::destroy", post)) }}
    {{ html().submit("Delete") }}
{{ html().form_close() }}
```

| Method | Writes |
| --- | --- |
| `form_open(method, action)` | The start of a form, with its hidden fields |
| `form_close()` | `</form>` |
| `form(method, action, contents)` | A whole form around the contents you pass |
| `token()` | The hidden field with the CSRF token, for a form you type yourself |

Three keywords are for forms alone:

- `files=true` lets the form send files, by setting `enctype="multipart/form-data"`.
- `novalidate=true` turns off the browser's own checks.
- `form="login"` names the form, for [pages with several forms](#pages-with-several-forms).

### Fields

| Method | Writes |
| --- | --- |
| `text(name, initial)` | A text field |
| `email(name, initial)`, `search(name, initial)`, `hidden(name, initial)` | A field of that type |
| `password(name)` | A password field, which is never filled in |
| `number(name, initial, min, max, step)`, `range(name, initial, min, max, step)` | A number field or a slider |
| `date(name, initial)`, `datetime(name, initial)`, `time(name, initial)` | A date, date and time, or time field |
| `input(type, name, initial)` | A field of any type |
| `textarea(name, initial)` | A field for longer text |
| `checkbox(name, checked, value)` | A checkbox, which sends `1` unless you give a value |
| `radio(name, checked, value)` | A radio button |
| `select(name, options, initial)` | A list of choices |
| `multiselect(name, options, initial)` | A list of choices that takes several |
| `file(name)` | A field for choosing files |

A field gets its name as its `id`, which is what `label(.., name)` points at:

```html
{{ html().label("Birthday", "birthday") }}
{{ html().date("birthday", min="1900-01-01") }}
```

```html
<label for="birthday">Birthday</label>
<input type="date" name="birthday" id="birthday" min="1900-01-01">
```

`date`, `datetime` and `time` write a value in the format the browser needs. A timestamp such as `2026-10-05T14:30:00Z` becomes `2026-10-05` in a date field, `2026-10-05T14:30:00` in a date and time field, and `14:30:00` in a time field. The date and time are kept as they are written, without a change of time zone, and a value that isn't an ISO date or time is left alone. Pass `format=false` to write every value as it is.

### How a field is filled in

A field looks its value up by its name, in this order:

1. **What was sent.** When the form came back with errors, the field shows what the visitor typed. A field the visitor emptied stays empty.
2. **The starting value**: the argument after the name, which `initial=` also sets.
3. **The model** you [bound](#binding-a-model).

`value=` skips all three and always wins.

```html
{# Starts as "Guest", and shows what the visitor typed when the form comes back. #}
{{ html().text("name", "Guest") }}

{# Always "Guest". #}
{{ html().text("name", value="Guest") }}
```

A checkbox, a radio button and a select that takes several send nothing when nothing is chosen. So once their form has come back, they are filled in from what was sent alone: a checkbox the visitor unchecked stays unchecked, whatever its starting value and the model say.

A name with brackets is read as a path. `address[city]` is filled in from `address.city` of what was sent, or from the `city` of the model's `address`.

`html().value(name, fallback)` gives you the value a field would get, for markup of your own:

```html
<output>{{ html().value("quantity", 1) }}</output>
```

### Checkboxes and radio buttons

A checkbox is checked when its field has something other than `false`, zero, an empty text or `"0"`. Its second argument says how it starts, and its third is the value it sends:

```html
{{ html().checkbox("newsletter") }}
{{ html().checkbox("terms", false) }}
{{ html().checkbox("format", true, "html") }}
```

```html
<input type="checkbox" name="newsletter" id="newsletter" value="1">
<input type="checkbox" name="terms" id="terms" value="1">
<input type="checkbox" name="format" id="format" value="html" checked="checked">
```

For checkboxes that send a list, end the name with `[]` and give each its own value. Each one is checked when the list has its value:

```html
{% for role in ["editor", "admin"] %}
    {{ html().checkbox("roles[]", value=role, id="role_" ~ role) }}
{% endfor %}
```

A radio button is checked when its field has its value. Each button gets an `id` made of the name and the value:

```html
{{ html().radio("plan", true, "free") }}
{{ html().radio("plan", false, "pro") }}
```

```html
<input type="radio" name="plan" id="plan_free" value="free">
<input type="radio" name="plan" id="plan_pro" value="pro" checked="checked">
```

That is what a visitor on the `pro` plan sees. The `true` marks the button the group starts with, and it gives way to the model's choice and to the visitor's.

`checked=true` checks a checkbox or a radio button always.

### Selects

The options of a select are a map of values to the texts to show:

```html
{{ html().select("size", {"s": "Small", "m": "Medium", "l": "Large"}, "m") }}
```

```html
<select name="size" id="size"><option value="s">Small</option><option value="m" selected="selected">Medium</option><option value="l">Large</option></select>
```

They may also be:

- **A list of pairs**, which is how a `Vec` of tuples from your handler arrives: `[["ae", "United Arab Emirates"], ["be", "Belgium"]]`.
- **A list of texts** that are their own values: `["S", "M", "L"]`.
- **A list of maps**, such as models. By default a map's `value` and `text` are used, and `option_value` and `option_text` name other fields:

  ```html
  {{ html().select("author_id", authors, option_value="id", option_text="name") }}
  ```

- **Groups**: a map inside the map is a group of options with the key as its caption.

  ```html
  {{ html().select("pet", {"Cats": {"leopard": "Leopard"}, "Dogs": {"spaniel": "Spaniel"}}) }}
  ```

A map written in a template keeps its order. A map from Rust arrives in the order its type gives it, so pass a `Vec` of pairs when the order matters.

Three keywords are for selects alone:

- `placeholder="Choose a size"` puts an option with an empty value first, which is selected while nothing else is.
- `multiple=true` lets the visitor choose several, and adds `[]` to the name so that the form sends a list. `multiselect(..)` is a select with this on.
- `value=` selects options whatever old input and the model say. For several, give a list.

### Binding a model

`html().model(..)` binds a model, and from there on fields start with the model's values:

```html
{{ html().model(user) }}

{{ html().form_open("PUT", "/profile") }}
    {{ html().text("name") }}
    {{ html().email("email") }}
    {{ html().checkbox("newsletter") }}
    {{ html().select("country", countries) }}
{{ html().form_close() }}

{{ html().end_model() }}
```

A model is anything with fields: one of your models, a struct or a map that the handler passed to the view. `model_form_open` binds and opens in one call, and `close_model_form` closes and unbinds:

```html
{{ html().model_form_open(user, "PUT", "/profile") }}
    {{ html().text("name") }}
{{ html().close_model_form() }}
```

The model stays bound for the rest of the page, in the views the page includes and in the macros it calls, until `end_model()` or `close_model_form()`. On a page with two forms, unbind after the first.

What was sent still comes first. Once the form has come back with errors, a field that was sent shows what was sent, and the model only fills in the fields that weren't part of it.

### Pages with several forms

Old input doesn't say which form it came from. When one form of a page comes back with errors, a field of the same name in another form would show its value too, and the other form's checkboxes would count as unchecked. Name the forms to keep them apart:

```html
{{ html().form_open("POST", "/login", form="login") }}
    {{ html().email("email") }}
    {{ html().checkbox("remember", true) }}
{{ html().form_close() }}

{{ html().form_open("POST", "/register", form="register") }}
    {{ html().email("email") }}
    {{ html().checkbox("newsletter", true) }}
{{ html().form_close() }}
```

A named form carries its name in a hidden `_form` field, and the fields between its `form_open` and `form_close` are filled in only when it is that form that came back. `model_form_open` takes `form=` too. A whole `form(..)` can carry a name as well, but the fields you pass it were written before the form had it, so open and close a named form instead.

`_form` is the field Laravel reads to keep the [errors of several forms](https://laravel.com/rust/docs/validation#pages-with-several-forms) apart, so `error("email", form="login")` shows the errors of the same form.

### Showing a form again without a redirect

A handler that renders the form itself after a failed check, for example to swap it in place, gives the view the request's input with [`with_input`](https://laravel.com/rust/docs/validation#validating-in-a-handler). The fields are filled in from it as they are from old input in the session.

## Usage in Rust

### The builder

`html()` gives you a builder that makes any element:

```rust
use laravel_html::html;

let html = html();

let card = html
    .div((html.p("Hello"), html.a("/more", "More")))
    .class("card");

assert_eq!(
    card.to_string(),
    r#"<div class="card"><p>Hello</p><a href="/more">More</a></div>"#
);
```

In a handler, make the builder from the request. It then fills fields in from the request's old input, and gives forms the session's CSRF token:

```rust,no_run
use laravel::prelude::*;
use laravel::view::View;
use laravel_html::HtmlBuilder;

pub async fn edit(request: Request) -> laravel::Result<View> {
    let html = HtmlBuilder::for_request(&request);

    let form = html
        .form("PUT", "/profile")?
        .child(html.label("E-mail").for_("email"))
        .child(html.email("email").placeholder("you@example.com").required())
        .child(html.submit("Save"));

    Ok(view("profile.edit", data! {}).with_html("form", form.render()))
}
```

```html
<!-- resources/views/profile/edit.html -->
{{ form }}
```

An element is also a response by itself, which suits a page that swaps a fragment in place:

```rust,no_run
use laravel::prelude::*;
use laravel_html::{Div, HtmlBuilder};

pub async fn field(request: Request) -> Div {
    let html = HtmlBuilder::for_request(&request);

    html.div(html.text("name")).id("name-field")
}
```

The builder has a method for everything `html()` writes in templates: `a`, `mailto`, `tel`, `div`, `span`, `p`, `i`, `element`, `img`, `button`, `submit`, `reset`, `label`, `legend`, `fieldset`, `form`, `token`, `input`, `text`, `email`, `search`, `hidden`, `password`, `number`, `range`, `date`, `datetime`, `time`, `textarea`, `checkbox`, `checkbox_with_value`, `radio`, `select`, `multiselect`, `option`, `file`, `class` and `value`.

On a [page with several forms](#pages-with-several-forms), `for_form` gives each form a builder of its own:

```rust,no_run
use laravel::prelude::*;
use laravel::view::View;
use laravel_html::HtmlBuilder;

pub async fn show(request: Request) -> laravel::Result<View> {
    let login = HtmlBuilder::for_request(&request).for_form("login");
    let register = HtmlBuilder::for_request(&request).for_form("register");

    let login = login.form("POST", "/login")?.child(login.email("email"));
    let register = register.form("POST", "/register")?.child(register.email("email"));

    Ok(view("account", data! {})
        .with_html("login", login.render())
        .with_html("register", register.render()))
}
```

### Elements are values

A builder method takes what an element can't do without, and you chain the rest. Every element has these methods:

| Method | What it does |
| --- | --- |
| `attribute(name, value)`, `attributes([(name, value), ..])` | Sets attributes |
| `flag(name)` | Sets an attribute that has no value, such as `hidden` |
| `forget_attribute(name)` | Removes an attribute |
| `get_attribute(name)`, `has_attribute(name)` | Reads an attribute |
| `class(classes)`, `id(id)`, `style(style)` | Adds classes, and sets the `id` and the `style` |
| `data(name, value)`, `aria(name, value)` | Sets `data-name` and `aria-name` |
| `child(contents)`, `prepend_child(contents)`, `set_children(contents)` | Adds to what the element holds, adds before it, or replaces it |
| `children_with(items, \|item\| ..)` | Adds one child for each item of a list |
| `text(text)`, `html(markup)` | Replaces what the element holds with escaped text, or with markup as it is |
| `open()`, `close()`, `render()` | The start tag with the contents, the end tag, and the whole element |

`class` takes one class, several in one text, a list, or classes with a switch, and `style` takes text or pairs:

```rust
use laravel_html::html;

let active = true;

let item = html()
    .div("Inbox")
    .class("item")
    .class([("item-active", active), ("item-muted", !active)])
    .style([("color", "red"), ("margin", "0")])
    .data("id", 7);

assert_eq!(
    item.to_string(),
    r#"<div class="item item-active" style="color: red; margin: 0" data-id="7">Inbox</div>"#
);
```

An element never changes. Each method takes the element and gives back the changed one, so one element can be the start of several:

```rust
use laravel_html::html;

let icon = html().i(()).class("fa");

assert_eq!(icon.clone().class("fa-eye").to_string(), r#"<i class="fa fa-eye"></i>"#);
assert_eq!(icon.class("fa-bell").to_string(), r#"<i class="fa fa-bell"></i>"#);
```

Each element is a type of its own, with methods for the attributes it's known for:

| Element | Its own methods |
| --- | --- |
| `A` | `href`, `target` |
| `Button` | `type_`, `name`, `value`, `disabled` |
| `Fieldset` | `legend`, `disabled` |
| `File` | `accept`, `accept_image`, `accept_audio`, `accept_video`, `multiple`, `name`, `required`, `autofocus`, `disabled` |
| `Form` | `action`, `method`, `accepts_files`, `novalidate`, `autocomplete`, `name`, `target` |
| `Img` | `src`, `alt`, `srcset`, `loading`, `crossorigin` |
| `Input` | `type_`, `name`, `value`, `initial`, `placeholder`, `required`, `readonly`, `disabled`, `autofocus`, `autocomplete`, `minlength`, `maxlength`, `size`, `min`, `max`, `step`, `checked`, `unchecked`, `initially_checked` |
| `Label` | `for_` |
| `Optgroup` | `label`, `disabled` |
| `OptionElement` | `value`, `selected`, `unselected`, `disabled` |
| `Select` | `options`, `optgroup`, `placeholder`, `value`, `initial`, `multiple`, `name`, `required`, `readonly`, `disabled`, `autofocus`, `autocomplete` |
| `Textarea` | `value`, `initial`, `rows`, `cols`, `placeholder`, `name`, `required`, `readonly`, `disabled`, `autofocus`, `autocomplete`, `minlength`, `maxlength` |
| `Div`, `Span`, `P`, `I`, `Legend`, `Element` | None |

The switches have a form that takes a condition: `required_if`, `readonly_if`, `disabled_if`, `autofocus_if`, `checked_if`, `selected_if` and `novalidate_if` set the attribute when the condition holds and remove it when it doesn't.

`Input`, `File` and `Img` hold nothing, so they have no `child`, `text` or `html`. Each type also makes itself, without a builder: `Div::new()`, `Input::new()`, and `Element::with_tag("section")` for any other tag.

### Contents

Wherever an element or the builder asks for contents, you may give:

```rust
use laravel_html::{html, raw};

let html = html();

// Nothing.
assert_eq!(html.div(()).to_string(), "<div></div>");

// Text or a number, which is escaped.
assert_eq!(html.p("Tom & Jerry").to_string(), "<p>Tom &amp; Jerry</p>");

// An element.
assert_eq!(html.p(html.span("Hi")).to_string(), "<p><span>Hi</span></p>");

// Several things of different kinds, as a tuple.
assert_eq!(
    html.p((html.span("Hi"), " there")).to_string(),
    "<p><span>Hi</span> there</p>"
);

// Several things of one kind, as an array or a `Vec`.
assert_eq!(
    html.div(vec![html.p("One"), html.p("Two")]).to_string(),
    "<div><p>One</p><p>Two</p></div>"
);

// Something that may not be there.
assert_eq!(html.p(None::<&str>).to_string(), "<p></p>");

// Markup you trust, as it is.
assert_eq!(html.p(raw("<b>Bold</b>")).to_string(), "<p><b>Bold</b></p>");
```

`children_with` makes one child from each item of a list:

```rust
use laravel_html::html;

let html = html();
let fruits = ["Apple", "Pear"];

let list = html
    .element("ul")
    .children_with(fruits, |fruit| html.element("li").text(fruit));

assert_eq!(list.to_string(), "<ul><li>Apple</li><li>Pear</li></ul>");
```

`laravel::view::Html`, which a rendered view is, also goes in as it is.

### Forms in a handler

`form` gives the form the same hidden fields as in a template. It returns a `Result`, because the token comes from the session and a route outside the `web` group has none. A `GET` form never fails:

```rust
use laravel_html::{Form, html};

fn delete_form() -> laravel::Result<Form> {
    // A test or a command has no session, so this builder is given a token.
    let html = html().csrf_token("abc");

    Ok(html.form("DELETE", "/posts/1")?.child(html.submit("Delete")))
}

assert_eq!(
    delete_form().unwrap().to_string(),
    concat!(
        r#"<form method="POST" action="/posts/1">"#,
        r#"<input type="hidden" name="_method" value="DELETE">"#,
        r#"<input type="hidden" name="_token" value="abc" autocomplete="off">"#,
        r#"<button type="submit">Delete</button>"#,
        "</form>"
    )
);
```

Give `None` as the action to send the form to the address it's shown at. The action may also be text you own, so what `format!` and [`route!`](https://laravel.com/rust/docs/urls#urls-for-routes) return goes in as it is:

```rust,no_run
use laravel::prelude::*;
use laravel_html::{Form, HtmlBuilder};

pub async fn destroy(Params(post): Params<u64>) -> String {
    format!("Deleted post {post}")
}

pub fn delete_button(request: &Request, post: u64) -> laravel::Result<Form> {
    let html = HtmlBuilder::for_request(request);

    Ok(html
        .form("DELETE", route!(destroy, post)?)?
        .child(html.submit("Delete")))
}
```

`open()` and `close()` give the two halves of a form, for a view that writes the fields itself.

### Old input and the model

`model` binds a model, which is anything that serializes to a map: one of your models, a struct, or `json!({..})`. `initial` gives a field its starting value, and `value` the value that always wins:

```rust
use laravel_html::html;
use serde_json::json;

let user = json!({ "name": "Sebastian", "newsletter": true, "country": "be" });
let countries = [("ae", "United Arab Emirates"), ("be", "Belgium")];

// The first time the form is shown, the model fills it in.
let html = html().model(&user);

assert_eq!(
    html.text("name").to_string(),
    r#"<input type="text" name="name" id="name" value="Sebastian">"#
);
assert_eq!(
    html.text("name").initial("Guest").to_string(),
    r#"<input type="text" name="name" id="name" value="Guest">"#
);
assert!(html.checkbox("newsletter").has_attribute("checked"));
assert!(html.select("country", countries).to_string().contains(
    r#"<option value="be" selected="selected">Belgium</option>"#
));

// The form came back with errors. The visitor changed the name and unchecked the box.
let html = html.old_input(json!({ "name": "Seb", "country": "ae" }));

assert_eq!(
    html.text("name").initial("Guest").to_string(),
    r#"<input type="text" name="name" id="name" value="Seb">"#
);
assert_eq!(
    html.text("name").value("Guest").to_string(),
    r#"<input type="text" name="name" id="name" value="Guest">"#
);
assert!(!html.checkbox("newsletter").has_attribute("checked"));
```

In a handler you don't call `old_input` yourself: `HtmlBuilder::for_request(&request)` reads the old input that a redirect back flashed to the session. `old_input` is for tests, and for a handler that shows the form again without a redirect:

```rust,no_run
use laravel::prelude::*;
use laravel_html::{Div, HtmlBuilder};

pub async fn store(request: Request) -> laravel::Result<Div> {
    let sent: serde_json::Value = request.parse()?;
    let html = HtmlBuilder::for_request(&request).old_input(sent);

    Ok(html.div(html.text("name")).id("form"))
}
```

A checkbox takes `initially_checked(bool)` for how it starts and `checked()` to be checked always. `checkbox_with_value(name, value)` is a checkbox that sends something other than `1`. `radio(name, value)` is checked when the field has its value, and `initially_checked(true)` marks the button a group starts with.

A select takes pairs of a value and a text, as an array, a `Vec`, a slice or a `BTreeMap`. `optgroup` adds a group, and `child` takes an option you made yourself:

```rust
use laravel_html::{OptionElement, Select};

let select = Select::new()
    .name("pet")
    .optgroup("Cats", [("leopard", "Leopard")])
    .optgroup("Dogs", [("spaniel", "Spaniel")])
    .child(OptionElement::new().value("rock").text("Pet rock").disabled())
    .placeholder("Choose a pet")
    .value("spaniel");

assert_eq!(
    select.to_string(),
    concat!(
        r#"<select name="pet">"#,
        r#"<option value>Choose a pet</option>"#,
        r#"<optgroup label="Cats"><option value="leopard">Leopard</option></optgroup>"#,
        r#"<optgroup label="Dogs"><option value="spaniel" selected="selected">Spaniel</option></optgroup>"#,
        r#"<option value="rock" disabled="disabled">Pet rock</option>"#,
        "</select>"
    )
);
```

### Conditions

`when` changes an element only when a condition holds, `unless` when it doesn't, and `when_some` when there is a value, which it hands to the closure. `attribute_if`, `attribute_unless`, `attribute_if_some`, `class_if`, `class_unless` and `child_if` are the short forms you'll reach for most:

```rust
use laravel_html::html;

let is_admin = true;
let avatar: Option<&str> = None;

let row = html()
    .div("Taylor")
    .class_if(is_admin, "admin")
    .attribute_if_some("data-avatar", avatar)
    .when(is_admin, |row| row.child(" (admin)").aria("label", "Administrator"));

assert_eq!(
    row.to_string(),
    r#"<div class="admin" aria-label="Administrator">Taylor (admin)</div>"#
);
```

## Extending

### Methods of your own on `html()`

`with_macro` adds a method to `html()` in templates. The closure gets a builder that fills fields in as `html()` does at that place in the template, and the arguments the template passed. It returns the markup to write:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::view::minijinja::Value;
use laravel_html::HtmlServiceProvider;

pub fn configure() -> ApplicationBuilder {
    let html = HtmlServiceProvider::new().with_macro("yes_no", |html, args| {
        let name = args.first().and_then(Value::as_str).unwrap_or_default();

        Ok(html
            .div((
                html.label((html.radio(name, 1), " Yes")),
                html.label((html.radio(name, 0), " No")),
            ))
            .class("yes-no")
            .render())
    });

    Application::configure().with_providers(move |providers| {
        providers.add(html.clone());
    })
}
```

```html
{{ html().yes_no("newsletter") }}
```

A macro can't take the name of a method `html()` already has.

### Functions of your own

A template function of your own gets the same builder from `Builder::for_template`:

```rust
use laravel::view::minijinja::{Environment, State, Value};
use laravel_html::Builder;

fn search_box(state: &State<'_, '_>, name: &str) -> Value {
    let html = Builder::for_template(state);
    let field = html.div(html.search(name).placeholder("Search")).class("search");

    Value::from_safe_string(field.to_string())
}

pub fn functions(environment: &mut Environment<'static>) {
    environment.add_function("search_box", search_box);
}
```

Register it as any [function of your own](https://laravel.com/rust/docs/templates#custom-filters-and-functions), with `views.minijinja(functions)` inside `with_views`, and call it as `{{ search_box("q") }}`.

A component that only arranges elements needs no Rust at all. A [macro in a template](https://laravel.com/rust/docs/templates#components-with-macros) can call `html()`:

```html
{% macro field(name, label) %}
    {{ html().div([html().label(label, name), html().text(name)], class="field") }}
{% endmacro %}

{{ field("name", "Name") }}
```

### Methods of your own in Rust

In Rust, a trait adds methods to the builder. Make it generic over where the builder reads from, and it works in handlers, macros and template functions alike:

```rust
use laravel_html::{Builder, Div, Source, html};

trait FormFields {
    fn field(&self, name: &str, label: &str) -> Div;
}

impl<S: Source> FormFields for Builder<S> {
    fn field(&self, name: &str, label: &str) -> Div {
        self.div((self.label(label).for_(name), self.text(name)))
            .class("field")
    }
}

assert_eq!(
    html().field("city", "City").to_string(),
    r#"<div class="field"><label for="city">City</label><input type="text" name="city" id="city"></div>"#
);
```

## Escaping

Text and attribute values are escaped when an element is written: `&`, `<`, `>`, `"` and `'` become entities. Markup is only written as it is when you say so: with `|safe` in a template, and with `raw(..)`, `Html::raw(..)` or the element method `html(..)` in Rust. Never do that with something a visitor typed.

The name of a tag and the name of an attribute can't be escaped, so they are checked instead. In a template a wrong name is an error. In Rust, where methods don't fail, an attribute with a wrong name is left out and a tag keeps only the characters a tag can have.

## Testing your application

The test client follows a form back to its page, so a test can check what the visitor sees after a mistake:

```rust,ignore
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_profile_form_comes_back_with_what_was_typed(app: Application) {
    app.post("/profile")
        .from("/profile")
        .form([("_method", "PUT"), ("name", ""), ("email", "taylor@example.com")])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_see(r#"name="email" id="email" value="taylor@example.com""#);
}
```

The test client's requests pass CSRF protection without a token, so the form's `_token` doesn't have to be sent.

Elements you build in Rust need no application to test. Give the builder what a request would have given it:

```rust
use laravel_html::html;
use serde_json::json;

let html = html()
    .csrf_token("test-token")
    .old_input(json!({ "email": "taylor@example.com" }));

assert_eq!(
    html.email("email").to_string(),
    r#"<input type="email" name="email" id="email" value="taylor@example.com">"#
);

let form = html.form("POST", "/login").unwrap();

assert!(form.to_string().contains(r#"name="_token" value="test-token""#));
```

## Coming from the PHP package

In templates the methods keep their names and the order of their arguments. What you chained in Blade becomes keyword arguments:

| spatie/laravel-html | In a template | In Rust |
| --- | --- | --- |
| `html()->span('Hi')->class('x')` | `html().span("Hi", class="x")` | `html().span("Hi").class("x")` |
| `html()->a('/home', 'Home')` | `html().a("/home", "Home")` | `html().a("/home", "Home")` |
| `html()->text('name', 'Alex')` | `html().text("name", "Alex")` | `html.text("name").initial("Alex")` |
| `html()->text('name')->value('Alex')` | `html().text("name", value="Alex")` | `html.text("name").value("Alex")` |
| `html()->checkbox('terms', true, 'yes')` | `html().checkbox("terms", true, "yes")` | `html.checkbox_with_value("terms", "yes").initially_checked(true)` |
| `html()->radio('plan', false, 'pro')` | `html().radio("plan", false, "pro")` | `html.radio("plan", "pro")` |
| `html()->radio('plan', true, 'free')` | `html().radio("plan", true, "free")` | `html.radio("plan", "free").initially_checked(true)` |
| `html()->select('country', $countries, 'ae')` | `html().select("country", countries, "ae")` | `html.select("country", countries).initial("ae")` |
| `html()->number('n', 1, 0, 10, 1)` | `html().number("n", 1, 0, 10, 1)` | `html.number("n").initial(1).min(0).max(10).step(1)` |
| `html()->form('PUT', '/post')->open()` | `html().form_open("PUT", "/post")` | `html.form("PUT", "/post")?.open()` |
| `html()->form()->close()` | `html().form_close()` | `form.close()` |
| `html()->modelForm($user, 'PUT', '/url')->open()` | `html().model_form_open(user, "PUT", "/url")` | `html.model(&user)`, then `html.form("PUT", "/url")?` |
| `html()->closeModelForm()` | `html().close_model_form()` | `html.end_model()` |
| `html()->model($user)`, `html()->endModel()` | `html().model(user)`, `html().end_model()` | `html.model(&user)`, `html.end_model()` |
| `html()->class([...])` | `html().class([...])` | `html.class([...])` |
| `html()->value('name')` | `html().value("name")` | `html.value("name")` |
| `->route('posts.show', $post)` | `route("posts::show", post)` as the address | `route!(posts::show, post)?` as the address |
| `->attributeIf($ok, 'a', 'b')` | `a="b" if ok`, or `a=ok and "b"` | `.attribute_if(ok, "a", "b")` |
| `->if($ok, fn ($el) => ..)` | `{% if ok %}` | `.when(ok, \|element\| ..)` |
| `->isReadonly()`, `->disabled()` | `readonly=true`, `disabled=true` | `.readonly()`, `.disabled()` |
| `->acceptsFiles()` | `files=true` | `.accepts_files()` |
| `->placeholder('Choose')` on a select | `placeholder="Choose"` | `.placeholder("Choose")` |
| `Element::withTag('p')` | `html().element("p")` | `Element::with_tag("p")` |
| `Div::create()` | | `Div::new()` |
| `Html::macro('name', ..)` | | `HtmlServiceProvider::new().with_macro("name", ..)` |

In a template you may also write a method's name the way PHP does. `html().modelFormOpen(..)` and `html().closeModelForm()` are the same methods as `html().model_form_open(..)` and `html().close_model_form()`.

Some things work differently:

- In a template a method returns markup right away, and takes keyword arguments where Blade chains methods. Laravel Rust's templates escape everything that isn't marked as markup, and an element that could still be changed would be printed escaped.
- Text is escaped unless you say it's markup. In the PHP package a string you give as contents is written as it is.
- `&` is always escaped. The PHP package leaves text that looks like an entity alone.
- `form` and `token` return a `Result` in Rust, because the token needs a session.
- In Rust a field's starting value is `initial(..)` on the element, not an argument of the builder. The builder still decides: `initial` gives way to what was sent, as the PHP argument does.

A form that comes back is filled in more carefully:

- A field the visitor emptied stays empty. In PHP it gets its starting value again.
- A checkbox that starts checked stays unchecked once the visitor unchecked it. In PHP it comes back checked.
- A text field that wasn't in the form that was sent is still filled in from the model. The PHP package sets the model aside for every field as soon as there is old input.
- A radio button's `true` marks the button the group starts with, and gives way to the model and the visitor. In PHP it checks the button always.
- [Named forms](#pages-with-several-forms) keep the input of several forms on a page apart, which the PHP package can't.

And some details:

- A checkbox whose name ends in `[]` is checked from a list. The PHP package never checks one by itself.
- A select compares values as they are written, so `2` doesn't select `+2`. Its placeholder also isn't selected when an option inside a group is.
- `Select::optgroup` adds the group to the select. In PHP it returns a group for you to add.
- Radio buttons and selects compare a number in the model with the text of a value, so a model's `1` checks the button with the value `"1"`.
- Date and time fields read ISO dates and times. Anything else is left as it is, where PHP reads what `DateTime` understands.
- An element that holds nothing has no methods for contents in Rust, where the PHP package throws.
- The hidden fields a form adds have no `id`, so that two forms on a page don't share one. The token field has `autocomplete="off"`, as Laravel Rust's own `csrf_field()` has.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests render templates and send forms inside a booted Laravel Rust application:

```shell
cargo test -p laravel-html
cargo clippy -p laravel-html --all-targets -- -D warnings
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
