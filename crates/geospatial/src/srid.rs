//! Spatial reference identifiers.

use laravel::context::Context;

use crate::config::GeospatialConfig;

/// Well-known spatial reference identifiers (SRIDs), the PHP package's `Srid` enum.
///
/// An SRID is a `u32`, so any other one works as well, such as `27700` for the British National
/// Grid.
///
/// ```
/// use laravel_geospatial::prelude::*;
/// use laravel_geospatial::{Point, Srid};
///
/// let point = Point::new(51.5032973, -0.1217424).with_srid(Srid::WGS84);
///
/// assert_eq!(point.srid, 4326);
/// ```
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Srid;

impl Srid {
    /// [WGS 84](https://epsg.io/4326), latitude and longitude in degrees, as GPS gives them.
    pub const WGS84: u32 = 4326;

    /// [Web Mercator](https://epsg.io/3857), the projection of web maps, in meters.
    pub const WEB_MERCATOR: u32 = 3857;
}

/// The SRID a new geometry gets when nothing gives it one: `GEOSPATIAL_DEFAULT_SRID`, or what
/// [`GeospatialConfig`] says, and 0 outside an application or without the provider.
///
/// [`Point::new`](crate::Point::new), a collection of no members, and the WKT and GeoJSON
/// readers use it.
#[must_use]
pub fn default_srid() -> u32 {
    if Context::current().is_none() {
        return 0;
    }
    laravel::config()
        .get::<GeospatialConfig>()
        .map_or(0, |config| config.default_srid)
}
