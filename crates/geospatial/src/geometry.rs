//! The geometry types: a point, a line, a polygon, their multi-part forms, and a collection of
//! any of them, each with the SRID of its spatial reference system.

use std::fmt;
use std::ops::Index;

use crate::error::Error;
use crate::srid::default_srid;
use crate::{geojson, wkb, wkt};

/// The type of a geometry, as WKT, WKB and GeoJSON name it.
///
/// [`Geometry`] stands for any type, as in a migration's column that takes every geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GeometryType {
    /// Any geometry.
    Geometry,
    /// A [`Point`].
    Point,
    /// A [`LineString`].
    LineString,
    /// A [`Polygon`].
    Polygon,
    /// A [`MultiPoint`].
    MultiPoint,
    /// A [`MultiLineString`].
    MultiLineString,
    /// A [`MultiPolygon`].
    MultiPolygon,
    /// A [`GeometryCollection`].
    GeometryCollection,
}

impl GeometryType {
    /// The type's name, such as `LineString`, as GeoJSON writes it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Geometry => "Geometry",
            Self::Point => "Point",
            Self::LineString => "LineString",
            Self::Polygon => "Polygon",
            Self::MultiPoint => "MultiPoint",
            Self::MultiLineString => "MultiLineString",
            Self::MultiPolygon => "MultiPolygon",
            Self::GeometryCollection => "GeometryCollection",
        }
    }

    /// The type's number in WKB, 0 for any geometry.
    pub(crate) const fn code(self) -> u32 {
        match self {
            Self::Geometry => 0,
            Self::Point => 1,
            Self::LineString => 2,
            Self::Polygon => 3,
            Self::MultiPoint => 4,
            Self::MultiLineString => 5,
            Self::MultiPolygon => 6,
            Self::GeometryCollection => 7,
        }
    }

    /// The type whose WKB number is `code`.
    pub(crate) const fn from_code(code: u32) -> Option<Self> {
        Some(match code {
            1 => Self::Point,
            2 => Self::LineString,
            3 => Self::Polygon,
            4 => Self::MultiPoint,
            5 => Self::MultiLineString,
            6 => Self::MultiPolygon,
            7 => Self::GeometryCollection,
            _ => return None,
        })
    }

    /// The type's keyword in WKT, such as `LINESTRING`.
    pub(crate) const fn keyword(self) -> &'static str {
        match self {
            Self::Geometry => "GEOMETRY",
            Self::Point => "POINT",
            Self::LineString => "LINESTRING",
            Self::Polygon => "POLYGON",
            Self::MultiPoint => "MULTIPOINT",
            Self::MultiLineString => "MULTILINESTRING",
            Self::MultiPolygon => "MULTIPOLYGON",
            Self::GeometryCollection => "GEOMETRYCOLLECTION",
        }
    }
}

impl fmt::Display for GeometryType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// A position: a latitude and a longitude, or the y and x of a projected system.
///
/// The arguments of [`Point::new`] come in the PHP package's order, latitude first. WKT, WKB and
/// GeoJSON write the longitude first, as x.
///
/// ```
/// use laravel_geospatial::prelude::*;
/// use laravel_geospatial::{Point, Srid};
///
/// let london_eye = Point::new(51.5032973, -0.1217424).with_srid(Srid::WGS84);
///
/// assert_eq!(london_eye.latitude, 51.5032973);
/// assert_eq!(london_eye.to_wkt(), "POINT(-0.1217424 51.5032973)");
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// The latitude, which is the y coordinate.
    pub latitude: f64,
    /// The longitude, which is the x coordinate.
    pub longitude: f64,
    /// The identifier of the spatial reference system, such as 4326 for WGS 84, or 0 for none.
    pub srid: u32,
}

impl Point {
    /// A point at `latitude` and `longitude`, with the [default SRID](crate::default_srid).
    #[must_use]
    pub fn new(latitude: f64, longitude: f64) -> Self {
        Self {
            latitude,
            longitude,
            srid: default_srid(),
        }
    }

    /// The x coordinate, which is the longitude.
    #[must_use]
    pub const fn x(&self) -> f64 {
        self.longitude
    }

