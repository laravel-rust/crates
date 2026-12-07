//! Fake positions for model factories.

use laravel::model::Faker;

use crate::geometry::Point;
use crate::srid::Srid;

/// Mean radius of the earth, in meters, for [`FakeGeometry::point_near`].
const EARTH_RADIUS: f64 = 6_371_008.8;

/// Fake latitudes, longitudes and WGS 84 points for a factory's `Faker`.
///
/// Like the framework's own fake data, they repeat in a test, whose faker is seeded from its
/// name. The trait is in the [prelude](crate::prelude).
///
/// ```no_run
/// use laravel::model::{Faker, IntoCreate, create, factory, model};
/// use laravel_geospatial::Point;
/// use laravel_geospatial::prelude::*;
///
/// #[model]
/// pub struct Place {
///     pub id: i64,
///     pub name: String,
///     pub location: Point,
/// }
///
/// #[factory(Place)]
/// pub struct PlaceFactory;
///
/// impl PlaceFactory {
///     fn definition(fake: &mut Faker) -> impl IntoCreate<Place> {
///         create!(Place {
///             name: fake.city(),
///             location: fake.point(),
///         })
///     }
/// }
/// ```
pub trait FakeGeometry {
    /// A latitude, from -90 to 90 degrees.
    fn latitude(&mut self) -> f64;

    /// A longitude, from -180 to 180 degrees.
    fn longitude(&mut self) -> f64;

    /// A point anywhere on the earth, with SRID 4326 (WGS 84).
    fn point(&mut self) -> Point;

    /// A point at most `meters` from `center` on the earth's surface, with `center`'s SRID.
    /// `center` is a WGS 84 latitude and longitude.
    fn point_near(&mut self, center: &Point, meters: f64) -> Point;
}

impl FakeGeometry for Faker {
    fn latitude(&mut self) -> f64 {
        self.float(-90.0..=90.0)
    }

    fn longitude(&mut self) -> f64 {
        self.float(-180.0..=180.0)
    }

    fn point(&mut self) -> Point {
        Point {
            latitude: self.latitude(),
            longitude: self.longitude(),
            srid: Srid::WGS84,
        }
    }

    fn point_near(&mut self, center: &Point, meters: f64) -> Point {
        // A uniform position in the disc: the square root spreads the distances evenly by area.
        let distance = meters.max(0.0) * self.float(0.0..=1.0).sqrt() / EARTH_RADIUS;
        let bearing = self.float(0.0..std::f64::consts::TAU);
        let (latitude, longitude) = (center.latitude.to_radians(), center.longitude.to_radians());
        let to_latitude = (latitude.sin() * distance.cos()
            + latitude.cos() * distance.sin() * bearing.cos())
        .asin();
        let to_longitude = longitude
            + (bearing.sin() * distance.sin() * latitude.cos())
                .atan2(distance.cos() - latitude.sin() * to_latitude.sin());
        // Back into -180..=180 after crossing the antimeridian.
        let to_longitude = (to_longitude.to_degrees() + 540.0).rem_euclid(360.0) - 180.0;
        Point {
            latitude: to_latitude.to_degrees(),
            longitude: to_longitude,
            srid: center.srid,
        }
    }
}
