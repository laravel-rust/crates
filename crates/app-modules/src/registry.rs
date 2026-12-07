//! The application's modules: the list it compiles in ([`Modules`]), and the statuses and order
//! they start with ([`ModuleInfo`] and the functions that find them).

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use laravel::config::Config;

use crate::activator::{Activator, FileActivator};
use crate::module::Module;
use crate::names;
use crate::{Error, ModulesConfig};

type ActivatorFactory = Arc<dyn Fn(&Config) -> Arc<dyn Activator> + Send + Sync>;

/// The modules compiled into the application, and the activator that keeps their statuses.
///
/// The application builds its list in `src/modules.rs` with [`modules!`](crate::modules!) and
/// passes it to [`with_modules`](crate::WithModules::with_modules). `module:make` adds new modules
/// to that list.
///
/// ```
/// use laravel_app_modules::{MemoryActivator, Module, Modules};
///
/// let modules = Modules::new()
///     .with(Module::new("Blog"))
///     .with(Module::new("Shop").priority(-1))
///     .activator(MemoryActivator::all_enabled());
///
/// assert_eq!(modules.names(), ["Blog", "Shop"]);
/// ```
#[derive(Clone, Default)]
pub struct Modules {
    modules: Vec<Arc<Module>>,
    activator: Option<ActivatorFactory>,
}

impl Modules {
    /// An empty list.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a module to the list.
    #[must_use]
    pub fn with(mut self, module: Module) -> Self {
        self.modules.push(Arc::new(module));
        self
    }

    /// Keep statuses with this activator instead of the [`FileActivator`].
    #[must_use]
    pub fn activator(mut self, activator: impl Activator) -> Self {
        let activator: Arc<dyn Activator> = Arc::new(activator);
        self.activator = Some(Arc::new(move |_| Arc::clone(&activator)));
        self
    }

    /// Keep statuses with the activator this function builds from the configuration, as the
    /// application starts. Use it for an activator that needs a setting, such as the environment's
    /// name.
    #[must_use]
    pub fn activator_with<A: Activator>(
        mut self,
        activator: impl Fn(&Config) -> A + Send + Sync + 'static,
    ) -> Self {
        self.activator = Some(Arc::new(move |config| {
            Arc::new(activator(config)) as Arc<dyn Activator>
        }));
        self
    }

    /// The names of the modules, in the order of the list.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.modules.iter().map(|module| module.name()).collect()
    }

    pub(crate) fn make_activator(&self, config: &Config) -> Arc<dyn Activator> {
        match &self.activator {
            Some(factory) => factory(config),
            None => Arc::new(FileActivator::new(
                config.section::<ModulesConfig>().statuses_file.clone(),
            )),
        }
    }

    pub(crate) fn list(&self) -> &[Arc<Module>] {
        &self.modules
    }
}

impl fmt::Debug for Modules {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Modules")
            .field("modules", &self.names())
            .field("activator", &self.activator.is_some())
            .finish()
    }
}

/// A module the application knows, and whether it runs.
///
/// [`find`](crate::find), [`all`](crate::all), [`enabled`](crate::enabled) and
/// [`disabled`](crate::disabled) return these. The status is the one the application started
/// with: a module enabled or disabled since then changes at the next start.
#[derive(Clone)]
pub struct ModuleInfo {
    module: Arc<Module>,
    enabled: bool,
}

