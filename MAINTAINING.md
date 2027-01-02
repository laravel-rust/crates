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
5. Search the READMEs, the stubs that generators write and the doc comments for what the upgrade guide changed. Code in a README that isn't a doctest isn't compiled by anything, and a sentence about what the framework does is true only while a test says the same: `laravel-postgresql-enhanced` said that a string needs a cast to be written to an `inet` column for three releases after Laravel Rust 0.3 had made it untrue.
6. Give each package its next minor version. In its README, "Requirements" names the new Laravel Rust and the versions for the earlier ones. In its changelog, the entry says which Laravel Rust the version is for and what changes for the application, or that nothing does.
7. Add the column to the compatibility table in the README.
8. Release, then install every package from crates.io in a new application: see [After a release](#after-a-release).

When two minors came out since the last release, as Laravel Rust 0.6 and 0.7 did on one day, each gets its line, the earlier one first. Finish and release its line before the manifests move on to the next, because the Release workflow publishes what the manifests on `main` say.

## The framework's hidden parts

Some packages use parts of Laravel Rust that its documentation hides, because code that is generic over a model or a query has no public way to them. They change without a line in the upgrade guide, so compile these first:

| Package | What it uses |
| --- | --- |
| `laravel-app-modules` | `MigrationsInternals`, `SeedersInternals` and `seeders::run` of `laravel-rust-database` |
| `laravel-composite-relations` | The hidden setters of a model's create and update, `Assignments::__set` and a field's `__from_other` |
| `laravel-geospatial`, `laravel-query-cte` | `BuilderInternals` of `laravel-rust-database`; Query CTE also `ErrorInternals` |
| `laravel-geospatial` | `Raw::__value` and `Raw::__template`, which `db::raw!` expands to; `validation::__private::Project`, so that a geometry is a field of a validated request; and the `Debug` output of a query, for whether it selects columns yet, and of a row, which starts with its database (`Row(MySql(`). PostGIS and MySQL both call a column's type `geometry` and send different bytes for it, and `Row::raw` doesn't say whose row it is |
| `laravel-query-cte`, `laravel-postgresql-enhanced` | The `Debug` output of a compiled query (`Sql`), which is the one place that shows a text the query builder waits to embed (`pending_vectors`, since Laravel Rust 0.5). Both refuse such a query, because they run its SQL themselves |
| `laravel-livewire` | `Internals` of `laravel-rust-core`'s context, the route table, and running a middleware group around a handler |
| `laravel-observe` | The `Migrator` of `laravel-rust-database`, for the migrations of a database of its own |
| `laravel-repositories` | `laravel::model::__query`, `__delete`, `__first_or_create` and `__update_or_create`; and the `Debug` output of a compiled query, whole, in the key of a cached read |

Most keep them in one module, `src/internals.rs`. Don't add a use of a hidden part where a public one does the job.

## What the framework brings under a package's name

A new Laravel Rust may bring something that a package already has, under the same name. Then everything compiles and the package's tests pass, because they use the package's own. Laravel Rust 0.5 brought translations, with the view functions `__` and `trans_choice`. `laravel-app-modules` registers both names too, after Laravel does, so in an application with the package a view written for Laravel's `trans_choice` failed until the package's functions learned to do Laravel's job as well.

So read the changelog's new features, not only the upgrade guide, against what the packages add to an application under a name anyone might choose:

| Package | What it adds |
| --- | --- |
| `laravel-app-modules` | The view functions `__`, `trans`, `trans_choice`, `module_enabled` and `module_asset` |
| `laravel-charts` | The view functions `chart_container`, `chart_script` and `render_chart` |
| `laravel-html` | The view global `html` |
| `laravel-icons` | The view function `svg` |
| `laravel-livewire` | The view functions `livewire`, `livewire_links`, `livewire_scripts` and `livewire_styles` |

When the framework takes one of them, write a test that uses the framework's own, as its documentation shows it, in an application with the package. The same goes for a README that says what Laravel Rust lacks: search them for "has no" and "yet".

A package can also do the job of one of the framework's functions, and then has to follow what that function starts to do. `laravel_ldap::attempt` signs users in where Laravel's `attempt` would. Since Laravel Rust 0.6, Laravel's asks a user who turned on two-factor authentication for their code, and counts the attempts of each login. The package compiled and passed its tests as it was, and would have signed such a user in with the password alone. So read the changelog against these as well:

| Package | What it does in the framework's place |
| --- | --- |
| `laravel-ldap` | `attempt` and `validate`, for Laravel's own of the same names |
| `laravel-saml` | Its login event's listener signs the user in with Laravel's `login`, as the README shows |
| `laravel-dusk` | `login_as` signs a user in for a browser test |
| `laravel-app-modules`, `laravel-repositories` | Generators that name tables, files and routes with the framework's plurals. Ask `laravel::str::Str` for them: a rule copied into a package stays behind when the framework's changes, as its plurals did in Laravel Rust 0.6 |

## Logging layers

Bugsnag, Elasticsearch, Observe, Pail and Rollbar each add a `tracing` layer to the application's logger, with a filter of its own. `tracing` keeps what every filter said about a message in one place per thread, and loses it when a layer opens a span or logs while it handles that message: each layer after it then gets the message, whatever its filter said. Observe and Elasticsearch open a span when Laravel's `debug` line says that a command has finished, to write what they hold before the process ends, and Pail, registered after either, showed that line at `LOG_LEVEL=info`.

It only happens with the logger an application installs for the whole process. A test that installs one for itself, with `tracing::subscriber::with_default`, never shows it, because `tracing` gives a span opened inside a layer to no logger at all there. So a layer that must not get a message below a level asks for the level again in `on_event`, as Observe, Elasticsearch and Pail do, and a layer should open no span and log nothing in `on_event` where it can be helped.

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

A machine without the databases can have them. On Ubuntu 24.04, the package `postgresql-16-postgis-3` brings PostGIS, which a superuser creates in `template1` so that the copies `refresh_database()` makes have it. `mysql-server-core-8.0` and `mysql-client-core-8.0` bring MySQL, which is started by hand on a data directory of its own: `mysqld --initialize-insecure`, then `mysqld`, both with `--user=root` when run as root, and the second with `--secure-file-priv=NULL`. MariaDB's server can't be installed beside MySQL's, so install `liburing2`, which it needs, download `mariadb-server-core` and `mariadb-client-core` with `apt-get download`, unpack them with `dpkg -x`, and run that `mariadb-install-db` and `mariadbd` on another port.

Before a push, as the build does: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo doc --no-deps` with `RUSTDOCFLAGS="-D warnings"`. The packages that need a database driver to compile are documented with their `docsrs` feature, as on docs.rs. One command documents them all:

```shell
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --workspace --features "laravel-app-modules/docsrs laravel-composite-relations/docsrs laravel-deep-relations/docsrs laravel-dusk/database laravel-geospatial/docsrs laravel-observe/docsrs laravel-query-cte/docsrs laravel-repositories/docsrs laravel-scout-algolia/docsrs laravel-short-url/docsrs"
```

## When a new Rust comes out

The build on GitHub lints with the newest stable Rust and fails on a warning. So a new Rust can fail the next push with no change here, because its Clippy finds what the one before let pass: Rust 1.101 refused five borrows in `laravel-saml` that 1.100 accepted.

The log of the newest CI run on `main` names the Rust it used. When `rustup check` shows a newer one, run `rustup update stable` and then everything under [Tests](#tests) that a push needs: the format check, the lints, the tests and the documentation. Push what the new lints ask for, so that the build has run on the new Rust before a release depends on it. A change that only satisfies a lint leaves a package as it was for an application, and needs no release.

## Releasing

A push to `main` that changes anything under `crates/` runs the Release workflow, which can also be started by hand. It publishes every package whose version isn't on crates.io yet, after running that package's tests, with the repository's `CARGO_REGISTRY_TOKEN` secret. Nothing is published from a developer's machine.

- To release a package, raise its version in `Cargo.toml`, add the changelog entry and push.
- A package whose manifest says `verify = false` under `[package.metadata.release]` can't be compiled alone, because it needs the application's database driver. The workflow packages it, unpacks the package and tests that.
- crates.io limits how many versions one account publishes in a short time. Release more than about 25 packages in two pushes, the second after the first has finished.
- A package that depends on another one here, as Heroicons on Icons and Livewire on its macros, names the new version of it in the same push.

## After a release

Install every released package from crates.io in a new application made from [Laravel's starter](https://github.com/laravel/rust), following only its published README. Check that `Cargo.lock` holds one `laravel-rust`, that the application builds, that its tests pass and that it starts. Then run the README's examples for the packages whose code changed.

The starter is a repository on GitHub. Where it can't be fetched, make the application by hand, in the starter's layout: `src/main.rs`, `src/lib.rs`, `src/app.rs`, `src/testing.rs`, the routes, `database/migrations` and `build.rs`, as the documentation inside the `laravel-rust` crate describes them (`docs/structure.md`, `docs/testing.md`, `docs/migrations.md`) and as [`benchmarks/livewire/rust`](benchmarks/livewire/rust), which came from the starter, shows them. The report then says so, because the starter's own files weren't part of the check.

A problem found there is fixed in a patch version and released the same way.
