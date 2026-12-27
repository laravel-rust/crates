# Changelog

All notable changes to `laravel-livewire` are documented here.

## 0.8.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which version 0.7 of this crate can't be built with. Version 0.7 stays the one for applications on Laravel Rust 0.6, 0.6 for Laravel Rust 0.5, 0.5 for Laravel Rust 0.4, 0.4 for Laravel Rust 0.3, and 0.3 for Laravel Rust 0.2: `cargo add laravel-livewire@0.7`.

Nothing changes in how the package is used.

## 0.7.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which version 0.6 of this crate can't be built with. Version 0.6 stays the one for applications on Laravel Rust 0.5, 0.5 for Laravel Rust 0.4, 0.4 for Laravel Rust 0.3, and 0.3 for Laravel Rust 0.2: `cargo add laravel-livewire@0.6`.

Nothing changes in how the package is used.

## 0.6.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which version 0.5 of this crate can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.4, 0.4 for Laravel Rust 0.3, and 0.3 for Laravel Rust 0.2: `cargo add laravel-livewire@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.3, and 0.3 for Laravel Rust 0.2: `cargo add laravel-livewire@0.4`.

Nothing changes in how the package is used.

- A property of the type `laravel::str::Ulid` travels in lowercase, as Laravel Rust 0.4 writes ULIDs. A page that was open during the upgrade, with the ULID in uppercase, is read as before.

## 0.4.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-livewire@0.3`.

### Changed

- A request to the update endpoint whose CSRF token is missing or isn't the session's is answered with a `419`, as before, which livewire.js shows as an expired page. Laravel Rust 0.3 answers such a request with a `403` and the header `X-CSRF-Error: token-mismatch`, which livewire.js would show as an error, so the crate turns that answer into the `419` for its own endpoint and leaves it as it is for every other route. The header is on the `419` too. A renderer for `TokenMismatch` in your application's `with_errors` comes before the crate's, for the update endpoint as well.
- The types of rows, connections and migrations have Laravel's new names, as its upgrade guide lists them: `laravel::db::Row` was `AnyRow`, `Connection` was `AnyConnection`, `Transaction` was `AnyTransaction`. Rename them where your components and migrations name them.
- `laravel-livewire-macros` is 0.4.0, the same version as this crate, with no change of its own.

Nothing changes in how components are written, in their templates or in what the browser sends and receives.

## 0.3.0

This release is 0.3.0 rather than 0.2.1 because a few of its fixes change behaviour that an application on 0.2.0 may rely on: `validate` without rules fails, a form struct's rules see the form's own fields, an unsaved model no longer travels in a property, and a view with more than one root element fails in debug mode. `laravel-livewire-macros` is 0.3.0 too, and this crate asks for exactly that version, because the code the macros write calls functions that are new in this release. An application on 0.2.0 keeps the 0.2.0 macros.

Fixed, where PHP Livewire 3.8.13's own unit tests found the crate doing otherwise:

