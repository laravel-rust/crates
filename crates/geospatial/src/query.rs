//! The PHP package's spatial scopes, as methods of Laravel Rust's query builder.
//!
//! Each method writes SQL for the database of the connection the query runs on:
//!
//! - PostgreSQL with PostGIS: a column is cast with `::geometry`, as the PHP package does, so a
//!   `geography` column works too; a geometry is written as hexadecimal EWKB cast to
//!   `geometry`; the sphere distance is `ST_DistanceSphere`.
//! - MySQL and MariaDB: a geometry is written in their own format, `X'..'`, which has no axis
//!   order to get wrong; the sphere distance is `ST_Distance_Sphere`.
//! - SQLite has no spatial functions, so a spatial method makes the query fail with an error
//!   that says so.
//!
//! An error that a method finds, such as an unknown operator, is kept in the query, which fails
//! with it when it runs, so the methods chain like the framework's own.

use std::future::Future;
use std::marker::PhantomData;
use std::str::FromStr;
use std::sync::Arc;

use laravel::db::{
    AnyRow, Builder, Decode, Direction, Driver, FromRow, IntoCondition, Order, Raw, Value, col,
};
use laravel::model::{Column, Model};

use crate::column::{Target, encode, failing};
use crate::error::Error;
use crate::geometry::{
    Geometry, GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon, Point,
    Polygon, Spatial, View,
};
use crate::internals;
use crate::wkb::hex;

/// What a spatial method compares: a column, a geometry, or SQL that gives a geometry.
///
/// A `&str` or a `String` names a column, and may name its table first, as in
/// `"places.location"`. A model's typed column, such as `Place::location`, names its table too.
/// A geometry, owned or borrowed, is a value. [`Operand::sql`] takes SQL as it is.
#[derive(Clone, Debug)]
pub struct Operand(Kind);

#[derive(Clone, Debug)]
enum Kind {
    Column(String),
    Geometry(Geometry),
    Sql(String),
}

impl Operand {
    /// SQL that gives a geometry, written into the query as it is, such as
    /// `POINT(longitude, latitude)` on MySQL. Never put a request's input in it.
    ///
    /// On PostgreSQL, a `geography` expression needs `::geometry`, which the methods add to a
    /// column but not to SQL.
    #[must_use]
    pub fn sql(sql: impl Into<String>) -> Self {
        Self(Kind::Sql(sql.into()))
    }

    /// The operand as the database reads it.
    fn render(&self, driver: Driver) -> Result<String, Error> {
        Ok(match &self.0 {
            Kind::Column(name) => match driver {
                Driver::Postgres => format!("{}::geometry", quote(name, driver)),
                _ => quote(name, driver),
            },
            Kind::Geometry(geometry) => {
                let bytes = encode(View::of(geometry), Target::from(driver))?;
                match driver {
                    Driver::Postgres => format!("'{}'::geometry", hex(&bytes)),
                    _ => format!("X'{}'", hex(&bytes)),
                }
            }
            Kind::Sql(sql) => sql.clone(),
        })
    }
}

impl From<&str> for Operand {
    fn from(column: &str) -> Self {
        Self(Kind::Column(column.to_owned()))
    }
}

impl From<String> for Operand {
    fn from(column: String) -> Self {
        Self(Kind::Column(column))
    }
}

impl From<&String> for Operand {
    fn from(column: &String) -> Self {
        Self(Kind::Column(column.clone()))
    }
}

impl<M: Model, T> From<Column<M, T>> for Operand {
    fn from(column: Column<M, T>) -> Self {
        Self(Kind::Column(format!("{}.{}", M::META.table, column.name())))
    }
}

macro_rules! geometry_operand {
    ($($type:ty),+) => { $(
        impl From<$type> for Operand {
            fn from(geometry: $type) -> Self {
                Self(Kind::Geometry(geometry.into_geometry()))
            }
        }

        impl From<&$type> for Operand {
            fn from(geometry: &$type) -> Self {
                Self(Kind::Geometry(geometry.to_geometry()))
            }
        }
    )+ };
}

