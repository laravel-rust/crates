//! GeoJSON (RFC 7946): geometry objects, features and feature collections, and serde.
//!
//! The writer writes whole numbers without a fraction, `[180,0]` rather than `[180.0,0.0]`, as
//! PHP's `json_encode` does, and keeps `-0.0` as written so the sign survives a round trip.

use serde::de::Error as _;
use serde::ser::{Error as _, SerializeMap, SerializeSeq};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::error::Error;
use crate::geometry::{
    Geometry, GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon, Point,
    Polygon, Spatial, View, build,
};
use crate::srid::default_srid;

/// How deep collections may nest, so that hostile input can't exhaust the stack.
const MAX_DEPTH: usize = 64;

/// The largest whole number an `f64` holds exactly, 2^53.
const EXACT: f64 = 9_007_199_254_740_992.0;

/// A coordinate, written as PHP writes a float.
struct Number(f64);

impl Serialize for Number {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = self.0;
        if !value.is_finite() {
            return Err(S::Error::custom(format!(
                "the coordinate {value} isn't a finite number, which GeoJSON can't hold"
            )));
        }
        let whole = value.fract() == 0.0 && value.abs() < EXACT;
        if whole && !(value == 0.0 && value.is_sign_negative()) {
            // Exact: the value is a whole number below 2^53.
            #[allow(clippy::cast_possible_truncation)]
            return serializer.serialize_i64(value as i64);
        }
        serializer.serialize_f64(value)
    }
}

struct Position<'a>(&'a Point);

impl Serialize for Position<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(2))?;
        seq.serialize_element(&Number(self.0.longitude))?;
        seq.serialize_element(&Number(self.0.latitude))?;
        seq.end()
    }
}

struct Positions<'a>(&'a [Point]);

impl Serialize for Positions<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(Position))
    }
}

struct Rings<'a>(&'a Polygon);

impl Serialize for Rings<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.rings().iter().map(|ring| Positions(ring.points())))
    }
}

/// The `coordinates` of a geometry, or of each geometry of a collection.
struct Coordinates<'a>(View<'a>);

impl Serialize for Coordinates<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            View::Point(point) => Position(point).serialize(serializer),
            View::LineString(line) => Positions(line.points()).serialize(serializer),
            View::MultiPoint(points) => Positions(points.points()).serialize(serializer),
            View::Polygon(polygon) => Rings(polygon).serialize(serializer),
            View::MultiLineString(lines) => serializer.collect_seq(
                lines
                    .line_strings()
                    .iter()
                    .map(|line| Positions(line.points())),
            ),
            View::MultiPolygon(polygons) => {
                serializer.collect_seq(polygons.polygons().iter().map(Rings))
            }
            View::GeometryCollection(collection) => serializer.collect_seq(
                collection
                    .geometries()
                    .iter()
                    .map(|member| Coordinates(View::of(member))),
            ),
        }
    }
}

/// A GeoJSON geometry object, `type` first.
pub(crate) struct Object<'a>(pub(crate) View<'a>);

impl Serialize for Object<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry("type", self.0.geometry_type().name())?;
        match self.0 {
            View::GeometryCollection(collection) => {
                let members: Vec<Object<'_>> = collection
                    .geometries()
                    .iter()
                    .map(|member| Object(View::of(member)))
                    .collect();
                map.serialize_entry("geometries", &members)?;
            }
            view => map.serialize_entry("coordinates", &Coordinates(view))?,
        }
        map.end()
    }
}

struct Feature<'a>(View<'a>);

impl Serialize for Feature<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry("type", "Feature")?;
        map.serialize_entry("properties", &serde_json::Map::new())?;
        map.serialize_entry("geometry", &Object(self.0))?;
        map.end()
    }
}

struct FeatureCollection<'a>(View<'a>);

impl Serialize for FeatureCollection<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let features: Vec<Feature<'_>> = match self.0 {
            View::GeometryCollection(collection) => collection
                .geometries()
                .iter()
                .map(|member| Feature(View::of(member)))
                .collect(),
            view => vec![Feature(view)],
        };
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry("type", "FeatureCollection")?;
        map.serialize_entry("features", &features)?;
        map.end()
    }
}

