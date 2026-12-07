#![doc = include_str!("../README.md")]

mod activator;
mod commands;
mod config;
mod error;
pub mod lang;
mod module;
mod names;
mod provider;
mod registry;
mod scaffold;
#[cfg(feature = "minijinja")]
mod views;

pub use activator::{Activator, FileActivator, MemoryActivator, Statuses};
pub use config::ModulesConfig;
pub use error::Error;
pub use module::{Module, Rollback, RollbackFuture};
pub use provider::{ModulesServiceProvider, WithModules};
pub use registry::{
    ModuleInfo, Modules, all, disabled, enabled, find, is_enabled, module_asset, module_path,
};

/// Start a module crate's [`Module`], with the crate's name, directory and version.
///
/// The name is the module's, such as `Blog`. The crate's name lets the application discover the
/// module's services, listeners, commands, config sections and seeders while it's enabled.
///
/// ```
/// use laravel_app_modules::Module;
///
/// pub fn module() -> Module {
///     laravel_app_modules::module!("Blog").priority(10)
/// }
///
/// assert_eq!(module().name(), "Blog");
/// ```
#[macro_export]
macro_rules! module {
    ($name:expr) => {
        $crate::Module::new($name)
            .crate_name(::core::env!("CARGO_CRATE_NAME"))
            .path(::core::env!("CARGO_MANIFEST_DIR"))
            .version(::core::env!("CARGO_PKG_VERSION"))
    };
}

/// List the module crates compiled into the application, each by its crate name, as
/// `src/modules.rs` does:
///
/// ```
/// # mod blog { pub fn module() -> laravel_app_modules::Module { laravel_app_modules::Module::new("Blog") } }
/// # mod shop { pub fn module() -> laravel_app_modules::Module { laravel_app_modules::Module::new("Shop") } }
/// pub fn modules() -> laravel_app_modules::Modules {
///     laravel_app_modules::modules![blog, shop]
/// }
/// # fn main() { assert_eq!(modules().names(), ["Blog", "Shop"]); }
/// ```
///
/// Each crate's `module()` function describes its module. `module:make` adds new modules to the
/// list, and `module:delete` removes them.
#[macro_export]
macro_rules! modules {
    ($($module:ident),* $(,)?) => {
        $crate::Modules::new()$(.with($module::module()))*
    };
}

/// Turn an async function that undoes a migration into a [`Rollback`] for
/// [`Module::rollback`].
///
/// ```
/// use laravel::db::AnyTransaction;
/// use laravel_app_modules::Module;
///
/// async fn drop_posts(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
///     tx.schema().drop("posts").await
/// }
///
/// let module = Module::new("Blog").rollback(
///     "2026_12_07_000001_create_posts_table",
///     laravel_app_modules::rollback!(drop_posts),
/// );
/// ```
#[macro_export]
macro_rules! rollback {
    ($function:path) => {{
        fn __rollback<'a, 'b>(
            tx: &'a mut ::laravel::db::AnyTransaction<'b>,
        ) -> $crate::RollbackFuture<'a> {
            ::std::boxed::Box::pin($function(tx))
        }
        __rollback as $crate::Rollback
    }};
}
