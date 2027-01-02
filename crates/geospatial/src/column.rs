//! Geometry columns: how a geometry binds as a query's value, and how a column decodes into one.
//!
//! Laravel Rust binds a value without knowing the database it goes to, and PostgreSQL and MySQL
//! store geometries in different bytes. So a geometry binds as bytes in the format of the
//! database of the current task's default connection:
//!
//! - PostgreSQL: EWKB, which PostGIS casts to `geometry` and `geography` by itself.
//! - MySQL and MariaDB: their own format, the SRID then WKB, which needs no conversion function
//!   and so no axis order either. On MySQL, SRID 4326 coordinates are checked against the
//!   ranges `ST_GeomFromText` checks. Laravel Rust sends the bytes as text, which a column and
//!   MySQL's functions take, while nearly all of MariaDB's spatial functions refuse it: SQL of
//!   the application's own writes `BINARY` before a bound geometry there.
//! - SQLite, which has no spatial types, and code outside an application: EWKB.
//!
//! Decoding reads whatever the row holds: PostGIS's EWKB, MySQL's format, WKB from
//! `ST_AsBinary`, hexadecimal text, or WKT from `ST_AsText`.

use std::borrow::Cow;

use laravel::context::Context;
use laravel::db::{Decode, Driver, Nullable, Row, Value};
use serde::Serialize;
use serde::ser::Error as _;

use crate::error::Error;
use crate::geometry::{
    Geometry, GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon, Point,
    Polygon, Spatial, View,
};
use crate::internals;
use crate::wkb::{self, Format};
use crate::wkt;

/// The database a geometry is written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Postgres,
    MySql,
    MariaDb,
    /// SQLite, or no database at all: EWKB.
    Other,
}

impl From<Driver> for Target {
    fn from(driver: Driver) -> Self {
        match driver {
            Driver::Postgres => Self::Postgres,
            Driver::MySql => Self::MySql,
            Driver::MariaDb => Self::MariaDb,
            Driver::Sqlite => Self::Other,
        }
    }
}

/// The database of the current task's default connection, which `db::using_connection`
/// changes. When it is SQLite, the database of the application's other connections, if they
/// agree on one.
pub(crate) fn target() -> Target {
    if Context::current().is_none() {
        return Target::Other;
    }
    let manager = laravel::db::manager();
    let default = manager.default_connection_name();
    match manager
        .default_connection()
        .map(|connection| connection.driver())
    {
        Ok(Driver::Sqlite) | Err(_) => {}
        Ok(driver) => return driver.into(),
    }
    let mut others = manager
        .connection_names()
        .into_iter()
        .filter(|name| *name != default)
        .filter_map(|name| manager.connection(&name).ok())
        .map(|connection| Target::from(connection.driver()))
        .filter(|target| *target != Target::Other);
    let Some(first) = others.next() else {
        return Target::Other;
    };
    others
        .try_fold(first, |agreed, target| match (agreed, target) {
            (agreed, target) if agreed == target => Some(agreed),
            // MySQL and MariaDB store the same format; MariaDB checks less.
            (Target::MySql | Target::MariaDb, Target::MySql | Target::MariaDb) => {
                Some(Target::MariaDb)
            }
            _ => None,
        })
        .unwrap_or(Target::Other)
}

/// The bytes of `view` for `target`.
pub(crate) fn encode(view: View<'_>, target: Target) -> Result<Vec<u8>, Error> {
    view.check_finite()?;
    Ok(match target {
        Target::MySql => {
            check_wgs84(view)?;
            wkb::write(view, Format::MySql)
        }
        Target::MariaDb => wkb::write(view, Format::MySql),
        Target::Postgres | Target::Other => wkb::write(view, Format::Ewkb),
    })
}