    /// The y coordinate, which is the latitude.
    #[must_use]
    pub const fn y(&self) -> f64 {
        self.latitude
    }

    /// Whether the point's coordinates are the same as `other`'s, whatever their SRIDs.
    pub(crate) fn same_position(&self, other: &Self) -> bool {
        self.latitude == other.latitude && self.longitude == other.longitude
    }
}

/// Fails unless a collection of `geometry` has at least `minimum` members.
fn at_least(
    geometry: GeometryType,
    minimum: usize,
    members: &'static str,
    found: usize,
) -> Result<(), Error> {
    if found < minimum {
        return Err(Error::TooFew {
            geometry: geometry.name(),
            minimum,
            members,
            found,
        });
    }
    Ok(())
}

/// The one SRID of a collection's members, the default SRID when it has none, or an error when
/// they differ.
fn shared_srid(geometry: GeometryType, srids: impl IntoIterator<Item = u32>) -> Result<u32, Error> {
    let mut srids = srids.into_iter();
    let Some(first) = srids.next() else {
        return Ok(default_srid());
    };
    match srids.find(|srid| *srid != first) {
        Some(second) => Err(Error::MixedSrids {
            geometry: geometry.name(),
            first,
            second,
        }),
        None => Ok(first),
    }
}

/// Fails unless `ring` of a polygon is closed and has at least four points.
fn check_ring(index: usize, ring: &LineString) -> Result<(), Error> {
    let points = &ring.points;
    if points.len() < 4 {
        return Err(Error::Ring {
            ring: index,
            problem: format!(
                "has {} points; a ring needs at least 4, with the first repeated as the last",
                points.len()
            ),
        });
    }
    let (first, last) = (&points[0], &points[points.len() - 1]);
    if !first.same_position(last) {
        return Err(Error::Ring {
            ring: index,
            problem: format!(
                "isn't closed: it starts at ({} {}) and ends at ({} {})",
                first.longitude, first.latitude, last.longitude, last.latitude
            ),
        });
    }
    Ok(())
}

/// Several points.
#[derive(Clone, Debug, PartialEq)]
pub struct MultiPoint {
    points: Vec<Point>,
    srid: u32,
}

impl MultiPoint {
    /// Points as one geometry, with their SRID.
    ///
    /// # Errors
    ///
    /// Fails without a point, or when the points have different SRIDs.
    pub fn new(points: impl IntoIterator<Item = Point>) -> Result<Self, Error> {
        let points: Vec<Point> = points.into_iter().collect();
        at_least(GeometryType::MultiPoint, 1, "point", points.len())?;
        let srid = shared_srid(
            GeometryType::MultiPoint,
            points.iter().map(|point| point.srid),
        )?;
        Ok(Self { points, srid })
    }

    /// The points.
    #[must_use]
    pub fn points(&self) -> &[Point] {
        &self.points
    }

    /// The points, taken out of the geometry.
    #[must_use]
    pub fn into_points(self) -> Vec<Point> {
        self.points
    }
}

/// A line through two or more points.
#[derive(Clone, Debug, PartialEq)]
pub struct LineString {
    points: Vec<Point>,
    srid: u32,
}

impl LineString {
    /// A line through `points`, with their SRID.
    ///
    /// # Errors
    ///
    /// Fails with fewer than two points, or when the points have different SRIDs.
    pub fn new(points: impl IntoIterator<Item = Point>) -> Result<Self, Error> {
        let points: Vec<Point> = points.into_iter().collect();
        at_least(GeometryType::LineString, 2, "points", points.len())?;
        let srid = shared_srid(
            GeometryType::LineString,
            points.iter().map(|point| point.srid),
        )?;
        Ok(Self { points, srid })
    }

    /// The points.
    #[must_use]
    pub fn points(&self) -> &[Point] {
        &self.points
    }

    /// The points, taken out of the geometry.
    #[must_use]
    pub fn into_points(self) -> Vec<Point> {
        self.points
    }

    /// Whether the line ends where it starts.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        match (self.points.first(), self.points.last()) {
            (Some(first), Some(last)) => first.same_position(last),
            _ => false,
        }
    }
}