fn written<T: Serialize>(value: &T) -> String {
    match serde_json::to_string(value) {
        Ok(json) => json,
        Err(error) => panic!("laravel-geospatial can't write the geometry as GeoJSON: {error}"),
    }
}

pub(crate) fn to_string(view: View<'_>) -> String {
    written(&Object(view))
}

pub(crate) fn to_value(view: View<'_>) -> Value {
    match serde_json::to_value(Object(view)) {
        Ok(value) => value,
        Err(error) => panic!("laravel-geospatial can't write the geometry as GeoJSON: {error}"),
    }
}

pub(crate) fn feature_collection(view: View<'_>) -> String {
    written(&FeatureCollection(view))
}

pub(crate) fn coordinates(view: View<'_>) -> Value {
    match serde_json::to_value(Coordinates(view)) {
        Ok(value) => value,
        Err(error) => panic!("laravel-geospatial can't write the geometry's coordinates: {error}"),
    }
}

macro_rules! serde_impls {
    ($($type:ty),+) => { $(
        /// Serializes as a GeoJSON geometry object, as the PHP package's `jsonSerialize` does,
        /// so a model's geometry column is GeoJSON in a JSON response.
        impl Serialize for $type {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                Object(crate::geometry::sealed::Sealed::view(self)).serialize(serializer)
            }
        }

        /// Deserializes from a GeoJSON geometry, feature or feature collection, with the
        /// default SRID.
        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = Value::deserialize(deserializer)?;
                <$type as Spatial>::from_geometry(read(&value, default_srid()).map_err(D::Error::custom)?)
                    .map_err(D::Error::custom)
            }
        }
    )+ };
}

serde_impls!(
    Point,
    LineString,
    Polygon,
    MultiPoint,
    MultiLineString,
    MultiPolygon,
    GeometryCollection,
    Geometry
);

