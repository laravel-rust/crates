//! What can go wrong with a geometry, a spatial query or a spatial column.

/// An error from reading or building a geometry, or from a spatial query or migration.
///
/// The message names the problem, such as `a LineString needs at least 2 points, got 1` or
/// `invalid WKT at byte 6: expected a number, found "x"`. Every variant converts into
/// `laravel::Error`, so `?` works in handlers and migrations.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Text that isn't well-known text (WKT or PostGIS's EWKT).
    #[error("invalid WKT at byte {position}: {message}")]
    Wkt {
        /// The byte the reader stopped at, counted from 0.
        position: usize,
        /// What the reader expected there.
        message: String,
    },

    /// Bytes that aren't well-known binary (WKB, PostGIS's EWKB or MySQL's stored format).
    #[error("invalid WKB at byte {offset}: {message}")]
    Wkb {
        /// The byte the reader stopped at, counted from 0.
        offset: usize,
        /// What the reader expected there.
        message: String,
    },

    /// JSON that isn't a GeoJSON geometry, feature or feature collection.
    #[error("invalid GeoJSON{}: {message}", at(.path))]
    GeoJson {
        /// Where in the document the problem is, such as `features[1].geometry.coordinates`,
        /// or empty for the document itself.
        path: String,
        /// What the reader expected there.
        message: String,
    },

    /// A geometry of another type than the one asked for, such as a line read into a `Point`.
    #[error("expected a {expected}, got a {found}")]
    UnexpectedType {
        /// The type asked for.
        expected: &'static str,
        /// The type found.
        found: &'static str,
    },

    /// A collection with fewer members than its type needs, such as a line of one point.
    #[error("a {geometry} needs at least {minimum} {members}, got {found}")]
    TooFew {
        /// The type of the collection.
        geometry: &'static str,
        /// The fewest members it may have.
        minimum: usize,
        /// What its members are, such as `points`.
        members: &'static str,
        /// How many it has.
        found: usize,
    },

    /// A polygon's ring that doesn't end where it starts, or has fewer than 4 points.
    #[error("ring {ring} of the polygon {problem}")]
    Ring {
        /// The ring, counted from 0: ring 0 is the outer ring, the others are holes.
        ring: usize,
        /// What is wrong with it.
        problem: String,
    },

    /// A coordinate that is infinite or not a number.
    #[error("{coordinate} {value} isn't a finite number")]
    NotFinite {
        /// `latitude` or `longitude`.
        coordinate: &'static str,
        /// The value.
        value: f64,
    },

    /// Members of one geometry with different SRIDs.
    #[error(
        "the members of the {geometry} have different SRIDs, {first} and {second}; give them one SRID or set the {geometry}'s with `with_srid`"
    )]
    MixedSrids {
        /// The type of the geometry.
        geometry: &'static str,
        /// The first member's SRID.
        first: u32,
        /// An SRID of another member.
        second: u32,
    },

    /// Coordinates with a Z (height) or M (measure) value, which the geometry types don't hold.
    #[error(
        "{source_format} has {dimensions} coordinates, and laravel-geospatial reads two-dimensional geometries only"
    )]
    Dimensions {
        /// Where the geometry came from, such as `the WKB`.
        source_format: &'static str,
        /// `Z`, `M` or `ZM`.
        dimensions: &'static str,
    },

    /// A point without coordinates, such as `POINT EMPTY`. Only a `GeometryCollection` may be
    /// empty.
    #[error("{0} has no coordinates; only a GeometryCollection may be empty")]
    Empty(&'static str),

    /// A latitude or longitude that MySQL refuses for SRID 4326.
    #[error("{coordinate} {value} is out of range for SRID 4326, which takes {range}")]
    OutOfRange {
        /// `latitude` or `longitude`.
        coordinate: &'static str,
        /// The value.
        value: f64,
        /// The range it must be in.
        range: &'static str,
    },

    /// A spatial query that can't be written, such as one on SQLite or with an unknown operator.
    #[error("{0}")]
    Query(String),

    /// A spatial column or index that can't be written for the database.
    #[error("{0}")]
    Schema(String),
}

impl Error {
    pub(crate) fn wkt(position: usize, message: impl Into<String>) -> Self {
        Self::Wkt {
            position,
            message: message.into(),
        }
    }

    pub(crate) fn wkb(offset: usize, message: impl Into<String>) -> Self {
        Self::Wkb {
            offset,
            message: message.into(),
        }
    }

    pub(crate) fn geo_json(path: &str, message: impl Into<String>) -> Self {
        Self::GeoJson {
            path: path.to_owned(),
            message: message.into(),
        }
    }
}

/// ` at `path`` for a place in a GeoJSON document, or nothing for the document itself.
fn at(path: &str) -> String {
    if path.is_empty() {
        String::new()
    } else {
        format!(" at `{path}`")
    }
}
