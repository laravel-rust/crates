# Livewire for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-livewire.svg)](https://crates.io/crates/laravel-livewire)
[![Documentation](https://docs.rs/laravel-livewire/badge.svg)](https://docs.rs/laravel-livewire)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Build interactive pages for a [Laravel Rust](https://laravel.com/rust) application without writing JavaScript. A component is a Rust struct whose public fields are its state, a template that shows it, and methods the page may call. In the browser, Livewire's own JavaScript sends clicks and form input to your server, and updates the page with the HTML the component renders in return:

```rust,no_run
// src/livewire/counter.rs
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct Counter {
    pub count: i64,
}

#[component]
impl Counter {
    #[action]
    fn increment(&mut self) {
        self.count += 1;
    }
}
```

```html
<!-- resources/views/livewire/counter.html -->
<div>
    <h1>{{ count }}</h1>
    <button wire:click="increment">+</button>
</div>
```

`{{ livewire("counter") }}` puts the counter in any view, and every click runs `increment` on the server.

This is a community port of [Livewire](https://livewire.laravel.com) 3, the PHP package. It isn't affiliated with, or endorsed by, Livewire, its authors or Laravel. The browser runs Livewire's `livewire.js`, which this crate ships unchanged under its MIT licence; the crate is the server side of the protocol that script speaks. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what is different.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Making a component](#making-a-component)
    - [Rendering a component](#rendering-a-component)
    - [Full-page components](#full-page-components)
    - [Livewire's script and styles](#livewires-script-and-styles)
    - [Properties](#properties)
    - [Actions](#actions)
    - [Computed properties](#computed-properties)
    - [Lifecycle hooks](#lifecycle-hooks)
    - [Names for the browser](#names-for-the-browser)
    - [Validation](#validation)
    - [Events](#events)
    - [Nested components](#nested-components)
    - [Redirects and flash messages](#redirects-and-flash-messages)
    - [Navigation](#navigation)
    - [The query string](#the-query-string)
    - [Pagination](#pagination)
    - [Models](#models)
    - [Authorization](#authorization)
    - [Errors](#errors)
    - [Keys in templates](#keys-in-templates)
    - [Security](#security)
    - [The JavaScript](#the-javascript)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with its `minijinja` feature, which is on by default
- For Laravel Rust 0.6, use version 0.7 of this crate (`cargo add laravel-livewire@0.7`); for Laravel Rust 0.5, version 0.6; for Laravel Rust 0.4, version 0.5; for Laravel Rust 0.3, version 0.4; for Laravel Rust 0.2, version 0.3
- Rust 1.99 or later
- An `APP_KEY`, since components' state is signed with it. `laravel key:generate` makes one
- For components that hold [models](#models): one of Laravel Rust's database features, `database-postgres`, `database-mysql` or `database-sqlite`, as your application already has if it uses a database
- Some examples also use `serde`, with its `derive` feature, and `serde_json`. A new Laravel Rust application depends on both

[Persistent middleware](#persistent-middleware) uses two parts of Laravel Rust that the framework keeps for its own crates: the application's route table, and running a middleware group around a handler. They are tested with Laravel Rust 0.7.0, so a later 0.7 release of the framework may need a new release of this crate before the two work together.

## Installation

Add the crate to your application:

```shell
cargo add laravel-livewire
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_livewire::LivewireServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure().with_providers(|providers| {
        providers.add(LivewireServiceProvider::new());
    })
}
```

The provider reads the `LIVEWIRE_*` variables, and then:

- adds `POST /livewire/update` to the `web` route group. livewire.js sends every update there, with the session's CSRF token
- serves livewire.js at `/vendor/livewire/livewire.min.js`
- adds the `livewire()`, `livewire_styles()`, `livewire_scripts()` and `livewire_links()` template functions, and the views of the [pagination links](#pagination) as `livewire::pagination` and `livewire::simple-pagination`
- adds a middleware to the `web` group that mounts the components a view names, and adds Livewire's script and styles to pages that show a component
- adds the `make:livewire` command
- finds every component of your application by itself, so there is no list to keep. At boot, it fails when two components have the same name

Components live in `src/livewire/`, and their views in `resources/views/livewire/`.

## Configuration

Livewire needs no configuration. These are the variables you are most likely to set in `.env`:

```ini
LIVEWIRE_LAYOUT=layouts.app
LIVEWIRE_RELEASE_TOKEN=2026-12-07
```

`LIVEWIRE_LAYOUT` is the view that [full-page components](#full-page-components) render in.

A page that is open during a deploy sends back state from before it. Where the deploy added a property to a component or renamed one, that state lacks a property the component has now: the page's next update is refused with a `419`, and livewire.js offers the user a reload, whatever the release token is. The same goes for a property whose old value no longer fits its type. State with a property that the component no longer has goes on without it.

Change `LIVEWIRE_RELEASE_TOKEN` for a deploy that open pages can't follow in a way their state doesn't show, such as a property that keeps its name and its type and means something else: every page from before the deploy then offers the reload on its next update.

### All variables

| Variable | Default | What it sets |
| --- | --- | --- |
| `LIVEWIRE_UPDATE_URI` | `/livewire/update` | The path that livewire.js sends updates to |
| `LIVEWIRE_VIEW_PREFIX` | `livewire` | Where components' views are: `livewire` makes `posts.create-post` render `livewire.posts.create-post`, and `make:livewire` write that view |
| `LIVEWIRE_LAYOUT` | `layouts.app` | The view that full-page components render in, unless they name their own |
| `LIVEWIRE_INJECT_ASSETS` | `true` | Whether pages that show a component get Livewire's styles and script by themselves |
| `LIVEWIRE_RENDER_ON_REDIRECT` | `false` | Whether a component that redirects still renders |
| `LIVEWIRE_NAVIGATE_PROGRESS_BAR` | `true` | Whether `wire:navigate` shows a progress bar |
| `LIVEWIRE_NAVIGATE_PROGRESS_BAR_COLOR` | `#2299dd` | The progress bar's colour |
| `LIVEWIRE_RELEASE_TOKEN` | `a` | A token every component's state carries. State with another token is refused with a `419` |
| `LIVEWIRE_MAX_PAYLOAD_KILOBYTES` | `1024` | The largest update request, in kilobytes |
| `LIVEWIRE_MAX_COMPONENTS` | `50` | The most components one update request may carry |
| `LIVEWIRE_MAX_UPDATES` | `250` | The most property changes one component may receive in one request |
| `LIVEWIRE_MAX_CALLS` | `50` | The most actions and events one component may receive in one request |
| `LIVEWIRE_MAX_MODELS` | `100` | The most route keys a list of models may take from the browser, as an action's argument |
| `LIVEWIRE_MAX_MODEL_LOOKUPS` | `1000` | The most models one update request may read by their keys, for its components' [model properties](#models) and its actions' model arguments |
| `LIVEWIRE_MAX_MOUNTS` | `1000` | The most components one request may mount, counting the children of children |
| `LIVEWIRE_MAX_DOWNLOAD_KILOBYTES` | `10240` | How large the files may be that one request's actions [send to the browser](#downloads), all of them together, in kilobytes |
| `LIVEWIRE_SNAPSHOT_LIFETIME` | `SESSION_LIFETIME` | How many minutes a component's state stays usable after the server sent it. Every response sends a new one, so only pages left alone for longer expire |

### Changing the configuration in code

`LivewireConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_livewire::{LivewireConfig, LivewireServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(LivewireServiceProvider::new());
        })
        .with_config(|config, _| {
            let livewire = config.section_mut::<LivewireConfig>();

            livewire.layout = "layouts.dashboard".to_owned();
            livewire.max_payload_kilobytes = 256;
        })
}
```

The update endpoint has the `web` group's middleware. The provider can add more, such as `Throttle` to limit how often a browser sends updates, which nothing limits by default, or `Authenticate` for an application whose components are all behind a login:

```rust,no_run
use laravel::Application;
use laravel::auth::Authenticate;
use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::Throttle;
use laravel_livewire::LivewireServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure().with_providers(|providers| {
        providers.add(
            LivewireServiceProvider::new()
                .update_middleware(Throttle::per_minute(120))
                .update_middleware(Authenticate),
        );
    })
}
```

The middleware of a component's own page, such as `Authenticate` on an admin page, runs again on every update of the component when it is [persistent](#persistent-middleware).

## Usage

### Making a component

The `make:livewire` command writes a component and its view:

```shell
laravel make:livewire posts.create-post
```

That makes `src/livewire/posts/create_post.rs` and `resources/views/livewire/posts/create-post.html`, and declares the modules, `pub mod livewire;` in `src/lib.rs` included. With another `LIVEWIRE_VIEW_PREFIX`, the view goes where that puts components' views. `--test` also writes a test in `tests/`, and `--force` replaces files that exist. `Posts/CreatePost` names the same component.

A component is a struct that derives `Component` and `Default`, with an `impl` block marked `#[component]`:

```rust,no_run
// src/livewire/posts/create_post.rs
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct CreatePost {
    pub title: String,
    pub content: String,
}

#[component]
impl CreatePost {
    #[action]
    fn save(&mut self) {
        // Store the post...

        self.reset(&[]);
    }
}
```

The derive reads the fields, and `#[component]` reads the methods. Every component needs both, even with an empty `impl` block. `Default` is the component's state before it mounts.

A component's name is where it is: `app::livewire::posts::create_post::CreatePost` is `posts.create-post`, the modules after `livewire` and the struct's name in kebab case, with a file named like its struct counted once. So give each component a file of its own, named like its struct, as `make:livewire` does: a `CreatePost` in `src/livewire/posts.rs` would be `posts.create-post` too, but one in `src/livewire/blog.rs` would be `blog.create-post`. A component outside a `livewire` module is the struct's name: `CreatePost` is `create-post`. Choose the name yourself with `#[component(name = "post-editor")]`.

A component renders the view `livewire.<name>`, here `resources/views/livewire/posts/create-post.html`. The view sees the public fields, the [computed properties](#computed-properties) and the [errors](#validation), and has one root element, which Livewire adds its attributes to. With `APP_DEBUG` on, a view that renders more than one fails the component's first render with an error, as Livewire's does; `<script>` elements may follow the root:

```html
<form wire:submit="save">
    <input type="text" id="title" wire:model="title">
    <textarea id="content" wire:model="content"></textarea>
    <button type="submit">Save</button>
</form>
```

To render another view, or to give the view more data, add a `render` method:

```rust,no_run
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct InvoiceList {
    pub year: i32,
}

#[component]
impl InvoiceList {
    fn render(&self) -> View {
        view(
            "billing.invoices",
            data! { heading => format!("Invoices of {}", self.year) },
        )
    }
}
```

`render` may also return `Option<View>`, with `None` for the usual view. Like a component's other methods, it may be `async` and return a `laravel::Result`.

### Rendering a component

`livewire()` mounts a component where a view calls it:

```html
{{ livewire("posts.create-post") }}

{{ livewire("counter", count=5) }}

{{ livewire("counter", {"count": 10}) }}
```

Parameters, as keyword arguments or as a map, go to the component's `mount` method by name, and set the public fields of the same name, as `count` sets the counter's field here. A parameter that names neither is ignored. `livewire()` works in the views of routes in the `web` group, where Livewire's middleware runs.

### Full-page components

A component can be a whole page. Route to it with `laravel_livewire::page`:

```rust,no_run
use laravel::routing::Router;
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct ShowOrders {
    pub status: String,
}

#[component(title = "Orders")]
impl ShowOrders {}

pub fn routes(route: &mut Router) {
    route.get("/orders/{status}", laravel_livewire::page::<ShowOrders>);
}
```

Route parameters go to `mount` by name, and set the public fields of the same name, as `{status}` sets `status` here.

The page renders in the layout `layouts.app`, `resources/views/layouts/app.html`, or in the one that `#[component(layout = "layouts.admin")]` names. The layout gets the component's HTML as `slot` and the page's title as `title`:

```html
<!DOCTYPE html>
<html>
<head>
    <meta charset="utf-8">
    <title>{{ title or app_name }}</title>
</head>
<body>
    {{ slot }}
</body>
</html>
```

The title is the one `#[component(title = "..")]` gives, or what a `title` method returns:

```rust,no_run
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct ShowTicket {
    pub number: u32,
}

#[component(layout = "layouts.support")]
impl ShowTicket {
    fn title(&self) -> String {
        format!("Ticket #{}", self.number)
    }
}
```

A route parameter that doesn't fit its type is a `404`, as it is for Laravel Rust's own handlers: on a `/tickets/{number}` route, `/tickets/abc` is no page, whether `number` is a public field, as here, or a parameter of `mount`.

#### Pages that a handler sets up

`page::<C>` is a handler of its own. A handler of yours can render the page instead, with [`Page`], and choose the component's parameters, the layout and what the layout gets. One component type can then serve many routes:

```rust,no_run
use laravel::http::{Request, Response};
use laravel::routing::Router;
use laravel::view::data;
use laravel_livewire::Page;
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct ListRecords {
    #[locked]
    pub resource: String,
    pub search: String,
}

#[component]
impl ListRecords {
    fn mount(&mut self, resource: String) {
        self.resource = resource;
    }
}

async fn posts(request: Request) -> laravel::Result<Response> {
    Page::<ListRecords>::new()
        .param("resource", "posts")
        .layout("layouts.admin", data! { section => "Posts" })
        .render(request)
        .await
}

async fn users(request: Request) -> laravel::Result<Response> {
    Page::<ListRecords>::new()
        .param("resource", "users")
        .layout("layouts.admin", data! { section => "Users" })
        .render(request)
        .await
}

pub fn admin_routes(route: &mut Router) {
    route.get("/admin/posts", posts);
    route.get("/admin/users", users);
}
```

`param` gives a value to `mount`'s parameter of that name, and to the public property of that name, as a route parameter does. A name that is neither is an error. What the handler gives wins over the route's parameter of the same name and over the [query string](#the-query-string), so it never comes from the browser. `layout` names the view and its data. The view also gets `slot` and `title`, and the component's own title wins over a `title` in the data. Without `layout`, the page renders in the layout `page::<C>` would use.

The handler runs once, for the page. Updates from the page go to the component through the route's [persistent middleware](#persistent-middleware), and never through the handler again. So what a later request relies on belongs in a `#[locked]` property, as `resource` is here, where the component's [`authorize`](#authorization) can check it. A check that the handler makes itself, such as whether this user may see the resource, holds for the page and isn't made again for its updates: make it in `authorize` or in persistent middleware, which every update passes.

### Livewire's script and styles

A page that shows a component gets Livewire's styles before `</head>` and its script before `</body>`, unless it has them already. A page without a head and a body gets them right after its `<html>` tag and before `</html>`, as with PHP's Livewire. To place them yourself, or with `LIVEWIRE_INJECT_ASSETS=false`, call the template functions:

```html
<head>
    {{ livewire_styles() }}
</head>
<body>
    ...
    {{ livewire_scripts() }}
</body>
```

The script loads `/vendor/livewire/livewire.min.js`, or the unminified `livewire.js` when `APP_DEBUG` is on, with the page's CSRF token and the update endpoint's path. livewire.js comes with Alpine, so don't load Alpine yourself. When a middleware sets a nonce with `laravel::view::use_csp_nonce`, both tags carry it; Alpine evaluates expressions with `new Function`, so a Content Security Policy must also allow `'unsafe-eval'`. In Rust, `laravel_livewire::scripts()` and `laravel_livewire::styles()` return the same tags.

### Properties

A component's public fields are its properties. They go to the browser with every response and come back with the next request, so their types implement serde's `Serialize` and `Deserialize`, and [`Wireable`], which says that a type may travel as it is: numbers, strings, `bool`, `Option`, `Vec`, maps, `serde_json::Value`, `laravel::numeric::Decimal`, `Uuid` and the dates of `laravel::time` are. Derive it for your own structs and enums:

```rust,no_run
use laravel::numeric::Decimal;
use laravel::time::civil::Date;
use laravel_livewire::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize, Wireable)]
pub struct Address {
    pub street: String,
    pub city: String,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, Wireable)]
#[serde(rename_all = "lowercase")]
pub enum Plan {
    #[default]
    Free,
    Pro,
}

#[derive(Default, Component)]
pub struct EditCustomer {
    pub name: String,
    pub age: Option<u32>,
    pub plan: Plan,
    pub credit: Option<Decimal>,
    pub renews_on: Option<Date>,
    pub tags: Vec<String>,
    pub address: Address,
}

#[component]
impl EditCustomer {}
```

`#[derive(Wireable)]` needs every field to be `Wireable`, as serde's derives need every field to be `Serialize`. A [model](#models) never is, so a type that holds one doesn't compile as a property: a model is a property of its own, or a [`ModelKey`] inside another type. For a field whose type comes from another crate and holds no model, say so with `#[wireable(unchecked)]`, on the field of your struct or on the component's property. Its type is then taken as it is, unless it names a model. That check reads the type as you wrote it and nothing behind it: a model inside a type alias, or inside a type of your own that you mark this way, isn't seen, and it would travel with every field it serializes and be the page's to rewrite. So use it only for types that hold no model, and give types of your own the derive instead:

```rust,no_run
# mod money { #[derive(Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Money(pub i64); }
use laravel_livewire::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize, Wireable)]
pub struct Line {
    pub product: String,
    #[wireable(unchecked)]
    pub price: money::Money,
}

#[derive(Default, Component)]
pub struct Basket {
    pub lines: Vec<Line>,
    #[wireable(unchecked)]
    pub total: money::Money,
}

#[component]
impl Basket {}
```

`wire:model` binds a form field to a property, or to a path inside one:

```html
<input type="text" id="name" wire:model="name">
<input type="number" id="age" wire:model="age">
<select id="plan" wire:model.live="plan">
    <option value="free">Free</option>
    <option value="pro">Pro</option>
</select>
<input type="text" id="city" wire:model.blur="address.city">
```

`wire:model` sends the value with the next action, `wire:model.live` as you type, and `wire:model.blur` when the field loses focus. Fields send text, which is read the way a form means it: `"42"` fills a number, an empty field is `None` for an `Option`, `"1"`, `"true"` and `"on"` fill a `bool`, and an enum takes the names serde gives its variants. The keys of a map are names, not values: a key that is a number or a `bool` is read only as it is written, `2` and not `02` or `+2`, `true` and not `on`. A value that doesn't fit isn't set: the property keeps its value, and the error bag gets a message for the field, such as "The age field must be an integer."

Private fields never leave the server, and the browser can't see or change them. They start from their `Default` on every request, so set them in the [`boot` hook](#lifecycle-hooks) when the component needs them.

The browser can't change a `#[locked]` property. A request that tries gets a `419`, which livewire.js shows as an expired page. Your own code can still change it. A locked ID only says which record the component is about, though, not that the user may use it, so [`authorize`](#authorization) checks that on every request, here with a function of the application's own, `billing::can_edit`:

```rust,no_run
# mod models {
#     use laravel::auth::Authenticatable;
#     #[derive(Clone)] pub struct User { pub id: i64 }
#     impl Authenticatable for User {
#         type Id = i64;
#         fn auth_id(&self) -> i64 { self.id }
#         fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
#         fn remember_token(&self) -> Option<&str> { None }
#     }
# }
# mod billing {
#     pub async fn can_edit(_user: &crate::models::User, _invoice_id: i64) -> laravel::Result<bool> { Ok(true) }
# }
# fn main() {}
use laravel::http::Request;
use laravel_livewire::prelude::*;

use crate::models::User;

#[derive(Default, Component)]
pub struct EditInvoice {
    #[locked]
    pub invoice_id: i64,
    pub note: String,
}

#[component]
impl EditInvoice {
    async fn authorize(&self, request: &Request) -> laravel::Result<bool> {
        match request.user::<User>().await? {
            Some(user) => crate::billing::can_edit(&user, self.invoice_id).await,
            None => Ok(false),
        }
    }
}
```

```html
{{ livewire("edit-invoice", invoice_id=invoice.id) }}
```

`reset` puts properties back to their defaults, every one of them when you name none, and `reset_except` all but those you name. `reset` also takes a path inside a property, such as `form.title`, and puts back the value a new component has there, as Livewire does; a path with a `*` or inside a model stays as it is. Like a reset of a whole property, a reset of a path is your code's, so it puts back a `#[locked]` value too, as Livewire's does: never reset a path that the page chose. `fill` sets several at once from a map or a struct:

```rust,no_run
use laravel_livewire::prelude::*;
use serde_json::json;

#[derive(Default, Component)]
pub struct NewsletterForm {
    pub email: String,
    pub topics: Vec<String>,
}

#[component]
impl NewsletterForm {
    #[action]
    async fn suggest(&mut self) -> laravel::Result<()> {
        self.fill(json!({ "topics": ["releases", "security"] })).await
    }

    #[action]
    fn clear(&mut self) {
        self.reset(&["email", "topics"]);
    }
}
```

### Actions

The page may call the methods marked `#[action]`, and no others. An action's parameters, and a listener's, are read from what the page sends into the types they declare, the way [form fields](#properties) are: `"1"` fills a number, `"on"` a `bool`, and an empty string an `Option`'s `None`. A value that doesn't fit fails the request with a `400`. The page chooses every parameter either way, so check a parameter's value, not how it was spelled. A [model](#models) parameter is the record of whatever key the page sends, so check that the user may use it. A `&Request` parameter, anywhere in the list, gets the request instead. What the action returns goes back to the page:

```rust,no_run
use laravel::http::Request;
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct ShoppingCart {
    pub lines: Vec<(i64, u32)>,
    pub language: String,
}

#[component]
impl ShoppingCart {
    #[action]
    fn add(&mut self, product_id: i64, quantity: u32) -> usize {
        self.lines.push((product_id, quantity));
        self.lines.len()
    }

    #[action]
    async fn remove(&mut self, index: usize) -> laravel::Result<()> {
        if index >= self.lines.len() {
            return Err(laravel::abort(404));
        }
        self.lines.remove(index);
        Ok(())
    }

    #[action]
    fn detect_language(&mut self, request: &Request) {
        self.language = request.header("accept-language").unwrap_or("en").to_owned();
    }
}
```

```html
<div>
    <button wire:click="add(42, 1)">Add to cart</button>
    <button x-on:click="$wire.add(42, 2).then(lines => console.log(lines))">Add two</button>
    {% for line in lines %}
        <button wire:click="remove({{ loop.index0 }})" wire:key="line-{{ loop.index0 }}">Remove</button>
    {% endfor %}
</div>
```

livewire.js's own magic actions, such as `$refresh`, `$set('language', 'nl')`, `$toggle(..)` and `$parent.save()`, are sent as ordinary updates and calls, so they need nothing more.

An action that returns an error fails the request, as a route's error does, unless the error is a validation error: then the error bag gets its messages and the component renders. See [Errors](#errors) for handling other errors in the component.

After a `#[renderless]` action, the page keeps the component's HTML as it is. `self.skip_render()` does the same from inside any method:

```rust,no_run
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct ArticleReader {
    pub read_to_end: bool,
}

#[component]
impl ArticleReader {
    #[renderless]
    #[action]
    fn mark_read(&mut self) {
        self.read_to_end = true;
    }
}
```

#### Downloads

An action that returns a [`Download`] has the browser save a file:

```rust,no_run
use laravel_livewire::Download;
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct ExportOrders {
    pub year: i32,
}

#[component]
impl ExportOrders {
    #[action]
    fn export(&self) -> Download {
        let csv = format!("year,total\n{},1200\n", self.year);

        Download::new(format!("orders-{}.csv", self.year), csv).content_type("text/csv")
    }
}
```

```html
<button wire:click="export">Export</button>
```

The file travels inside the response to the action, so this is for small files. `LIVEWIRE_MAX_DOWNLOAD_KILOBYTES`, 10 megabytes unless you change it, is the limit for the files of one request together: livewire.js sends the updates of several components in one request, and each of them may answer with a file. A file that is over the limit on its own fails the request with a `500`, as any error in the action does. Files that are each within it and over it together are refused with a `413`. The request counts the files that its actions send, so a file can't come from a task that an action spawns: send it from the action itself. Serve larger files from a route, and [redirect](#redirects-and-flash-messages) to it.

The browser gets the file's name without directories and without the characters that file systems and HTML give a meaning, so `../../report<1>.csv` is saved as `report1.csv`. A name that Windows reads as a device, such as `CON` or `nul.txt`, gets an underscore in front. A content type that isn't a media type is sent as `application/octet-stream`.

An action that returns something else, or that only sometimes has a file, calls `self.download(file)?` instead. A component can't send a file while it mounts, since the browser saves a file as the answer to an action.

### Computed properties

A `#[computed]` method's value reaches the template under the method's name, but never the browser:

```rust,no_run
use laravel_livewire::prelude::*;

const COLOURS: [&str; 5] = ["amber", "blue", "crimson", "green", "indigo"];

#[derive(Default, Component)]
pub struct ColourPicker {
    pub search: String,
}

#[component]
impl ColourPicker {
    #[computed]
    fn matches(&self) -> Vec<&'static str> {
        COLOURS
            .into_iter()
            .filter(|colour| colour.contains(self.search.as_str()))
            .collect()
    }

    #[action]
    fn pick_first(&mut self) {
        if let Some(first) = self.matches().first() {
            self.search = (*first).to_owned();
            self.forget_computed("matches");
        }
    }
}
```

```html
<div>
    <input type="search" id="search" wire:model.live="search">
    <ul>
        {% for colour in matches %}<li wire:key="{{ colour }}">{{ colour }}</li>{% endfor %}
    </ul>
</div>
```

The value is computed at most once per request, however often the template and your methods ask for it. `forget_computed` forgets it, as `pick_first` does after changing what it depends on. A computed method takes `&self` and nothing else but a `&Request`, and its value implements `Serialize` and `Clone`.

### Lifecycle hooks

Methods with these names run at points of a component's life. Each may take fewer parameters, leaving them out from the end, take a `&Request` too, be `async` and return a `laravel::Result`:

| Method | When it runs |
| --- | --- |
| `boot(&mut self)` | At the start of every request, before `mount` or `hydrate` |
| `mount(&mut self, ..)` | Once, when the component first renders, with its parameters by name |
| `hydrate(&mut self)` | On every later request, once the component's state is back |
| `booted(&mut self)` | After `mount` or `hydrate` |
| `updating(&mut self, path: &str, value: &Value)` | Before the page changes a property. `path` may reach inside it, as in `address.city` |
| `updating_<property>(&mut self, value: &Value, key: Option<&str>)` | Before the page changes that property. `key` is the rest of the path, as in `city` |
| `updated(&mut self, path: &str, value: &Value)` | After the page changed a property, once every change of the request is in |
| `updated_<property>(&mut self, value: &Value, key: Option<&str>)` | After the page changed that property |
| `rendering(&mut self)` | Before the component renders |
| `render(&self) -> View` | To choose the view, as [above](#making-a-component) |
| `rendered(&mut self, html: &str)` | After the component rendered |
| `dehydrate(&mut self)` | At the end of every request, before the state goes to the browser |
| `authorize(&self, attempt: &Attempt) -> bool` | After `booted` when the component first renders, and as soon as its state is back on every request from the page, before any other hook. See [Authorization](#authorization) |
| `exception(&mut self, error: &laravel::Error) -> bool` | When an action, a listener, or an `updating` or `updated` hook fails. See [Errors](#errors) |
| `title(&self) -> String` | For a full-page component's title |

`Value` is `serde_json::Value`. On a request from the page, the order is `authorize`, `boot`, `hydrate`, `booted`, the `updating` and `updated` hooks, the actions, `rendering`, `render`, `rendered` and `dehydrate`. An `updating` hook that returns a validation error leaves that change out:

```rust,no_run
use laravel::validation::invalid;
use laravel_livewire::prelude::*;
use serde_json::Value;

#[derive(Default, Component)]
pub struct ChooseUsername {
    pub username: String,
    pub changes: u32,
}

#[component]
impl ChooseUsername {
    fn mount(&mut self, username: Option<String>) {
        self.username = username.unwrap_or_default();
    }

    fn updating_username(&mut self, value: &Value) -> laravel::Result<()> {
        if value.as_str().is_some_and(|name| name.contains(' ')) {
            invalid!(username => "A username can't have spaces.");
        }
        Ok(())
    }

    fn updated_username(&mut self) {
        self.username = self.username.to_lowercase();
        self.changes += 1;
    }
}
```

### Names for the browser

The browser, templates and error messages know a component's properties and methods by their names in Rust. JavaScript that was written for PHP's Livewire spells them in camelCase. `rename_all` does that for a whole component, and `name` for one property or action:

```rust,no_run
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct OrdersTable {
    #[validate(max_length(50))]
    pub table_search: String,
    #[locked]
    pub is_table_loaded: bool,
    #[livewire(name = "data")]
    pub selected_records: Vec<String>,
}

#[component(rename_all = "camelCase")]
impl OrdersTable {
    #[action]
    fn load_table(&mut self) {
        self.is_table_loaded = true;
    }

    #[action(name = "forceRender")]
    fn render_again(&mut self) {}

    #[on("record-saved")]
    fn select_record(&mut self, record_key: String) {
        self.selected_records.push(record_key);
    }

    #[computed]
    fn selected_count(&self) -> usize {
        self.selected_records.len()
    }

    fn updated_table_search(&mut self) {
        self.is_table_loaded = false;
    }
}
```

```html
<div>
    <input type="search" id="tableSearch" wire:model.live="tableSearch">
    {% if error("tableSearch") %}<span class="error" wire:key="search-error">{{ error("tableSearch") }}</span>{% endif %}
    <button wire:click="loadTable">Load</button>
    <button x-on:click="$wire.forceRender()">Render</button>
    <p>{{ selectedCount }} selected, {{ "loaded" if isTableLoaded else "not loaded" }}</p>
</div>
```

`rename_all` on the struct spells the properties, and on `#[component]` the actions, the listeners' methods, the computed properties and the parameters an event carries by name: `record-saved` gives `select_record` its `recordKey`. It takes `"camelCase"` or `"snake_case"`. A `name` is letters, digits and `_`.

Everything outside your Rust code uses these names: the template and `wire:model`, `$wire`, the paths the `updating` and `updated` hooks get, the keys of the error bag, and [`Livewire::test`](#testing-your-application). The names in Rust don't exist there, so a request that names `table_search` or `load_table` gets a `404`. A validation message still calls the field "table search".

In Rust, either name does wherever a method takes one: `reset`, `reset_except`, `fill`, `validate_only`, `add_error`, `reset_error`, `forget_computed` and `invalid!`, and `updates_property` and `calls_action` of the [`Attempt`] that `authorize` gets, so a check written with the field's name holds. The two names are the property's. A path inside it, the `first_name` of `form_data.first_name`, has one spelling, the browser's, which is how serde names the fields of the property's type. The error bag keeps its keys in the browser's names whichever you gave. A parameter that a route, a handler or a template gives the component names a property either way too, since the server writes those. Hooks named after a property keep the field's name, as `updated_table_search` does, and `mount`'s parameters keep theirs: the browser never fills them.

Two properties that would get the same name don't compile, and neither do two methods. Nor does a name for the browser that is the name of another property's field, or of another method that the browser runs: Rust code takes either name, so that one would mean both. livewire.js keeps some names of `$wire` for itself, such as `get`, `set`, `call`, `on`, `el`, `id`, `watch`, `dispatch` and `upload`, and for a name that a property and an action share, `$wire` gives the property. Name those apart.

### Validation

`#[validate(..)]` puts Laravel Rust's [validation rules](https://laravel.com/rust/docs/validation) on a property, and `validate` checks them:

```rust,no_run
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct ContactUs {
    #[validate(required, min_length(3))]
    pub name: String,
    #[validate(required, email)]
    pub email: String,
    #[validate(required, max_length(1000))]
    pub message: String,
}

#[component]
impl ContactUs {
    #[action]
    async fn send(&mut self) -> laravel::Result<()> {
        self.validate().await?;

        // Send the message...

        self.flash("status", "Thanks, we'll be in touch.");
        self.reset(&[]);
        Ok(())
    }
}
```

When a rule fails, `validate` returns an error, which `?` passes on: the action stops, the error bag gets the messages, and the component renders with them. The request still succeeds. When every rule passes, the error bag is emptied. A component that has no `#[validate]` property has nothing to check, which is a mistake: there `validate` and `validate_only` return an error that fails the request.

Templates show the messages with `error("field")`, the field's first message, and `errors`, every field's messages, as other Laravel Rust views do:

```html
<form wire:submit="send">
    <input type="text" id="name" wire:model="name">
    {% if error("name") %}<span class="error" wire:key="name-error">{{ error("name") }}</span>{% endif %}

    <input type="email" id="email" wire:model.blur="email">
    {% if error("email") %}<span class="error" wire:key="email-error">{{ error("email") }}</span>{% endif %}

    <textarea id="message" wire:model="message"></textarea>
    {% if error("message") %}<span class="error" wire:key="message-error">{{ error("message") }}</span>{% endif %}

    <button type="submit">Send</button>
    <span wire:loading wire:target="send">Sending...</span>

    {% if session("status") %}<p wire:key="status">{{ session("status") }}</p>{% endif %}
</form>
```

A component that mounts on a page where a form elsewhere sent the browser back after failed validation starts with that form's messages, so its view shows them as the page's other views do.

A property with rules is also checked whenever the page changes it, so with `wire:model.blur` the email's message shows as soon as the field is left. Only that field's rules run then, and only its messages change. The rules see every public property, whether it has rules or not, so a rule that reads another field finds it, except inside a [form object](#validation), whose rules see the form's fields: `confirmed` reads the `password_confirmation` property, also where [the browser calls it](#names-for-the-browser) `passwordConfirmation`, and a rule of your own reads what it likes with `field.get("username")`. A rule that names another field, such as `same(email)`, needs that field to have a `#[validate(..)]` too.

The component has more for the error bag:

- `self.validate_only("email").await?` checks one field's rules, which see every property, and keeps the other fields' messages. A `*` stands for any one segment: `validate_only("items.*.name")` checks the name of every item. A field whose list item or key isn't there, such as `items.0.name` of an empty list, is checked as missing, so a `required` rule fails
- `self.add_error("email", "That address is taken.")` adds a message
- `invalid!(email => "That address is taken.")`, from `laravel::validation`, returns a validation error from a method, as `validate` does
- `self.reset_validation()` empties the bag, and `self.reset_error("email")` forgets one field
- `self.errors()` is the [`ErrorBag`], for checks of your own

A property can be a struct with rules of its own, a form object. Mark it `#[validate]` without rules. It is checked on its own, as Livewire checks a form object: with its own rules against its own value, so its rules, yours included, see the form's fields, and its messages call a field by its own name, "The title field is required.". The messages are kept under the field's path, such as `form.title`. A list of structs, or an `Option` of one, is checked as part of the component, and its messages name the path, "The items.0.name field is required.", as Livewire's do for arrays and objects that may be null:

```rust,no_run
use laravel::validation::Validate;
use laravel_livewire::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize, Validate, Wireable)]
pub struct ArticleForm {
    #[validate(required, max_length(120))]
    pub title: String,
    #[validate(required)]
    pub body: String,
}

#[derive(Default, Component)]
pub struct WriteArticle {
    #[validate]
    pub form: ArticleForm,
}

#[component]
impl WriteArticle {
    #[action]
    async fn publish(&mut self) -> laravel::Result<()> {
        self.validate().await?;

        // Store self.form...

        self.reset(&["form"]);
        Ok(())
    }
}
```

```html
<form wire:submit="publish">
    <input type="text" id="title" wire:model="form.title">
    {% if error("form.title") %}<span class="error" wire:key="title-error">{{ error("form.title") }}</span>{% endif %}
    <textarea id="body" wire:model="form.body"></textarea>
    <button type="submit">Publish</button>
</form>
```

### Events

`dispatch` sends an event from a component. On the page, every component that listens to it gets it, and so does JavaScript:

```rust,no_run
// src/livewire/comment_form.rs
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct CommentForm {
    pub post_id: i64,
    pub body: String,
}

#[component]
impl CommentForm {
    #[action]
    fn post(&mut self) {
        // Store the comment...

        self.dispatch("comment-posted").with("post_id", self.post_id);
        self.body.clear();
    }
}
```

```rust,no_run
// src/livewire/comment_counter.rs
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct CommentCounter {
    pub post_id: i64,
    pub count: u32,
}

#[component]
impl CommentCounter {
    #[on("comment-posted")]
    fn count_one(&mut self, post_id: i64) {
        if post_id == self.post_id {
            self.count += 1;
        }
    }
}
```

A listener's parameters are the event's parameters of the same names, read as an action's parameters are. `#[on("a", "b")]` listens to two events, every method that listens to an event runs, and a listener may also be `#[renderless]`. The page can send any event to a component's listeners, so a listener checks what it is told as an action does.

`dispatch` returns a [`Dispatch`], which adds parameters and chooses who gets the event:

| Call | What it does |
| --- | --- |
| `.with("post_id", 7)` | Adds a parameter |
| `.params(json!({ "post_id": 7 }))` | Sets every parameter at once |
| `.to::<CommentCounter>()` | Sends the event only to `CommentCounter` components |
| `.to_component("comment-counter")` | The same, by the component's name |
| `.to_self()` | Sends the event only to the component that dispatched it |

The page dispatches events with livewire.js's helpers, and JavaScript and Alpine listen as usual:

```html
<button wire:click="$dispatch('comment-posted', { post_id: 7 })">Pretend</button>
<button wire:click="$dispatchTo('comment-counter', 'comment-posted', { post_id: 7 })">Only the counter</button>

<div x-data="{ posted: false }" x-on:comment-posted.window="posted = true">
    <span x-show="posted">Thanks for your comment.</span>
</div>

<script>
    document.addEventListener('livewire:init', () => {
        Livewire.on('comment-posted', ({ post_id }) => console.log(post_id))
    })
</script>
```

`self.js("..")` runs JavaScript in the page once the request is done, with `$wire` at hand.

#### Without the component at hand

Code that an action calls, such as a helper that shows a notification, has no `&self` to dispatch with. `laravel_livewire::current()` gives it the component that is running:

```rust,no_run
use laravel_livewire::prelude::*;

/// Shows a toast, from wherever an action calls it.
pub fn notify(message: &str) {
    if let Some(component) = laravel_livewire::current() {
        component.dispatch("notify").with("message", message);
    }
}

#[derive(Default, Component)]
pub struct SaveSettings {
    pub saves: u32,
}

#[component]
impl SaveSettings {
    #[action]
    fn save(&mut self) {
        // Store the settings...

        self.saves += 1;
        notify("Saved.");
    }
}
```

[`Current`] has `dispatch`, `js`, `redirect`, `redirect_navigate`, `flash`, `effect`, `download`, `skip_render` and `add_error`, which do what the component's own methods do. `current()` is `None` where no component is running: in a route's handler, a command or a job, and in a task that a component spawned. A task may take a `Current` along, but what it adds only reaches the browser while the request is still being answered, and a file from there is refused: the task has no request to count the file against `LIVEWIRE_MAX_DOWNLOAD_KILOBYTES`, so send files from the action itself.

#### Effects of your own

livewire.js gets what a request did as a map of effects: the HTML, the events, a redirect. `effect` adds one of your own, for JavaScript of yours that reads them, and it is sent even when the component doesn't render:

```rust,no_run
use laravel_livewire::prelude::*;
use serde_json::json;

#[derive(Default, Component)]
pub struct PriceTable {
    pub discount: u32,
}

#[component]
impl PriceTable {
    #[action]
    fn apply(&mut self, discount: u32) -> laravel::Result<()> {
        // The page may send any number: no discount is larger than the price.
        let discount = discount.min(100);
        self.discount = discount;
        self.effect("totals", json!({ "net": 100 - discount, "gross": 120 - discount }))?;
        self.skip_render();
        Ok(())
    }
}
```

```html
<script>
    document.addEventListener('livewire:init', () => {
        Livewire.hook('commit', ({ succeed }) => {
            succeed(({ effects }) => {
                if (effects.totals) console.log(effects.totals.gross)
            })
        })
    })
</script>
```

An effect's name is 1 to 64 letters, digits, `_`, `-` and `.`. The names livewire.js reads itself, such as `html`, `returns`, `redirect`, `dispatches`, `download` and `url`, are taken: `effect` returns an error for them, and for `__proto__`, `constructor` and `prototype`, which every JavaScript object keeps for itself. The value goes to the page as JSON, where the visitor can read it.

### Nested components

A component's view can render other components. In a loop, give each child a `key`, so that it keeps its state when the list changes:

```html
<!-- resources/views/livewire/checklist.html -->
<div>
    <ul>
        {% for item in items %}
            <li wire:key="item-{{ item.id }}">{{ livewire("checklist-item", key=item.id, item_id=item.id, label=item.label) }}</li>
        {% endfor %}
    </ul>
</div>
```

A child mounts once, with the parameters it is given then. When the parent renders again, the children it had keep their state and their HTML, and children with new keys mount. Two children of one parent can't have the same key, and a key is at most 255 bytes. Components nest at most 64 levels deep, and one request mounts at most `LIVEWIRE_MAX_MOUNTS` of them.

A child that the parent stops rendering is gone, and when the parent renders it again it mounts afresh with the parameters it is given then, as in PHP: a panel under a fixed `key="editor"` that the parent hides, points at another post and shows again edits that post. While the parent keeps rendering a child, the child keeps what it mounted with, so a child that should follow the parent's state needs a key that changes with it, as `key=item.id` does above. If the browser claims to have lost such a child, the child mounts again only with the parameters it had, and a request that would give it others gets a `419`.

Parameters come from the parent's state, and the page can change that state. So a child's `mount` may run with parameters the browser chose, and its `authorize` only runs after it, on what `mount` loaded: treat `mount`'s parameters as input, keep `mount` free of side effects, and check what it loaded in the child's own `authorize`. Where the page shouldn't choose at all, mark the parent's property `#[locked]`.

A child talks to its parent with events, or calls its actions with `$parent`:

```rust,no_run
// src/livewire/checklist.rs
use laravel_livewire::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize, Wireable)]
pub struct ChecklistEntry {
    pub id: i64,
    pub label: String,
}

#[derive(Default, Component)]
pub struct Checklist {
    pub items: Vec<ChecklistEntry>,
}

#[component]
impl Checklist {
    #[on("item-done")]
    fn remove(&mut self, id: i64) {
        self.items.retain(|item| item.id != id);
    }

    #[action]
    fn sort(&mut self) {
        self.items.sort_by(|a, b| a.label.cmp(&b.label));
    }
}
```

```rust,no_run
# mod livewire {
#     pub mod checklist {
#         use laravel_livewire::prelude::*;
#         #[derive(Default, Component)] pub struct Checklist {}
#         #[component] impl Checklist {}
#     }
# }
# fn main() {}
// src/livewire/checklist_item.rs
use laravel_livewire::prelude::*;

use crate::livewire::checklist::Checklist;

#[derive(Default, Component)]
pub struct ChecklistItem {
    #[locked]
    pub item_id: i64,
    pub label: String,
}

#[component]
impl ChecklistItem {
    #[action]
    fn done(&self) {
        self.dispatch("item-done").with("id", self.item_id).to::<Checklist>();
    }
}
```

```html
<!-- resources/views/livewire/checklist-item.html -->
<span>
    {{ label }}
    <button wire:click="done">Done</button>
    <button wire:click="$parent.sort()">Sort the list</button>
</span>
```

#### Children placed by Rust code

Where Rust builds part of a component's HTML, no template is there to call `livewire()`. [`child`] gives a child's place as text to put into that HTML:

```rust,no_run
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct Dashboard {
    pub widgets: Vec<String>,
}

#[component]
impl Dashboard {
    fn mount(&mut self) {
        self.widgets = vec!["sales".to_owned(), "visitors".to_owned()];
    }

    fn render(&self) -> laravel::Result<View> {
        let mut grid = String::new();
        for widget in &self.widgets {
            let child = laravel_livewire::child("widget")
                .key(format!("widget-{widget}"))
                .param("kind", widget)
                .html()?;
            grid.push_str(&format!("<section>{child}</section>"));
        }
        Ok(view("livewire.dashboard", data! { grid }))
    }
}
```

```html
<!-- resources/views/livewire/dashboard.html -->
<div>
    <h1>Dashboard</h1>
    {{ grid|safe }}
</div>
```

The child mounts where its text ends up, with the key and the parameters it was given, and is a child like any other from then on: it keeps its state while the parent renders it under the same key. Put the text into the HTML as it is, without escaping it. A child whose text doesn't reach the component's HTML isn't mounted.

Inside a component, `child` works while the component renders: in `render`, in the `rendering` hook and in computed properties. Anywhere else, as in an action, `html()` returns an error. A route's handler can place children the same way, in HTML that it gives to its view.

### Redirects and flash messages

An action can send the browser to another page, and leave a message for it. Here `projects::can_delete` is a function of the application's own:

```rust,no_run
# mod models {
#     use laravel::auth::Authenticatable;
#     #[derive(Clone)] pub struct User { pub id: i64 }
#     impl Authenticatable for User {
#         type Id = i64;
#         fn auth_id(&self) -> i64 { self.id }
#         fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
#         fn remember_token(&self) -> Option<&str> { None }
#     }
# }
# mod projects {
#     pub async fn can_delete(_user: &crate::models::User, _project_id: i64) -> laravel::Result<bool> { Ok(true) }
# }
# fn main() {}
use laravel::http::Request;
use laravel_livewire::prelude::*;

use crate::models::User;

#[derive(Default, Component)]
pub struct DeleteProject {
    #[locked]
    pub project_id: i64,
}

#[component]
impl DeleteProject {
    async fn authorize(&self, request: &Request) -> laravel::Result<bool> {
        match request.user::<User>().await? {
            Some(user) => crate::projects::can_delete(&user, self.project_id).await,
            None => Ok(false),
        }
    }

    #[action]
    fn delete(&mut self) {
        // Delete the project...

        self.flash("status", "The project was deleted.");
        self.redirect("/projects");
    }
}
```

`redirect` sends the browser to another page once the request is done, and `redirect_navigate` does it the [`wire:navigate`](#navigation) way, without a full reload. The URL is a path or an `http` or `https` URL: livewire.js would run a `javascript:` URL in the page, so any other URL fails the request with a `400` instead. A component that redirects doesn't render again, unless `LIVEWIRE_RENDER_ON_REDIRECT` is `true`. In `mount`, a redirect answers the page's request with the redirect.

`flash` puts a value in the session for the next page when the component redirects. Without a redirect, the value is there for the component's own render, and gone after it. Templates read it with `session("status")`.

### Navigation

Links with `wire:navigate` load the next page in the background and swap it in, without a full reload:

```html
<nav>
    <a href="/" wire:navigate>Dashboard</a>
    <a href="/orders/open" wire:navigate>Orders</a>
</nav>
```

livewire.js stays loaded from page to page, and the components of the new page start as they would after a full load. `LIVEWIRE_NAVIGATE_PROGRESS_BAR` and `LIVEWIRE_NAVIGATE_PROGRESS_BAR_COLOR` set the progress bar at the top of the page.

### The query string

A `#[url]` property is kept in the page's query string. The page starts with the value its address has for the property, and livewire.js changes the address when the property changes, so a link to the page brings its state along:

```rust,no_run
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct SearchOrders {
    #[url]
    pub search: String,
    #[url(as = "s", history)]
    pub status: String,
    #[url(keep)]
    pub sort: String,
    #[url(except = 25)]
    pub per_page: u32,
    #[url(as = "action")]
    #[locked]
    pub default_action: Option<String>,
}

#[component]
impl SearchOrders {
    fn mount(&mut self) {
        if self.per_page == 0 {
            self.per_page = 25;
        }
        if self.sort.is_empty() {
            self.sort = "newest".to_owned();
        }
    }
}
```

`/orders?search=shoes&s=open` mounts the component with `search` and `status` set, and typing in a field bound to `search` changes the address to match.

| Option | What it does |
| --- | --- |
| `as = "s"` | The name in the query string, when it isn't the property's |
| `history` | Each change adds an entry to the browser's history, so the back button undoes it. Without it, a change replaces the current entry |
| `keep` | The value is in the query string even while it is the one the page started with |
| `except = 25` | The value that stays out of the query string: text, a number, `true` or `false` |

A value from the query string is input, and is read the way [form fields](#properties) are: `"25"` fills a number, `filters[status]=open` fills the `status` field of a struct or the key of a map, laid over the property's default, and `tags[]=a&tags[]=b` fills a list. A value that doesn't fit its property is left out, and the property keeps its default. A query string of more than 8 kilobytes is left out altogether. No `#[validate]` rule has seen the value when `mount` runs, so check it before you use it, as you would any property the page can set.

The value is there before `mount` runs, so `mount` sees it and can overrule it. What the server chose itself comes first: a parameter from a route, a [handler](#pages-that-a-handler-sets-up) or a template is never replaced by the query string. A component that first renders during an update, such as a child that its parent starts to show, reads the query string of the page that sent the update, from the request's `Referer`, as PHP does. That header is the visitor's own, like the address: a child that is hidden and shown again mounts again, and reads whatever the `Referer` says then.

[`authorize`](#authorization) hears of a value from the query string as it hears of an update: while the component mounts, its `Attempt` lists the paths that the address, or the `Referer`, gave a value. A rule there about who may change a property covers both.

`#[url]` goes with `#[locked]`: the property takes its first value from the query string, and from then on the page can't change it, as with `default_action` above. `#[locked]` doesn't stop the address: that first value is the visitor's choice, each time the component mounts. A [model](#models) can't be a `#[url]` property, which doesn't compile: a record that the address names belongs in a route parameter. A [`ModelKey`] inside a `#[url]` property stays as the server set it, and that is all that stays: the query string can change everything beside it, such as the other fields of a struct that holds the key, or which variant of an enum holds it.

### Pagination

[`Paginators`] holds the pages that a component's lists are on, and `pagination` lets the page turn them. Here `Post` is a model of the application, with a `title`:

```rust,no_run
# mod models {
#     #[laravel::model::model] pub struct Post { pub id: i64, pub title: String }
# }
# fn main() {}
use laravel::pagination::Paginator;
use laravel_livewire::Paginators;
use laravel_livewire::prelude::*;

use crate::models::Post;

#[derive(Default, Component)]
pub struct ShowPosts {
    #[url]
    pub paginators: Paginators,
    pub search: String,
}

#[component(pagination)]
impl ShowPosts {
    #[computed]
    async fn posts(&self) -> laravel::Result<Paginator<Post>> {
        Post::query()
            .filter(Post::title.contains(&self.search))
            .order_by(Post::id)
            .paginate(10)
            .page(self.paginators.current("page"))
            .await
    }

    fn updated_search(&mut self) {
        self.paginators.reset_page("page");
    }
}
```

```html
<div>
    <input type="search" id="search" wire:model.live="search">
    <ul>
        {% for post in posts.data %}<li wire:key="post-{{ post.id }}">{{ post.title }}</li>{% endfor %}
    </ul>
    {{ livewire_links(posts) }}
</div>
```

`livewire_links` renders a paginator's links as buttons that call `previousPage`, `nextPage` and `gotoPage`. With `pagination`, the page may call those, and `setPage` and `resetPage`, under these names whatever `rename_all` says, and they turn the property named `paginators`. Give the query its page with `.page(..)`, as above: a paginator that is left to find the page looks in the request's own query string, and an update has none.

With `#[url]`, the page is in the address as `?page=2`, each turn is an entry of the browser's history, and a link to page 2 opens page 2.

A component starts with one paginator, `page`. One with two lists names them in its `Default`, or asks for them in `mount`, and tells the links which one they turn:

```rust
use laravel_livewire::Paginators;

let mut paginators = Paginators::named(["posts", "comments"]);
paginators.set_page("comments", 3);

assert_eq!(paginators.current("posts"), 1);
assert_eq!(paginators.current("comments"), 3);
```

```html
{{ livewire_links(comments, page_name="comments") }}
```

`self.paginators.page("comments")` gives the page of `comments`, and adds the paginator when the component doesn't have it yet. While the component mounts, in `boot`, `mount` or `booted`, the new paginator starts on the page that the address names for it, as `?comments=3` does, and `authorize`, which runs next, sees that page. With `#[url]`, the paginators that `Default` names take their pages from the address as well, before `mount`, and `authorize` hears of them as of any `#[url]` value. Anywhere else, such as while the component renders or in an action, `authorize` has had its say, so a paginator that is new there starts on page 1 whatever the address says. A page that the browser turns with `gotoPage`, `setPage` or `nextPage` isn't seen by `authorize` either, which runs before the call: a limit on the pages a user may see belongs where the query runs.

The page turns the pages of the paginators the component has, to whole numbers from 1, and can't add or drop one. A page that isn't whole, such as `2.5`, is the whole number before it, as in PHP. That holds for a property that is a `Paginators` itself, and `pagination` compiles with no other: inside a `Box` or a struct of your own, a `Paginators` is data like any other, which the page changes as it likes. Which rows a page number past the last one gets is the query's answer, usually none. `livewire_links(posts, view="pagination.links")` renders a view of your own, which gets `paginator` and `page_name`. A link's `page` is a whole number there or nothing, whatever the paginator was, so a view can print it into `wire:click`. The crate's views are `livewire::pagination`, and `livewire::simple-pagination` for the paginator of `simple_paginate`, which only knows whether another page follows. Cursor pagination has no page numbers, so these helpers don't turn it.

### Models

A property, an action's parameter or a `mount` parameter can be a model. A model travels as its route key: the browser gets the key, never the record's fields, and every request reads the record again from the database. A record that is gone fails the request with a `404`, and the browser can't change a model property:

```rust,no_run
use laravel::model::model;
use laravel_livewire::prelude::*;

#[model]
pub struct Project {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
    pub budget: i64,
}

#[derive(Default, Component)]
pub struct ProjectBudget {
    pub project: Option<Project>,
    pub compared: Vec<Project>,
}

#[component]
impl ProjectBudget {
    fn mount(&mut self, project: Project) {
        self.project = Some(project);
    }

    #[action]
    fn compare(&mut self, other: Project) -> laravel::Result<()> {
        // The page may send any project's key: compare only with projects of the same team.
        let same_team = self
            .project
            .as_ref()
            .is_some_and(|project| project.team_id == other.team_id);
        if !same_team {
            return Err(laravel::abort(404));
        }
        self.compared.push(other);
        Ok(())
    }
}
```

```rust,no_run
# use laravel_livewire::prelude::*;
# #[laravel::model::model] pub struct Project { pub id: i64 }
# #[derive(Default, Component)] pub struct ProjectBudget { pub project: Option<Project> }
# #[component] impl ProjectBudget {}
use laravel::routing::Router;

pub fn routes(route: &mut Router) {
    route.get("/projects/{project}", laravel_livewire::page::<ProjectBudget>);
}
```

```html
<div>
    <h1>{{ project.name }}: {{ project.budget }}</h1>
    <button wire:click="compare(3)">Compare with project 3</button>
    <ul>
        {% for other in compared %}<li wire:key="compared-{{ other.id }}">{{ other.name }}: {{ other.budget }}</li>{% endfor %}
    </ul>
</div>
```

The route's `{project}` parameter gives `mount` the record through the route's binding, as a handler's `Bound<Project>` gets it: with [`scope_bindings`](https://laravel.com/rust/docs/routing) and custom keys such as `{project:slug}`. In a view, `livewire("project-budget", project=project.id)` gives it by key.

An action's model parameter is whatever record's key the page sends, so check that the user may see it, in the action as `compare` does, or in [`authorize`](#authorization). A model is a type that implements `RouteModel`, `RouteParam` and `Serialize`, as a `#[model]` struct does. Properties can be the model, an `Option` of it or a `Vec` of it. The records of a `Vec` are read one by one, and those that are gone are left out, so keep such lists short; an action's `Vec` parameter takes at most `LIVEWIRE_MAX_MODELS` keys. One update request reads at most `LIVEWIRE_MAX_MODEL_LOOKUPS` models by their keys, for its components' properties, its calls' arguments and the `ModelKey`s it loads, and gets a `413` when it asks for more. A model that a request's properties and arguments name again is read once, until a component's own code runs, such as a hook or an action, which may change the record. Templates see the model's fields, which never reach the browser unless the template shows them.

A model that isn't in the database yet has no key for the browser to send back. Laravel Rust models have no `exists`, so the route key that a new record has stands for that: an empty key, `0`, the nil UUID or the nil ULID. A record whose key is one of these, such as a row with the id 0, travels as one that isn't saved; a key of another column, such as a branch code `000`, is a key like any other. In an `Option` property such a model travels without a key, and the next request has `None` there; Livewire restores a new, empty model, which it can tell from a stored one. A model property that isn't an `Option`, or a `Vec` of models with such an item, fails the render with an error that names the property: keep a new record's fields in a form struct until it is saved.

#### Models inside your own types

A model inside another type, such as a form object of yours, would travel as JSON, with every field it serializes, and the browser could send back another record's key or fields that no record has. So no model is [`Wireable`], and a struct, an enum or a type alias that holds one doesn't compile as a property, or as a parameter of `mount`, an action or a listener:

```rust,compile_fail,E0277
# #[laravel::model::model] #[derive(serde::Deserialize)] pub struct Ticket { pub id: i64, pub subject: String }
use laravel_livewire::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize, Wireable)]
pub struct ReplyForm {
    pub ticket: Option<Ticket>, // `Ticket` can't travel in a component's state
    pub body: String,
}
```

Keep it as a [`ModelKey`] there: the browser gets the key, which it can't change, and [`load`](https://docs.rs/laravel-livewire/latest/laravel_livewire/struct.ModelKey.html#method.load) reads the record again when you need it:

```rust,no_run
# mod models {
#     use laravel::auth::Authenticatable;
#     #[derive(Clone)] pub struct User { pub team_id: i64 }
#     impl Authenticatable for User {
#         type Id = u64;
#         fn auth_id(&self) -> u64 { 1 }
#         fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
#         fn remember_token(&self) -> Option<&str> { None }
#     }
#     #[laravel::model::model] pub struct Ticket { pub id: i64, pub team_id: i64, pub subject: String }
# }
# fn main() {}
use laravel::http::Request;
use laravel_livewire::ModelKey;
use laravel_livewire::prelude::*;
use serde::{Deserialize, Serialize};

use crate::models::{Ticket, User};

#[derive(Clone, Default, Serialize, Deserialize, Wireable)]
pub struct ReplyForm {
    pub ticket: Option<ModelKey<Ticket>>,
    pub body: String,
}

#[derive(Default, Component)]
pub struct ReplyToTicket {
    pub form: ReplyForm,
}

#[component]
impl ReplyToTicket {
    fn mount(&mut self, ticket: Ticket) {
        self.form.ticket = Some(ModelKey::new(&ticket));
    }

    async fn authorize(&mut self, request: &Request) -> laravel::Result<bool> {
        let (Some(user), Some(ticket)) = (request.user::<User>().await?, &mut self.form.ticket) else {
            return Ok(false);
        };
        Ok(ticket.load().await?.team_id == user.team_id)
    }

    #[action]
    async fn send(&mut self) -> laravel::Result<String> {
        let Some(ticket) = &mut self.form.ticket else {
            return Err(laravel::abort(404));
        };
        let subject = ticket.load().await?.subject.clone();

        // Store the reply...

        self.form.body.clear();
        Ok(format!("Replied to {subject}"))
    }
}
```

The page can't change, replace or remove a `ModelKey`, or the value that holds it directly, such as the list item or the struct it is a field of, and it can't make one where there was none or move one between the places of a tuple or an array. Fields beside a `ModelKey` are ordinary state: where an enum carries its variant's name as a field (`#[serde(tag = "..")]`), the page can change that field, and with it the variant around the same key, and in a list it can remove items that hold no key. Mark the property `#[locked]` when the page shouldn't change anything around the key. A `ModelKey` keeps the record it loaded for the rest of the request, so `send` doesn't read the ticket a second time.

### Authorization

A component's state comes back from the browser with every request, and the page that rendered it may be long gone, so each request needs its own check. The `authorize` hook runs when a component first renders, after `mount`, and on every request from the page, as soon as the component's state is back and before any other hook. [`Attempt`] says what the request asks: which properties it changes, which methods it runs, the actions it calls and the listeners of the events it sends, and which events those are. Return `false` to refuse the request with a `403`. Here the application's `User` model has a `team_id` and an `admin` field:

```rust,no_run
# mod models {
#     use laravel::auth::Authenticatable;
#     #[derive(Clone)] pub struct User { pub team_id: i64, pub admin: bool }
#     impl Authenticatable for User {
#         type Id = u64;
#         fn auth_id(&self) -> u64 { 1 }
#         fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
#         fn remember_token(&self) -> Option<&str> { None }
#     }
# }
# fn main() {}
use laravel::http::Request;
use laravel_livewire::prelude::*;

use crate::models::User;

#[derive(Default, Component)]
pub struct TeamSettings {
    #[locked]
    pub team_id: i64,
    pub name: String,
    pub billing_email: String,
}

#[component]
impl TeamSettings {
    async fn authorize(&self, request: &Request, attempt: &Attempt) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        if attempt.updates_property("billing_email") && !user.admin {
            return Ok(false);
        }
        Ok(user.team_id == self.team_id)
    }
}
```

When the component first renders, `attempt.is_mounting()` is `true`, and `mount` has run, so the hook sees what it loaded. Keep `mount` free of side effects that a refused user mustn't cause. On a request from the page, the hook sees the public properties as the browser sent them back, with their models read again, but private fields have their defaults: `boot` hasn't run yet. A `#[locked]` property, like `team_id` here, is safe to authorize with, since the page can't change it.

`updates_property` takes a property, or a path inside one such as `form.email`, and answers for every change that reaches the value there: a change of `form.email`, of anything inside it, and of `form` as a whole, which brings a new `email` along. An item that leaves a list moves the ones after it, so a check on `members.1.role` also hears when the page removes `members.0`. Name the property as the browser does or by its field; the path after it is spelled as the browser has it.

While a component mounts, the visitor asks with the page's address. `attempt.updates()` then lists what the query string gave the [`#[url]` properties](#the-query-string), path by path: `status` for `?status=open`, `filters.owner` for `?filters[owner]=ann`, `paginators.page` for `?page=2`. So a rule about who may change a property holds for the value that a link brings too: if `billing_email` above were a `#[url]` property, the hook would refuse `?billing_email=..` from a user who isn't an admin, as it refuses the update. A value that didn't fit its property, or that the server's own parameter overruled, changed nothing and isn't listed. What your code reads from the request itself in `mount` isn't an attempt either, such as the page that [`Paginators::page`](#pagination) takes from the address there: the hook sees it in the component's state, as it sees whatever `mount` loaded.

`authorize` stands on its own: it doesn't know which page rendered the component or who the user was then, and what a route's handler checked before it [rendered the page](#pages-that-a-handler-sets-up) isn't checked again unless the hook does. It can't see an action's arguments either, so an action checks what it gets, as [`compare`](#models) does.

#### Persistent middleware

A component's state is tied to the session that rendered it: once the user logs out, or logs in, the old pages' updates are refused with a `419`. Within a session, the middleware of the page's route runs again on every update when it is persistent. `Authenticate`, `RequireVerifiedEmail` and `RedirectIfAuthenticated` are; add your own with the provider:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::{Next, Request, Response, middleware};
use laravel_livewire::LivewireServiceProvider;

#[middleware]
pub async fn admins_only(request: Request, next: Next) -> laravel::Result<Response> {
    let role = request.session()?.get::<String>("role");
    laravel::abort_unless(role.as_deref() == Some("admin"), 403)?;
    Ok(next.run(request).await)
}

pub fn configure() -> ApplicationBuilder {
    Application::configure().with_providers(|providers| {
        providers.add(LivewireServiceProvider::new().persistent_middleware(admins_only));
    })
}
```

An update of a component on a route with `admins_only` then passes it again, with the page's method and path. The update runs the middleware given to the provider, not the copy on the route, so persistent middleware is a type without fields, such as a `#[middleware]` function or a unit struct: its copies can't differ. Given one with settings, such as `RequireRole("admin")`, the provider panics when the application starts. The middleware gets the page's method and path, as `request.method()`, `request.path()` and `request.url()` give them, without the page's query string, and the update request's headers. The route it reads, with `current_route`, `route` and `route_is`, is the update endpoint's, not the page's: what depends on the page's route, its settings or its parameters belongs in `authorize`.

A middleware has passed when it lets the request through and doesn't answer with an error on the way back. Otherwise its own answer, such as a redirect to the login page, goes back to the page. A route tells its middleware by the name of its type. Two types can have one name, as two structs that are declared inside one function under the same name do: an update of a page whose route has either one passes both.

A package makes its own middleware persistent from its service provider, with `laravel_livewire::persistent_middleware`, whether the application adds that provider before Livewire's or after it:

```rust,no_run
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel::http::{Next, Request, Response, middleware};

#[middleware]
pub async fn panel_access(request: Request, next: Next) -> laravel::Result<Response> {
    let role = request.session()?.get::<String>("role");
    laravel::abort_unless(role.as_deref() == Some("admin"), 403)?;
    Ok(next.run(request).await)
}

pub struct PanelServiceProvider;

impl ServiceProvider for PanelServiceProvider {
    fn register(&self, app: &mut Registrar) {
        laravel_livewire::persistent_middleware(app, panel_access);
    }
}
```

The function takes what the provider's method takes, a middleware type without fields, and panics for any other. It also panics when the application has no `LivewireServiceProvider`.

### Errors

An action that returns an error fails the request, as a route's error does: Laravel Rust's error handler reports it, and livewire.js shows the response in a dialog, as it does with PHP. The `exception` hook sees the error first, from actions, listeners and the `updating` and `updated` hooks. Returning `true` handles it: the request goes on, and the component renders:

```rust,no_run
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct ImportContacts {
    pub unavailable: bool,
}

#[component]
impl ImportContacts {
    #[action]
    async fn import(&mut self) -> laravel::Result<()> {
        Err(laravel::abort_with(503, "The address book is unavailable."))
    }

    fn exception(&mut self, error: &laravel::Error) -> bool {
        if error.status() == 503 {
            self.unavailable = true;
            return true;
        }
        false
    }
}
```

### Keys in templates

livewire.js updates the page by morphing the old HTML into the new, matching elements by `wire:key`, `wire:id` and `id`. Blade marks the start and end of every `@if` and `@foreach` for it; MiniJinja templates have no such marks. So:

- give elements that come and go a `wire:key`, as the error messages above have. Otherwise a message that appears before a field can make the morph replace the field while someone types in it
- or write Blade's marks yourself, which do the same job: `<!--[if BLOCK]><![endif]-->` before an `{% if %}` or a `{% for %}`, and `<!--[if ENDBLOCK]><![endif]-->` after it. livewire.js finds the two comments by their text. Put them outside the block, so that both are there when the block renders nothing
- give form fields an `id`
- give each element of a loop a `wire:key`, and each child component in a loop a `key`

```html
<!--[if BLOCK]><![endif]-->{% if error("name") %}
    <span class="error">{{ error("name") }}</span>
{% endif %}<!--[if ENDBLOCK]><![endif]-->
<input type="text" id="name" wire:model.blur="name">
```

### Security

The page sends a component's state back with every request, and anyone can change what a browser sends. So:

- The state is signed with HMAC-SHA256, with a key derived from `APP_KEY` and `APP_URL`; keys in `APP_PREVIOUS_KEYS` still verify. State that was changed is refused with a `419`, which livewire.js shows as an expired page. The signature covers the component's name, so state only brings back the component it was made for, and the page can name no other type than a registered component. The state is signed, not encrypted: anyone can read public properties, so keep secrets in private fields.
- The state belongs to the session that rendered it, and expires after `LIVEWIRE_SNAPSHOT_LIFETIME`. After a logout or a login, which give the session a new CSRF token, a page's old state is refused. With the `cookie` session driver, a copy of an old session cookie still works until the cookie expires.
- [Persistent middleware](#persistent-middleware) of the page's route runs again on every update, and the [`authorize` hook](#authorization) checks the component's own rules, before anything else runs.
- The page can call `#[action]` methods and the `#[on(..)]` listeners, and nothing else: not hooks, `render`, computed properties or other methods.
- The page can change public properties that aren't `#[locked]` and aren't models, and nothing else: no [`ModelKey`] either, at any depth, and it can't make one.
- A model never travels with its fields. What isn't a model travels as it is and must be [`Wireable`], which no model is and no type that holds one: such a property, or such a parameter of `mount`, an action or a listener, doesn't compile.
- Values and parameters are read with serde into the types you declared. Values nest at most 32 levels deep.
- The update endpoint is in the `web` group, so it checks the session's CSRF token. A request without that token gets a `419` there, which livewire.js shows as an expired page. Laravel's own answer for it, a `403` with the header `X-CSRF-Error: token-mismatch`, stays for every other route, and the header is on the `419` too. The endpoint's body, the number of components, changes, calls and model keys in it, and the models it reads in all are limited, and each component may come once. Nothing limits how often a browser sends updates: add `Throttle` [to the endpoint](#changing-the-configuration-in-code).
- A redirect goes to a path or an `http` or `https` URL only. Components nest at most 64 levels deep, and one request mounts at most `LIVEWIRE_MAX_MOUNTS` of them.
- A child component mounts with what its parent's state gives it, before its own `authorize` runs, and the page can change that state: keep `mount` free of side effects, and see [nested components](#nested-components). A child that its parent still renders can't be made to mount again with other parameters.
- State from a deployment with another `APP_URL` or `APP_KEY`, such as staging, or from another release, is refused. So is state from before a deploy that lacks a property the component has now: no property, a `#[locked]` one least of all, takes its default because the state doesn't have it. State that names another host than the request's is refused too, but a client chooses its own `Host` header, so give each deployment its own `APP_URL` or key.
- A component with [names for the browser](#names-for-the-browser) is reached under those names only. `authorize` can ask its `Attempt` by either name, so a check written with the Rust name holds, and no name for the browser is another property's or method's name in Rust. A check on a path inside a property also hears of a change to what is around it. A place in a list has one spelling, `items.0` and not `items.00`, and so has a key of a map that is a number or a `bool`: `scores.2`, and not `scores.02` or `scores.+2`.
- What a [handler](#pages-that-a-handler-sets-up) gives a page with `param` never comes from the browser, and neither does a route's or a template's parameter: the query string can't replace them. Updates don't pass the handler again, so what they rely on belongs in `#[locked]` properties.
- A [`#[url]` property](#the-query-string) takes its first value from the address, so that value is input. It is read into the property's type, from at most 8 kilobytes of query string, 256 pairs and 8 levels of brackets, and no `#[validate]` rule has seen it. With `#[locked]`, the visitor still chooses that first value, and `authorize` is told of it as of an update: its `Attempt` lists the paths the address set. A model can't be a `#[url]` property, and a `ModelKey` inside one stays as it is, while what stands beside the key can change.
- The page turns the [pages](#pagination) of the paginators a component has, to whole numbers, and can't add a paginator.
- A [download](#downloads) is whatever your action returns, so check that the user may have it, as for anything an action shows. The files of one request are limited in size, all of them together, and a file's name and content type are made safe to hand to the browser.
- [Effects of your own](#effects-of-your-own) can't take the names of Livewire's, so none replaces the HTML or a redirect. Their values go to the page.

Component state can't keep a single-use rule on its own: the page can send the same state again, in another request, as often as it likes until it expires. A redeemed coupon or a one-time payment needs a record in the database that the action checks and changes in one step.

| Status | When |
| --- | --- |
| `400` | The request or a component's state is malformed, a component comes twice, a value nests too deeply, an action's parameter doesn't fit its type, the page turns to a page that isn't a number, or a component redirects to a URL that isn't a path or an http(s) URL |
| `403` | `authorize` returned `false`, or a persistent middleware refused with it |
| `404` | The page calls something that isn't an action, sends an event the component doesn't listen to, changes a property that doesn't exist, turns the pages of a paginator the component doesn't have, or sends state that names another host |
| `413` | The request is larger than the limits allow, reads more models than `LIVEWIRE_MAX_MODEL_LOOKUPS`, or is answered with files that are larger together than `LIVEWIRE_MAX_DOWNLOAD_KILOBYTES` |
| `419` | The state was changed, expired, belongs to another session, release or deployment, names no component, lacks a property of the component or no longer fits one, or would mount a child that its parent still renders again with other parameters; the page changes a locked property or a model, or makes one; the page's route is gone; or the CSRF token is missing |
| `500` | Components nest more than 64 levels deep, the request mounts more than `LIVEWIRE_MAX_MOUNTS` of them, one download alone is larger than `LIVEWIRE_MAX_DOWNLOAD_KILOBYTES`, or an effect takes a name it can't have |

### The JavaScript

The crate ships livewire.js from Livewire's release [v3.8.13](https://github.com/livewire/livewire/releases/tag/v3.8.13), commit `6071a1132d186800e8d2a1589e938c3278628755`, unchanged, with its licence:

| File | SHA-256 |
| --- | --- |
| `dist/livewire.js` | `8e7428e1d0cfcd02924b50a2495cf120a65511ec13d5546aec897968b34b2a39` |
| `dist/livewire.min.js` | `cfa720182979a66080a5e8b86ffd868346d761b4c7b2a2e7b042bdcedc3104d2` |
| `dist/LICENSE.md` | `e06b537e2f726f4011b882b3f2169acbd7ba54854edddb132af88f65d0d92e27` |

`laravel_livewire::LIVEWIRE_JS_VERSION` is the release's version. livewire.js is Copyright © Caleb Porzio, under the MIT licence in `dist/LICENSE.md`.

Much of Livewire is livewire.js's own work, and needs nothing from the server but its protocol. The crate's browser tests run these against it: `wire:model` with `.live`, `.blur`, `.debounce` and `.fill`, `wire:submit`, `wire:loading`, `wire:poll`, `wire:init`, `wire:navigate` with the back button, Alpine's `x-intersect`, and `$wire` with `$set`, `$toggle`, `$commit`, `$entangle`, `$dispatch` and `$parent`, also on paths deep inside a map, such as `$wire.$set('data.meta.tags.1', 'new')`.

## Testing your application

`Livewire::test` mounts a component in your application, and sends the requests livewire.js would send:

```rust,ignore
use laravel::testing::prelude::*;
use laravel_livewire::Livewire;

use app::livewire::counter::Counter;

#[laravel::test]
async fn the_counter_counts(app: Application) {
    let mut counter = Livewire::test::<Counter>(&app).await;

    counter.assert_set("count", 0).assert_see("0");

    counter
        .call("increment", ())
        .await
        .assert_set("count", 1)
        .assert_see("1");
}
```

The test route that mounts components only exists while `APP_ENV` is `testing`, as it is in tests.

| Method | What it does |
| --- | --- |
| `Livewire::test::<C>(&app)` | Mounts `C` once awaited. Before that, `.with("name", value)` passes a parameter, `.with_query("name", value)` puts one in the page's [query string](#the-query-string), `.acting_as(&user)` logs a user in for every request, and `.with_request(\|request\| request.header("accept-language", "nl"))` changes every request, here to add a header |
| `set("path", value)` | Changes a property, or a path inside one, as `wire:model` does |
| `toggle("path")` | Flips a `bool`, as `$toggle` does |
| `call("action", params)` | Calls an action: `()` for no parameters, a value for one, a tuple or a list for more |
| `dispatch("event", params)` | Sends an event to the component's listeners: a map of parameters by name, or `()` |
| `refresh()` | Sends a request without changes, as `$refresh` does |
| `get::<T>("path")` | A property's value, as an `Option<T>`: `None` when the path isn't there, or its value doesn't fit `T` |
| `html()`, `id()`, `errors()`, `effects()`, `response()` | The component's HTML, ID and error bag, and the last response with its effects, such as `effects()["download"]` |
| `assert_set`, `assert_not_set`, `assert_count` | Check a property, or the length of a list |
| `assert_see`, `assert_dont_see`, `assert_see_html`, `assert_dont_see_html` | Check the HTML, as text or as markup |
| `assert_has_errors(&["field"])`, `assert_has_error_message`, `assert_has_no_errors(&[])` | Check the error bag. No fields means any field |
| `assert_dispatched`, `assert_dispatched_with`, `assert_dispatched_to::<C>`, `assert_not_dispatched` | Check the events of the last request |
| `assert_redirect`, `assert_redirect_navigate`, `assert_no_redirect` | Check the redirect of the last request |
| `assert_returned` | Checks what the last action returned |
| `assert_ok`, `assert_status`, `assert_forbidden`, `assert_not_found` | Check the last response's status |

`set`, `call` and the other requests return the component again, so their assertions follow them. A request that fails doesn't panic: the assertions after it do, with the response's status and the start of its body.

## Coming from the PHP package

| livewire/livewire | laravel-livewire |
| --- | --- |
| `class Counter extends Component` | `#[derive(Default, Component)] pub struct Counter` and a `#[component] impl Counter` |
| `public $count = 0;` | `pub count: i64`, with its value in `Default` or `mount` |
| `protected` and `private` properties | Private fields |
| `#[Locked]` | `#[locked]` |
| `#[Computed]` | `#[computed]` |
| `public function increment()` | `#[action] fn increment(&mut self)` |
| `#[Renderless]`, `$this->skipRender()` | `#[renderless]`, `self.skip_render()` |
| `mount`, `boot`, `booted`, `hydrate`, `dehydrate`, `updating`, `updated`, `rendering`, `rendered`, `exception` | Methods of the same names |
| `updatingTitle`, `updatedTitle` | `updating_title`, `updated_title` |
| `render()` returning `view('livewire.counter')` | No `render` method, or one that returns a `View` |
| `#[Layout('layouts.admin')]`, `#[Title('Orders')]` | `#[component(layout = "layouts.admin", title = "Orders")]`, or a `title` method |
| `Route::get('/orders', ShowOrders::class)` | `route.get("/orders", laravel_livewire::page::<ShowOrders>)` |
| A route's own action that renders the component with parameters and a layout | `Page::<ShowOrders>::new().param(..).layout(..).render(request)` |
| Property and method names in camelCase | `#[livewire(rename_all = "camelCase")]` on the struct, `#[component(rename_all = "camelCase")]` on the `impl` |
| `<livewire:counter :count="5" />`, `@livewire('counter', ['count' => 5])` | `{{ livewire("counter", count=5) }}` |
| `wire:key` and `:key` on a child | `wire:key` on the element, `key=..` in `livewire()` |
| `Livewire::mount('widget', ['kind' => 'sales'], 'widget-sales')` in HTML that PHP builds | `laravel_livewire::child("widget").key("widget-sales").param("kind", "sales").html()?` |
| `Livewire::current()` | `laravel_livewire::current()` |
| `@livewireStyles`, `@livewireScripts` | `{{ livewire_styles() }}`, `{{ livewire_scripts() }}` |
| `#[Validate('required\|min:3')]` | `#[validate(required, min_length(3))]` |
| `$this->validate()`, `$this->validateOnly('email')` | `self.validate().await?`, `self.validate_only("email").await?` |
| `$this->addError(..)`, `$this->resetValidation()`, `$this->resetErrorBag('email')` | `self.add_error(..)`, `self.reset_validation()`, `self.reset_error("email")` |
| `@error('email') {{ $message }} @enderror` | `{% if error("email") %}{{ error("email") }}{% endif %}` |
| `$this->reset('title')`, `$this->resetExcept(..)`, `$this->fill([..])` | `self.reset(&["title"])`, `self.reset_except(..)`, `self.fill(json!({..})).await?` |
| `$this->dispatch('saved', id: 1)` | `self.dispatch("saved").with("id", 1)` |
| `->to(Dashboard::class)`, `->self()` | `.to::<Dashboard>()`, `.to_self()` |
| `#[On('saved')]` | `#[on("saved")]` |
| `$this->js('..')` | `self.js("..")` |
| `#[Url]`, `#[Url(as: 'q', history: true, keep: true, except: '')]` | `#[url]`, `#[url(as = "q", history, keep, except = "")]` |
| `use WithPagination;`, `{{ $posts->links() }}` | A `paginators: Paginators` property, `#[component(pagination)]` and `{{ livewire_links(posts) }}` |
| `return response()->download(..)`, `response()->streamDownload(..)` | An action that returns a `Download`, or `self.download(..)?` |
| `wire:poll`, `wire:init`, `wire:model.fill`, `$wire.$entangle(..)` | The same: they are livewire.js's own |
| `@if` and `@foreach` in a component's Blade view | `{% if %}` and `{% for %}` with `<!--[if BLOCK]><![endif]-->` and `<!--[if ENDBLOCK]><![endif]-->` around them, or with [keys](#keys-in-templates) |
| `$this->redirect('/posts')`, `navigate: true` | `self.redirect("/posts")`, `self.redirect_navigate("/posts")` |
| `session()->flash('status', '..')` | `self.flash("status", "..")` |
| Models as properties | The same, by route key |
| A model inside a `Form` object or an array | [`ModelKey<T>`](#models-inside-your-own-types) |
| A class of your own as a property, with `Wireable` | A struct or an enum with `#[derive(Serialize, Deserialize, Wireable)]` |
| `Livewire::test(Counter::class)` | `Livewire::test::<Counter>(&app).await` |
| `->set()`, `->call()`, `->assertSet()`, `->assertSee()`, `->assertHasErrors()`, `->assertDispatched()`, `->assertRedirect()` | `.set()`, `.call()`, `.assert_set()`, `.assert_see()`, `.assert_has_errors()`, `.assert_dispatched()`, `.assert_redirect()` |
| `Livewire::actingAs($user)` | `.acting_as(&user)` before awaiting `Livewire::test` |
| `Livewire::withQueryParams(['search' => 'shoes'])` | `.with_query("search", "shoes")` before awaiting `Livewire::test` |
| `php artisan make:livewire` | `laravel make:livewire` |
| `config/livewire.php` | `LivewireConfig`, from the `LIVEWIRE_*` variables |
| `Livewire::setUpdateRoute(..)` | `LIVEWIRE_UPDATE_URI`, and `update_middleware` on the provider |
| `Livewire::addPersistentMiddleware([..])` | `persistent_middleware(..)` on the provider, or `laravel_livewire::persistent_middleware(app, ..)` in a package's provider |
| `$this->authorize('update', $post)` in an action | The `authorize` hook, or the same check in the action |

Some things work differently:

- Templates are MiniJinja, not Blade, so components render with `livewire()`, and elements that come and go need [keys](#keys-in-templates).
- A property with rules is always checked when the page changes it. PHP's `#[Validate(onUpdate: false)]` has no counterpart.
- Rules are Laravel Rust's: `assert_has_errors` takes field names, without the rule that failed.
- `mount` gets its parameters by name, and a `&Request`. Services come from `laravel::resolve`, not from `mount`'s parameters.
- Event names are fixed: `#[On('post-updated.{post.id}')]` and `getListeners()` have no counterpart.
- The state's signature is not PHP Livewire's, so pages of a PHP application can't talk to a Rust one. The state also belongs to its session and expires, which PHP's doesn't.
- `authorize` runs before `boot` and `hydrate` on a request from the page. Persistent middleware is a type without fields, and runs without the page's route parameters, where PHP runs the route's own middleware with its parameters.
- A model inside another type needs `ModelKey`, where PHP keeps any model by its key. A type that holds a model as it is doesn't compile.
- Within one request, a model that several properties or arguments name is read once, until a component's own code runs.
- A `#[url]` value that doesn't fit its property is left out, where PHP sets what it got. A list is taken from the query string whole, where PHP lays it over the default item by item.
- The page can't make a paginator by naming one, where PHP's `setPage` makes any it is given. A query needs `.page(self.paginators.current("page"))`, since an update's own address has no `?page=`.
- A download is held in memory and has a size limit. There is no streamed download.

Not carried over yet: file uploads, lazy components, streaming, `#[Reactive]` and `#[Modelable]`, `Form` classes beyond structs with rules, and Blade's `@script`, `@assets` and `@persist`.

## Performance

In a [benchmark](https://github.com/laravel-rust/crates/blob/main/benchmarks/livewire/README.md) that serves the same four components with the same requests on one 4-vCPU GitHub Actions runner, laravel-livewire 0.2.0 answered 4.4 to 12.3 times as many requests per second as PHP Livewire 3.8.13 on Laravel Octane with FrankenPHP, the faster of the two PHP setups measured, and 7.4 to 13.5 times as many as on nginx with PHP-FPM, at 32 connections. At one connection its median answer took 0.7 to 1.3 ms, against 2.5 to 13.4 ms on Octane, and its server held 102 MB of memory at rest, against 184 MB for FrankenPHP and 142 MB for nginx with PHP-FPM. The components are small and synthetic: a real application spends much of its time in its database and its own code, and will see smaller differences.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace, with its macros in `laravel-livewire-macros`. Its tests run components in a booted Laravel Rust application on SQLite. The integration tests post the requests livewire.js sends, some of them recorded from livewire.js in Chrome, and the browser tests drive the shipped livewire.js in Chrome through [laravel-dusk](https://crates.io/crates/laravel-dusk), so they need Chrome or Chromium:

```shell
cargo test -p laravel-livewire
cargo clippy -p laravel-livewire --all-targets -- -D warnings
```

`LIVEWIRE_CAPTURE_FIXTURES=1 cargo test -p laravel-livewire --test browser` records the requests again, into `tests/fixtures`. `scripts/update-livewire-js.sh v3.X.Y` replaces livewire.js with another Livewire 3 release, and prints the hashes for [the table above](#the-javascript); a test checks that the README names the hash of every shipped file.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md). livewire.js, in `dist/`, is Livewire's, under its own MIT licence in `dist/LICENSE.md`.

[`Attempt`]: https://docs.rs/laravel-livewire/latest/laravel_livewire/struct.Attempt.html
[`ModelKey`]: https://docs.rs/laravel-livewire/latest/laravel_livewire/struct.ModelKey.html
[`Wireable`]: https://docs.rs/laravel-livewire/latest/laravel_livewire/trait.Wireable.html
[`Dispatch`]: https://docs.rs/laravel-livewire/latest/laravel_livewire/struct.Dispatch.html
[`ErrorBag`]: https://docs.rs/laravel-livewire/latest/laravel_livewire/struct.ErrorBag.html
[`Page`]: https://docs.rs/laravel-livewire/latest/laravel_livewire/struct.Page.html
[`Download`]: https://docs.rs/laravel-livewire/latest/laravel_livewire/struct.Download.html
[`Current`]: https://docs.rs/laravel-livewire/latest/laravel_livewire/struct.Current.html
[`child`]: https://docs.rs/laravel-livewire/latest/laravel_livewire/fn.child.html
[`Paginators`]: https://docs.rs/laravel-livewire/latest/laravel_livewire/struct.Paginators.html