/// Reads a GeoJSON geometry, feature or feature collection, giving every geometry `srid`.
pub(crate) fn read(value: &Value, srid: u32) -> Result<Geometry, Error> {
    object(value, "", srid, 0)
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

fn object(value: &Value, path: &str, srid: u32, depth: usize) -> Result<Geometry, Error> {
    if depth > MAX_DEPTH {
        return Err(Error::geo_json(
            path,
            format!("geometry collections nest more than {MAX_DEPTH} levels deep"),
        ));
    }
    let Value::Object(members) = value else {
        return Err(Error::geo_json(
            path,
            format!("expected a GeoJSON object, found {}", kind_of(value)),
        ));
    };
    let kind = match members.get("type") {
        Some(Value::String(kind)) => kind.as_str(),
        Some(other) => {
            return Err(Error::geo_json(
                &join(path, "type"),
                format!("expected the type as a string, found {}", kind_of(other)),
            ));
        }
        None => {
            return Err(Error::geo_json(
                path,
                "expected a `type` member, such as \"Point\" or \"Feature\"",
            ));
        }
    };
    let coordinates = || {
        let at = join(path, "coordinates");
        members
            .get("coordinates")
            .map(|coordinates| (coordinates, at.clone()))
            .ok_or_else(|| Error::geo_json(path, format!("a {kind} needs a `coordinates` member")))
    };
    Ok(match kind {
        "Point" => {
            let (value, at) = coordinates()?;
            Geometry::Point(position(value, &at, srid)?)
        }
        "LineString" => {
            let (value, at) = coordinates()?;
            Geometry::LineString(build::line_string(positions(value, &at, srid)?, srid)?)
        }
        "Polygon" => {
            let (value, at) = coordinates()?;
            Geometry::Polygon(polygon(value, &at, srid)?)
        }
        "MultiPoint" => {
            let (value, at) = coordinates()?;
            Geometry::MultiPoint(build::multi_point(positions(value, &at, srid)?, srid)?)
        }
        "MultiLineString" => {
            let (value, at) = coordinates()?;
            let lines = array(value, &at)?
                .iter()
                .enumerate()
                .map(|(index, line)| {
                    build::line_string(positions(line, &format!("{at}[{index}]"), srid)?, srid)
                })
                .collect::<Result<Vec<_>, Error>>()?;
            Geometry::MultiLineString(build::multi_line_string(lines, srid)?)
        }
        "MultiPolygon" => {
            let (value, at) = coordinates()?;
            let polygons = array(value, &at)?
                .iter()
                .enumerate()
                .map(|(index, rings)| polygon(rings, &format!("{at}[{index}]"), srid))
                .collect::<Result<Vec<_>, Error>>()?;
            Geometry::MultiPolygon(build::multi_polygon(polygons, srid)?)
        }
        "GeometryCollection" => {
            let at = join(path, "geometries");
            let members = members.get("geometries").ok_or_else(|| {
                Error::geo_json(path, "a GeometryCollection needs a `geometries` member")
            })?;
            let geometries = array(members, &at)?
                .iter()
                .enumerate()
                .map(|(index, member)| object(member, &format!("{at}[{index}]"), srid, depth + 1))
                .collect::<Result<Vec<_>, Error>>()?;
            Geometry::GeometryCollection(build::collection(geometries, srid))
        }
        "Feature" => feature(
            members.get("geometry"),
            &join(path, "geometry"),
            srid,
            depth,
        )?,
        "FeatureCollection" => {
            let at = join(path, "features");
            let features = members.get("features").ok_or_else(|| {
                Error::geo_json(path, "a FeatureCollection needs a `features` member")
            })?;
            let geometries = array(features, &at)?
                .iter()
                .enumerate()
                .map(|(index, feature)| {
                    let at = format!("{at}[{index}]");
                    match feature {
                        Value::Object(members)
                            if members.get("type").and_then(Value::as_str) == Some("Feature") =>
                        {
                            self::feature(
                                members.get("geometry"),
                                &join(&at, "geometry"),
                                srid,
                                depth + 1,
                            )
                        }
                        _ => Err(Error::geo_json(&at, "expected a Feature")),
                    }
                })
                .collect::<Result<Vec<_>, Error>>()?;
            Geometry::GeometryCollection(build::collection(geometries, srid))
        }
        other => {
            return Err(Error::geo_json(
                &join(path, "type"),
                format!(
                    "\"{other}\" isn't a GeoJSON type; expected one of Point, LineString, Polygon, MultiPoint, MultiLineString, MultiPolygon, GeometryCollection, Feature or FeatureCollection"
                ),
            ));
        }
    })
}

fn feature(
    geometry: Option<&Value>,
    path: &str,
    srid: u32,
    depth: usize,
) -> Result<Geometry, Error> {
    match geometry {
        None | Some(Value::Null) => Err(Error::geo_json(path, "the feature has no geometry")),
        Some(geometry) => object(geometry, path, srid, depth + 1),
    }
}

fn array<'a>(value: &'a Value, path: &str) -> Result<&'a [Value], Error> {
    match value {
        Value::Array(items) => Ok(items),
        other => Err(Error::geo_json(
            path,
            format!("expected an array, found {}", kind_of(other)),
        )),
    }
}

fn position(value: &Value, path: &str, srid: u32) -> Result<Point, Error> {
    let numbers = array(value, path)?;
    match numbers.len() {
        0 => return Err(Error::Empty("a GeoJSON position with no numbers")),
        1 => {
            return Err(Error::geo_json(
                path,
                "a position needs two numbers, longitude and latitude, found 1",
            ));
        }
        2 => {}
        count => {
            return Err(Error::Dimensions {
                source_format: "the GeoJSON",
                dimensions: if count == 3 { "Z" } else { "ZM" },
            });
        }
    }
    let number = |index: usize| {
        numbers[index].as_f64().ok_or_else(|| {
            Error::geo_json(
                &format!("{path}[{index}]"),
                format!("expected a number, found {}", kind_of(&numbers[index])),
            )
        })
    };
    Ok(Point {
        longitude: number(0)?,
        latitude: number(1)?,
        srid,
    })
}

fn positions(value: &Value, path: &str, srid: u32) -> Result<Vec<Point>, Error> {
    array(value, path)?
        .iter()
        .enumerate()
        .map(|(index, item)| position(item, &format!("{path}[{index}]"), srid))
        .collect()
}

fn polygon(value: &Value, path: &str, srid: u32) -> Result<Polygon, Error> {
    let rings = array(value, path)?
        .iter()
        .enumerate()
        .map(|(index, ring)| {
            Ok(build::ring(
                positions(ring, &format!("{path}[{index}]"), srid)?,
                srid,
            ))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    build::polygon(rings, srid)
}
