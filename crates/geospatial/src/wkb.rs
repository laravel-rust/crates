//! Well-known binary: standard WKB, PostGIS's EWKB, and the format MySQL and MariaDB store.
//!
//! - WKB: a byte order (`0` big-endian, `1` little-endian), a type number, then the type's data.
//! - EWKB: the same, with `0x20000000` in the type number when the SRID follows it, as four bytes.
//! - MySQL and MariaDB: the SRID as four little-endian bytes, then WKB.

use std::borrow::Cow;

use crate::error::Error;
use crate::geometry::{Geometry, GeometryType, LineString, Point, Polygon, View, build};

/// How deep collections may nest, so that hostile input can't exhaust the stack.
const MAX_DEPTH: usize = 64;

/// EWKB's flags in a type number.
const Z_FLAG: u32 = 0x8000_0000;
const M_FLAG: u32 = 0x4000_0000;
const SRID_FLAG: u32 = 0x2000_0000;

/// Which binary format to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    /// Standard WKB, without the SRID.
    Wkb,
    /// PostGIS's EWKB, with the SRID unless it is 0.
    Ewkb,
    /// MySQL's and MariaDB's: the SRID, then WKB.
    MySql,
}

pub(crate) fn write(view: View<'_>, format: Format) -> Vec<u8> {
    let mut out = Vec::new();
    let srid = view.srid();
    let header_srid = match format {
        Format::MySql => {
            out.extend(srid.to_le_bytes());
            None
        }
        Format::Ewkb if srid != 0 => Some(srid),
        Format::Ewkb | Format::Wkb => None,
    };
    geometry(view, header_srid, &mut out);
    out
}

fn header(kind: GeometryType, srid: Option<u32>, out: &mut Vec<u8>) {
    out.push(1);
    let code = kind.code() | if srid.is_some() { SRID_FLAG } else { 0 };
    out.extend(code.to_le_bytes());
    if let Some(srid) = srid {
        out.extend(srid.to_le_bytes());
    }
}

fn count(length: usize, out: &mut Vec<u8>) {
    // A geometry with more than four billion members doesn't fit in memory anyway.
    out.extend(u32::try_from(length).unwrap_or(u32::MAX).to_le_bytes());
}

fn positions(points: &[Point], out: &mut Vec<u8>) {
    count(points.len(), out);
    for point in points {
        out.extend(point.longitude.to_le_bytes());
        out.extend(point.latitude.to_le_bytes());
    }
}

fn geometry(view: View<'_>, srid: Option<u32>, out: &mut Vec<u8>) {
    header(view.geometry_type(), srid, out);
    match view {
        View::Point(point) => {
            out.extend(point.longitude.to_le_bytes());
            out.extend(point.latitude.to_le_bytes());
        }
        View::LineString(line) => positions(line.points(), out),
        View::Polygon(polygon) => {
            count(polygon.rings().len(), out);
            for ring in polygon.rings() {
                positions(ring.points(), out);
            }
        }
        View::MultiPoint(points) => {
            count(points.points().len(), out);
            for point in points.points() {
                geometry(View::Point(point), None, out);
            }
        }
        View::MultiLineString(lines) => {
            count(lines.line_strings().len(), out);
            for line in lines.line_strings() {
                geometry(View::LineString(line), None, out);
            }
        }
        View::MultiPolygon(polygons) => {
            count(polygons.polygons().len(), out);
            for polygon in polygons.polygons() {
                geometry(View::Polygon(polygon), None, out);
            }
        }
        View::GeometryCollection(collection) => {
            count(collection.len(), out);
            for member in collection.geometries() {
                geometry(View::of(member), None, out);
            }
        }
    }
}

/// Reads any of the three formats, as bytes or as hexadecimal text, whichever the input is.
///
/// Input that reads as WKB or EWKB from its first byte to its last is that; otherwise it's tried
/// as MySQL's format. Because MySQL's format starts with the SRID, its first byte is a byte order
/// only for a few SRIDs, and even then the rest doesn't read as one geometry to the end.
pub(crate) fn read(input: &[u8]) -> Result<Geometry, Error> {
    let bytes = unhex(input);
    let as_wkb = Reader::new(&bytes, 0).whole(None);
    if as_wkb.is_ok() || bytes.len() < 9 {
        return as_wkb;
    }
    match read_mysql(&bytes) {
        Ok(geometry) => Ok(geometry),
        // A first byte that is a byte order says the input was meant as WKB.
        Err(_) if matches!(bytes.first(), Some(0 | 1)) => as_wkb,
        Err(error) => Err(error),
    }
}

/// Reads the format MySQL and MariaDB store: the SRID, then WKB.
pub(crate) fn read_mysql(bytes: &[u8]) -> Result<Geometry, Error> {
    let Some(prefix) = bytes.get(..4) else {
        return Err(Error::wkb(
            bytes.len(),
            "expected the four bytes of MySQL's SRID, found the end of the bytes",
        ));
    };
    let srid = u32::from_le_bytes([prefix[0], prefix[1], prefix[2], prefix[3]]);
    Reader::new(&bytes[4..], 4).whole(Some(srid))
}