geometry_operand!(
    Point,
    LineString,
    Polygon,
    MultiPoint,
    MultiLineString,
    MultiPolygon,
    GeometryCollection,
    Geometry
);

/// A name quoted for `driver`, each part of a dotted name on its own.
pub(crate) fn quote(name: &str, driver: Driver) -> String {
    let quote = match driver {
        Driver::Postgres => '"',
        _ => '`',
    };
    name.split('.')
        .map(|part| {
            let escaped = part.replace(quote, &format!("{quote}{quote}"));
            format!("{quote}{escaped}{quote}")
        })
        .collect::<Vec<_>>()
        .join(".")
}

/// The comparison operator `operator` stands for.
fn operator(operator: &str) -> Result<&'static str, Error> {
    Ok(match operator.trim() {
        "=" => "=",
        "<>" | "!=" => "<>",
        "<" => "<",
        "<=" => "<=",
        ">" => ">",
        ">=" => ">=",
        other => {
            return Err(Error::Query(format!(
                "`{other}` isn't a comparison operator; use =, <>, !=, <, <=, > or >="
            )));
        }
    })
}

fn direction(direction: &str) -> Result<Direction, Error> {
    Direction::from_str(direction.trim()).map_err(|_| {
        Error::Query(format!(
            "`{direction}` isn't an order direction; use asc or desc"
        ))
    })
}

/// The database of a query, refusing SQLite.
fn spatial_driver(driver: laravel::Result<Driver>) -> Result<Driver, Error> {
    match driver {
        Ok(Driver::Sqlite) => Err(Error::Query(
            "spatial queries don't run on SQLite, which has no spatial functions; run them on PostgreSQL with PostGIS, MySQL or MariaDB".to_owned(),
        )),
        Ok(driver) => Ok(driver),
        Err(error) => Err(Error::Query(format!(
            "laravel-geospatial can't tell which database the query runs on: {error}"
        ))),
    }
}

fn distance_function(sphere: bool, driver: Driver) -> &'static str {
    match (sphere, driver) {
        (false, _) => "ST_Distance",
        (true, Driver::Postgres) => "ST_DistanceSphere",
        (true, _) => "ST_Distance_Sphere",
    }
}

/// `function(a, b)` for `driver`.
fn call(function: &str, a: &Operand, b: &Operand, driver: Driver) -> Result<String, Error> {
    Ok(format!(
        "{function}({}, {})",
        a.render(driver)?,
        b.render(driver)?
    ))
}

/// The SQL of a distance between `a` and `b`.
fn distance(sphere: bool, a: &Operand, b: &Operand, driver: Driver) -> Result<String, Error> {
    call(distance_function(sphere, driver), a, b, driver)
}

/// The condition that the query keeps when a method failed, which fails the query when it runs.
fn failed(error: &Error) -> Raw {
    internals::value(failing(error))
}

/// A false value, as each database writes it in `= false`.
const fn false_value(driver: Driver) -> &'static str {
    match driver {
        Driver::Postgres => "false",
        _ => "0",
    }
}

/// The spatial scopes of the PHP package's `HasSpatial` trait, on every query: conditions and
/// orders by distance, and conditions on how two geometries relate.
///
/// The trait is in the [prelude](crate::prelude). Each method takes a column or a geometry on
/// either side, as an [`Operand`].
///
/// ```no_run
/// # use laravel::model::model;
/// # use laravel_geospatial::{Point, Polygon};
/// # #[model] pub struct Place { pub id: i64, pub name: String, pub location: Option<Point>, pub area: Option<Polygon> }
/// # async fn example() -> laravel::Result<()> {
/// use laravel_geospatial::prelude::*;
/// use laravel_geospatial::{Point, Srid};
///
/// let here = Point::new(51.5032973, -0.1217424).with_srid(Srid::WGS84);
///
/// let nearby = Place::query()
///     .where_distance_sphere(Place::location, here, "<", 5_000.0)
///     .order_by_distance_sphere(Place::location, here, "asc")
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
pub trait SpatialQuery: Sized {
    /// The database the query runs on.
    #[doc(hidden)]
    fn __spatial_driver(&self) -> laravel::Result<Driver>;