/// Several lines.
#[derive(Clone, Debug, PartialEq)]
pub struct MultiLineString {
    line_strings: Vec<LineString>,
    srid: u32,
}

impl MultiLineString {
    /// Lines as one geometry, with their SRID.
    ///
    /// # Errors
    ///
    /// Fails without a line, or when the lines have different SRIDs.
    pub fn new(line_strings: impl IntoIterator<Item = LineString>) -> Result<Self, Error> {
        let line_strings: Vec<LineString> = line_strings.into_iter().collect();
        at_least(
            GeometryType::MultiLineString,
            1,
            "LineString",
            line_strings.len(),
        )?;
        let srid = shared_srid(
            GeometryType::MultiLineString,
            line_strings.iter().map(|line| line.srid),
        )?;
        Ok(Self { line_strings, srid })
    }

    /// The lines.
    #[must_use]
    pub fn line_strings(&self) -> &[LineString] {
        &self.line_strings
    }

    /// The lines, taken out of the geometry.
    #[must_use]
    pub fn into_line_strings(self) -> Vec<LineString> {
        self.line_strings
    }
}

/// An area: an outer ring, and inner rings for its holes.
///
/// Each ring is a [`LineString`] that ends where it starts, with at least four points.
#[derive(Clone, Debug, PartialEq)]
pub struct Polygon {
    rings: Vec<LineString>,
    srid: u32,
}

impl Polygon {
    /// The area within the first ring, without the areas within the others, with the rings' SRID.
    ///
    /// # Errors
    ///
    /// Fails without a ring, when a ring has fewer than four points or doesn't end where it
    /// starts, or when the rings have different SRIDs.
    pub fn new(rings: impl IntoIterator<Item = LineString>) -> Result<Self, Error> {
        let rings: Vec<LineString> = rings.into_iter().collect();
        at_least(GeometryType::Polygon, 1, "ring", rings.len())?;
        for (index, ring) in rings.iter().enumerate() {
            check_ring(index, ring)?;
        }
        let srid = shared_srid(GeometryType::Polygon, rings.iter().map(|ring| ring.srid))?;
        Ok(Self { rings, srid })
    }

    /// The rings: the outer ring first, then the holes.
    #[must_use]
    pub fn rings(&self) -> &[LineString] {
        &self.rings
    }

    /// The outer ring.
    #[must_use]
    pub fn exterior(&self) -> &LineString {
        &self.rings[0]
    }

    /// The rings of the holes.
    #[must_use]
    pub fn interiors(&self) -> &[LineString] {
        &self.rings[1..]
    }

    /// The rings, taken out of the geometry.
    #[must_use]
    pub fn into_rings(self) -> Vec<LineString> {
        self.rings
    }
}

/// Several polygons.
#[derive(Clone, Debug, PartialEq)]
pub struct MultiPolygon {
    polygons: Vec<Polygon>,
    srid: u32,
}

impl MultiPolygon {
    /// Polygons as one geometry, with their SRID.
    ///
    /// # Errors
    ///
    /// Fails without a polygon, or when the polygons have different SRIDs.
    pub fn new(polygons: impl IntoIterator<Item = Polygon>) -> Result<Self, Error> {
        let polygons: Vec<Polygon> = polygons.into_iter().collect();
        at_least(GeometryType::MultiPolygon, 1, "Polygon", polygons.len())?;
        let srid = shared_srid(
            GeometryType::MultiPolygon,
            polygons.iter().map(|polygon| polygon.srid),
        )?;
        Ok(Self { polygons, srid })
    }

    /// The polygons.
    #[must_use]
    pub fn polygons(&self) -> &[Polygon] {
        &self.polygons
    }

    /// The polygons, taken out of the geometry.
    #[must_use]
    pub fn into_polygons(self) -> Vec<Polygon> {
        self.polygons
    }
}

/// Geometries of any types as one, including other collections. It may be empty.
#[derive(Clone, Debug, PartialEq)]
pub struct GeometryCollection {
    geometries: Vec<Geometry>,
    srid: u32,
}

