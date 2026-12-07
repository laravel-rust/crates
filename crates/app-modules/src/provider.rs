use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::{ApplicationBuilder, ServiceProvider};

use crate::lang::Translator;
use crate::registry::Registry;
use crate::{Modules, ModulesConfig};

/// Registers the enabled modules, and the `module:*` commands.
///
/// [`with_modules`](WithModules::with_modules) adds it, with the seeders and authentication pages
/// that only an application can register. While the application starts, the provider:
///
/// 1. reads [`ModulesConfig`] from the environment and every module's status from the activator;
/// 2. orders the enabled modules by priority, and leaves out any whose required modules don't run;
/// 3. reads each enabled module's config sections;
/// 4. registers each enabled module's services, listeners, commands, schedules, routes, views,
///    translations, assets, migrations and providers;
/// 5. stops the application, at boot, when the statuses can't be read, two modules share a name,
///    or a module's requirements aren't met.
///
/// A disabled module registers nothing.
#[derive(Debug, Clone)]
pub struct ModulesServiceProvider {
    modules: Modules,
    /// The [`with_modules`](WithModules::with_modules) call that added the provider, if one did.
    call: Option<u64>,
}

impl ModulesServiceProvider {
    /// A provider for these modules.
    #[must_use]
    pub const fn new(modules: Modules) -> Self {
        Self {
            modules,
            call: None,
        }
    }

    /// Whether this provider's modules are the ones that run: those of the last `with_modules`
    /// call, which names itself in the environment.
    fn is_current(&self, env: &Env) -> bool {
        self.call
            .is_none_or(|call| env.get::<u64>(CALL_VARIABLE) == Some(call))
    }

    /// Whether this provider worked out the modules in the configuration.
    fn resolved(&self, config: &Config) -> bool {
        config.get::<Current>() == Some(&Current(self.call))
    }
}

/// The environment variable that names the last [`with_modules`](WithModules::with_modules) call,
/// so that a later call, such as one in `src/testing.rs` on top of `src/app.rs`, replaces an
/// earlier one.
const CALL_VARIABLE: &str = "LARAVEL_APP_MODULES_CALL";

/// Numbers the [`with_modules`](WithModules::with_modules) calls of the process.
static CALLS: AtomicU64 = AtomicU64::new(1);

/// The [`with_modules`](WithModules::with_modules) call whose modules run, kept in the
/// configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Current(Option<u64>);

impl ServiceProvider for ModulesServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        if !self.is_current(env) {
            return;
        }

        let settings = ModulesConfig::from_env(env, &config.app);
        config.set(settings);

        let activator = self.modules.make_activator(config);
        let registry = Registry::resolve(&self.modules, activator);

        let mut translator =
            Translator::new(config.app.base_path.join("lang")).reload_directories(config.app.debug);
        for info in registry.running() {
            let module = info.module();
            module.configure(config, env);
            if let Some(source) = module.translation_source() {
                translator = translator.namespace(info.alias(), source.clone());
            }
        }

        config.set(Arc::new(translator));
        config.set(registry);
        config.set(Current(self.call));
    }

    fn register(&self, app: &mut Registrar) {
        if !self.resolved(app.config()) {
            return;
        }

        app.discover(env!("CARGO_CRATE_NAME"));

        let registry = app.config().section::<Registry>().clone();
        for info in registry.running() {
            info.module().register(app);
        }

        #[cfg(feature = "minijinja")]
        crate::views::register(app, &registry);
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        if !self.resolved(app.config()) {
            return Ok(());
        }

        let registry = app.config().section::<Registry>().clone();
        registry.check(fixing_statuses())?;

        for info in registry.running() {
            info.module().boot(app).await?;
        }

        Ok(())
    }
}

/// Whether the process runs a command that changes or shows module statuses, which must work while
/// a module's requirements aren't met, so that you can fix them.
fn fixing_statuses() -> bool {
    std::env::args()
        .skip(1)
        .find(|argument| !argument.starts_with('-'))
        .is_some_and(|command| is_status_command(&command))
}

pub(crate) fn is_status_command(command: &str) -> bool {
    command.starts_with("module:")
        && !command.starts_with("module:migrate")
        && command != "module:seed"
}

/// Adds modules to an application.
///
/// ```no_run
/// use laravel::Application;
/// use laravel::foundation::ApplicationBuilder;
/// use laravel_app_modules::WithModules;
///
/// # mod modules { pub fn modules() -> laravel_app_modules::Modules { laravel_app_modules::modules![] } }
/// pub fn configure() -> ApplicationBuilder {
///     Application::configure().with_modules(modules::modules())
/// }
/// ```
pub trait WithModules {
    /// Register the enabled modules with [`ModulesServiceProvider`], and their seeders and
    /// authentication pages, which a provider can't register.
    ///
    /// A later call replaces the modules of an earlier one, so `src/testing.rs` may call it on top
    /// of `src/app.rs` to test with other statuses.
    #[must_use]
    fn with_modules(self, modules: Modules) -> Self;
}

impl WithModules for ApplicationBuilder {
    fn with_modules(self, modules: Modules) -> Self {
        let call = CALLS.fetch_add(1, Ordering::Relaxed);

        self.with_env(CALL_VARIABLE, call.to_string())
            .with_providers(|providers| {
                providers.add(ModulesServiceProvider {
                    modules,
                    call: Some(call),
                });
            })
            .with_seeders(move |seeders, config| {
                for crate_name in running_crates(config, call) {
                    seeders.discover(&crate_name);
                }
            })
            .with_auth(move |auth, config| {
                for crate_name in running_crates(config, call) {
                    auth.discover(&crate_name);
                }
            })
    }
}

/// The crates of the modules that run, when `call` is the `with_modules` call they come from.
fn running_crates(config: &Config, call: u64) -> Vec<String> {
    if config.get::<Current>() != Some(&Current(Some(call))) {
        return Vec::new();
    }

    config.get::<Registry>().map_or_else(Vec::new, |registry| {
        registry
            .running()
            .filter_map(|info| info.crate_name().map(ToOwned::to_owned))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_commands_are_told_apart_from_database_commands() {
        for command in [
            "module:enable",
            "module:disable",
            "module:list",
            "module:make",
            "module:make-model",
            "module:delete",
        ] {
            assert!(is_status_command(command), "{command}");
        }
        for command in [
            "module:migrate",
            "module:migrate-refresh",
            "module:seed",
            "serve",
            "migrate",
            "queue:work",
        ] {
            assert!(!is_status_command(command), "{command}");
        }
    }
}