impl ModuleInfo {
    /// The module's name, such as `Blog`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.module.name
    }

    /// The namespace of the module's views, translations and assets, such as `blog`.
    #[must_use]
    pub fn alias(&self) -> &str {
        &self.module.alias
    }

    /// The module's description.
    #[must_use]
    pub fn description(&self) -> &str {
        &self.module.description
    }

    /// The module's keywords.
    #[must_use]
    pub fn keywords(&self) -> &[String] {
        &self.module.keywords
    }

    /// The module's priority. Lower numbers register first.
    #[must_use]
    pub fn priority(&self) -> i64 {
        self.module.priority
    }

    /// The modules this one requires.
    #[must_use]
    pub fn requires(&self) -> &[String] {
        &self.module.requires
    }

    /// The module's crate, whose services, listeners, commands and seeders belong to it.
    #[must_use]
    pub fn crate_name(&self) -> Option<&str> {
        self.module.crate_name.as_deref()
    }

    /// The module's directory, on the machine that built the application.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.module.path.as_deref()
    }

    /// The module's version.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        self.module.version.as_deref()
    }

    /// Whether the module runs: it's enabled, and every module it requires runs.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// The names of the module's migrations, in the order they run.
    #[must_use]
    pub fn migrations(&self) -> Vec<&'static str> {
        self.module.migration_names()
    }

    /// The name of a view of the module, such as `blog::index` for `index`.
    #[must_use]
    pub fn view(&self, name: &str) -> String {
        format!("{}::{name}", self.module.alias)
    }

    /// The URL of one of the module's public files, as `vendor_asset` makes it.
    ///
    /// # Panics
    ///
    /// Panics outside an application context.
    #[must_use]
    pub fn asset(&self, path: &str) -> String {
        laravel::url::vendor_asset(&self.module.alias, path)
    }

    pub(crate) const fn module(&self) -> &Arc<Module> {
        &self.module
    }
}

impl fmt::Debug for ModuleInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModuleInfo")
            .field("name", &self.name())
            .field("enabled", &self.enabled)
            .field("priority", &self.priority())
            .finish_non_exhaustive()
    }
}

/// The modules in the order they register, with their statuses, worked out as the application
/// starts. The provider keeps it in the configuration.
#[derive(Clone)]
pub(crate) struct Registry {
    inner: Arc<Inner>,
}

struct Inner {
    modules: Vec<ModuleInfo>,
    activator: Arc<dyn Activator>,
    /// Problems that stop the application from starting.
    problems: Vec<String>,
    /// Modules that are enabled but don't run, because a module they require doesn't.
    unmet: Vec<String>,
}

impl Registry {
    /// Read the statuses, order the modules, and check their names and requirements.
    pub fn resolve(modules: &Modules, activator: Arc<dyn Activator>) -> Self {
        let mut problems = Vec::new();
        let statuses = match activator.statuses() {
            Ok(statuses) => Some(statuses),
            Err(error) => {
                problems.push(error.to_string());
                None
            }
        };

        let mut list: Vec<ModuleInfo> = modules
            .list()
            .iter()
            .map(|module| ModuleInfo {
                enabled: statuses.as_ref().is_some_and(|statuses| {
                    statuses
                        .get(&module.name)
                        .unwrap_or_else(|| activator.default_status())
                }),
                module: Arc::clone(module),
            })
            .collect();
        list.sort_by_key(ModuleInfo::priority);

        for (index, info) in list.iter().enumerate() {
            let clash = list[..index].iter().find(|earlier| {
                earlier.name().eq_ignore_ascii_case(info.name())
                    || earlier.alias().eq_ignore_ascii_case(info.alias())
            });
            if clash.is_some() {
                problems.push(Error::Duplicate(info.name().to_owned()).to_string());
            }
        }

        let unmet = unmet_requirements(&mut list);

        Self {
            inner: Arc::new(Inner {
                modules: list,
                activator,
                problems,
                unmet,
            }),
        }
    }

    /// Every module, in the order they register.
    pub fn all(&self) -> &[ModuleInfo] {
        &self.inner.modules
    }

    /// The modules that run, in the order they register.
    pub fn running(&self) -> impl Iterator<Item = &ModuleInfo> {
        self.inner.modules.iter().filter(|info| info.enabled)
    }

    /// The module that `name` names: its name in any case, in studly case, or its crate's name.
    pub fn find(&self, name: &str) -> Option<&ModuleInfo> {
        self.inner
            .modules
            .iter()
            .find(|info| names::matches(name, info.name(), info.crate_name()))
    }

    pub fn activator(&self) -> &Arc<dyn Activator> {
        &self.inner.activator
    }

    /// Fail when the application can't start with these modules. Unmet requirements don't stop
    /// the commands that fix them.
    pub fn check(&self, fixing_statuses: bool) -> Result<(), Error> {
        if !self.inner.problems.is_empty() {
            return Err(Error::Startup(self.inner.problems.join("\n")));
        }
        if !self.inner.unmet.is_empty() && !fixing_statuses {
            return Err(Error::Requirements(self.inner.unmet.join("\n")));
        }
        Ok(())
    }