impl GeometryCollection {
    /// Geometries as one, with their SRID, or the default SRID when there are none.
    ///
    /// # Errors
    ///
    /// Fails when the geometries have different SRIDs.
    pub fn new(geometries: impl IntoIterator<Item = impl Into<Geometry>>) -> Result<Self, Error> {
        let geometries: Vec<Geometry> = geometries.into_iter().map(Into::into).collect();
        let srid = shared_srid(
            GeometryType::GeometryCollection,
            geometries.iter().map(Geometry::srid),
        )?;
        Ok(Self { geometries, srid })
    }

    /// An empty collection, `GEOMETRYCOLLECTION EMPTY`, with the default SRID.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            geometries: Vec::new(),
            srid: default_srid(),
        }
    }

    /// The geometries.
    #[must_use]
    pub fn geometries(&self) -> &[Geometry] {
        &self.geometries
    }

    /// The geometries, taken out of the collection.
    #[must_use]
    pub fn into_geometries(self) -> Vec<Geometry> {
        self.geometries
    }

    /// How many geometries the collection holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.geometries.len()
    }

    /// Whether the collection holds no geometry.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.geometries.is_empty()
    }
}

/// A geometry of any type, for a column that holds every type, and for what a reader returns
/// before it knows the type.
#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    /// A point.
    Point(Point),
    /// A line.
    LineString(LineString),
    /// A polygon.
    Polygon(Polygon),
    /// Several points.
    MultiPoint(MultiPoint),
    /// Several lines.
    MultiLineString(MultiLineString),
    /// Several polygons.
    MultiPolygon(MultiPolygon),
    /// Geometries of any types.
    GeometryCollection(GeometryCollection),
}

impl Geometry {
    /// The geometry's SRID.
    #[must_use]
    pub const fn srid(&self) -> u32 {
        match self {
            Self::Point(point) => point.srid,
            Self::LineString(line) => line.srid,
            Self::Polygon(polygon) => polygon.srid,
            Self::MultiPoint(points) => points.srid,
            Self::MultiLineString(lines) => lines.srid,
            Self::MultiPolygon(polygons) => polygons.srid,
            Self::GeometryCollection(collection) => collection.srid,
        }
    }
}

macro_rules! indexed {
    ($($collection:ty => $member:ty, $field:ident;)+) => { $(
        impl Index<usize> for $collection {
            type Output = $member;

            fn index(&self, index: usize) -> &$member {
                &self.$field[index]
            }
        }
    )+ };
}

indexed! {
    MultiPoint => Point, points;
    LineString => Point, points;
    MultiLineString => LineString, line_strings;
    Polygon => LineString, rings;
    MultiPolygon => Polygon, polygons;
    GeometryCollection => Geometry, geometries;
}

pub(crate) mod sealed {
    use super::{
        GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon,
    };

