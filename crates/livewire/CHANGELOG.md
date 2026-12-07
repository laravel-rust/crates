# Changelog

All notable changes to `laravel-livewire` are documented here.

## 0.1.0

- Components: a struct that derives `Component`, whose public fields are its state, with an `impl` block marked `#[component]` for its `#[action]` methods, `#[on(..)]` listeners, `#[computed]` properties and lifecycle hooks (`boot`, `mount`, `hydrate`, `booted`, `updating`, `updated`, `updating_<property>`, `updated_<property>`, `rendering`, `render`, `rendered`, `dehydrate`, `authorize`, `exception` and `title`).
- The server side of Livewire 3's protocol, for the livewire.js of Livewire v3.8.13, which the crate ships: the first render with `wire:snapshot` and `wire:effects`, and `POST /livewire/update` for several components at once, with property changes at nested paths, calls with parameters, return values, events, redirects and JavaScript to run.
- Snapshots signed with HMAC-SHA256, with a key derived from `APP_KEY`, and checked on every request together with the component's name, the release token and the site they come from.
- Properties of any type serde reads and writes, read from form input the way a form means it, `#[locked]` properties, private fields that never leave the server, and models that travel as their route key and are read again on every request.
- Validation with `#[validate(..)]` rules on properties and on form objects, checked by `validate`, `validate_only` and whenever the page changes a property, with the error bag in templates through `error()` and `errors`.
- Events with `dispatch`, to every listener, one component or the component itself, and `#[on(..)]` listeners; `$parent`; `js`; `#[renderless]` and `skip_render`.
- Nested components that keep their state by key, full-page components with a layout and a title, `wire:navigate`, redirects and flash messages.
- `livewire()`, `livewire_styles()` and `livewire_scripts()` in templates, and a middleware that mounts components in ordinary views and adds Livewire's script and styles to the pages that need them.
- The `authorize` hook for each component's own rules, the `exception` hook, and limits on the size and contents of update requests.
- `Livewire::test` for testing components the way livewire.js uses them, with assertions for state, HTML, errors, events, redirects and statuses.
- The `make:livewire` command.
- `LivewireServiceProvider` and `LivewireConfig`, from the `LIVEWIRE_*` variables.