- A model that isn't in the database no longer makes the next request a `404`. Laravel Rust models have no `exists`, so a model counts as one that isn't saved when its route key is what a new record's key prints as: an empty key, `0`, the nil UUID or the nil ULID; any other key, such as a branch code `000` or a slug `-`, names a record. In an `Option` property it travels without a key and comes back as `None`, where Livewire, whose models know whether they `exist`, restores a new, empty model. In a model property that isn't an `Option`, or as an item of a `Vec` of models, it fails the render with an error that names the property and says to use an `Option` or keep the fields in a form struct (LW-9).
- With `APP_DEBUG` on, a component whose view renders more than one root element fails its first render with an error that names it and says to wrap the elements in one, as Livewire's `MultipleRootElementsDetectedException` does; `<script>` elements after the root are allowed. Before, it rendered, and livewire.js kept only the first element in step with the component. Without `APP_DEBUG` nothing is checked (LW-12).
- `validate_only` of a field whose list item or key isn't there, such as `validate_only("items.0.name")` with no items, checks the field as missing, as Livewire's `validateOnly` does: a `required` rule fails with its message. Before, the item's rules didn't run and the check passed. The list grows by one empty item at most, and only in what the rules see (LW-4).
- `reset` takes a path inside a property, as Livewire's `reset('form.title')` does: `reset(&["form.title"])` puts back the title a new component has, and `reset(&["form.content.foo"])` that key alone, or removes it where a new component has none. Before, a path reset nothing, silently. A path with a `*`, or inside a model, is still left as it is (LW-10).
- Livewire's styles and script find a page's `</head>` and `</body>` whatever the whitespace inside the tags, as in `</body\n>`, and a page without a head and a body gets the styles right after its `<html>` tag, as Livewire puts them, past a `>` that a quoted attribute of the tag holds, as in `<html data-x="a>b">`. Before, the script went after a `</body\n>`, and such a page got the styles at its very start, before `<html>` and before a doctype, which puts browsers in quirks mode.
- `gotoPage` and `setPage` turn a page that isn't a whole number to the whole number before it, as Livewire's `(int)` does: `gotoPage(2.5)` and `gotoPage('2.5')` go to page 2. Before, `2.5` went to page 1 and `'2.5'` was refused with a `400`.
- `assert_dispatched_with` checks the parameters it is given and lets the event have others, as Livewire's `assertDispatched` does: `assert_dispatched_with("saved", json!({ "id": 1 }))` holds for an event with an `id` of 1 and a `title`. Before, every parameter had to be given.
- `Livewire::test`'s `errors()`, `assert_has_errors` and `assert_has_no_errors` see every error the component had when it last rendered, as Livewire's `assertHasErrors` does, also one whose field isn't a property, such as `add_error("bob", ..)` or `invalid!(plop => ..)` adds. Before, they saw only the errors of properties, which the state that goes back to the browser keeps.
- A component starts with the messages that the session flashed for the default form, as after a redirect back from a form that failed validation, so its view shows them as the page's other views do, as in Livewire. Before, the component's own empty error bag hid them from its view.
- `validate` and `validate_only` on a component that has no `#[validate]` property fail the request with an error that names the component, as Livewire's `MissingRulesException` does. Before, they checked nothing and succeeded.
- `validate_only` with a `*` in the field, as in `validate_only("items.*.name")`, checks the field of every item, reports their messages and clears the old ones of the items that pass, as Livewire's `validateOnly` does. Before, it reported nothing and kept the old messages.

Changed, to check form objects as Livewire does:

- A form object, a struct property marked with a bare `#[validate]`, is checked on its own, with its own rules against its own value, as Livewire checks a form object: its messages call a field by its own name, "The title field is required.", where they said "The form.title field is required.", and `:attribute` is `title`. The messages stay under `form.title`, and `validate`, `validate_only("form")` and `validate_only("form.title")` work as before. Custom rules inside the struct now see the form's fields: `Field::input` is the form's value, no longer every property of the component, so a rule that read another property of the component from inside the form doesn't find it there; `Field::get` read the form's fields already. A list of structs, or an `Option` of one, is still checked as part of the component, and its messages name the path, as Livewire's do (LW-11).

Fixed, where a fresh install from the published README found the crate or the README doing otherwise:

- The README's `ShowPosts` example imports the `Post` it uses, so it compiles as printed in an application, as the other examples do. A test checks that no example uses a type that only its hidden lines declare.
- The README's `PriceTable` example takes no discount larger than the price. It subtracted the number the page sent from 100, so `apply(200)` overflowed: a `500` in a debug build, and a wrapped total in a release build.
- A component without a `render` method reads `LIVEWIRE_VIEW_PREFIX` as `make:livewire` does, with `.` or `/` between directories. Before, `make:livewire` wrote the view of `components/livewire` to `resources/views/components/livewire/`, but the component looked for the view `components/livewire.<name>`, which isn't a view name, and the page failed with a `500`.

Documented, after the review of this release:

