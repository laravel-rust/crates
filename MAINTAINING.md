# Maintaining these packages

How the packages in this repository are kept working with each release of [Laravel Rust](https://laravel.com/rust), and how a release reaches crates.io.

## One version line per Laravel Rust minor

Cargo treats `laravel-rust` 0.3 and 0.4 as different crates. A package built for one doesn't compile in an application on the other: the application ends up with two copies of the framework, and `providers.add(...)` fails with "multiple different versions of crate `laravel`".

So each package has one minor version line per Laravel Rust minor, and its next minor version moves it to the next Laravel Rust. The table in the [README](README.md#compatibility) lists the lines. An older line stays on crates.io for applications that haven't upgraded, and gets no new features.

A range such as `laravel-rust = ">=0.3, <0.5"` doesn't help. Cargo picks the newest version a range allows, without looking at the version the application uses, so the application still gets two frameworks.

## When a new Laravel Rust minor comes out

1. Read its upgrade guide, `docs/upgrade.md` in the `laravel-rust` crate, and its changelog.
2. Point every package at the new version: `laravel-rust` and the inner crates (`laravel-rust-database`, `laravel-rust-core` and the others) in each `crates/*/Cargo.toml`.
3. Compile everything, tests included: `cargo check --workspace --all-targets`. Fix what the upgrade guide names, and what it doesn't: see [the framework's hidden parts](#the-frameworks-hidden-parts).
4. Run the tests, with the databases and Chrome: see [Tests](#tests).
5. Search the READMEs, the stubs that generators write and the doc comments for what the upgrade guide changed. Code in a README that isn't a doctest isn't compiled by anything.
6. Give each package its next minor version. In its README, "Requirements" names the new Laravel Rust and the versions for the earlier ones. In its changelog, the entry says which Laravel Rust the version is for and what changes for the application, or that nothing does.
7. Add the column to the compatibility table in the README.
8. Release, then install every package from crates.io in a new application: see [After a release](#after-a-release).

## The framework's hidden parts

Some packages use parts of Laravel Rust that its documentation hides, because code that is generic over a model or a query has no public way to them. They change without a line in the upgrade guide, so compile these first:

| Package | What it uses |
| --- | --- |
| `laravel-app-modules` | `MigrationsInternals`, `SeedersInternals` and `seeders::run` of `laravel-rust-database` |
| `laravel-composite-relations` | The hidden setters of a model's create and update, `Assignments::__set` and a field's `__from_other` |
| `laravel-geospatial`, `laravel-query-cte` | `BuilderInternals` of `laravel-rust-database`; Query CTE also `ErrorInternals` |
| `laravel-livewire` | `Internals` of `laravel-rust-core`'s context, the route table, and running a middleware group around a handler |
| `laravel-observe` | The `Migrator` of `laravel-rust-database`, for the migrations of a database of its own |
| `laravel-repositories` | `laravel::model::__query`, `__delete`, `__first_or_create` and `__update_or_create` |

Most keep them in one module, `src/internals.rs`. Don't add a use of a hidden part where a public one does the job.

## Tests

`cargo test --workspace` runs everything that needs no service, which is what the build on GitHub runs. The tests that need a service read where it is from the environment and pass without it, so run them before a release:

| Tests | Variables |
| --- | --- |
| Query CTE on PostgreSQL, MySQL, MariaDB | `LARAVEL_CTE_TEST_POSTGRES_URL`, `LARAVEL_CTE_TEST_MYSQL_URL`, `LARAVEL_CTE_TEST_MARIADB_URL` |
| Deep Relations | `LARAVEL_DEEP_RELATIONS_PGSQL_URL`, `LARAVEL_DEEP_RELATIONS_MYSQL_URL` |
| Composite Relations | `LARAVEL_COMPOSITE_RELATIONS_PGSQL_URL`, `LARAVEL_COMPOSITE_RELATIONS_MYSQL_URL`, `LARAVEL_COMPOSITE_RELATIONS_MARIADB_URL` |
| PostgreSQL Enhanced | `LARAVEL_PGSQL_TEST_URL` |
| Geospatial | `LARAVEL_GEOSPATIAL_PGSQL_URL`, `LARAVEL_GEOSPATIAL_MYSQL_URL`, `LARAVEL_GEOSPATIAL_MARIADB_URL` |
| Observe on a database server | `LARAVEL_OBSERVE_TEST_DATABASE_URL`, one run per database. It also needs a second database, named as the first with `_store` after it |
| Elasticsearch | `LARAVEL_ELASTICSEARCH_URL` and the variables beside it in `crates/elasticsearch/tests` |
| Kafka, IMAP Client, LDAP | The `LARAVEL_KAFKA_*`, `LARAVEL_IMAP_DOVECOT*` and `LARAVEL_LDAP_OPENLDAP*` variables in each package's tests |

The browser tests of Dusk and Livewire drive Chrome, which the build's machine has. Set `DUSK_CHROME_BINARY` when Chrome isn't where Dusk looks for it.

Before a push, as the build does: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo doc --no-deps` with `RUSTDOCFLAGS="-D warnings"`. The packages that need a database driver to compile are documented with their `docsrs` feature, as on docs.rs.

## Releasing

A push to `main` that changes anything under `crates/` runs the Release workflow, which can also be started by hand. It publishes every package whose version isn't on crates.io yet, after running that package's tests, with the repository's `CARGO_REGISTRY_TOKEN` secret. Nothing is published from a developer's machine.

- To release a package, raise its version in `Cargo.toml`, add the changelog entry and push.
- A package whose manifest says `verify = false` under `[package.metadata.release]` can't be compiled alone, because it needs the application's database driver. The workflow packages it, unpacks the package and tests that.
- crates.io limits how many versions one account publishes in a short time. Release more than about 25 packages in two pushes, the second after the first has finished.
- A package that depends on another one here, as Heroicons on Icons and Livewire on its macros, names the new version of it in the same push.

## After a release

Install every released package from crates.io in a new application made from [Laravel's starter](https://github.com/laravel/rust), following only its published README. Check that `Cargo.lock` holds one `laravel-rust`, that the application builds, that its tests pass and that it starts. Then run the README's examples for the packages whose code changed.

A problem found there is fixed in a patch version and released the same way.