/// Fails on a latitude or longitude that MySQL's `ST_GeomFromText` refuses for SRID 4326, which
/// MySQL doesn't check on a value that arrives in its own format.
fn check_wgs84(view: View<'_>) -> Result<(), Error> {
    if view.srid() != crate::Srid::WGS84 {
        return Ok(());
    }
    let mut problem = None;
    view.for_each_point(&mut |point| {
        if problem.is_some() {
            return;
        }
        if !(-90.0..=90.0).contains(&point.latitude) {
            problem = Some(Error::OutOfRange {
                coordinate: "latitude",
                value: point.latitude,
                range: "-90 to 90",
            });
        } else if !(-180.0..=180.0).contains(&point.longitude) {
            problem = Some(Error::OutOfRange {
                coordinate: "longitude",
                value: point.longitude,
                range: "-180 to 180",
            });
        }
    });
    problem.map_or(Ok(()), Err)
}

/// A value that makes the query it's bound to fail with `error` when the query runs.
pub(crate) fn failing(error: &Error) -> Value<'static> {
    Value::json(Failing(error.to_string()))
}

struct Failing(String);

impl Serialize for Failing {
    fn serialize<S: serde::Serializer>(&self, _serializer: S) -> Result<S::Ok, S::Error> {
        Err(S::Error::custom(format!("laravel-geospatial: {}", self.0)))
    }
}

fn bind(view: View<'_>) -> Value<'static> {
    match encode(view, target()) {
        Ok(bytes) => Value::Binary(Some(Cow::Owned(bytes))),
        Err(error) => failing(&error),
    }
}

/// The geometry in a column, whatever form the database gave it in.
fn decode_geometry(row: &Row, index: usize) -> laravel::Result<Geometry> {
    let column = row.raw(index)?;
    let geometry = match column.type_name {
        // MySQL and MariaDB send a geometry column as they store it: the SRID, then WKB. PostGIS
        // sends EWKB for a column of the same name, so the row has to say whose it is.
        "geometry" if internals::is_mysql(row) => wkb::read_mysql(column.bytes),
        // PostGIS's `geometry` and `geography`, and whatever else arrives as bytes: a binary
        // column or SQLite's blob with WKB, or text with hexadecimal or WKT.
        _ => read(column.bytes),
    };
    Ok(geometry?)
}

/// Reads WKT or EWKT text, or any of the binary formats, as bytes or hexadecimal text.
fn read(bytes: &[u8]) -> Result<Geometry, Error> {
    let text = bytes.trim_ascii_start();
    let is_hex = text.iter().all(u8::is_ascii_hexdigit);
    if !is_hex
        && text.first().is_some_and(u8::is_ascii_alphabetic)
        && let Ok(text) = std::str::from_utf8(bytes)
    {
        return wkt::read(text);
    }
    wkb::read(bytes)
}

macro_rules! column {
    ($($type:ty),+) => { $(
        /// Binds as the bytes of the database of the current default connection.
        impl From<$type> for Value<'_> {
            fn from(geometry: $type) -> Self {
                bind(crate::geometry::sealed::Sealed::view(&geometry))
            }
        }

        impl From<&$type> for Value<'_> {
            fn from(geometry: &$type) -> Self {
                bind(crate::geometry::sealed::Sealed::view(geometry))
            }
        }

        impl From<&&$type> for Value<'_> {
            fn from(geometry: &&$type) -> Self {
                bind(crate::geometry::sealed::Sealed::view(*geometry))
            }
        }

        /// A missing geometry binds as a binary NULL.
        impl Nullable for $type {
            fn null() -> Value<'static> {
                Value::Binary(None)
            }
        }

        /// Reads a geometry column, or a column with WKB, hexadecimal or WKT, and fails when it
        /// holds another type.
        impl Decode for $type {
            fn decode(row: &Row, index: usize) -> laravel::Result<Self> {
                Ok(<$type as Spatial>::from_geometry(decode_geometry(row, index)?)?)
            }
        }
    )+ };
}

column!(
    Point,
    LineString,
    Polygon,
    MultiPoint,
    MultiLineString,
    MultiPolygon,
    GeometryCollection,
    Geometry
);