    /// A geometry, borrowed, for the writers.
    #[derive(Clone, Copy, Debug)]
    pub enum View<'a> {
        Point(&'a Point),
        LineString(&'a LineString),
        Polygon(&'a Polygon),
        MultiPoint(&'a MultiPoint),
        MultiLineString(&'a MultiLineString),
        MultiPolygon(&'a MultiPolygon),
        GeometryCollection(&'a GeometryCollection),
    }

    /// Keeps [`Spatial`](super::Spatial) to this crate's types.
    pub trait Sealed {
        /// The geometry, borrowed.
        fn view(&self) -> View<'_>;
    }
}

pub(crate) use sealed::View;

impl<'a> View<'a> {
    pub(crate) const fn geometry_type(self) -> GeometryType {
        match self {
            Self::Point(_) => GeometryType::Point,
            Self::LineString(_) => GeometryType::LineString,
            Self::Polygon(_) => GeometryType::Polygon,
            Self::MultiPoint(_) => GeometryType::MultiPoint,
            Self::MultiLineString(_) => GeometryType::MultiLineString,
            Self::MultiPolygon(_) => GeometryType::MultiPolygon,
            Self::GeometryCollection(_) => GeometryType::GeometryCollection,
        }
    }

    pub(crate) const fn srid(self) -> u32 {
        match self {
            Self::Point(point) => point.srid,
            Self::LineString(line) => line.srid,
            Self::Polygon(polygon) => polygon.srid,
            Self::MultiPoint(points) => points.srid,
            Self::MultiLineString(lines) => lines.srid,
            Self::MultiPolygon(polygons) => polygons.srid,
            Self::GeometryCollection(collection) => collection.srid,
        }
    }

    pub(crate) fn of(geometry: &'a Geometry) -> Self {
        match geometry {
            Geometry::Point(point) => Self::Point(point),
            Geometry::LineString(line) => Self::LineString(line),
            Geometry::Polygon(polygon) => Self::Polygon(polygon),
            Geometry::MultiPoint(points) => Self::MultiPoint(points),
            Geometry::MultiLineString(lines) => Self::MultiLineString(lines),
            Geometry::MultiPolygon(polygons) => Self::MultiPolygon(polygons),
            Geometry::GeometryCollection(collection) => Self::GeometryCollection(collection),
        }
    }

    /// Every point of the geometry, in order.
    pub(crate) fn for_each_point(self, visit: &mut dyn FnMut(&Point)) {
        match self {
            Self::Point(point) => visit(point),
            Self::LineString(line) => line.points.iter().for_each(visit),
            Self::MultiPoint(points) => points.points.iter().for_each(visit),
            Self::Polygon(polygon) => polygon
                .rings
                .iter()
                .flat_map(|ring| &ring.points)
                .for_each(visit),
            Self::MultiLineString(lines) => lines
                .line_strings
                .iter()
                .flat_map(|line| &line.points)
                .for_each(visit),
            Self::MultiPolygon(polygons) => polygons
                .polygons
                .iter()
                .flat_map(|polygon| &polygon.rings)
                .flat_map(|ring| &ring.points)
                .for_each(visit),
            Self::GeometryCollection(collection) => {
                for geometry in &collection.geometries {
                    Self::of(geometry).for_each_point(visit);
                }
            }
        }
    }

    /// Fails at the first coordinate that isn't a finite number.
    pub(crate) fn check_finite(self) -> Result<(), Error> {
        let mut problem = None;
        self.for_each_point(&mut |point| {
            if problem.is_some() {
                return;
            }
            if !point.latitude.is_finite() {
                problem = Some(Error::NotFinite {
                    coordinate: "latitude",
                    value: point.latitude,
                });
            } else if !point.longitude.is_finite() {
                problem = Some(Error::NotFinite {
                    coordinate: "longitude",
                    value: point.longitude,
                });
            }
        });
        problem.map_or(Ok(()), Err)
    }
}

/// What every geometry type can do: tell its type and SRID, and read and write WKT, WKB and
/// GeoJSON.
///
/// [`Point`], [`LineString`], [`Polygon`], [`MultiPoint`], [`MultiLineString`],
/// [`MultiPolygon`], [`GeometryCollection`] and [`Geometry`] implement it. A reader returns the
/// type it's called on, and fails with [`Error::UnexpectedType`] when the input holds another
/// type; [`Geometry`] takes every type.
///
/// The trait is in the [prelude](crate::prelude). To give every geometry type a method of your
/// own, as the PHP package's macros do, write a trait for every `T: Spatial`:
///
/// ```
/// use laravel_geospatial::prelude::*;
/// use laravel_geospatial::{LineString, Point};
///
/// trait Named {
///     fn name(&self) -> &'static str;
/// }
///
/// impl<T: Spatial> Named for T {
///     fn name(&self) -> &'static str {
///         self.geometry_type().name()
///     }
/// }
///
/// assert_eq!(Point::new(51.5, -0.12).name(), "Point");
/// ```
pub trait Spatial:
    sealed::Sealed + Clone + fmt::Debug + PartialEq + Send + Sync + Sized + 'static
{
    /// The type this Rust type holds: `Point` for a [`Point`], and `Geometry` for a [`Geometry`],
    /// which holds every type.
    const TYPE: GeometryType;

    /// The geometry's type, such as `Polygon`.
    fn geometry_type(&self) -> GeometryType {
        self.view().geometry_type()
    }

    /// The identifier of the geometry's spatial reference system, 0 when it has none.
    fn srid(&self) -> u32 {
        self.view().srid()
    }

    /// Sets the SRID of the geometry and of every geometry within it.
    fn set_srid(&mut self, srid: u32);

    /// The geometry with `srid` for it and for every geometry within it.
    ///
    /// ```
    /// use laravel_geospatial::prelude::*;
    /// use laravel_geospatial::{Point, Srid};
    ///
    /// let white_house = Point::new(38.8976763, -77.0365298).with_srid(Srid::WGS84);
    ///
    /// assert_eq!(white_house.srid, 4326);
    /// ```
    #[must_use]
    fn with_srid(mut self, srid: u32) -> Self {
        self.set_srid(srid);
        self
    }

    /// The geometry as a [`Geometry`].
    fn into_geometry(self) -> Geometry;

    /// A copy of the geometry as a [`Geometry`].
    #[must_use]
    fn to_geometry(&self) -> Geometry {
        self.clone().into_geometry()
    }

    /// The geometry in `geometry`, when it has this type.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::UnexpectedType`] when `geometry` holds another type.
    fn from_geometry(geometry: Geometry) -> Result<Self, Error>;

    /// The geometry as WKT, such as `POINT(-0.1217424 51.5032973)`, without its SRID.
    #[must_use]
    fn to_wkt(&self) -> String {
        wkt::write(self.view())
    }

    /// The geometry as PostGIS's EWKT, its SRID first, such as `SRID=4326;POINT(1 2)`.
    #[must_use]
    fn to_ewkt(&self) -> String {
        format!("SRID={};{}", self.srid(), self.to_wkt())
    }

    /// The geometry as standard WKB (ISO 13249), little-endian, without its SRID.
    #[must_use]
    fn to_wkb(&self) -> Vec<u8> {
        wkb::write(self.view(), wkb::Format::Wkb)
    }

    /// The geometry as PostGIS's EWKB, with its SRID unless it is 0.
    #[must_use]
    fn to_ewkb(&self) -> Vec<u8> {
        wkb::write(self.view(), wkb::Format::Ewkb)
    }

    /// The geometry as MySQL and MariaDB store it: the SRID as four little-endian bytes, then
    /// the WKB.
    #[must_use]
    fn to_mysql_wkb(&self) -> Vec<u8> {
        wkb::write(self.view(), wkb::Format::MySql)
    }

    /// The geometry as a GeoJSON geometry object, such as
    /// `{"type":"Point","coordinates":[-0.1217424,51.5032973]}`.
    ///
    /// GeoJSON has no SRID. Whole numbers are written without a fraction, as the PHP package
    /// writes them.
    ///
    /// # Panics
    ///
    /// Panics when a coordinate isn't a finite number, which JSON can't hold. A geometry from a
    /// reader always has finite coordinates.
    #[must_use]
    fn to_json(&self) -> String {
        geojson::to_string(self.view())
    }

    /// The geometry as a GeoJSON geometry object, as a JSON value.
    ///
    /// # Panics
    ///
    /// Panics when a coordinate isn't a finite number, as [`to_json`](Self::to_json) does.
    #[must_use]
    fn to_geojson(&self) -> serde_json::Value {
        geojson::to_value(self.view())
    }

    /// The geometry as a GeoJSON feature collection: one feature for each geometry of a
    /// [`GeometryCollection`], and one feature for any other geometry.
    ///
    /// # Panics
    ///
    /// Panics when a coordinate isn't a finite number, as [`to_json`](Self::to_json) does.
    #[must_use]
    fn to_feature_collection_json(&self) -> String {
        geojson::feature_collection(self.view())
    }

    /// The GeoJSON `coordinates` of the geometry: `[x, y]` for a point, an array of them for a
    /// line, and so on. A [`GeometryCollection`] gives the coordinates of each of its geometries.
    ///
    /// # Panics
    ///
    /// Panics when a coordinate isn't a finite number, as [`to_json`](Self::to_json) does.
    #[must_use]
    fn coordinates(&self) -> serde_json::Value {
        geojson::coordinates(self.view())
    }

    /// Reads WKT, or PostGIS's EWKT with an SRID such as `SRID=4326;POINT(1 2)`.
    ///
    /// Without an SRID in the text, the geometry gets the [default SRID](crate::default_srid).
    /// Chain [`with_srid`](Self::with_srid) to give it another.
    ///
    /// ```
    /// use laravel_geospatial::prelude::*;
    /// use laravel_geospatial::Point;
    ///
    /// let point = Point::from_wkt("SRID=4326;POINT(180 0)")?;
    ///
    /// assert_eq!((point.latitude, point.longitude, point.srid), (0.0, 180.0, 4326));
    /// # Ok::<(), laravel_geospatial::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the text isn't WKT, when it holds another type, or when the geometry isn't
    /// valid, such as a line of one point.
    fn from_wkt(wkt: &str) -> Result<Self, Error> {
        Self::from_geometry(wkt::read(wkt)?)
    }

    /// Reads WKB, PostGIS's EWKB, or the format MySQL and MariaDB store, as bytes or as
    /// hexadecimal text.
    ///
    /// The SRID comes from the input, and is 0 when plain WKB has none.
    ///
    /// # Errors
    ///
    /// Fails when the input isn't one of these formats, when it holds another type, or when the
    /// geometry isn't valid.
    fn from_wkb(wkb: impl AsRef<[u8]>) -> Result<Self, Error> {
        Self::from_geometry(wkb::read(wkb.as_ref())?)
    }

    /// Reads a GeoJSON geometry, a feature, or a feature collection, which becomes a
    /// [`GeometryCollection`] of the features' geometries.
    ///
    /// GeoJSON has no SRID, so the geometry gets the [default SRID](crate::default_srid).
    ///
    /// # Errors
    ///
    /// Fails when the text isn't JSON, or isn't GeoJSON, when it holds another type, or when the
    /// geometry isn't valid.
    fn from_json(json: &str) -> Result<Self, Error> {
        let value: serde_json::Value = serde_json::from_str(json)
            .map_err(|error| Error::geo_json("", format!("the text isn't JSON: {error}")))?;
        Self::from_geojson(&value)
    }

    /// Reads GeoJSON that is already a JSON value, as the PHP package's `fromArray` does.
    ///
    /// # Errors
    ///
    /// Fails as [`from_json`](Self::from_json) does.
    fn from_geojson(value: &serde_json::Value) -> Result<Self, Error> {
        Self::from_geometry(geojson::read(value, default_srid())?)
    }
}

impl sealed::Sealed for Point {
    fn view(&self) -> View<'_> {
        View::Point(self)
    }
}

impl Spatial for Point {
    const TYPE: GeometryType = GeometryType::Point;

    fn set_srid(&mut self, srid: u32) {
        self.srid = srid;
    }

    fn into_geometry(self) -> Geometry {
        Geometry::Point(self)
    }

    fn from_geometry(geometry: Geometry) -> Result<Self, Error> {
        match geometry {
            Geometry::Point(point) => Ok(point),
            other => Err(unexpected(Self::TYPE, &other)),
        }
    }
}

macro_rules! collection {
    ($type:ident, $field:ident, |$member:ident, $srid:ident| $set:expr) => {
        impl sealed::Sealed for $type {
            fn view(&self) -> View<'_> {
                View::$type(self)
            }
        }

        impl Spatial for $type {
            const TYPE: GeometryType = GeometryType::$type;

            fn set_srid(&mut self, $srid: u32) {
                self.srid = $srid;
                for $member in &mut self.$field {
                    $set;
                }
            }

            fn into_geometry(self) -> Geometry {
                Geometry::$type(self)
            }

            fn from_geometry(geometry: Geometry) -> Result<Self, Error> {
                match geometry {
                    Geometry::$type(geometry) => Ok(geometry),
                    other => Err(unexpected(Self::TYPE, &other)),
                }
            }
        }

        impl From<$type> for Geometry {
            fn from(geometry: $type) -> Self {
                Self::$type(geometry)
            }
        }

        impl TryFrom<Geometry> for $type {
            type Error = Error;

            fn try_from(geometry: Geometry) -> Result<Self, Error> {
                <Self as Spatial>::from_geometry(geometry)
            }
        }
    };
}

collection!(MultiPoint, points, |point, srid| point.srid = srid);
collection!(LineString, points, |point, srid| point.srid = srid);
collection!(MultiLineString, line_strings, |line, srid| line
    .set_srid(srid));
collection!(Polygon, rings, |ring, srid| ring.set_srid(srid));
collection!(MultiPolygon, polygons, |polygon, srid| polygon
    .set_srid(srid));
collection!(GeometryCollection, geometries, |geometry, srid| geometry
    .set_srid(srid));

impl From<Point> for Geometry {
    fn from(point: Point) -> Self {
        Self::Point(point)
    }
}

impl TryFrom<Geometry> for Point {
    type Error = Error;

    fn try_from(geometry: Geometry) -> Result<Self, Error> {
        <Self as Spatial>::from_geometry(geometry)
    }
}

impl sealed::Sealed for Geometry {
    fn view(&self) -> View<'_> {
        View::of(self)
    }
}

impl Spatial for Geometry {
    const TYPE: GeometryType = GeometryType::Geometry;

    fn set_srid(&mut self, srid: u32) {
        match self {
            Self::Point(point) => point.set_srid(srid),
            Self::LineString(line) => line.set_srid(srid),
            Self::Polygon(polygon) => polygon.set_srid(srid),
            Self::MultiPoint(points) => points.set_srid(srid),
            Self::MultiLineString(lines) => lines.set_srid(srid),
            Self::MultiPolygon(polygons) => polygons.set_srid(srid),
            Self::GeometryCollection(collection) => collection.set_srid(srid),
        }
    }

    fn into_geometry(self) -> Geometry {
        self
    }

    fn from_geometry(geometry: Geometry) -> Result<Self, Error> {
        Ok(geometry)
    }
}

fn unexpected(expected: GeometryType, found: &Geometry) -> Error {
    Error::UnexpectedType {
        expected: expected.name(),
        found: View::of(found).geometry_type().name(),
    }
}

/// Builds geometries from what the readers found, with the members' SRID set to the root's,
/// checking the counts and rings that the constructors check.
pub(crate) mod build {
    use super::{
        Error, Geometry, GeometryCollection, GeometryType, LineString, MultiLineString, MultiPoint,
        MultiPolygon, Point, Polygon, at_least, check_ring,
    };

    pub(crate) fn line_string(points: Vec<Point>, srid: u32) -> Result<LineString, Error> {
        at_least(GeometryType::LineString, 2, "points", points.len())?;
        Ok(LineString { points, srid })
    }

    /// A polygon's ring, which [`polygon`] checks.
    pub(crate) const fn ring(points: Vec<Point>, srid: u32) -> LineString {
        LineString { points, srid }
    }

    pub(crate) fn multi_point(points: Vec<Point>, srid: u32) -> Result<MultiPoint, Error> {
        at_least(GeometryType::MultiPoint, 1, "point", points.len())?;
        Ok(MultiPoint { points, srid })
    }

    pub(crate) fn polygon(rings: Vec<LineString>, srid: u32) -> Result<Polygon, Error> {
        at_least(GeometryType::Polygon, 1, "ring", rings.len())?;
        for (index, ring) in rings.iter().enumerate() {
            check_ring(index, ring)?;
        }
        Ok(Polygon { rings, srid })
    }

    pub(crate) fn multi_line_string(
        lines: Vec<LineString>,
        srid: u32,
    ) -> Result<MultiLineString, Error> {
        at_least(GeometryType::MultiLineString, 1, "LineString", lines.len())?;
        Ok(MultiLineString {
            line_strings: lines,
            srid,
        })
    }

    pub(crate) fn multi_polygon(polygons: Vec<Polygon>, srid: u32) -> Result<MultiPolygon, Error> {
        at_least(GeometryType::MultiPolygon, 1, "Polygon", polygons.len())?;
        Ok(MultiPolygon { polygons, srid })
    }

    pub(crate) const fn collection(geometries: Vec<Geometry>, srid: u32) -> GeometryCollection {
        GeometryCollection { geometries, srid }
    }
}