    /// The query with one more condition.
    #[doc(hidden)]
    #[must_use]
    fn __spatial_filter(self, condition: Raw) -> Self;

    /// The query with one more order.
    #[doc(hidden)]
    #[must_use]
    fn __spatial_order(self, order: Order) -> Self;

    /// Keeps the rows where the distance between `column` and `geometry_or_column` compares
    /// with `value` as `operator` says: `=`, `<>`, `!=`, `<`, `<=`, `>` or `>=`.
    ///
    /// The distance is `ST_Distance`'s, in the units of the SRID: on MySQL a geographic SRID
    /// such as 4326 gives meters on its ellipsoid, while PostGIS and MariaDB give degrees for
    /// SRID 4326. For meters on every database, use
    /// [`where_distance_sphere`](Self::where_distance_sphere).
    #[must_use]
    fn where_distance(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
        operator: &str,
        value: f64,
    ) -> Self {
        distance_condition(
            self,
            false,
            column.into(),
            geometry_or_column.into(),
            operator,
            value,
        )
    }

    /// Orders the rows by the distance between `column` and `geometry_or_column`, `"asc"` or
    /// `"desc"`.
    #[must_use]
    fn order_by_distance(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
        direction: &str,
    ) -> Self {
        distance_order(
            self,
            false,
            column.into(),
            geometry_or_column.into(),
            direction,
        )
    }

    /// Keeps the rows where the distance on a sphere between `column` and
    /// `geometry_or_column`, in meters, compares with `value` as `operator` says.
    ///
    /// The distance is `ST_DistanceSphere`'s on PostgreSQL and `ST_Distance_Sphere`'s on MySQL
    /// and MariaDB: the great-circle distance between longitudes and latitudes in degrees, on a
    /// sphere with the mean radius of WGS 84, 6,371,008.8 m. MariaDB, and MySQL for SRID 0,
    /// use a radius of 6,370,986 m, which gives distances 3.6 parts per million shorter. A
    /// sphere's distance differs from the WGS 84 ellipsoid's by up to about 0.5%: London to
    /// Paris is 343,556.5 m on the sphere and 343,923.1 m on the ellipsoid.
    ///
    /// MySQL and MariaDB measure it between points and multipoints only. PostGIS refuses a
    /// projected SRID such as 3857, and MariaDB a latitude outside -90 to 90.
    #[must_use]
    fn where_distance_sphere(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
        operator: &str,
        value: f64,
    ) -> Self {
        distance_condition(
            self,
            true,
            column.into(),
            geometry_or_column.into(),
            operator,
            value,
        )
    }

    /// Orders the rows by the distance on a sphere between `column` and `geometry_or_column`,
    /// `"asc"` or `"desc"`.
    #[must_use]
    fn order_by_distance_sphere(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
        direction: &str,
    ) -> Self {
        distance_order(
            self,
            true,
            column.into(),
            geometry_or_column.into(),
            direction,
        )
    }

