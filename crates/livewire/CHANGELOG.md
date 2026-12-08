# Changelog

All notable changes to `laravel-livewire` are documented here.

## 0.1.1

Fixes from installing 0.1.0 from crates.io into a new application made from the official skeleton, following the README, and running its components over HTTP and in Google Chrome:

- A full-page component's route parameter that doesn't fit its type is a `404`, as it is for Laravel Rust's own handlers. Before, `/tickets/abc` for a `number: u32` property answered `500` and logged an error, and a parameter of `mount` answered `400`. A parameter that a view or a test passes still fails as before.
- A model parameter of an action or a listener that the page sends in the wrong shape (nothing, an object, a list for one model, or something that isn't a list for several) fails the request with a `400`, like any other parameter that doesn't fit. Before, it answered `500` and logged an error.
- `make:livewire` declares a new module where rustfmt keeps it, among the other `mod` lines in name order. Before, it added the line at the end of the file, so a new application's `cargo fmt --check` failed as soon as a component's module sorted before another's.
- The README's `livewire("counter", start=5)` passed a parameter that its own counter doesn't take, so the counter started at 0. The examples pass `count`, and the README says that a parameter that names neither a parameter of `mount` nor a public field is ignored.
- The README's `EditInvoice` and `DeleteProject` examples import the `User` they use, and name the application's own functions they call by their path, so they compile as printed in an application.
- The README's testing table says that `get::<T>` gives an `Option`, and shows a `with_request` call.

## 0.1.0

- Components: a struct that derives `Component`, whose public fields are its state, with an `impl` block marked `#[component]` for its `#[action]` methods, `#[on(..)]` listeners, `#[computed]` properties and lifecycle hooks (`boot`, `mount`, `hydrate`, `booted`, `updating`, `updated`, `updating_<property>`, `updated_<property>`, `rendering`, `render`, `rendered`, `dehydrate`, `authorize`, `exception` and `title`).
- The server side of Livewire 3's protocol, for the livewire.js of Livewire v3.8.13, which the crate ships: the first render with `wire:snapshot` and `wire:effects`, and `POST /livewire/update` for several components at once, with property changes at nested paths, calls with parameters, return values, events, redirects and JavaScript to run.
- Snapshots signed with HMAC-SHA256, with a key derived from `APP_KEY` and `APP_URL`, bound to the session that rendered them and expiring after `LIVEWIRE_SNAPSHOT_LIFETIME`, and checked on every request together with the component's name, the release token and the site they come from.
- Persistent middleware: `Authenticate`, `RequireVerifiedEmail`, `RedirectIfAuthenticated` and the middleware given to `persistent_middleware` run again on every update of a component whose page's route has them. It is a middleware type without fields, since an update runs the provider's copy of it.
- Properties of the types that are `Wireable`, read from form input the way a form means it: what serde and Laravel Rust offer, and your own structs and enums with `#[derive(Wireable)]`. `#[locked]` properties, private fields that never leave the server, and models that travel as their route key and are read again on every request: as properties, `Option`s and `Vec`s of them, and as `ModelKey<T>` inside your own types. No model is `Wireable`, so a struct, an enum or a type alias that holds one doesn't compile as a property, or as a parameter of `mount`, an action or a listener.
- Full-page components find their route's models through the route's binding, with scoped bindings and custom keys such as `{post:slug}`.
- Validation with `#[validate(..)]` rules on properties and on form objects, checked by `validate`, `validate_only` and whenever the page changes a property, with the error bag in templates through `error()` and `errors`. A property's check runs its own rules, which see every property.
- Events with `dispatch`, to every listener, one component or the component itself, and `#[on(..)]` listeners; `$parent`; `js`; `#[renderless]` and `skip_render`.
- Nested components that keep their state by key, full-page components with a layout and a title, `wire:navigate`, redirects and flash messages.
- `livewire()`, `livewire_styles()` and `livewire_scripts()` in templates, and a middleware that mounts components in ordinary views and adds Livewire's script and styles to the pages that need them.
- The `authorize` hook for each component's own rules, which runs before any other hook on an update and sees the methods that the request's events run, the `exception` hook, and limits on the size and contents of update requests: the body, the components, changes, calls and model keys in it, the models it reads in all, each component once, values at most 32 levels deep, components nested at most 64 levels deep, and at most `LIVEWIRE_MAX_MOUNTS` components mounted by one request.
- Redirects only to paths and http(s) URLs, child keys kept in an alphabet that livewire.js can't misread, and a child that the browser dropped while its parent still renders it mounting again only with the parameters it had.
- `Livewire::test` for testing components the way livewire.js uses them, with assertions for state, HTML, errors, events, redirects and statuses.
- The `make:livewire` command.
- `LivewireServiceProvider` and `LivewireConfig`, from the `LIVEWIRE_*` variables.