- A Performance section with the results of the [benchmark](https://github.com/laravel-rust/crates/blob/main/benchmarks/livewire/README.md) against PHP Livewire 3.8.13.
- An action's parameters, and a listener's, are read the way form fields are: `"1"` fills a number, `"on"` a `bool`, and an empty string an `Option`'s `None`. The README said "with serde". This is safe, since the page chooses every parameter either way: check a parameter's value, not how it was spelled.
- `reset` with a path, like `reset` of a whole property, is the application's own code, so it puts back `#[locked]` values too, as Livewire's does: never reset a path that the page chose.

## 0.2.0

- Names for the browser: `#[livewire(rename_all = "camelCase")]` on a component's struct and `#[component(rename_all = "camelCase")]` on its `impl` spell the properties, actions, listeners' methods, computed properties and events' named parameters as JavaScript written for PHP's Livewire calls them, and `#[livewire(name = "..")]` and `#[action(name = "..")]` name one. Templates, `wire:model`, `$wire`, the error bag and `Livewire::test` use these names, and the names in Rust don't reach a component from the page. In Rust, the methods that take a name take either, `Attempt::updates_property` and `Attempt::calls_action` included, so a name for the browser that is the Rust name of another property, or of another method the browser runs, doesn't compile. `confirmed` finds a `password_confirmation` field that the browser calls `passwordConfirmation`.
- `Page`, for a route's own handler to render a full-page component with parameters, a layout and layout data that it chooses while the application runs, so one component type serves many routes. What the handler gives never comes from the browser.
- `laravel_livewire::persistent_middleware`, which makes a middleware persistent from another provider's `register`, as a package's provider needs. A type that is made persistent twice, by the application and by a package, runs once for an update.
- `laravel_livewire::current()`, the component that is running, for code without `&self`: it dispatches, runs JavaScript, redirects, flashes, adds an effect or a download, skips the render and adds errors.
- `laravel_livewire::child()`, which places a child component in HTML that Rust builds, in a component's `render`, `rendering` hook or computed properties, or in a route's handler.
- `#[url]` properties, with `as`, `history`, `keep` and `except`: the page's query string holds them, a component takes their first values from it when it mounts, read like form input and within limits, and livewire.js keeps the address in step. `#[url]` with `#[locked]` takes the first value from the address and refuses changes from the page. `authorize` hears of what the address set as it hears of an update: while a component mounts, `Attempt::updates` lists those paths. `Livewire::test` has `with_query`.
- Downloads: an action that returns a `Download`, or calls `self.download(..)`, has the browser save a file. `LIVEWIRE_MAX_DOWNLOAD_KILOBYTES` limits the files of one request together: a file that is over it alone fails the request, and files of several components that are over it together are refused with a `413`. The browser gets a name without directories, without characters that file systems and HTML give a meaning, and with an underscore in front where Windows would read a device, such as `CON`.
- `self.effect(name, value)`, for effects of your own that JavaScript of yours reads, sent even when the component doesn't render. An effect can't take a name that livewire.js reads itself, or `__proto__`, `constructor` and `prototype`.
- Pagination: a `Paginators` property, `#[component(pagination)]` for `gotoPage`, `nextPage`, `previousPage`, `setPage` and `resetPage`, `livewire_links()` in templates with the views `livewire::pagination` and `livewire::simple-pagination`, and `?page=` through `#[url]`. The page turns the pages of the paginators a component has and adds none, so `pagination` takes a property that is a `Paginators` itself, and the links turn to whole numbers only.
- Browser tests for what livewire.js does by itself against this server: `wire:poll`, `wire:init`, `x-intersect`, `wire:navigate` between pages of one component type with the back button, `$wire.$entangle`, `$commit` and `$set` on paths deep inside a map, `wire:model.fill`, and the `<!--[if BLOCK]><![endif]-->` and `<!--[if ENDBLOCK]><![endif]-->` comments, which the README now describes beside `wire:key`.

Changed:

- `Attempt::updates_property` with a path, such as `"member.role"`, is also true when the page changes what is around the path: `member` as a whole, which brings a new `role` along, and an earlier item that it removes from a list, which moves the later ones. Before, only a change of the path itself or of something inside it counted, so a check on a path in `authorize` didn't hear when the page sent the whole property.
- A place in a list has one spelling in a path from the page: `items.0`. Before, `items.00` and `items.+0` reached the same item, under a path that a check on `items.0` didn't know. Such a path now names nothing: the property keeps its value, and the error bag says so. `Livewire::test` reads paths the same way.
- A key of a map that is a number or a `bool` is read only as it is written: `2`, and not `02`, `+2`, ` 2` or `002`; `true` and `false`, and not `1` or `on`. Before, keys were read as leniently as values, so an update of `scores.02` changed entry 2 under a path that a check on `scores.2` didn't know. Such a key now fits nothing, and the property keeps its value. The address of a `#[url]` property is read the same way, and so is the component's state. Keys that are text, and every value, are read as before.
- A file can't come from a task that a component starts, even through a `Current` that the task took along: the task has no request to count the file against `LIVEWIRE_MAX_DOWNLOAD_KILOBYTES`, so `download` returns an error there. Send files from the action itself.
- `Paginators::page(name)`, for a paginator that the component doesn't have yet, reads its page from the address only while the component mounts, in `boot`, `mount` or `booted`, before `authorize` runs, which then sees that page. A paginator that is first asked for later, while the component renders, in an action or in an update, starts on page 1 whatever the address says. A page that `gotoPage`, `setPage` or `nextPage` turns isn't seen by `authorize` either, which runs before the call: a limit on the pages a user may see belongs where the query runs.
- State that lacks one of the component's properties is refused with a `419`, so livewire.js offers a reload. Before, the property took its default, a `#[locked]` one too. This is what a page sends that was open during a deploy which added a property or renamed one, as `rename_all` does: such pages now offer the reload on their next update, with or without a new `LIVEWIRE_RELEASE_TOKEN`. State with a property that the component no longer has goes on, as before.
- `LivewireServiceProvider::persistent_middleware` takes a middleware type that is `'static`, which a type without fields is. A type that is given twice is kept once. Two types that share a name are both kept, and both run for a route that has either, as before.
- The crate turns on serde_json's `preserve_order` itself, which Laravel Rust already does: it tells a list in a query string by the order of its keys.
- `LivewireConfig` has a new public field, `max_download_kilobytes`. Code that builds a `LivewireConfig` field by field needs it, or `..Default::default()`. Code that changes fields of the section, as the README shows, is unaffected.
- A child component whose place isn't in its parent's HTML is no longer mounted. Before, a `livewire()` call whose output a template dropped still mounted the child, unseen.
- A component's own code may place children from its `rendering` hook, its computed properties and `render`, with `child()`. A `livewire()` call in a view that such code renders by itself now belongs to the component, where it used to go to the page.
- The message for a value that doesn't fit its property names a path in camelCase as words, as it did for one in snake case: `form.firstName` is "form first name".
- `make:livewire` writes a component's view where `LIVEWIRE_VIEW_PREFIX` puts components' views, and its stub names that view. Before, both were under `livewire` whatever the prefix said.
- The README's Rust examples are formatted as `cargo fmt` formats them in a new application, so code copied from it passes `cargo fmt --check`.

Fixed:

- Persistent middleware that runs again for an update sees the page's path, as `request.path()`, `request.url()`, `request.full_url()` and `request.resembles(..)` read it, without the page's query string. Before, in 0.1.0 and 0.1.1 too, it saw the update endpoint's path, `/livewire/update`: a middleware that checks only some paths, such as those under `/admin`, let every update through, one that allows only some paths refused every update, and one that finds a tenant in the path found none. The route that `current_route`, `route` and `route_is` read is still the update endpoint's, so what depends on the page's route or its parameters belongs in `authorize`.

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
