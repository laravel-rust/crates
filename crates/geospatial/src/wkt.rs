//! Well-known text: WKT, and PostGIS's EWKT with an `SRID=n;` prefix.
//!
//! The writer writes what the PHP package writes, such as `POINT(180 0)`,
//! `MULTIPOINT(180 0, 179 1)` and `GEOMETRYCOLLECTION EMPTY`, with each number as its shortest
//! text that reads back as the same `f64`.

use std::fmt::Write as _;

use crate::error::Error;
use crate::geometry::{Geometry, GeometryType, Point, Polygon, View, build};
use crate::srid::default_srid;

/// How deep collections may nest, so that hostile input can't exhaust the stack.
const MAX_DEPTH: usize = 64;

pub(crate) fn write(view: View<'_>) -> String {
    let mut out = String::new();
    geometry(view, &mut out);
    out
}

fn geometry(view: View<'_>, out: &mut String) {
    out.push_str(view.geometry_type().keyword());
    match view {
        View::Point(point) => {
            out.push('(');
            position(point, out);
            out.push(')');
        }
        View::LineString(line) => positions(line.points(), out),
        View::MultiPoint(points) => positions(points.points(), out),
        View::Polygon(polygon) => rings(polygon, out),
        View::MultiLineString(lines) => {
            out.push('(');
            for (index, line) in lines.line_strings().iter().enumerate() {
                separate(index, out);
                positions(line.points(), out);
            }
            out.push(')');
        }
        View::MultiPolygon(polygons) => {
            out.push('(');
            for (index, polygon) in polygons.polygons().iter().enumerate() {
                separate(index, out);
                rings(polygon, out);
            }
            out.push(')');
        }
        View::GeometryCollection(collection) if collection.is_empty() => out.push_str(" EMPTY"),
        View::GeometryCollection(collection) => {
            out.push('(');
            for (index, member) in collection.geometries().iter().enumerate() {
                separate(index, out);
                geometry(View::of(member), out);
            }
            out.push(')');
        }
    }
}

fn separate(index: usize, out: &mut String) {
    if index > 0 {
        out.push_str(", ");
    }
}

fn position(point: &Point, out: &mut String) {
    // Writing to a `String` can't fail.
    let _ = write!(out, "{} {}", point.longitude, point.latitude);
}

fn positions(points: &[Point], out: &mut String) {
    out.push('(');
    for (index, point) in points.iter().enumerate() {
        separate(index, out);
        position(point, out);
    }
    out.push(')');
}

fn rings(polygon: &Polygon, out: &mut String) {
    out.push('(');
    for (index, ring) in polygon.rings().iter().enumerate() {
        separate(index, out);
        positions(ring.points(), out);
    }
    out.push(')');
}

/// Reads WKT or EWKT. The geometry and its members get the SRID of the `SRID=n;` prefix, or the
/// default SRID without one, as the PHP package's `fromWkt` gives them.
pub(crate) fn read(text: &str) -> Result<Geometry, Error> {
    let mut reader = Reader {
        text: text.as_bytes(),
        position: 0,
    };
    reader.skip_space();
    let srid = match reader.srid()? {
        Some(srid) if srid != 0 => srid,
        _ => default_srid(),
    };
    let geometry = reader.geometry(srid, 0)?;
    reader.skip_space();
    if reader.position < reader.text.len() {
        return Err(reader.error("expected the end of the text after the geometry"));
    }
    Ok(geometry)
}

struct Reader<'a> {
    text: &'a [u8],
    position: usize,
}

