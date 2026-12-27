# Changelog

All notable changes to `laravel-app-modules` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-app-modules@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-app-modules@0.4`.

Nothing changes in how the package is used.

- The generators take their plurals from Laravel Rust, so `module:make-model` and the migration, seeder and handlers it writes follow the plurals that Laravel Rust 0.6 changed, as the tables of your models do: `module:make-model Feedback Blog --migration` writes `create_feedback_table`, where it wrote `create_feedbacks_table`.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-app-modules@0.3`.

Laravel Rust 0.5 has translations of its own: texts looked up by their English wording, a locale for each request, and the view functions `__` and `trans_choice`. Those two names are this crate's as well, so the crate now works beside Laravel's translations. Nothing has to change in your modules, your views or your code.

### Changed

- `__` and `trans_choice` in views do Laravel's job too. A text that isn't a key of a module's or the application's group files is passed on to Laravel's translations, and a `trans_choice` that starts with the count, `trans_choice(count, singular, plural)`, is Laravel's. The crate's functions take the place of Laravel's in every view, and as they were, a view written for Laravel's `trans_choice` failed with "too many arguments", and the texts of Laravel's own emails, which their views pass to `__`, weren't translated into the language Laravel had chosen for the email.
- There is one locale, Laravel's. `lang::set_locale` sets it and `lang::locale` reads it: the language a middleware chooses with `laravel::lang::set_locale` is the one of the modules' translations, and the one `lang::set_locale` chooses is the one of Laravel's own messages. `ModulesConfig::locale` is the locale while nothing has chosen another.
- `lang::trans`, `lang::trans_with` and `lang::has` find a text in Laravel's translations when no file of the modules or the application's groups has it.

A job that version 0.3 queued in a locale of its own still runs in it.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-app-modules@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-app-modules@0.1`.

### Changed

- Migrations take Laravel's renamed transaction, in the modules you have and in the ones `module:make` and `module:make-migration` write: `&mut laravel::db::Transaction<'_>` was `&mut AnyTransaction<'_>`. Rename it in your modules' migrations, as Laravel's upgrade guide says for an application's own.

Nothing else changes in how modules are declared, registered or scaffolded.

## 0.1.1

- A later `with_modules` call replaces the modules of an earlier one, so `src/testing.rs` may call it on top of `src/app.rs` to test with other statuses. Before, the second call registered every module twice, and the application stopped with "migrations are registered more than once".
- `module:delete` refuses to delete a module that another module requires, and says to delete both. Before, it deleted the module, and a module whose crate used it no longer built.
- `module:make` makes a module again right after `module:delete` removed it. Before, it said the module already existed until the application was built again.
- `module:seed --class` fails when the module has no seeder of that name. Before, it warned and exited with success.
- `module:enable` and `module:disable` say when a module had that status already, and ask for a restart only when a status changed. `module:delete` asks for a build only when it deleted a module.
- Modules that `module:make` writes depend on `tracing`, as a new application does, so the README's listener compiles in a module.
- The handlers of `module:make-controller` redirect to their own routes with `redirect!`, which keeps the module's prefix. Before, they redirected to `/posts` instead of `/blog/posts`. The hint after it names the same path as the handlers' docs.
- The README follows what a new application from the official skeleton has: its testing example calls `with_modules` in the `configure` of `src/testing.rs`, and the module test requests `/api/blog`, where a module made by `module:make` answers; it says a module that requires others needs them in its tests. The Routes example puts `Authenticate` on a group of web routes, since the module's middleware runs on its API routes too, where `Authenticate` answered `500` for want of a session. The Config and Seeders sections show what `module:make` writes, the Views example passes the `name` its view greets, the migration example no longer makes a second `posts` table, and the provider and finding-modules examples compile without warnings when copied.

## 0.1.0

- Modules as crates in the application's workspace, each described by a `module` function built with `module!`: name, alias, description, keywords, priority, requirements, routes with a prefix and middleware, views, translations, public files, config, migrations, rollbacks, seeders and service providers.
- `modules!` and `with_modules`, which register the enabled modules in priority order, with their discovered commands, listeners, services, schedules, config sections, seeders and authentication pages. A disabled module registers nothing.
- Statuses in `modules_statuses.json`, in the PHP package's format, through the `Activator` trait, with `FileActivator` and `MemoryActivator`.
- Requirements between modules, checked at boot, except while a command that fixes statuses runs.
- A translator for modules and the application: JSON files per locale and group, `lang::trans`, `trans_with`, `trans_choice` with Laravel's plural forms, `set_locale`, and the `__`, `trans`, `trans_choice`, `module_enabled` and `module_asset` view functions.
- Commands: `module:make`, `module:list`, `module:enable`, `module:disable`, `module:delete`, `module:use`, `module:unuse`, `module:migrate`, `module:migrate-status`, `module:migrate-rollback`, `module:migrate-reset`, `module:migrate-refresh`, `module:seed` and `module:publish-stubs`.
- Twenty generators, from `module:make-model` to `module:make-route`, writing code that compiles, from stubs an application may publish and change.
- `all`, `enabled`, `disabled`, `find`, `is_enabled`, `module_path` and `module_asset`.
