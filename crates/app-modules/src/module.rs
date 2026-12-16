//! [`Module`]: what a module is called and what it adds to the application.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::db::{Migrations, Transaction};
use laravel::embed::Embedded;
use laravel::foundation::ServiceProvider;
use laravel::http::{IntoMiddleware, MiddlewareGroup};
use laravel::routing::Router;
use laravel::str::Str;
use laravel::view::ViewSource;
// For `by_name`: Laravel exports it there for its own crates.
use laravel_database::db::migrations::MigrationsInternals as _;

use crate::lang::LangSource;

/// The future a [`Rollback`] returns.
pub type RollbackFuture<'a> = Pin<Box<dyn Future<Output = laravel::Result<()>> + Send + 'a>>;

/// A function that undoes one of a module's migrations, made with [`rollback!`](crate::rollback!).
pub type Rollback = for<'a, 'b> fn(&'a mut Transaction<'b>) -> RollbackFuture<'a>;

type ConfigHook = Arc<dyn Fn(&mut Config, &Env) + Send + Sync>;
type RouteFile = Arc<dyn Fn(&mut Router) + Send + Sync>;

/// A module: its name, its place in the boot order, and what it adds to the application while it
/// is enabled.
///
/// Each module crate has a `module` function that returns its `Module`. [`module!`](crate::module!)
/// starts one with the crate's name and directory, which the module needs to have its services,
/// listeners, commands, config sections and seeders discovered:
///
/// ```
/// use laravel::prelude::*;
/// use laravel_app_modules::Module;
///
/// pub fn module() -> Module {
///     laravel_app_modules::module!("Blog")
///         .description("Posts and comments")
///         .priority(10)
///         .requires(["Users"])
///         .prefix("/blog")
///         .web(web)
/// }
///
/// fn web(route: &mut Router) {
///     route.get("/", async || "The blog");
/// }
/// # fn main() { assert_eq!(module().name(), "Blog"); }
/// ```
///
/// A module crate embeds its views, translations and public files in the binary, and compiles its
/// migrations into it, from directories next to its `Cargo.toml`:
///
/// ```ignore
/// laravel::db::migrations!(fn migrations = "database/migrations");
///
/// pub fn module() -> Module {
///     laravel_app_modules::module!("Blog")
///         .views(laravel::embed!("resources/views"))
///         .translations(laravel::embed!("lang"))
///         .assets(laravel::embed!("public"))
///         .migrations(migrations())
/// }
/// ```
pub struct Module {
    pub(crate) name: String,
    pub(crate) alias: String,
    pub(crate) description: String,
    pub(crate) keywords: Vec<String>,
    pub(crate) priority: i64,
    pub(crate) requires: Vec<String>,
    pub(crate) crate_name: Option<String>,
    pub(crate) path: Option<PathBuf>,
    pub(crate) version: Option<String>,
    pub(crate) config: Vec<ConfigHook>,
    pub(crate) web: Vec<RouteFile>,
    pub(crate) api: Vec<RouteFile>,
    pub(crate) prefix: Option<String>,
    pub(crate) middleware: Option<MiddlewareGroup>,
    pub(crate) views: Option<ViewSource>,
    pub(crate) translations: Option<LangSource>,
    pub(crate) assets: Option<Embedded>,
    pub(crate) migrations: Migrations,
    pub(crate) rollbacks: BTreeMap<String, Rollback>,
    pub(crate) seeder: Option<String>,
    pub(crate) providers: Vec<Arc<dyn DynProvider>>,
}

impl Module {
    /// A module named `name`, such as `Blog`. Its alias, which namespaces its views, translations
    /// and assets, is the name in lower case.
    ///
    /// A module made this way doesn't know its crate, so nothing in it is discovered. Use
    /// [`module!`](crate::module!) in a module crate.
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();