/// The bytes of hexadecimal text, such as PostGIS's text form of a geometry, or the input itself
/// when it isn't hexadecimal.
fn unhex(input: &[u8]) -> Cow<'_, [u8]> {
    let digits = input
        .strip_prefix(b"\\x")
        .or_else(|| input.strip_prefix(b"0x"))
        .unwrap_or(input);
    if digits.is_empty()
        || !digits.len().is_multiple_of(2)
        || !digits.iter().all(u8::is_ascii_hexdigit)
    {
        return Cow::Borrowed(input);
    }
    let value = |digit: u8| match digit {
        b'0'..=b'9' => digit - b'0',
        b'a'..=b'f' => digit - b'a' + 10,
        _ => digit - b'A' + 10,
    };
    let (pairs, _) = digits.as_chunks::<2>();
    Cow::Owned(
        pairs
            .iter()
            .map(|[high, low]| (value(*high) << 4) | value(*low))
            .collect(),
    )
}

/// The bytes as uppercase hexadecimal text.
pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
    }
    text
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
    /// Where `bytes` starts in the input, for error messages.
    base: usize,
}

#[derive(Clone, Copy)]
enum Order {
    Big,
    Little,
}

impl<'a> Reader<'a> {
    const fn new(bytes: &'a [u8], base: usize) -> Self {
        Self {
            bytes,
            position: 0,
            base,
        }
    }

    fn error(&self, message: impl Into<String>) -> Error {
        Error::wkb(self.base + self.position, message)
    }

    /// One geometry that takes every byte. MySQL's format passes its SRID.
    fn whole(mut self, srid: Option<u32>) -> Result<Geometry, Error> {
        let geometry = self.geometry(srid, 0, None)?;
        if self.position != self.bytes.len() {
            return Err(self.error(format!(
                "expected the end of the geometry, found {} more bytes",
                self.bytes.len() - self.position
            )));
        }
        Ok(geometry)
    }

    fn take<const N: usize>(&mut self, what: &str) -> Result<[u8; N], Error> {
        let Some(bytes) = self.bytes.get(self.position..self.position + N) else {
            return Err(self.error(format!("expected {what}, found the end of the bytes")));
        };
        self.position += N;
        let mut array = [0; N];
        array.copy_from_slice(bytes);
        Ok(array)
    }

    fn u32(&mut self, order: Order, what: &str) -> Result<u32, Error> {
        let bytes = self.take::<4>(what)?;
        Ok(match order {
            Order::Big => u32::from_be_bytes(bytes),
            Order::Little => u32::from_le_bytes(bytes),
        })
    }

    fn f64(&mut self, order: Order) -> Result<f64, Error> {
        let bytes = self.take::<8>("a coordinate")?;
        Ok(match order {
            Order::Big => f64::from_be_bytes(bytes),
            Order::Little => f64::from_le_bytes(bytes),
        })
    }

    /// A count of members that each take at least `size` bytes, checked against the bytes left.
    fn count(&mut self, order: Order, members: &str, size: usize) -> Result<usize, Error> {
        let start = self.position;
        let count = self.u32(order, &format!("the number of {members}"))? as usize;
        let left = self.bytes.len() - self.position;
        if count > left / size {
            self.position = start;
            return Err(self.error(format!(
                "the geometry says it has {count} {members}, more than its remaining {left} bytes hold"
            )));
        }
        Ok(count)
    }

    /// A geometry. The root's SRID comes from MySQL's prefix or EWKB's flag; members get the
    /// root's. `expected` is the type a multi-part geometry's member must have.
    fn geometry(
        &mut self,
        srid: Option<u32>,
        depth: usize,
        expected: Option<GeometryType>,
    ) -> Result<Geometry, Error> {
        if depth > MAX_DEPTH {
            return Err(self.error(format!(
                "geometry collections nest more than {MAX_DEPTH} levels deep"
            )));
        }
        let start = self.position;
        let order = match self.take::<1>("a byte order")?[0] {
            0 => Order::Big,
            1 => Order::Little,
            other => {
                self.position = start;
                return Err(
                    self.error(format!("expected a byte order, 0 or 1, found {other:#04x}"))
                );
            }
        };
        let code_at = self.position;
        let code = self.u32(order, "a geometry type")?;
        let flagged = code & SRID_FLAG != 0;
        let base = code & 0x0FFF_FFFF;
        let dimensions = match (
            code & Z_FLAG != 0 || base / 1000 % 2 == 1,
            code & M_FLAG != 0 || base / 1000 >= 2,
        ) {
            (false, false) => None,
            (true, false) => Some("Z"),
            (false, true) => Some("M"),
            (true, true) => Some("ZM"),
        };
        if let Some(dimensions) = dimensions {
            return Err(Error::Dimensions {
                source_format: "the WKB",
                dimensions,
            });
        }
        let Some(kind) = GeometryType::from_code(base % 1000) else {
            self.position = code_at;
            return Err(self.error(format!(
                "expected a geometry type from 1 to 7, found {base}"
            )));
        };
        if flagged {
            let own = self.u32(order, "the SRID")?;
            // Only the root's SRID counts: PostGIS writes none on members.
            if depth == 0 && srid.is_none() {
                return self.body(kind, order, own, depth, start, expected);
            }
        }
        self.body(kind, order, srid.unwrap_or(0), depth, start, expected)
    }