    /// The requirement problems, one per module that doesn't run because of them.
    pub fn unmet(&self) -> &[String] {
        &self.inner.unmet
    }
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registry")
            .field("modules", &self.inner.modules)
            .field("unmet", &self.inner.unmet)
            .finish_non_exhaustive()
    }
}

/// Stop every enabled module whose requirements don't run, until none is left, and say why each
/// stopped.
fn unmet_requirements(list: &mut [ModuleInfo]) -> Vec<String> {
    let mut messages = Vec::new();
    loop {
        let mut stopped = None;
        'modules: for (index, info) in list.iter().enumerate() {
            if !info.enabled {
                continue;
            }
            for required in info.requires() {
                let found = list
                    .iter()
                    .find(|other| names::matches(required, other.name(), other.crate_name()));
                let problem = match found {
                    None => Some(format!(
                        "Module [{}] requires [{required}], which does not exist. Add it to the application, or disable {} with `module:disable {}`.",
                        info.name(),
                        info.name(),
                        info.name()
                    )),
                    Some(other) if !other.enabled => Some(format!(
                        "Module [{}] requires [{}], which is disabled. Enable it with `module:enable {}`, or disable {} with `module:disable {}`.",
                        info.name(),
                        other.name(),
                        other.name(),
                        info.name(),
                        info.name()
                    )),
                    Some(_) => None,
                };
                if let Some(problem) = problem {
                    stopped = Some((index, problem));
                    break 'modules;
                }
            }
        }

        match stopped {
            Some((index, problem)) => {
                list[index].enabled = false;
                messages.push(problem);
            }
            None => return messages,
        }
    }
}

/// The registry the application started with, or `None` without the provider.
pub(crate) fn current() -> Option<Registry> {
    laravel::context::Context::current()?;
    laravel::config().get::<Registry>().cloned()
}

/// Every module compiled into the application, in the order they register.
///
/// Inside an application context, as in a handler, a command or a job. Elsewhere, and without the
/// provider, the list is empty.
#[must_use]
pub fn all() -> Vec<ModuleInfo> {
    current()
        .map(|registry| registry.all().to_vec())
        .unwrap_or_default()
}

/// The modules that run, in the order they register.
#[must_use]
pub fn enabled() -> Vec<ModuleInfo> {
    all().into_iter().filter(ModuleInfo::is_enabled).collect()
}

/// The modules that don't run.
#[must_use]
pub fn disabled() -> Vec<ModuleInfo> {
    all()
        .into_iter()
        .filter(|info| !info.is_enabled())
        .collect()
}

/// The module that `name` names, in any case: `blog`, `Blog` and `BLOG` all find `Blog`, and
/// `blog-post` finds `BlogPost`.
#[must_use]
pub fn find(name: &str) -> Option<ModuleInfo> {
    current().and_then(|registry| registry.find(name).cloned())
}

/// Whether the module runs. An unknown module doesn't.
#[must_use]
pub fn is_enabled(name: &str) -> bool {
    find(name).is_some_and(|info| info.is_enabled())
}

/// The module's directory, on the machine that built the application, as `module_path('Blog')`
/// returns it in PHP. Join a path to it for a file inside: `module_path("Blog")?.join("lang")`.
///
/// # Errors
///
/// Fails when no module has the name, or when the module was made without
/// [`module!`](crate::module!) and doesn't know its directory.
pub fn module_path(name: &str) -> Result<PathBuf, Error> {
    let info = find(name).ok_or_else(|| Error::NotFound(name.to_owned()))?;
    info.path().map(Path::to_path_buf).ok_or_else(|| {
        Error::Scaffold(format!(
            "Module [{}] doesn't know its directory. Make it with `laravel_app_modules::module!`.",
            info.name()
        ))
    })
}