        Self {
            alias: name.to_lowercase(),
            name,
            description: String::new(),
            keywords: Vec::new(),
            priority: 0,
            requires: Vec::new(),
            crate_name: None,
            path: None,
            version: None,
            config: Vec::new(),
            web: Vec::new(),
            api: Vec::new(),
            prefix: None,
            middleware: None,
            views: None,
            translations: None,
            assets: None,
            migrations: Migrations::default(),
            rollbacks: BTreeMap::new(),
            seeder: None,
            providers: Vec::new(),
        }
    }

    /// Set the alias: the namespace of the module's views (`blog::index`), translations
    /// (`blog::messages.welcome`) and assets (`/vendor/blog/..`).
    #[must_use]
    pub fn alias(mut self, alias: impl Into<String>) -> Self {
        self.alias = alias.into();
        self
    }

    /// Describe the module, for `module:list --json` and your own tools.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Words that describe the module.
    #[must_use]
    pub fn keywords<S: Into<String>>(mut self, keywords: impl IntoIterator<Item = S>) -> Self {
        self.keywords = keywords.into_iter().map(Into::into).collect();
        self
    }

    /// Set the priority. Enabled modules register in ascending order of priority, so a module
    /// with a lower number registers its routes, services and listeners first. Modules with the
    /// same priority keep the order of the application's list. The default is `0`.
    #[must_use]
    pub const fn priority(mut self, priority: i64) -> Self {
        self.priority = priority;
        self
    }

    /// Name the modules this one needs. When one of them is missing or disabled, the application
    /// doesn't start, and says which.
    #[must_use]
    pub fn requires<S: Into<String>>(mut self, modules: impl IntoIterator<Item = S>) -> Self {
        self.requires.extend(modules.into_iter().map(Into::into));
        self
    }

    /// Set the crate whose `#[singleton]` and `#[bind]` services, `#[listener]` functions,
    /// `#[command]` functions, schedules, config sections and `#[seeder]` functions belong to the
    /// module. [`module!`](crate::module!) sets it.
    #[must_use]
    pub fn crate_name(mut self, crate_name: impl Into<String>) -> Self {
        self.crate_name = Some(crate_name.into());
        self
    }

    /// Set the module's directory: the crate's directory on the machine that built the
    /// application. [`module!`](crate::module!) sets it, and `module_path` returns it.
    #[must_use]
    pub fn path(mut self, path: impl Into<PathBuf>) -> Self {
        self.path = Some(path.into());
        self
    }

    /// Set the module's version. [`module!`](crate::module!) sets the crate's.
    #[must_use]
    pub fn version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    /// Set config sections that aren't derived, such as one of the framework's. Derived sections in
    /// the module's crate are read from the environment without this.
    #[must_use]
    pub fn config(mut self, configure: impl Fn(&mut Config, &Env) + Send + Sync + 'static) -> Self {
        self.config.push(Arc::new(configure));
        self
    }

    /// Add a route file whose routes run in the `web` middleware group, under the module's
    /// [prefix](Self::prefix).
    #[must_use]
    pub fn web(mut self, routes: impl Fn(&mut Router) + Send + Sync + 'static) -> Self {
        self.web.push(Arc::new(routes));
        self
    }

    /// Add a route file whose routes run in the `api` middleware group, under `/api` and the
    /// module's [prefix](Self::prefix).
    #[must_use]
    pub fn api(mut self, routes: impl Fn(&mut Router) + Send + Sync + 'static) -> Self {
        self.api.push(Arc::new(routes));
        self
    }

    /// Put the module's routes under a prefix, such as `/blog`.
    #[must_use]
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }

    /// Run middleware on every route of the module, after the `web` or `api` group's.
    #[must_use]
    pub fn middleware(mut self, middleware: impl IntoMiddleware) -> Self {
        self.middleware
            .get_or_insert_with(MiddlewareGroup::new)
            .append(middleware);
        self
    }

    /// Set where the module's views are, usually `laravel::embed!("resources/views")`. They're
    /// named after the alias, as in `view("blog::index", ..)`, and the application overrides one
    /// with a file in `resources/views/vendor/blog/`.
    #[must_use]
    pub fn views(mut self, views: impl Into<ViewSource>) -> Self {
        self.views = Some(views.into());
        self
    }

    /// Set where the module's translations are, usually `laravel::embed!("lang")`, with a JSON
    /// file for each group in a directory for each locale, such as `lang/en/messages.json`.
    #[must_use]
    pub fn translations(mut self, translations: impl Into<LangSource>) -> Self {
        self.translations = Some(translations.into());
        self
    }

    /// Serve the module's public files, usually `laravel::embed!("public")`, under
    /// `/vendor/<alias>/`.
    #[must_use]
    pub const fn assets(mut self, assets: Embedded) -> Self {
        self.assets = Some(assets);
        self
    }

    /// Add the module's migrations, built with `laravel::db::migrations!`. `migrate` runs them with
    /// the application's while the module is enabled, and `module:migrate` runs them alone.
    #[must_use]
    pub fn migrations(mut self, migrations: Migrations) -> Self {
        self.migrations.add(migrations);
        self
    }

    /// Register what undoes one of the module's migrations, for `module:migrate-rollback`,
    /// `module:migrate-reset` and `module:migrate-refresh`. Laravel's migrations only run forward,
    /// so a module that registers no rollbacks can't be rolled back. See
    /// [`rollback!`](crate::rollback!).
    #[must_use]
    pub fn rollback(mut self, migration: impl Into<String>, rollback: Rollback) -> Self {
        self.rollbacks.insert(migration.into(), rollback);
        self
    }

    /// Name the seeder that `module:seed` runs. It's the module's name in snake case unless you
    /// name another, so `module:seed Blog` runs the `#[seeder]` function `blog`.
    #[must_use]
    pub fn seeder(mut self, seeder: impl Into<String>) -> Self {
        self.seeder = Some(seeder.into());
        self
    }

    /// Add a service provider that runs while the module is enabled. Its hooks run with the
    /// module's, after the providers of modules with a lower priority.
    #[must_use]
    pub fn provider<P: ServiceProvider>(mut self, provider: P) -> Self {
        self.providers.push(Arc::new(provider));
        self
    }

    /// The module's name, such as `Blog`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The name of the seeder `module:seed` runs.
    pub(crate) fn seeder_name(&self) -> String {
        self.seeder.clone().unwrap_or_else(|| self.name.snake())
    }

    /// The names of the module's migrations, in the order they run.
    pub(crate) fn migration_names(&self) -> Vec<&'static str> {
        self.migrations.by_name().into_keys().collect()
    }

    pub(crate) const fn migration_set(&self) -> &Migrations {
        &self.migrations
    }

    pub(crate) fn rollback_for(&self, migration: &str) -> Option<Rollback> {
        self.rollbacks.get(migration).copied()
    }

    pub(crate) fn translation_source(&self) -> Option<&LangSource> {
        self.translations.as_ref()
    }

    /// Set the module's config sections: its derived ones, its own config hooks, and its
    /// providers'.
    pub(crate) fn configure(&self, config: &mut Config, env: &Env) {
        if let Some(crate_name) = &self.crate_name {
            config.discover(crate_name, env);
        }
        for configure in &self.config {
            configure(config, env);
        }
        for provider in &self.providers {
            provider.config(config, env);
        }
    }

    /// Register everything the module adds to the application.
    pub(crate) fn register(self: &Arc<Self>, app: &mut Registrar) {
        if let Some(crate_name) = &self.crate_name {
            app.discover(crate_name);
        }

        for routes in &self.web {
            let module = Arc::clone(self);
            let routes = Arc::clone(routes);
            app.routing()
                .web(move |route| module.group(route, |route| routes(route)));
        }
        for routes in &self.api {
            let module = Arc::clone(self);
            let routes = Arc::clone(routes);
            app.routing()
                .api(move |route| module.group(route, |route| routes(route)));
        }

        if let Some(views) = &self.views {
            app.views().namespace(&self.alias, views.clone());
        }
        if let Some(assets) = self.assets {
            app.routing().assets(&self.alias, assets);
        }
        app.migrations().add(self.migrations.clone());

        for provider in &self.providers {
            provider.register(app);
        }
    }

    /// Boot the module's providers.
    pub(crate) async fn boot(&self, app: &Container) -> laravel::Result<()> {
        for provider in &self.providers {
            provider.boot(app).await?;
        }
        Ok(())
    }

    /// Run a route file under the module's prefix and middleware.
    fn group(&self, route: &mut Router, routes: impl FnOnce(&mut Router)) {
        match (&self.prefix, &self.middleware) {
            (None, None) => routes(route),
            (Some(prefix), None) => route.prefix(prefix).group(routes),
            (None, Some(middleware)) => route.middleware(middleware.clone()).group(routes),
            (Some(prefix), Some(middleware)) => route
                .prefix(prefix)
                .middleware(middleware.clone())
                .group(routes),
        }
    }
}