    fn body(
        &mut self,
        kind: GeometryType,
        order: Order,
        srid: u32,
        depth: usize,
        start: usize,
        expected: Option<GeometryType>,
    ) -> Result<Geometry, Error> {
        if let Some(expected) = expected
            && expected != kind
        {
            self.position = start;
            return Err(self.error(format!(
                "expected a {expected} in the {}, found a {kind}",
                match expected {
                    GeometryType::Point => GeometryType::MultiPoint,
                    GeometryType::LineString => GeometryType::MultiLineString,
                    _ => GeometryType::MultiPolygon,
                }
            )));
        }
        Ok(match kind {
            GeometryType::Point => {
                let longitude = self.f64(order)?;
                let latitude = self.f64(order)?;
                if longitude.is_nan() && latitude.is_nan() {
                    return Err(Error::Empty("POINT EMPTY"));
                }
                Geometry::Point(point(latitude, longitude, srid)?)
            }
            GeometryType::LineString => {
                Geometry::LineString(build::line_string(self.positions(order, srid)?, srid)?)
            }
            GeometryType::Polygon => Geometry::Polygon(self.polygon(order, srid)?),
            GeometryType::MultiPoint => {
                let count = self.count(order, "points", 21)?;
                let mut points = Vec::with_capacity(count);
                for _ in 0..count {
                    match self.geometry(Some(srid), depth + 1, Some(GeometryType::Point))? {
                        Geometry::Point(point) => points.push(point),
                        _ => unreachable!("the member was checked to be a point"),
                    }
                }
                Geometry::MultiPoint(build::multi_point(points, srid)?)
            }
            GeometryType::MultiLineString => {
                let count = self.count(order, "LineStrings", 9)?;
                let mut lines: Vec<LineString> = Vec::with_capacity(count);
                for _ in 0..count {
                    match self.geometry(Some(srid), depth + 1, Some(GeometryType::LineString))? {
                        Geometry::LineString(line) => lines.push(line),
                        _ => unreachable!("the member was checked to be a line"),
                    }
                }
                Geometry::MultiLineString(build::multi_line_string(lines, srid)?)
            }
            GeometryType::MultiPolygon => {
                let count = self.count(order, "Polygons", 9)?;
                let mut polygons: Vec<Polygon> = Vec::with_capacity(count);
                for _ in 0..count {
                    match self.geometry(Some(srid), depth + 1, Some(GeometryType::Polygon))? {
                        Geometry::Polygon(polygon) => polygons.push(polygon),
                        _ => unreachable!("the member was checked to be a polygon"),
                    }
                }
                Geometry::MultiPolygon(build::multi_polygon(polygons, srid)?)
            }
            GeometryType::GeometryCollection => {
                let count = self.count(order, "geometries", 9)?;
                let mut geometries = Vec::with_capacity(count);
                for _ in 0..count {
                    geometries.push(self.geometry(Some(srid), depth + 1, None)?);
                }
                Geometry::GeometryCollection(build::collection(geometries, srid))
            }
            GeometryType::Geometry => unreachable!("`from_code` returns no abstract type"),
        })
    }

    fn positions(&mut self, order: Order, srid: u32) -> Result<Vec<Point>, Error> {
        let count = self.count(order, "points", 16)?;
        let mut points = Vec::with_capacity(count);
        for _ in 0..count {
            let longitude = self.f64(order)?;
            let latitude = self.f64(order)?;
            points.push(point(latitude, longitude, srid)?);
        }
        Ok(points)
    }

    fn polygon(&mut self, order: Order, srid: u32) -> Result<Polygon, Error> {
        let count = self.count(order, "rings", 4)?;
        let mut rings = Vec::with_capacity(count);
        for _ in 0..count {
            rings.push(build::ring(self.positions(order, srid)?, srid));
        }
        build::polygon(rings, srid)
    }
}

fn point(latitude: f64, longitude: f64, srid: u32) -> Result<Point, Error> {
    for (coordinate, value) in [("latitude", latitude), ("longitude", longitude)] {
        if !value.is_finite() {
            return Err(Error::NotFinite { coordinate, value });
        }
    }
    Ok(Point {
        latitude,
        longitude,
        srid,
    })
}