impl Reader<'_> {
    fn skip_space(&mut self) {
        while self
            .text
            .get(self.position)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.position += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.text.get(self.position).copied()
    }

    /// What the reader sees at its position, for an error message.
    fn found(&self) -> String {
        match self.peek() {
            None => "the end of the text".to_owned(),
            Some(_) => {
                let rest = &self.text[self.position..];
                let end = rest
                    .iter()
                    .position(|byte| {
                        byte.is_ascii_whitespace() || matches!(byte, b'(' | b')' | b',')
                    })
                    .unwrap_or(rest.len())
                    .max(1);
                format!("\"{}\"", String::from_utf8_lossy(&rest[..end.min(20)]))
            }
        }
    }

    fn error(&self, expected: &str) -> Error {
        Error::wkt(self.position, format!("{expected}, found {}", self.found()))
    }

    /// The letters at the reader's position, which may be none.
    fn word(&mut self) -> &str {
        self.skip_space();
        let start = self.position;
        while self.peek().is_some_and(|byte| byte.is_ascii_alphabetic()) {
            self.position += 1;
        }
        // Only ASCII letters were taken, so this is UTF-8.
        std::str::from_utf8(&self.text[start..self.position]).unwrap_or_default()
    }

    /// The `SRID=n;` prefix of EWKT, if there is one.
    fn srid(&mut self) -> Result<Option<u32>, Error> {
        let rest = &self.text[self.position..];
        if rest.len() < 5 || !rest[..5].eq_ignore_ascii_case(b"SRID=") {
            return Ok(None);
        }
        self.position += 5;
        let start = self.position;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.position += 1;
        }
        let digits = std::str::from_utf8(&self.text[start..self.position]).unwrap_or_default();
        let srid = digits.parse::<u32>().map_err(|_| {
            self.position = start;
            self.error("expected the SRID as a whole number after `SRID=`")
        })?;
        self.skip_space();
        if self.peek() != Some(b';') {
            return Err(self.error("expected `;` after the SRID"));
        }
        self.position += 1;
        self.skip_space();
        Ok(Some(srid))
    }

    fn expect(&mut self, byte: u8) -> Result<(), Error> {
        self.skip_space();
        if self.peek() == Some(byte) {
            self.position += 1;
            Ok(())
        } else {
            Err(self.error(&format!("expected `{}`", char::from(byte))))
        }
    }

    /// Whether a `,` comes next, which it takes, or a `)`, which it takes too. Anything else is
    /// an error.
    fn more(&mut self) -> Result<bool, Error> {
        self.skip_space();
        match self.peek() {
            Some(b',') => {
                self.position += 1;
                Ok(true)
            }
            Some(b')') => {
                self.position += 1;
                Ok(false)
            }
            _ => Err(self.error("expected `,` or `)`")),
        }
    }

    fn geometry(&mut self, srid: u32, depth: usize) -> Result<Geometry, Error> {
        if depth > MAX_DEPTH {
            return Err(self.error(&format!(
                "geometry collections nest more than {MAX_DEPTH} levels deep"
            )));
        }
        let start = self.position;
        let word = self.word().to_ascii_uppercase();
        let kind = match kind(&word) {
            Some(kind) => kind,
            None => {
                self.position = start;
                self.skip_space();
                if let Some(dimensions) = dimensions_suffix(&word) {
                    return Err(Error::Dimensions {
                        source_format: "the WKT",
                        dimensions,
                    });
                }
                return Err(self.error("expected a geometry type such as POINT or POLYGON"));
            }
        };
        let after_kind = self.position;
        let next = self.word().to_ascii_uppercase();
        match next.as_str() {
            "" => {}
            "EMPTY" => return empty(kind, srid),
            "Z" | "M" | "ZM" => {
                return Err(Error::Dimensions {
                    source_format: "the WKT",
                    dimensions: match next.as_str() {
                        "Z" => "Z",
                        "M" => "M",
                        _ => "ZM",
                    },
                });
            }
            _ => {
                self.position = after_kind;
                self.skip_space();
                return Err(self.error("expected `(` or EMPTY"));
            }
        }
        self.expect(b'(')?;
        Ok(match kind {
            GeometryType::Point => {
                let point = self.position_of(srid)?;
                self.expect(b')')?;
                Geometry::Point(point)
            }
            GeometryType::LineString => {
                Geometry::LineString(build::line_string(self.positions(srid)?, srid)?)
            }
            GeometryType::Polygon => Geometry::Polygon(self.polygon(srid)?),
            GeometryType::MultiPoint => {
                let mut points = Vec::new();
                loop {
                    self.skip_space();
                    if self.peek() == Some(b'(') {
                        self.position += 1;
                        points.push(self.position_of(srid)?);
                        self.expect(b')')?;
                    } else if self.text[self.position..]
                        .get(..5)
                        .is_some_and(|word| word.eq_ignore_ascii_case(b"EMPTY"))
                    {
                        return Err(Error::Empty("a MULTIPOINT's EMPTY point"));
                    } else {
                        points.push(self.position_of(srid)?);
                    }
                    if !self.more()? {
                        break;
                    }
                }
                Geometry::MultiPoint(build::multi_point(points, srid)?)
            }
            GeometryType::MultiLineString => {
                let mut lines = Vec::new();
                loop {
                    self.expect(b'(')?;
                    lines.push(build::line_string(self.positions(srid)?, srid)?);
                    if !self.more()? {
                        break;
                    }
                }
                Geometry::MultiLineString(build::multi_line_string(lines, srid)?)
            }
            GeometryType::MultiPolygon => {
                let mut polygons = Vec::new();
                loop {
                    self.expect(b'(')?;
                    polygons.push(self.polygon(srid)?);
                    if !self.more()? {
                        break;
                    }
                }
                Geometry::MultiPolygon(build::multi_polygon(polygons, srid)?)
            }
            GeometryType::GeometryCollection => {
                let mut geometries = Vec::new();
                loop {
                    geometries.push(self.geometry(srid, depth + 1)?);
                    if !self.more()? {
                        break;
                    }
                }
                Geometry::GeometryCollection(build::collection(geometries, srid))
            }
            GeometryType::Geometry => unreachable!("`kind` names no abstract type"),
        })
    }

    /// The rings of a polygon, after its `(`, up to and including its `)`.
    fn polygon(&mut self, srid: u32) -> Result<Polygon, Error> {
        let mut rings = Vec::new();
        loop {
            self.expect(b'(')?;
            rings.push(build::ring(self.positions(srid)?, srid));
            if !self.more()? {
                break;
            }
        }
        build::polygon(rings, srid)
    }

    /// Positions after a `(`, up to and including the `)`.
    fn positions(&mut self, srid: u32) -> Result<Vec<Point>, Error> {
        let mut points = Vec::new();
        loop {
            points.push(self.position_of(srid)?);
            if !self.more()? {
                return Ok(points);
            }
        }
    }

    /// A position, `x y`.
    fn position_of(&mut self, srid: u32) -> Result<Point, Error> {
        let longitude = self.number()?;
        let latitude = self.number()?;
        self.skip_space();
        if self
            .peek()
            .is_some_and(|byte| byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.'))
        {
            self.number()?;
            self.skip_space();
            let measured = self
                .peek()
                .is_some_and(|byte| byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.'));
            return Err(Error::Dimensions {
                source_format: "the WKT",
                dimensions: if measured { "ZM" } else { "Z" },
            });
        }
        Ok(Point {
            latitude,
            longitude,
            srid,
        })
    }

    fn number(&mut self) -> Result<f64, Error> {
        self.skip_space();
        let start = self.position;
        if matches!(self.peek(), Some(b'-' | b'+')) {
            self.position += 1;
        }
        let digits_start = self.position;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.position += 1;
        }
        let mut digits = self.position - digits_start;
        if self.peek() == Some(b'.') {
            self.position += 1;
            let fraction_start = self.position;
            while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                self.position += 1;
            }
            digits += self.position - fraction_start;
        }
        if digits == 0 {
            self.position = start;
            return Err(self.error("expected a number"));
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let exponent = self.position;
            self.position += 1;
            if matches!(self.peek(), Some(b'-' | b'+')) {
                self.position += 1;
            }
            let exponent_digits = self.position;
            while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                self.position += 1;
            }
            if self.position == exponent_digits {
                self.position = exponent;
                return Err(self.error("expected the digits of an exponent"));
            }
        }
        let text = std::str::from_utf8(&self.text[start..self.position]).unwrap_or_default();
        let number: f64 = text.parse().map_err(|_| {
            self.position = start;
            self.error("expected a number")
        })?;
        if !number.is_finite() {
            self.position = start;
            return Err(self.error("expected a number that fits in an f64"));
        }
        Ok(number)
    }
}

