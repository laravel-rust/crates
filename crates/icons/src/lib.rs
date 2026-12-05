#![doc = include_str!("../README.md")]

mod config;
mod error;
mod provider;
mod svg;
mod template;

pub use config::{DEFAULT_SET, IconSet, IconsConfig};
pub use error::Error;
pub use provider::IconsServiceProvider;
pub use svg::Svg;

/// Find an icon by its full name, such as `icon-camera` or `heroicon-o-arrow-left`.
///
/// The icon comes with the classes and attributes the configuration gives it. Add your own
/// and render it with [`Svg::to_html`]:
///
/// ```no_run
/// use laravel_icons::svg;
///
/// fn camera() -> laravel::Result<String> {
///     Ok(svg("icon-camera")?.class("w-6 h-6").to_html())
/// }
/// ```
///
/// In a template, call the `svg(...)` function instead.
///
/// # Errors
///
/// Returns an error when the name is invalid, when no set has the icon and there is no
/// fallback, or when the icon's file isn't an SVG.
pub fn svg(name: &str) -> Result<Svg, Error> {
    let config = laravel::config();
    let icons = config.get::<IconsConfig>().ok_or(Error::NotRegistered)?;

    icons.find(name, &config.app.base_path, config.app.debug)
}
