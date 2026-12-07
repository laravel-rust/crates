//! The `geospatial` configuration section.

use laravel::config::Env;

/// The configuration of laravel-geospatial, read from the environment by
/// [`GeospatialServiceProvider`](crate::GeospatialServiceProvider).
///
/// | Variable | Default | Field |
/// | --- | --- | --- |
/// | `GEOSPATIAL_DEFAULT_SRID` | `0` | `default_srid` |
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeospatialConfig {
    /// The SRID of a geometry that nothing gives one, such as `Point::new(..)` or a GeoJSON
    /// geometry. `4326` makes every such geometry a WGS 84 one.
    pub default_srid: u32,
}

impl GeospatialConfig {
    /// The configuration that the environment gives.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        Self {
            default_srid: env.get("GEOSPATIAL_DEFAULT_SRID").unwrap_or_default(),
        }
    }

    /// Sets the SRID of a geometry that nothing gives one.
    pub const fn default_srid(&mut self, srid: u32) -> &mut Self {
        self.default_srid = srid;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> Env {
        let mut env = Env::default();
        env.set(
            vars.iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        );
        env
    }

    #[test]
    fn nothing_set_gives_srid_zero() {
        assert_eq!(GeospatialConfig::from_env(&env(&[])).default_srid, 0);
    }

    #[test]
    fn the_default_srid_is_read() {
        let config = GeospatialConfig::from_env(&env(&[("GEOSPATIAL_DEFAULT_SRID", "4326")]));

        assert_eq!(config.default_srid, 4326);
    }
}