fn kind(word: &str) -> Option<GeometryType> {
    Some(match word {
        "POINT" => GeometryType::Point,
        "LINESTRING" => GeometryType::LineString,
        "POLYGON" => GeometryType::Polygon,
        "MULTIPOINT" => GeometryType::MultiPoint,
        "MULTILINESTRING" => GeometryType::MultiLineString,
        "MULTIPOLYGON" => GeometryType::MultiPolygon,
        // MySQL 8 writes `GEOMCOLLECTION`.
        "GEOMETRYCOLLECTION" | "GEOMCOLLECTION" => GeometryType::GeometryCollection,
        _ => return None,
    })
}

/// `Z`, `M` or `ZM` when `word` is a type with a dimension written onto it, such as `POINTZ`.
fn dimensions_suffix(word: &str) -> Option<&'static str> {
    [("ZM", "ZM"), ("Z", "Z"), ("M", "M")]
        .into_iter()
        .find(|(suffix, _)| {
            word.strip_suffix(suffix)
                .is_some_and(|stem| kind(stem).is_some())
        })
        .map(|(_, dimensions)| dimensions)
}

/// The geometry that `KIND EMPTY` stands for: an empty collection, or the error that a type
/// with members gives without them.
fn empty(kind: GeometryType, srid: u32) -> Result<Geometry, Error> {
    Ok(match kind {
        GeometryType::Point => return Err(Error::Empty("POINT EMPTY")),
        GeometryType::LineString => Geometry::LineString(build::line_string(Vec::new(), srid)?),
        GeometryType::Polygon => Geometry::Polygon(build::polygon(Vec::new(), srid)?),
        GeometryType::MultiPoint => Geometry::MultiPoint(build::multi_point(Vec::new(), srid)?),
        GeometryType::MultiLineString => {
            Geometry::MultiLineString(build::multi_line_string(Vec::new(), srid)?)
        }
        GeometryType::MultiPolygon => {
            Geometry::MultiPolygon(build::multi_polygon(Vec::new(), srid)?)
        }
        GeometryType::GeometryCollection | GeometryType::Geometry => {
            Geometry::GeometryCollection(build::collection(Vec::new(), srid))
        }
    })
}
