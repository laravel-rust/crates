#![doc = include_str!("../README.md")]

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel_icons::IconsServiceProvider;

pub use laravel_icons::{IconSet, IconsConfig, Svg, svg};

/// The name of the Heroicons set in the icons configuration.
pub const SET: &str = "heroicons";

/// The prefix Heroicons are asked for by: `heroicon-o-arrow-left`.
pub const PREFIX: &str = "heroicon";

/// The Heroicons release the icons come from.
pub const HEROICONS_VERSION: &str = "2.2.0";

/// The Heroicons set as this package registers it.
///
/// Change it and add it again to give every Heroicon a class, an attribute, a fallback or
/// another prefix:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_heroicons::{HeroiconsServiceProvider, IconsConfig};
///
/// let app = Application::configure()
///     .with_providers(|providers| {
///         providers.add(HeroiconsServiceProvider);
///     })
///     .with_config(|config, _| {
///         config
///             .section_mut::<IconsConfig>()
///             .add(laravel_heroicons::set().class("size-6"));
///     });
/// # let _ = app;
/// ```
pub fn set() -> IconSet {
    IconSet::embedded(SET, PREFIX, laravel::embed!("resources/svg"))
}

/// Adds Heroicons to your application, and everything [`laravel_icons`] needs to render
/// them. An application that registers this provider doesn't need to register
/// [`IconsServiceProvider`] as well, though doing so does no harm.
///
/// ```no_run
/// use laravel::Application;
/// use laravel_heroicons::HeroiconsServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(HeroiconsServiceProvider);
/// });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct HeroiconsServiceProvider;

impl ServiceProvider for HeroiconsServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        IconsServiceProvider.config(config, env);

        IconsConfig::of(config).add(set());
    }

    fn register(&self, app: &mut Registrar) {
        IconsServiceProvider.register(app);
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        IconsServiceProvider.boot(app).await
    }
}
