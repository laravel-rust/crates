# Modules for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-app-modules.svg)](https://crates.io/crates/laravel-app-modules)
[![Documentation](https://docs.rs/laravel-app-modules/badge.svg)](https://docs.rs/laravel-app-modules)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Split a large [Laravel Rust](https://laravel.com/rust) application into modules. A module is a crate in your application's workspace, such as `modules/blog`, with its own routes, handlers, models, migrations, seeders, views, translations, config, commands, events, listeners and service providers. Each module is enabled or disabled in `modules_statuses.json`, without recompiling, and a disabled module registers nothing:

```shell
laravel module:make Blog         # create modules/blog and wire it into the application
laravel module:make-model Post Blog --migration --factory
laravel module:list              # the modules, their status and priority
laravel module:disable Blog      # stop loading it at the next start
```

This is a community package. It isn't affiliated with, or endorsed by, Laravel.

It is the Laravel Rust counterpart of [nwidart/laravel-modules](https://github.com/nWidart/laravel-modules) for PHP, and keeps its `modules_statuses.json` format and its `module:*` commands. Because a Rust module is a compiled crate, some things work differently: [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what.

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Creating a module](#creating-a-module)
    - [The module function](#the-module-function)
    - [Routes](#routes)
    - [Views](#views)
    - [Translations](#translations)
    - [Config](#config)
    - [Public files](#public-files)
    - [Migrations](#migrations)
    - [Rolling migrations back](#rolling-migrations-back)
    - [Seeders](#seeders)
    - [Commands, listeners, services and schedules](#commands-listeners-services-and-schedules)
    - [Service providers](#service-providers)
    - [Enabling and disabling modules](#enabling-and-disabling-modules)
    - [Load order](#load-order)
    - [Requirements between modules](#requirements-between-modules)
    - [Keeping statuses somewhere else](#keeping-statuses-somewhere-else)
    - [Generators](#generators)
    - [Changing what generators write](#changing-what-generators-write)
    - [Deleting a module](#deleting-a-module)
    - [Finding modules in code](#finding-modules-in-code)
- [Commands](#commands)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with a [database](https://laravel.com/rust/docs/database) driver
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-app-modules@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later

Modules may have migrations and seeders, so the crate uses Laravel's database layer. Your application chooses the driver, as every new application does, by enabling `database-postgres`, `database-mysql` or `database-sqlite` on `laravel-rust`.

## Installation

Add the crate to your application:

```shell
cargo add laravel-app-modules
```

Then list your modules in a new file, `src/modules.rs`. The list starts empty, and `module:make` adds each module you create:

```rust
// src/modules.rs
use laravel_app_modules::Modules;

/// The modules compiled into the application. Their statuses decide which ones run.
pub fn modules() -> Modules {
    laravel_app_modules::modules![]
}
```

Declare it in `src/lib.rs`:

```rust,ignore
pub mod modules;
```

And register the modules in `src/app.rs`:

```rust,no_run
# mod modules { pub fn modules() -> laravel_app_modules::Modules { laravel_app_modules::modules![] } }
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_app_modules::WithModules;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        // ...
        .with_modules(crate::modules::modules())
}
# fn main() {}
```

`with_modules` registers `ModulesServiceProvider`, which adds the `module:*` commands. While the application starts, the provider reads every module's status, orders the enabled modules by priority, and registers each one's config sections, services, listeners, commands, schedules, routes, views, translations, public files, migrations and providers. It also registers the enabled modules' seeders and authentication pages, which only an application can register. A module that is disabled, or that requires a module that doesn't run, registers nothing.

## Configuration

The crate works without any configuration. These variables change its defaults in your `.env` file:

| Variable | Default | What it sets |
| --- | --- | --- |
| `MODULES_STATUSES_FILE` | `modules_statuses.json` | The file that keeps each module's status |
| `MODULES_PATH` | `modules` | The directory `module:make` creates modules in |
| `MODULES_STUBS_PATH` | `stubs/modules` | The directory of the stubs that `module:publish-stubs` copies, which generators use in place of their own |
| `APP_LOCALE` | `en` | The locale that [translations](#translations) use, as Laravel's own do |
| `APP_FALLBACK_LOCALE` | `en` | The locale a missing translation falls back to |

Relative paths are relative to your application's directory. A statuses file that isn't a JSON object of module names and `true` or `false` stops the application at startup, so that a broken file is never read as empty and then overwritten.

### Changing the configuration in code

The settings are a `ModulesConfig` section, which you may change in `with_config`:

```rust
use laravel_app_modules::ModulesConfig;

laravel::Application::configure().with_config(|config, _| {
    let modules = config.section_mut::<ModulesConfig>();
    modules.path = modules.path.with_file_name("packages");
    modules.fallback_locale = "fr".to_owned();
});
```

The statuses file is read while the application starts, before `with_config` runs, so set it with `MODULES_STATUSES_FILE`, or keep statuses [somewhere else](#keeping-statuses-somewhere-else).

## Usage

### Creating a module

```shell
laravel module:make Blog
```

`module:make` creates the crate `blog` in `modules/blog`:

```text
modules/blog/
├── Cargo.toml              the package `blog`, with serde, tracing and the workspace's laravel-rust
├── build.rs                rebuilds the crate when a file is added
├── src/
│   ├── lib.rs              the module() function
│   ├── config.rs           BlogConfig, read from BLOG_* variables
│   ├── provider.rs         BlogServiceProvider
│   ├── routes/             web.rs and api.rs
│   └── http/handlers/      blog.rs
├── database/
│   ├── migrations/
│   └── seeders/mod.rs      the `blog` seeder
├── resources/views/        index.html and layouts/master.html
├── lang/en/messages.json
├── public/css/blog.css
└── tests/module.rs
```

and wires it into the application:

- the root `Cargo.toml` gets a `[workspace]` with `modules/blog` among its members, shares `laravel-rust` and `laravel-app-modules` with the modules through `[workspace.dependencies]`, and depends on `blog = { path = "modules/blog" }`;
- `src/modules.rs` lists the crate, as `laravel_app_modules::modules![blog]`, and `src/lib.rs` declares `pub mod modules;` if it didn't;
- `modules_statuses.json` gets `"Blog": true`.

Build the application to load the new module. The `laravel` CLI builds before it runs any command, so `laravel serve` or `laravel module:list` does it for you. Running `module:make` again for the same module stops with `Module [Blog] already exists!`; pass `--force` to write its files again. The wiring is never added twice.

Several names make several modules: `laravel module:make Blog Shop`. A name may be written `BlogPost`, `blog-post` or `blog_post`; each makes the module `BlogPost`, whose crate is `blog_post` in `modules/blog-post`. Names that can't be crates, Rust keywords, `app`, `laravel`, and names your application already depends on, such as `serde`, are refused.

| Option | What it does |
| --- | --- |
| `--api` | An API module: API routes, without views or public files |
| `--plain`, `-p` | Only the crate and its `module` function |
| `--web` | A web module, the default. It wins over `--plain` and `--api` |
| `--disabled`, `-d` | Create the module disabled |
| `--force` | Write the module's files again |

### The module function

Each module crate has a `module` function that describes it. `module:make Blog` writes this `src/lib.rs`:

```rust,ignore
//! The Blog module.

pub mod config;
pub mod http;
pub mod provider;
pub mod routes;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;

use laravel_app_modules::Module;

laravel::db::migrations!(fn migrations = "database/migrations");

/// The Blog module: its name, its place in the boot order, and what it adds to the
/// application while it's enabled.
pub fn module() -> Module {
    laravel_app_modules::module!("Blog")
        .alias("blog")
        .description("")
        .priority(0)
        .prefix("/blog")
        .web(routes::web::routes)
        .api(routes::api::routes)
        .views(laravel::embed!("resources/views"))
        .translations(laravel::embed!("lang"))
        .assets(laravel::embed!("public"))
        .migrations(migrations())
        .provider(provider::BlogServiceProvider)
}
```

`module!` starts a `Module` with the crate's name, directory and version. The crate's name is how the application finds the module's commands, listeners, services, schedules, config sections and seeders. The name, alias, description, keywords and priority are what PHP modules keep in `module.json`:

```rust
use laravel_app_modules::Module;

pub fn module() -> Module {
    laravel_app_modules::module!("Blog")
        .alias("blog")
        .description("Posts and comments")
        .keywords(["posts", "comments"])
        .priority(10)
        .requires(["Users"])
}
# fn main() { assert_eq!(module().name(), "Blog"); }
```

The alias namespaces the module's views (`blog::index`), translations (`blog::messages.welcome`) and public files (`/vendor/blog/..`). It's the name in lower case unless you set another.

### Routes

A module has web routes, which run in the `web` middleware group, and API routes, which run in the `api` group under `/api`. Both go under the module's prefix, and run the module's middleware after the group's. Here the module's middleware is one made with `module:make-middleware EnsureBlogIsOpen Blog`:

```rust
use laravel::auth::Authenticate;
use laravel::prelude::*;
use laravel_app_modules::Module;

use crate::http::middleware::EnsureBlogIsOpen;

pub fn web(route: &mut Router) {
    route.get("/", index);                    // GET /blog
    route.middleware(Authenticate).group(|route| {
        route.get("/posts/{post}", show);     // GET /blog/posts/{post}, signed in
    });
}

pub fn api(route: &mut Router) {
    route.get("/posts", index);               // GET /api/blog/posts
}

pub async fn index() -> &'static str {
    "Posts"
}

pub async fn show(Params(post): Params<i64>) -> String {
    format!("Post {post}")
}

pub fn module() -> Module {
    laravel_app_modules::module!("Blog")
        .prefix("/blog")
        .middleware(EnsureBlogIsOpen)
        .web(web)
        .api(api)
}
# mod http {
#     pub mod middleware {
#         use laravel::http::{Middleware, Next, Request, Response};
#
#         pub struct EnsureBlogIsOpen;
#
#         impl Middleware for EnsureBlogIsOpen {
#             async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
#                 Ok(next.run(request).await)
#             }
#         }
#     }
# }
# fn main() {}
```

The module's middleware runs on its web and API routes alike. `Authenticate` reads the session, which only web routes have, so it goes on a group of web routes, as above; an API route authenticates with a request guard, through `Authenticate::via`.

Call `web` and `api` more than once to split routes across files. `module:make-route admin Blog` writes another route file. Link to a module's routes by their handlers, as everywhere in Laravel: `route!(blog::http::handlers::blog::index)?`. A disabled module has no routes, so its URLs answer `404`.

### Views

`.views(laravel::embed!("resources/views"))` embeds the module's views in the binary and names them after the alias. The `index.html` that `module:make` writes greets a `name`:

```rust
use laravel::prelude::*;
use laravel::view::View;

pub async fn index() -> View {
    view("blog::index", data! { name => "The blog" }) // Welcome to The blog
}
```

A view may extend the module's layout with `{% extends "blog::layouts.master" %}`, as `index.html` does. Your application overrides any module view with a file in `resources/views/vendor/blog/`, such as `resources/views/vendor/blog/index.html`. In debug builds, Laravel reads a module's views from its directory, so edits show without a rebuild.

### Translations

Laravel Rust translates text by its English wording, from one JSON file for each language, such as `lang/es.json`. The crate adds what a module needs beside that: translations with a key and a namespace, as in PHP, for modules and for your application. A module keeps a JSON file for each group in a directory for each locale, such as `lang/en/messages.json`:

```json
{
    "welcome": "Welcome to :name",
    "posts": "{0} No posts yet|{1} One post|[2,*] :count posts",
    "nav": { "home": "Home" }
}
```

and `.translations(laravel::embed!("lang"))` registers them under the alias. Look them up with the `lang` functions, inside a request, a job or a command:

```rust,no_run
use laravel_app_modules::lang;

# fn example() {
let welcome = lang::trans_with("blog::messages.welcome", [("name", "Taylor")]); // Welcome to Taylor
let posts = lang::trans_choice("blog::messages.posts", 3, []);                  // 3 posts
let home = lang::trans("blog::messages.nav.home");                             // Home
# }
```

Views have the same functions, and their placeholders are keyword arguments:

```html
<h1>{{ __("blog::messages.welcome", name=user.name) }}</h1>
<p>{{ trans_choice("blog::messages.posts", posts|length) }}</p>
```

A placeholder is replaced in three forms, as in PHP: `:name` with the value, `:Name` with its first letter in capitals, and `:NAME` in capitals. `trans_choice` replaces `:count` too, and picks a form by `{0}`, `[2,10]` or `[11,*]`, or else by the locale's plural rules, as PHP Laravel's `trans_choice` does. A missing translation comes from `APP_FALLBACK_LOCALE`, and a key without one comes back as it is.

`__` and `trans_choice` are also the names of Laravel Rust's own view functions, and with the crate installed they do both jobs. A text that isn't a key of these files is passed on to [Laravel's translations](https://laravel.com/rust/docs/localization), and a `trans_choice` that starts with the count is Laravel's, with the singular and the plural text after it:

```html
<h1>{{ __("Welcome back, :name!", name=user.name) }}</h1>
<p>{{ trans_choice(comments|length, ":count comment", ":count comments") }}</p>
```

So views written for Laravel's translations, the ones of its emails among them, render as they do without the crate. `lang::trans` passes a text on in the same way.

A module's translation files are compiled into the binary, so a changed file shows after the next build, which its `build.rs` triggers. Your application's own translations work the same way, without a namespace, and are read from disk: `messages.welcome` reads `lang/en/messages.json` in your application's directory. A text without a group, such as `Welcome back`, is one of Laravel's translations, in `lang/en.json`. Your application overrides a module's translations in `lang/vendor/blog/en/messages.json`.

The locale is Laravel's: `APP_LOCALE`, or the one that `laravel::lang::set_locale` chose for the request, job, command or email. A middleware that chooses the language for Laravel chooses it for the modules too:

```rust
use laravel::http::{Next, Request, Response, middleware};
use laravel::lang;

#[middleware]
pub async fn localize(request: Request, next: Next) -> Response {
    lang::set_locale(request.preferred_locale());

    next.run(request).await
}
```

The crate's own `lang::set_locale` and `lang::locale`, which it had before Laravel Rust had a locale, set and read that same one, so an application that calls them needs no change.

The view functions come with the crate's `minijinja` feature, which is on by default. An application that renders views without MiniJinja may turn it off with `default-features = false`.

### Config

A module's config sections are read from the environment while the module is enabled, as your application's own sections are. `module:make` writes one in `src/config.rs`:

```rust
use laravel::config::Section;

/// The Blog module's settings, read from the environment while the module is enabled.
#[derive(Debug, Clone, Section)]
pub struct BlogConfig {
    /// The module's name as visitors see it.
    #[env("BLOG_NAME", default = "Blog")]
    pub name: String,
}
```

Add a field for each setting, such as `#[env("BLOG_POSTS_PER_PAGE", default = 15)] pub posts_per_page: u32`. Read the section as any other: `Section<BlogConfig>` in a handler, as the module's `index` handler does, or `laravel::config().section::<BlogConfig>().name`. A disabled module's sections aren't set, so its required variables don't stop your application from starting; `laravel::config().get::<BlogConfig>()` returns `None` then. For a section that isn't derived, such as one of the framework's, pass a function to `Module::config`, which runs with the module's other config.

### Public files

`.assets(laravel::embed!("public"))` serves the module's `public` directory at `/vendor/blog/`. Link to a file with `module_asset`, which adds a hash of the file for cache busting:

```html
<link rel="stylesheet" href="{{ module_asset("Blog", "css/blog.css") }}">
```

In Rust, `laravel_app_modules::module_asset("Blog", "css/blog.css")` returns the same URL. Your application overrides a module's file with one in `public/vendor/blog/`.

### Migrations

A module's migrations are Laravel migrations in its `database/migrations` directory, registered with `.migrations(migrations())`. `laravel migrate` runs them with your application's, in filename order, while the module is enabled. `module:make-migration create_comments_table Blog` writes one, and `module:make-model Post Blog --migration` writes a model with its migration.

`module:migrate` runs one module's pending migrations and nothing else, and `module:migrate-status` shows which have run:

```shell
laravel module:migrate Blog
laravel module:migrate --all --seed
laravel module:migrate-status Blog --json
```

Both take `--database` for another connection. `module:migrate` asks for confirmation in production unless you pass `--force`.

### Rolling migrations back

Laravel Rust's migrations only run forward: a migration file has no `down` function, and the framework has no rollback command. `module:migrate-rollback`, `module:migrate-reset` and `module:migrate-refresh` exist for modules that register what undoes each migration, which is handy while you shape a module's tables during development:

```rust
use laravel::db::Transaction;
use laravel_app_modules::Module;

async fn drop_posts(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema().drop("posts").await
}

pub fn module() -> Module {
    laravel_app_modules::module!("Blog").rollback(
        "2026_12_07_000001_create_posts_table",
        laravel_app_modules::rollback!(drop_posts),
    )
}
# fn main() {}
```

A migration's name is its file name without `.rs`, as `module:migrate-status` shows it. `module:migrate-rollback Blog` undoes the module's last batch, newest first, `module:migrate-reset Blog` undoes every migration of the module that ran, and `module:migrate-refresh Blog --seed` resets the module, migrates it again and seeds it. Each rollback runs in a transaction with the removal of its migration's row. When a migration to undo has no rollback, the command changes nothing and says which one. In production, undo a change with a new migration instead.

### Seeders

A module's `#[seeder]` functions are registered while the module is enabled. Seeder names are shared by the whole application, so a module's seeders start with its crate's name. `module:seed Blog` runs the seeder named after the module, `blog`, which `module:make` writes in `database/seeders/mod.rs`. `module:make-seed posts Blog`, or `module:make-model Post Blog --seed`, writes another, `blog_posts`, in `database/seeders/posts.rs`, which `module:seed Blog --class=posts` runs alone. `mod.rs` exports it, so `blog` may call it:

```rust
use laravel::db::seeder;

/// Seed the Blog module's tables.
#[seeder]
pub async fn blog() -> laravel::Result<()> {
    blog_posts().await?;

    Ok(())
}
# #[seeder]
# pub async fn blog_posts() -> laravel::Result<()> {
#     Ok(())
# }
```

`laravel db:seed blog` runs the same seeder, and your application's `database` seeder may call `blog::seeders::blog().await?`. `.seeder("blog_database")` names another seeder for `module:seed`.

### Commands, listeners, services and schedules

Everything Laravel discovers by its attribute is registered while the module is enabled, and only then: `#[command]` functions, `#[listener]` functions, `#[singleton]` and `#[bind]` services, and `#[schedule::tasks]` functions. Write them in the module crate as in an application:

```rust
use laravel::console::{Console, command};
use laravel::event::{Event, listener};

/// Send the blog's weekly digest.
#[command("blog:send-digest")]
pub async fn send_digest(console: &mut Console) {
    console.success("Sent.");
}

#[derive(Event)]
pub struct PostPublished {
    pub post_id: i64,
}

#[listener]
pub async fn notify_subscribers(event: Event<PostPublished>) -> laravel::Result<()> {
    tracing::info!(post = event.post_id, "Telling subscribers");

    Ok(())
}
# fn main() {}
```

After `module:disable Blog` and a restart, `blog:send-digest` is an unknown command and `notify_subscribers` doesn't run. Queued jobs, workflows and feature flags are found in every crate by Laravel itself, so a disabled module's jobs that are already in a queue still run.

### Service providers

A module may add service providers, which run while the module is enabled, after the providers of modules with a lower priority. This one runs a middleware made with `module:make-middleware EnsureBlogIsOpen Blog` on every page of the application, not only the module's:

```rust
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel_app_modules::Module;

use crate::http::middleware::EnsureBlogIsOpen;

pub struct BlogServiceProvider;

impl ServiceProvider for BlogServiceProvider {
    fn register(&self, app: &mut Registrar) {
        app.middleware().web(|web| {
            web.append(EnsureBlogIsOpen);
        });
    }
}

pub fn module() -> Module {
    laravel_app_modules::module!("Blog").provider(BlogServiceProvider)
}
# mod http {
#     pub mod middleware {
#         use laravel::http::{Middleware, Next, Request, Response};
#
#         pub struct EnsureBlogIsOpen;
#
#         impl Middleware for EnsureBlogIsOpen {
#             async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
#                 Ok(next.run(request).await)
#             }
#         }
#     }
# }
# fn main() {}
```

A provider's `config`, `register` and `boot` hooks run as a package's do. Use them for what a module's `Module` function doesn't declare, such as global middleware, error renderers, ticks or command structs.

### Enabling and disabling modules

```shell
laravel module:disable Blog
laravel module:enable Blog Shop
laravel module:enable --all
```

Statuses are kept in `modules_statuses.json`, in the PHP package's format:

```json
{
    "Blog": true,
    "Shop": false
}
```

A module that isn't in the file is disabled, so a module crate you add by hand stays off until you enable it. Commit the file when every environment should run the same modules.

The application reads the statuses while it starts. **Restart the server and the queue workers after enabling or disabling a module.** Nothing needs to be rebuilt: the binary has every module compiled in, and a disabled one registers nothing. `module:list` shows the stored statuses:

```shell
laravel module:list
laravel module:list --only=disabled
laravel module:list --only=priority --direction=desc
laravel module:list --json
```

### Load order

Enabled modules register in ascending order of priority, so a module with priority `-10` registers its routes, services, listeners and providers before one with `10`. Modules with the same priority keep the order of `src/modules.rs`. Your application's own registrations come after every module's, so your application can always replace what a module registered.

### Requirements between modules

A module names the modules it needs with `.requires(["Users", "Billing"])`. When an enabled module requires a module that doesn't exist or doesn't run, the module doesn't run either, and the application stops at boot with an error that names both:

```text
Module [Blog] requires [Users], which is disabled. Enable it with `module:enable Users`, or disable Blog with `module:disable Blog`.
```

The commands that change and show statuses, `module:enable`, `module:disable`, `module:list`, `module:make` and the generators, still run, so that you can fix it. `module:enable` refuses to enable a module whose requirements stay disabled, and `module:disable` refuses to disable a module that an enabled module requires; pass both modules to change them together. `module:delete` refuses to delete a module that another module requires, whether that one is enabled or not.

To use another module's code, such as its models, a module also depends on its crate in its `Cargo.toml`: `users = { path = "../users" }`.

### Keeping statuses somewhere else

An activator keeps statuses. The default `FileActivator` uses `modules_statuses.json`, `MemoryActivator` keeps them in memory, and you may write your own by implementing `Activator`. This one keeps a file for each environment, such as `modules_statuses.production.json`, as the PHP package's guide does:

```rust
use laravel_app_modules::{FileActivator, Modules};

pub fn modules() -> Modules {
    laravel_app_modules::modules![].activator_with(|config| {
        FileActivator::new(config.app.base_path.join(format!(
            "modules_statuses.{}.json",
            config.app.env.as_str()
        )))
    })
}
```

`activator` takes an activator that needs no configuration. An activator returns every status at once with `statuses`, stores one with `set_status`, and forgets one with `forget`, which `module:delete` uses:

```rust
use std::collections::BTreeSet;

use laravel_app_modules::{Activator, Error, Statuses};

/// Enables the modules named in a list, such as one read from an environment variable.
pub struct Listed {
    enabled: BTreeSet<String>,
}

impl Activator for Listed {
    fn statuses(&self) -> Result<Statuses, Error> {
        Ok(self.enabled.iter().map(|name| (name.clone(), true)).collect())
    }

    fn set_status(&self, _module: &str, _enabled: bool) -> Result<(), Error> {
        Err(Error::Activator("Change the list of enabled modules instead.".to_owned()))
    }

    fn forget(&self, module: &str) -> Result<(), Error> {
        self.set_status(module, false)
    }
}
```

An activator is asked for statuses while the application starts, before its database connections are open, so keep statuses in a file, the environment or memory.

### Generators

Generators write files inside a module from stubs, and declare each new file in the module's `mod.rs` files and `src/lib.rs`. The module comes after the name, or from `module:use`:

```shell
laravel module:make-model Post Blog --migration --factory --seed
laravel module:use Blog
laravel module:make-controller Posts      # writes into Blog
laravel module:unuse
```

| Command | Writes | Options |
| --- | --- | --- |
| `module:make-model Post` | `src/models/post.rs`, a `#[model]` struct | `-m` migration, `-f` factory, `-s` seeder, `-c` handlers, `-p` policy, `-r` input, `-R` resource, `-a` all of them |
| `module:make-migration create_posts_table` | `database/migrations/<time>_create_posts_table.rs` | `--create=posts`, `--table=posts` |
| `module:make-seed posts` | `database/seeders/posts.rs`, the `blog_posts` seeder | |
| `module:make-factory Post` | `PostFactory` below the `Post` model | |
| `module:make-controller Posts` | `src/http/handlers/posts.rs`, the actions of a resource | `--api`, `--plain`, `--invokable` |
| `module:make-request StorePost` | `src/http/requests/store_post.rs`, a `#[laravel::input]` struct | |
| `module:make-middleware EnsureBlogIsOpen` | `src/http/middleware/ensure_blog_is_open.rs`, a `Middleware` struct | |
| `module:make-command SendDigest` | `src/console/send_digest.rs`, the `blog:send-digest` command | `--command=blog:digest` |
| `module:make-job PublishPost` | `src/jobs/publish_post.rs`, a queued job | |
| `module:make-event PostPublished` | `src/events/post_published.rs` | `--queueable` |
| `module:make-listener NotifyAuthor --event=PostPublished` | `src/listeners/notify_author.rs`, a `#[listener]` function | `--queued`, for an event made with `--queueable` |
| `module:make-mail Welcome` | `src/mail/welcome.rs` and `resources/views/mail/welcome.html` | |
| `module:make-notification PostPublished` | `src/notifications/post_published.rs`, sent by email to any notifiable | |
| `module:make-policy PostPolicy` | `src/policies/post_policy.rs` | |
| `module:make-provider EventServiceProvider` | `src/providers/event_service_provider.rs` | |
| `module:make-resource PostResource` | `src/http/resources/post_resource.rs`, a serializable struct | `--collection` |
| `module:make-rule Slug` | `src/rules/slug.rs`, a `ValidationRule` | `--implicit` |
| `module:make-test PostTest` | `tests/post_test.rs` | `--feature` |
| `module:make-view posts.index` | `resources/views/posts/index.html` | |
| `module:make-route admin` | `src/routes/admin.rs` | |

A generator refuses to replace a file that exists, unless you pass `--force` (or `-f`; `module:make-model` takes only `--force`, since `-f` is `--factory`). A new migration's time is a second after the module's newest one when both would have the same time, so migrations made one after the other run in that order. The code generators write compiles as it is, and they tell you what to add by hand: a route file and a provider are added to the module in `src/lib.rs`, with `.web(routes::admin::routes)` or `.provider(providers::EventServiceProvider)`, and a middleware with `.middleware(http::middleware::EnsureBlogIsOpen)`. A queued listener needs an event made with `--queueable`.

Laravel Rust names things its own way, so some generators make something other than a class: a "controller" is a module of [handlers](https://laravel.com/rust/docs/handlers), a "request" is an [input struct](https://laravel.com/rust/docs/validation), a factory goes below its model, and a resource is a struct you serialize. A policy needs the type that asks, usually your user model, so `module:make-policy` writes an empty policy for you to add abilities to.

### Changing what generators write

```shell
laravel module:publish-stubs
```

copies every stub to `stubs/modules` in your application. The generators read a stub there in place of their own, so edit the copy to change what they write, and delete it to go back. `module:make` reads the stubs in `stubs/modules/module/`. A stub's placeholders look like `$NAME$`: `$MODULE$` (`Blog`), `$MODULE_SNAKE$` (`blog`, the crate), `$MODULE_KEBAB$`, `$MODULE_LOWER$` (the alias) and `$MODULE_UPPER$` work in every stub, and each generator adds its own, such as `$NAME$` and `$TABLE$`. A generator warns about a placeholder that nothing replaced.

### Deleting a module

```shell
laravel module:delete Blog
```

asks first, unless you pass `--force`, then removes the module from the workspace members, the application's dependencies and `src/modules.rs`, forgets its status, and deletes its directory. It only deletes modules in the modules directory, and keeps a module that another module requires. The module stays in the running binary until you build the application again.

### Finding modules in code

Inside a request, a job or a command:

```rust,no_run
# fn example() -> Result<(), laravel_app_modules::Error> {
if laravel_app_modules::is_enabled("Blog") {
    // The Blog module runs...
}

let blog = laravel_app_modules::find("blog").expect("the Blog module is compiled in");
assert_eq!(blog.alias(), "blog");
assert_eq!(blog.view("index"), "blog::index");

let directory = laravel_app_modules::module_path("Blog")?; // the crate's directory
let names: Vec<String> = laravel_app_modules::enabled()
    .iter()
    .map(|module| module.name().to_owned())
    .collect();
tracing::info!(?names, blog = %directory.display(), "The modules that run");
# Ok(())
# }
```

| Function | Returns |
| --- | --- |
| `all()` | Every module compiled in, in the order they register |
| `enabled()`, `disabled()` | The modules that run, and the ones that don't |
| `find(name)` | The module named `name` in any case, `blog-post` and `blog_post` included |
| `is_enabled(name)` | Whether the module runs |
| `module_path(name)` | The module's directory, on the machine that built the application |
| `module_asset(name, path)` | The URL of a file of the module's `public` directory |

A `ModuleInfo` has the module's `name`, `alias`, `description`, `keywords`, `priority`, `requires`, `crate_name`, `path`, `version` and `migrations`, and `is_enabled`. Views have `module_enabled("Blog")`, which is the PHP package's `@module` directive, and `module_asset`. A module's status is the one the application started with.

## Commands

| Command | What it does |
| --- | --- |
| `module:make <name>...` | Create modules |
| `module:list` | List the modules, with `--only=enabled`, `--only=disabled`, `--only=priority` (the enabled ones, by priority), `--direction` and `--json` |
| `module:enable <module>...` | Enable modules, or `--all` |
| `module:disable <module>...` | Disable modules, or `--all` |
| `module:delete <module>...` | Delete modules, after asking, unless `--force` |
| `module:use <module>` | Choose the module generators write into |
| `module:unuse` | Forget it |
| `module:migrate <module>...` | Run modules' pending migrations, with `--all`, `--direction`, `--database`, `--force` and `--seed` |
| `module:migrate-status <module>...` | Show which of their migrations ran, with `--json` |
| `module:migrate-rollback <module>...` | Undo their last batch with registered rollbacks |
| `module:migrate-reset <module>...` | Undo every migration that ran with registered rollbacks |
| `module:migrate-refresh <module>...` | Reset and migrate again, with `--seed` |
| `module:seed <module>...` | Run modules' seeders, with `--class`, `--database` and `--force` |
| `module:publish-stubs` | Copy the stubs into the application |
| `module:make-*` | The [generators](#generators) |

The commands that take modules accept several names, or `--all`, and check every name before they change anything. Database commands only work on enabled modules, since a disabled module registered no migrations or seeders.

## Testing your application

Your application's tests run with its `modules_statuses.json`, so a test sees the modules your application runs. To test with other statuses, call `with_modules` again in the `configure` function of `src/testing.rs`, with another activator. A later call replaces the modules of an earlier one, here the call in `src/app.rs`:

```rust,no_run
# mod modules { pub fn modules() -> laravel_app_modules::Modules { laravel_app_modules::modules![] } }
# pub fn configure() -> laravel::foundation::ApplicationBuilder {
#     laravel_app_modules::WithModules::with_modules(laravel::Application::configure(), modules::modules())
# }
# mod testing {
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_app_modules::{MemoryActivator, WithModules};

pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        // ...
        .with_modules(crate::modules::modules().activator(MemoryActivator::new([("Blog", true), ("Shop", false)])))
}
# }
# fn main() {}
```

`MemoryActivator::new` disables every module it isn't told about, so list the modules that the enabled ones require too.

A module's own tests, in `modules/blog/tests`, run the module in an application of its own, which `module:make` writes in `tests/module.rs`. `MemoryActivator::all_enabled()` enables every module that it hasn't been told about:

```rust,no_run
# mod blog { pub fn module() -> laravel_app_modules::Module { laravel_app_modules::Module::new("Blog").prefix("/blog").api(|route| { route.get("/", async || "Blog"); }) } }
use laravel::testing::prelude::*;
use laravel_app_modules::{MemoryActivator, WithModules};

fn create() -> Application {
    let modules = laravel_app_modules::modules![blog];

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_modules(modules.activator(MemoryActivator::all_enabled()))
        .create()
}

#[laravel::test(app = create)]
async fn the_module_answers_its_api_route(app: Application) {
    app.get("/api/blog").await.assert_ok().assert_see("Blog");

    assert!(laravel_app_modules::is_enabled("Blog"));
}
# fn main() {}
```

Run them with `cargo test -p blog`. A module that requires others needs them in its test application too: add them to its `[dev-dependencies]`, such as `users = { path = "../users" }`, and to the list, as `modules![blog, users]`.

## Coming from the PHP package

| nwidart/laravel-modules | laravel-app-modules |
| --- | --- |
| `Modules/Blog/`, a folder with `module.json` and `composer.json` | `modules/blog/`, a crate in the workspace, listed in `src/modules.rs` |
| `module.json`: `name`, `alias`, `description`, `keywords`, `priority` | `module!("Blog").alias(..).description(..).keywords(..).priority(..)` |
| `module.json`: `providers` | `.provider(..)` |
| `modules_statuses.json` and the `file` activator | The same file and format, `FileActivator` |
| A custom activator in `config/modules.php` | `Activator`, with `Modules::activator` or `activator_with` |
| `RouteServiceProvider` mapping `routes/web.php` and `routes/api.php` | `.web(..)`, `.api(..)`, `.prefix(..)`, `.middleware(..)` |
| `loadViewsFrom` and `view('blog::index')` | `.views(..)` and `view("blog::index", ..)` |
| `loadTranslationsFrom`, `__('blog::messages.welcome')`, `trans_choice` | `.translations(..)`, `lang::trans`, `lang::trans_choice`, `{{ __(..) }}` |
| `config/config.php`, `config('blog.name')` | A `#[derive(Section)]` struct, `Section<BlogConfig>` |
| `module_path('Blog')` | `module_path("Blog")` |
| `Module::asset('blog:css/app.css')`, `module_vite` | `module_asset("Blog", "css/app.css")` |
| `Module::find`, `all`, `allEnabled`, `allDisabled`, `isEnabled` | `find`, `all`, `enabled`, `disabled`, `is_enabled` |
| `@module('Blog')` | `{% if module_enabled("Blog") %}` |
| `module:make`, `module:list`, `module:enable`, `module:disable`, `module:delete`, `module:use`, `module:unuse` | The same commands |
| `module:migrate`, `module:migrate-status`, `module:seed` | The same commands |
| `module:migrate-rollback`, `module:migrate-reset`, `module:migrate-refresh` | The same commands, for migrations with a registered rollback |
| `module:make-model`, `-controller`, `-migration`, `-seed`, `-factory`, `-request`, `-middleware`, `-command`, `-job`, `-event`, `-listener`, `-mail`, `-notification`, `-policy`, `-provider`, `-resource`, `-rule`, `-test`, `-view` | The same generators, writing Laravel Rust code |
| `module:route-provider` | `module:make-route`, a route file |
| `php artisan vendor:publish --tag=stubs` | `module:publish-stubs` |

Some things work differently, because a Rust module is compiled into the application's binary:

- **A new module needs a build.** `module:make` writes the crate and wires it in, and the module exists once the application is built again. There is no scanning of folders while the application runs, and no `module:install` or `module:update`, since Cargo installs and updates crates.
- **Enabling and disabling don't need a build, but need a restart.** Every module is compiled in, and the statuses decide which ones register while the application starts.
- **Modules can require each other.** `.requires([..])` is checked at boot. The PHP package has no requirements.
- **Migrations only run forward,** as Laravel Rust's do. Rolling a module back needs [rollbacks it registers](#rolling-migrations-back).
- **Database commands work on enabled modules only,** since a disabled module registers no migrations or seeders.
- **A module can't use your application's crate,** because your application depends on the module. Code that several modules share, such as the user model, goes in a module of its own that the others depend on.
- **Translations are JSON files,** not PHP arrays, and only the forms above are supported.
- **There's no `module.json`, no Composer autoloading and no `--plain` stub folders.** The crate's `Cargo.toml` and its `module` function replace them.
- `module:make-component`, `-component-view`, `-cast`, `-channel`, `-class`, `-enum`, `-exception`, `-helper`, `-interface`, `-observer`, `-repository`, `-scope`, `-service`, `-trait`, `-action`, `-inertia-*`, `module:publish-*`, `module:lang`, `module:prune`, `module:model-show`, `module:surface`, `module:test`, `module:setup`, `module:dump`, `module:list-commands` and the actuator endpoints have no counterpart. Write such Rust code by hand in the module, and use `cargo test -p blog` for a module's tests.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run modules inside booted Laravel Rust applications with SQLite databases, and run `module:make` and every generator in a new application's directory:

```shell
cargo test -p laravel-app-modules
cargo clippy -p laravel-app-modules --all-targets -- -D warnings
```

Laravel's database layer needs a driver to compile, and a package leaves that choice to the application. To build the crate on its own, without its tests, enable the `docsrs` feature, which brings in SQLite.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
