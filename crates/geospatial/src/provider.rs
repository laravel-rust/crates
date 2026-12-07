//! The service provider.

use laravel::config::{Config, Env};
use laravel::foundation::ServiceProvider;

use crate::config::GeospatialConfig;

/// Reads laravel-geospatial's configuration from the environment.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_geospatial::GeospatialServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(GeospatialServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// The geometry types, model columns, queries and migrations work without it. It adds the
/// [`GeospatialConfig`] section, whose `GEOSPATIAL_DEFAULT_SRID` gives new geometries an SRID
/// other than 0.
#[derive(Clone, Copy, Debug, Default)]
pub struct GeospatialServiceProvider;

impl ServiceProvider for GeospatialServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(GeospatialConfig::from_env(env));
    }
}