impl fmt::Debug for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Module")
            .field("name", &self.name)
            .field("alias", &self.alias)
            .field("priority", &self.priority)
            .field("requires", &self.requires)
            .field("crate_name", &self.crate_name)
            .field("path", &self.path)
            .field("prefix", &self.prefix)
            .field("web", &self.web.len())
            .field("api", &self.api.len())
            .field("migrations", &self.migration_names())
            .field("providers", &self.providers.len())
            .finish_non_exhaustive()
    }
}

/// A [`ServiceProvider`] behind a pointer, so that a module can hold providers of any type.
pub(crate) trait DynProvider: Send + Sync + 'static {
    fn config(&self, config: &mut Config, env: &Env);

    fn register(&self, app: &mut Registrar);

    fn boot<'a>(
        &'a self,
        app: &'a Container,
    ) -> Pin<Box<dyn Future<Output = laravel::Result<()>> + Send + 'a>>;
}

impl<P: ServiceProvider> DynProvider for P {
    fn config(&self, config: &mut Config, env: &Env) {
        ServiceProvider::config(self, config, env);
    }

    fn register(&self, app: &mut Registrar) {
        ServiceProvider::register(self, app);
    }

    fn boot<'a>(
        &'a self,
        app: &'a Container,
    ) -> Pin<Box<dyn Future<Output = laravel::Result<()>> + Send + 'a>> {
        Box::pin(ServiceProvider::boot(self, app))
    }
}
