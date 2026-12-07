#![doc = include_str!("../README.md")]

mod column;
mod config;
mod error;
mod faker;
mod geojson;
mod geometry;
mod internals;
mod provider;
mod query;
mod schema;
mod srid;
#[cfg(test)]
mod tests;
mod wkb;
mod wkt;

pub use config::GeospatialConfig;
pub use error::Error;
pub use faker::FakeGeometry;
pub use geometry::{
    Geometry, GeometryCollection, GeometryType, LineString, MultiLineString, MultiPoint,
    MultiPolygon, Point, Polygon, Spatial,
};
pub use provider::GeospatialServiceProvider;
pub use query::{Operand, SpatialColumns, SpatialQuery, SpatialValues, WithValue};
pub use schema::{ConnectionExt, SpatialColumn, SpatialSchema, Table, TableChange, TransactionExt};
pub use srid::{Srid, default_srid};

/// The traits that give geometries, queries, migrations and factories their spatial methods.
///
/// ```
/// use laravel_geospatial::prelude::*;
/// ```
pub mod prelude {
    pub use crate::Spatial;
    pub use crate::{
        ConnectionExt as _, FakeGeometry as _, SpatialColumns as _, SpatialQuery as _,
        SpatialValues as _, TransactionExt as _,
    };
}