    /// Keeps the rows where `column` lies within `geometry_or_column` (`ST_Within`).
    #[must_use]
    fn where_within(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> Self {
        relation(
            self,
            "ST_Within",
            false,
            column.into(),
            geometry_or_column.into(),
        )
    }

    /// Keeps the rows where `column` doesn't lie within `geometry_or_column`.
    #[must_use]
    fn where_not_within(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> Self {
        relation(
            self,
            "ST_Within",
            true,
            column.into(),
            geometry_or_column.into(),
        )
    }

    /// Keeps the rows where `column` contains `geometry_or_column` (`ST_Contains`).
    #[must_use]
    fn where_contains(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> Self {
        relation(
            self,
            "ST_Contains",
            false,
            column.into(),
            geometry_or_column.into(),
        )
    }

    /// Keeps the rows where `column` doesn't contain `geometry_or_column`.
    #[must_use]
    fn where_not_contains(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> Self {
        relation(
            self,
            "ST_Contains",
            true,
            column.into(),
            geometry_or_column.into(),
        )
    }

    /// Keeps the rows where `column` touches `geometry_or_column`: their boundaries meet and
    /// their interiors don't (`ST_Touches`).
    #[must_use]
    fn where_touches(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> Self {
        relation(
            self,
            "ST_Touches",
            false,
            column.into(),
            geometry_or_column.into(),
        )
    }

    /// Keeps the rows where `column` and `geometry_or_column` share any point
    /// (`ST_Intersects`).
    #[must_use]
    fn where_intersects(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> Self {
        relation(
            self,
            "ST_Intersects",
            false,
            column.into(),
            geometry_or_column.into(),
        )
    }

    /// Keeps the rows where `column` crosses `geometry_or_column`, such as a line that runs
    /// into and out of an area (`ST_Crosses`).
    #[must_use]
    fn where_crosses(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> Self {
        relation(
            self,
            "ST_Crosses",
            false,
            column.into(),
            geometry_or_column.into(),
        )
    }

    /// Keeps the rows where `column` and `geometry_or_column` share no point (`ST_Disjoint`).
    #[must_use]
    fn where_disjoint(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> Self {
        relation(
            self,
            "ST_Disjoint",
            false,
            column.into(),
            geometry_or_column.into(),
        )
    }

    /// Keeps the rows where `column` and `geometry_or_column` overlap: they share some of
    /// their area, and neither contains the other (`ST_Overlaps`).
    #[must_use]
    fn where_overlaps(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> Self {
        relation(
            self,
            "ST_Overlaps",
            false,
            column.into(),
            geometry_or_column.into(),
        )
    }

    /// Keeps the rows where `column` and `geometry_or_column` are the same shape
    /// (`ST_Equals`).
    #[must_use]
    fn where_equals(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> Self {
        relation(
            self,
            "ST_Equals",
            false,
            column.into(),
            geometry_or_column.into(),
        )
    }

    /// Keeps the rows where the SRID of `column` compares with `value` as `operator` says.
    #[must_use]
    fn where_srid(self, column: impl Into<Operand>, operator: &str, value: u32) -> Self {
        let column = column.into();
        let condition = spatial_driver(self.__spatial_driver()).and_then(|driver| {
            Ok(internals::sql_then_value(
                format!(
                    "ST_SRID({}) {} ",
                    column.render(driver)?,
                    self::operator(operator)?
                ),
                Value::BigInteger(Some(i64::from(value))),
            ))
        });
        match condition {
            Ok(condition) => self.__spatial_filter(condition),
            Err(error) => self.__spatial_filter(failed(&error)),
        }
    }
}

fn distance_condition<Q: SpatialQuery>(
    query: Q,
    sphere: bool,
    a: Operand,
    b: Operand,
    operator: &str,
    value: f64,
) -> Q {
    let condition = spatial_driver(query.__spatial_driver()).and_then(|driver| {
        Ok(internals::sql_then_value(
            format!(
                "{} {} ",
                distance(sphere, &a, &b, driver)?,
                self::operator(operator)?
            ),
            Value::Double(Some(value)),
        ))
    });
    match condition {
        Ok(condition) => query.__spatial_filter(condition),
        Err(error) => query.__spatial_filter(failed(&error)),
    }
}

fn distance_order<Q: SpatialQuery>(
    query: Q,
    sphere: bool,
    a: Operand,
    b: Operand,
    direction: &str,
) -> Q {
    let order = spatial_driver(query.__spatial_driver()).and_then(|driver| {
        let raw = internals::sql(distance(sphere, &a, &b, driver)?);
        Ok(match self::direction(direction)? {
            Direction::Asc => raw.asc(),
            Direction::Desc => raw.desc(),
        })
    });
    match order {
        Ok(order) => query.__spatial_order(order),
        Err(error) => query.__spatial_filter(failed(&error)),
    }
}

fn relation<Q: SpatialQuery>(query: Q, function: &str, negated: bool, a: Operand, b: Operand) -> Q {
    let condition = spatial_driver(query.__spatial_driver()).and_then(|driver| {
        let call = call(function, &a, &b, driver)?;
        Ok(internals::sql(if negated {
            format!("{call} = {}", false_value(driver))
        } else {
            call
        }))
    });
    match condition {
        Ok(condition) => query.__spatial_filter(condition),
        Err(error) => query.__spatial_filter(failed(&error)),
    }
}

impl<M> SpatialQuery for Builder<M> {
    fn __spatial_driver(&self) -> laravel::Result<Driver> {
        internals::driver(self)
    }

    fn __spatial_filter(self, condition: Raw) -> Self {
        self.filter(condition)
    }

    fn __spatial_order(self, order: Order) -> Self {
        self.order_by(order)
    }
}

/// A selected value of `query`, or the error that fails it.
fn selected(
    driver: laravel::Result<Driver>,
    sql: impl FnOnce(Driver) -> Result<String, Error>,
) -> Result<Raw, Error> {
    let driver = spatial_driver(driver)?;
    Ok(internals::sql(sql(driver)?))
}

/// The PHP package's `withDistance`, `withDistanceSphere` and `withCentroid` on a table query
/// from `db::table`: each adds its value as a column, after every column of the table when the
/// query selects none yet, as the PHP package does.
///
/// Read the rows into a [`FromRow`] type with a field for the value. Model queries have
/// [`SpatialValues`] instead.
///
/// ```no_run
/// # async fn example() -> laravel::Result<()> {
/// use laravel::db;
/// use laravel_geospatial::prelude::*;
/// use laravel_geospatial::{Point, Srid};
///
/// #[derive(db::FromRow)]
/// struct Nearby {
///     name: String,
///     distance: f64,
/// }
///
/// let here = Point::new(51.5032973, -0.1217424).with_srid(Srid::WGS84);
///
/// let places: Vec<Nearby> = db::table("places")
///     .select(["name"])
///     .with_distance_sphere("location", here)
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
pub trait SpatialColumns: Sized {
    /// Adds the distance between `column` and `geometry_or_column` as `distance`, as
    /// [`SpatialQuery::where_distance`] measures it.
    #[must_use]
    fn with_distance(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> Self {
        self.with_distance_as(column, geometry_or_column, "distance")
    }

    /// Adds the distance between `column` and `geometry_or_column` as `alias`.
    #[must_use]
    fn with_distance_as(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
        alias: &str,
    ) -> Self;

    /// Adds the distance on a sphere between `column` and `geometry_or_column`, in meters, as
    /// `distance`, as [`SpatialQuery::where_distance_sphere`] measures it.
    #[must_use]
    fn with_distance_sphere(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> Self {
        self.with_distance_sphere_as(column, geometry_or_column, "distance")
    }

    /// Adds the distance on a sphere between `column` and `geometry_or_column` as `alias`.
    #[must_use]
    fn with_distance_sphere_as(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
        alias: &str,
    ) -> Self;

    /// Adds the centroid of `column`, a [`Point`], as `centroid`.
    ///
    /// Each database computes it on the plane of the geometry's coordinates. MySQL refuses a
    /// centroid for a geographic SRID such as 4326, so there the crate asks for the centroid of
    /// the coordinates and gives it the geometry's SRID.
    #[must_use]
    fn with_centroid(self, column: impl Into<Operand>) -> Self {
        self.with_centroid_as(column, "centroid")
    }

    /// Adds the centroid of `column` as `alias`.
    #[must_use]
    fn with_centroid_as(self, column: impl Into<Operand>, alias: &str) -> Self;
}

/// Adds a selected value to a table query, after `*` when it selects nothing yet.
fn add_selected(query: Builder, value: Result<Raw, Error>, alias: &str) -> Builder {
    match value {
        Ok(value) => {
            let query = if internals::selects_nothing(&query) {
                query.select(["*"])
            } else {
                query
            };
            query.add_select([value.alias(alias)])
        }
        Err(error) => query.filter(failed(&error)),
    }
}

impl SpatialColumns for Builder {
    fn with_distance_as(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
        alias: &str,
    ) -> Self {
        let (a, b) = (column.into(), geometry_or_column.into());
        let value = selected(internals::driver(&self), |driver| {
            distance(false, &a, &b, driver)
        });
        add_selected(self, value, alias)
    }

    fn with_distance_sphere_as(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
        alias: &str,
    ) -> Self {
        let (a, b) = (column.into(), geometry_or_column.into());
        let value = selected(internals::driver(&self), |driver| {
            distance(true, &a, &b, driver)
        });
        add_selected(self, value, alias)
    }

    fn with_centroid_as(self, column: impl Into<Operand>, alias: &str) -> Self {
        let column = column.into();
        let value = selected(internals::driver(&self), |driver| centroid(&column, driver));
        add_selected(self, value, alias)
    }
}

/// The centroid of `column`.
///
/// MySQL computes centroids on the plane only, and refuses a geometry with a geographic SRID
/// such as 4326. There the centroid is computed on the plane of the geometry's coordinates, as
/// PostGIS computes it for a `geometry` and MariaDB for any geometry, and gets the geometry's
/// SRID back.
fn centroid(column: &Operand, driver: Driver) -> Result<String, Error> {
    let column = column.render(driver)?;
    Ok(match driver {
        Driver::MySql => {
            format!("ST_SRID(ST_Centroid(ST_SRID({column}, 0)), ST_SRID({column}))")
        }
        _ => format!("ST_Centroid({column})"),
    })
}

/// The PHP package's `withDistance`, `withDistanceSphere` and `withCentroid` on a model query:
/// each returns the models with the value, as pairs.
///
/// A model in Laravel Rust has no field for a value it doesn't store, so the query reads the
/// model's columns and the value, and [`WithValue::get`] returns `(model, value)` pairs.
/// Call these last, after the conditions and orders. The pairs come without the relations that
/// `with` would load; load them afterwards with `load`. A row whose geometry column is NULL has
/// no value, and reading it fails, so leave such rows out.
///
/// ```no_run
/// # use laravel::model::model;
/// # use laravel_geospatial::{Point, Polygon};
/// # #[model] pub struct Place { pub id: i64, pub name: String, pub location: Option<Point>, pub area: Option<Polygon> }
/// # async fn example() -> laravel::Result<()> {
/// use laravel_geospatial::prelude::*;
/// use laravel_geospatial::{Point, Srid};
///
/// let here = Point::new(51.5032973, -0.1217424).with_srid(Srid::WGS84);
///
/// let places: Vec<(Place, f64)> = Place::query()
///     .filter(Place::location.is_not_null())
///     .order_by_distance_sphere(Place::location, here, "asc")
///     .with_distance_sphere(Place::location, here)
///     .get()
///     .await?;
///
/// for (place, meters) in &places {
///     println!("{} is {meters:.0} m away", place.name);
/// }
/// # Ok(()) }
/// ```
pub trait SpatialValues<M>: Sized {
    /// Each model with the distance between `column` and `geometry_or_column`, as
    /// [`SpatialQuery::where_distance`] measures it.
    fn with_distance(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> WithValue<M, f64>;

    /// Each model with the distance on a sphere between `column` and `geometry_or_column`, in
    /// meters.
    fn with_distance_sphere(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> WithValue<M, f64>;

    /// Each model with the centroid of `column`, computed on the plane of its coordinates, as
    /// [`SpatialColumns::with_centroid`] says.
    fn with_centroid(self, column: impl Into<Operand>) -> WithValue<M, Point>;
}

impl<M: Model> SpatialValues<M> for Builder<M> {
    fn with_distance(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> WithValue<M, f64> {
        let (a, b) = (column.into(), geometry_or_column.into());
        WithValue::new(self, |driver| distance(false, &a, &b, driver))
    }

    fn with_distance_sphere(
        self,
        column: impl Into<Operand>,
        geometry_or_column: impl Into<Operand>,
    ) -> WithValue<M, f64> {
        let (a, b) = (column.into(), geometry_or_column.into());
        WithValue::new(self, |driver| distance(true, &a, &b, driver))
    }

    fn with_centroid(self, column: impl Into<Operand>) -> WithValue<M, Point> {
        let column = column.into();
        WithValue::new(self, |driver| centroid(&column, driver))
    }
}

/// A model query that returns each model with a value, from [`SpatialValues`].
///
/// It takes more conditions, orders, and the spatial methods of [`SpatialQuery`].
#[must_use = "a query does nothing until it runs"]
pub struct WithValue<M, V> {
    query: Builder,
    pair: PhantomData<fn() -> (M, V)>,
}

impl<M, V> Clone for WithValue<M, V> {
    fn clone(&self) -> Self {
        Self {
            query: self.query.clone(),
            pair: PhantomData,
        }
    }
}

impl<M, V> std::fmt::Debug for WithValue<M, V> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WithValue")
            .field("query", &self.query)
            .finish()
    }
}

impl<M: Model, V> WithValue<M, V> {
    fn new(query: Builder<M>, value: impl FnOnce(Driver) -> Result<String, Error>) -> Self {
        let value = selected(internals::driver(&query), value);
        // Every column of the model's table, then the value, which the pairs read by position.
        let query = query.select_column(col(format!("{}.*", M::META.table)));
        let query = match value {
            Ok(value) => query.add_select([value.alias("laravel_geospatial_value")]),
            Err(error) => query.filter(failed(&error)),
        };
        Self {
            query,
            pair: PhantomData,
        }
    }
}

impl<M, V> WithValue<M, V> {
    /// Adds a condition, as a query's `filter` does.
    pub fn filter(mut self, condition: impl IntoCondition) -> Self {
        self.query = self.query.filter(condition);
        self
    }

    /// Adds an order, as a query's `order_by` does.
    pub fn order_by(mut self, order: impl Into<Order>) -> Self {
        self.query = self.query.order_by(order);
        self
    }

    /// Returns at most `limit` pairs.
    pub fn limit(mut self, limit: u64) -> Self {
        self.query = self.query.limit(limit);
        self
    }

    /// Skips the first `offset` pairs.
    pub fn offset(mut self, offset: u64) -> Self {
        self.query = self.query.offset(offset);
        self
    }
}

impl<M: Model, V: Decode + Send + 'static> WithValue<M, V> {
    /// Runs the query and returns every model with its value.
    ///
    /// A row whose geometry column is NULL has no value, so leave such rows out, such as with
    /// `.filter(Place::location.is_not_null())`.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails, such as on SQLite, a row can't be read, or a row's
    /// geometry column is NULL.
    #[track_caller]
    pub fn get(&self) -> impl Future<Output = laravel::Result<Vec<(M, V)>>> + Send + use<M, V> {
        let rows = self.query.get::<Pair<M, V>>();
        async move {
            Ok(rows
                .await?
                .into_iter()
                .map(|pair| (pair.0, pair.1))
                .collect())
        }
    }

    /// Runs the query and returns the first model with its value, if any.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails, the row can't be read, or its geometry column is
    /// NULL.
    #[track_caller]
    pub fn first(
        &self,
    ) -> impl Future<Output = laravel::Result<Option<(M, V)>>> + Send + use<M, V> {
        let row = self.query.first::<Pair<M, V>>();
        async move { Ok(row.await?.map(|pair| (pair.0, pair.1))) }
    }
}

impl<M, V> SpatialQuery for WithValue<M, V> {
    fn __spatial_driver(&self) -> laravel::Result<Driver> {
        internals::driver(&self.query)
    }

    fn __spatial_filter(self, condition: Raw) -> Self {
        self.filter(condition)
    }

    fn __spatial_order(self, order: Order) -> Self {
        self.order_by(order)
    }
}

/// A model and the value in the row's last column.
struct Pair<M, V>(M, V);

impl<M: Model, V: Decode> FromRow for Pair<M, V> {
    fn from_row(row: &AnyRow) -> laravel::Result<Self> {
        let last = row.len().checked_sub(1).ok_or_else(|| {
            laravel::Error::msg("a model's row with a spatial value has no columns")
        })?;
        // A NULL geometry has no distance or centroid, which the pair can't hold.
        let value = row.try_get::<Option<V>>(last)?.ok_or_else(|| {
            laravel::Error::msg(
                "laravel-geospatial: a row has no distance or centroid, because its geometry \
                 column is NULL: leave such rows out first, such as with \
                 `.filter(Place::location.is_not_null())`",
            )
        })?;
        Ok(Self(M::from_row(row)?, value))
    }

    fn __read_from(&mut self, connection: &Arc<str>) {
        self.0.__read_from(connection);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_quoted_for_each_database() {
        assert_eq!(
            quote("places.location", Driver::Postgres),
            "\"places\".\"location\""
        );
        assert_eq!(quote("location", Driver::MySql), "`location`");
        assert_eq!(quote("odd`name", Driver::MariaDb), "`odd``name`");
        assert_eq!(quote("odd\"name", Driver::Postgres), "\"odd\"\"name\"");
    }

    #[test]
    fn operators_are_checked() {
        assert_eq!(operator("<"), Ok("<"));
        assert_eq!(operator(" != "), Ok("<>"));
        assert!(matches!(operator("<=>"), Err(Error::Query(message)) if message.contains("`<=>`")));
        assert!(operator("< 1; drop table places").is_err());
    }

    #[test]
    fn directions_are_checked() {
        assert_eq!(direction("DESC"), Ok(Direction::Desc));
        assert!(direction("down").is_err());
    }

    #[test]
    fn geometries_are_written_for_each_database() -> Result<(), Error> {
        let point = Operand::from(Point {
            latitude: 50.0,
            longitude: 10.0,
            srid: 4326,
        });

        assert_eq!(
            point.render(Driver::Postgres)?,
            "'0101000020E610000000000000000024400000000000004940'::geometry"
        );
        assert_eq!(
            point.render(Driver::MySql)?,
            "X'E6100000010100000000000000000024400000000000004940'"
        );
        assert_eq!(
            Operand::from("location").render(Driver::Postgres)?,
            "\"location\"::geometry"
        );
        assert_eq!(
            Operand::sql("POINT(lng, lat)").render(Driver::MariaDb)?,
            "POINT(lng, lat)"
        );
        Ok(())
    }

    #[test]
    fn mysql_refuses_latitudes_that_srid_4326_does_not_have() {
        let point = Operand::from(Point {
            latitude: 91.0,
            longitude: 0.0,
            srid: 4326,
        });

        assert!(matches!(
            point.render(Driver::MySql),
            Err(Error::OutOfRange {
                coordinate: "latitude",
                ..
            })
        ));
        assert!(point.render(Driver::MariaDb).is_ok());
        assert!(point.render(Driver::Postgres).is_ok());
    }

    #[test]
    fn centroids_are_planar_on_every_database() -> Result<(), Error> {
        let area = Operand::from("area");

        assert_eq!(
            centroid(&area, Driver::Postgres)?,
            "ST_Centroid(\"area\"::geometry)"
        );
        assert_eq!(
            centroid(&area, Driver::MySql)?,
            "ST_SRID(ST_Centroid(ST_SRID(`area`, 0)), ST_SRID(`area`))"
        );
        assert_eq!(centroid(&area, Driver::MariaDb)?, "ST_Centroid(`area`)");
        Ok(())
    }
}
