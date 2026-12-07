# Changelog

All notable changes to `laravel-app-modules` are documented here.

## 0.1.0

- Modules as crates in the application's workspace, each described by a `module` function built with `module!`: name, alias, description, keywords, priority, requirements, routes with a prefix and middleware, views, translations, public files, config, migrations, rollbacks, seeders and service providers.
- `modules!` and `with_modules`, which register the enabled modules in priority order, with their discovered commands, listeners, services, schedules, config sections, seeders and authentication pages. A disabled module registers nothing.
- Statuses in `modules_statuses.json`, in the PHP package's format, through the `Activator` trait, with `FileActivator` and `MemoryActivator`.
- Requirements between modules, checked at boot, except while a command that fixes statuses runs.
- A translator for modules and the application: JSON files per locale and group, `lang::trans`, `trans_with`, `trans_choice` with Laravel's plural forms, `set_locale`, and the `__`, `trans`, `trans_choice`, `module_enabled` and `module_asset` view functions.
- Commands: `module:make`, `module:list`, `module:enable`, `module:disable`, `module:delete`, `module:use`, `module:unuse`, `module:migrate`, `module:migrate-status`, `module:migrate-rollback`, `module:migrate-reset`, `module:migrate-refresh`, `module:seed` and `module:publish-stubs`.
- Twenty generators, from `module:make-model` to `module:make-route`, writing code that compiles, from stubs an application may publish and change.
- `all`, `enabled`, `disabled`, `find`, `is_enabled`, `module_path` and `module_asset`.