/// The URL of a module's public file, such as `module_asset("Blog", "css/app.css")` for
/// `/vendor/blog/css/app.css?id=..`, which `vendor_asset` makes with the module's alias.
///
/// # Panics
///
/// Panics outside an application context.
#[must_use]
pub fn module_asset(name: &str, path: &str) -> String {
    let alias = find(name).map_or_else(|| name.to_lowercase(), |info| info.alias().to_owned());
    laravel::url::vendor_asset(&alias, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemoryActivator;

    fn registry(modules: Modules, statuses: &[(&str, bool)]) -> Registry {
        Registry::resolve(
            &modules,
            Arc::new(MemoryActivator::new(statuses.iter().copied())),
        )
    }

    fn running(registry: &Registry) -> Vec<&str> {
        registry.running().map(ModuleInfo::name).collect()
    }

    #[test]
    fn enabled_modules_run_in_priority_order_and_ties_keep_the_list_order() {
        let modules = Modules::new()
            .with(Module::new("Blog").priority(10))
            .with(Module::new("Shop"))
            .with(Module::new("Forum").priority(-5))
            .with(Module::new("Wiki"))
            .with(Module::new("Chat").priority(10));
        let registry = registry(
            modules,
            &[
                ("Blog", true),
                ("shop", true),
                ("Forum", true),
                ("Wiki", false),
                ("Chat", true),
            ],
        );

        assert_eq!(running(&registry), ["Forum", "Shop", "Blog", "Chat"]);
        assert_eq!(
            registry
                .all()
                .iter()
                .map(ModuleInfo::name)
                .collect::<Vec<_>>(),
            ["Forum", "Shop", "Wiki", "Blog", "Chat"]
        );
        assert!(registry.check(false).is_ok());
    }

    #[test]
    fn a_module_without_a_status_is_disabled() {
        let registry = registry(Modules::new().with(Module::new("Blog")), &[]);

        assert!(running(&registry).is_empty());
    }

    #[test]
    fn a_module_whose_requirement_is_disabled_doesnt_run_and_says_why() {
        let modules = Modules::new()
            .with(Module::new("Blog").requires(["Shop"]))
            .with(Module::new("Shop"))
            .with(Module::new("Forum").requires(["blog"]))
            .with(Module::new("Wiki").requires(["Payments"]));
        let registry = registry(
            modules,
            &[
                ("Blog", true),
                ("Shop", false),
                ("Forum", true),
                ("Wiki", true),
            ],
        );

        assert!(running(&registry).is_empty());
        assert_eq!(registry.unmet().len(), 3);
        let error = registry.check(false).unwrap_err().to_string();
        assert!(error.contains("Module [Blog] requires [Shop], which is disabled. Enable it with `module:enable Shop`"), "{error}");
        assert!(
            error.contains("Module [Forum] requires [Blog], which is disabled."),
            "{error}"
        );
        assert!(
            error.contains("Module [Wiki] requires [Payments], which does not exist."),
            "{error}"
        );
        assert!(registry.check(true).is_ok());
    }

    #[test]
    fn met_requirements_let_modules_run() {
        let modules = Modules::new()
            .with(Module::new("Blog").requires(["Shop"]))
            .with(Module::new("Shop"));
        let registry = registry(modules, &[("Blog", true), ("Shop", true)]);

        assert_eq!(running(&registry), ["Blog", "Shop"]);
        assert!(registry.unmet().is_empty());
    }

    #[test]
    fn two_modules_with_one_name_or_alias_stop_the_application() {
        let modules = Modules::new()
            .with(Module::new("Blog"))
            .with(Module::new("Journal").alias("blog"));
        let registry = registry(modules, &[]);

        let error = registry.check(true).unwrap_err().to_string();
        assert!(error.contains("Two modules are named [Journal]"), "{error}");
    }

    #[test]
    fn modules_are_found_by_any_form_of_their_name() {
        let modules = Modules::new()
            .with(Module::new("BlogPost").crate_name("blog_post"))
            .with(Module::new("Shop"));
        let registry = registry(modules, &[]);

        for name in ["BlogPost", "blogpost", "blog-post", "blog_post", "BLOGPOST"] {
            assert_eq!(
                registry.find(name).map(ModuleInfo::name),
                Some("BlogPost"),
                "{name}"
            );
        }
        assert!(registry.find("Forum").is_none());
    }
}
