# Spatial columns and queries for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-geospatial.svg)](https://crates.io/crates/laravel-geospatial)
[![Documentation](https://docs.rs/laravel-geospatial/badge.svg)](https://docs.rs/laravel-geospatial)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Store points, lines and polygons in [Laravel Rust](https://laravel.com/rust) models, on PostgreSQL with PostGIS, MySQL and MariaDB, and find rows by their distance from a point or by how their shapes relate to another shape:

```rust,no_run
# use laravel::model::model;
# use laravel_geospatial::{Point, Polygon};
# #[model] pub struct Place { pub id: i64, pub name: String, pub location: Option<Point>, pub area: Option<Polygon> }
# async fn example() -> laravel::Result<()> {
use laravel_geospatial::prelude::*;
use laravel_geospatial::{Point, Srid};

let here = Point::new(51.5032973, -0.1217424).with_srid(Srid::WGS84);

// The places within 5 km, nearest first, each with its distance in meters.
let nearby: Vec<(Place, f64)> = Place::query()
    .where_distance_sphere(Place::location, here, "<", 5_000.0)
    .order_by_distance_sphere(Place::location, here, "asc")
    .with_distance_sphere(Place::location, here)
    .get()
    .await?;
# Ok(()) }
```

This is a community package. It isn't affiliated with, or endorsed by, Laravel.

It is the Laravel Rust counterpart of [matanyadaev/laravel-eloquent-spatial](https://github.com/MatanYadaev/laravel-eloquent-spatial) for PHP, and keeps that package's geometry classes, their formats, and its scope names. Laravel Rust doesn't call its models Eloquent, so the crate is called `laravel-geospatial`. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what is different.

- [Requirements](#requirements)
- [Installation](#installation)
    - [PostgreSQL and PostGIS](#postgresql-and-postgis)
- [Configuration](#configuration)
- [Usage](#usage)
    - [Migrations](#migrations)
    - [Models](#models)
    - [Geometry types](#geometry-types)
    - [WKT, WKB and GeoJSON](#wkt-wkb-and-geojson)
    - [Distances](#distances)
    - [How shapes relate](#how-shapes-relate)
    - [Distances and centroids with the rows](#distances-and-centroids-with-the-rows)
    - [Columns, geometries and SQL in queries](#columns-geometries-and-sql-in-queries)
    - [How geometries reach the database](#how-geometries-reach-the-database)
    - [SQLite](#sqlite)
    - [Methods for every geometry type](#methods-for-every-geometry-type)
    - [Your own geometry types](#your-own-geometry-types)
    - [Factories](#factories)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7, with a database driver: `database-postgres`, `database-mysql` or `database-sqlite`
- For Laravel Rust 0.6, use version 0.2 of this crate (`cargo add laravel-geospatial@0.2`); for Laravel Rust 0.2, version 0.1. Laravel Rust 0.3, 0.4 and 0.5 give a package no way to read a geometry column, so there is no version for them
- Rust 1.99 or later
- PostgreSQL with PostGIS 3, MySQL 8, or MariaDB 10.2 or later. The tests run on PostgreSQL 16 with PostGIS 3.4, MySQL 8.0 and MariaDB 10.11.
- SQLite stores geometries, but has no spatial functions: see [SQLite](#sqlite).

## Installation

Add the crate:

```shell
cargo add laravel-geospatial
```

It reads the geometry columns of every database your application enables on `laravel-rust`. Version 0.1 needed its own `database-postgres` or `database-mysql` feature for that. Both features remain and only enable the same feature on `laravel-rust`, so a `Cargo.toml` that names one keeps working.

Some examples below also use `serde`, with its `derive` feature, and `serde_json`. Add them if your application doesn't have them yet:

```shell
cargo add serde serde_json --features serde/derive
```

Register the provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel_geospatial::GeospatialServiceProvider;

let app = Application::configure().with_providers(|providers| {
    providers.add(GeospatialServiceProvider);
});
# let _ = app;
```

The provider reads the [configuration](#configuration): the SRID that new geometries get. The geometry types, model columns, queries and migrations work without it, and then a new geometry has SRID 0.

The spatial methods come from traits, which the prelude imports:

```rust
use laravel_geospatial::prelude::*;
```

- `Spatial` is what every geometry type can do: its SRID, and WKT, WKB and GeoJSON.
- `SpatialQuery` adds the distance and relation filters and orders to every query.
- `SpatialValues` and `SpatialColumns` add `with_distance` and `with_centroid` to model queries and to `db::table` queries.
- `TransactionExt` and `ConnectionExt` add `spatial()` to a migration's transaction and to a connection.
- `FakeGeometry` adds fake points to a factory's `Faker`.

### PostgreSQL and PostGIS

The database needs the PostGIS extension, which a superuser creates once:

```sql
CREATE EXTENSION postgis;
```

A migration can do it with `tx.spatial().ensure_postgis().await?` when your database role may create the extension. It does nothing on MySQL, MariaDB and SQLite.

`migrate:fresh` and a test's `refresh_database()` leave what belongs to an extension in place, so PostGIS and its `geography_columns` and `geometry_columns` views stay when Laravel Rust empties the database. Version 0.1 of this crate asked you to detach the two views from the extension, because Laravel Rust 0.2 dropped every view. That step is gone.

A test's `refresh_database()` makes a database for each test thread, as a copy of `template1`. Create the extension there too, so that the copies have it.

## Configuration

Add the variable to your `.env` file when new geometries should have an SRID:

```dotenv
GEOSPATIAL_DEFAULT_SRID=4326
```

| Variable | Default | What it does |
| --- | --- | --- |
| `GEOSPATIAL_DEFAULT_SRID` | `0` | The SRID of a geometry that nothing gives one: `Point::new(..)`, a collection without members, and WKT or GeoJSON without an SRID |

`laravel_geospatial::default_srid()` returns it. Outside an application, as in a unit test, it is 0.

### Changing the configuration in code

`GeospatialConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so you can set it in `with_config`. Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_geospatial::{GeospatialConfig, GeospatialServiceProvider, Srid};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(GeospatialServiceProvider);
        })
        .with_config(|config, _| {
            config.section_mut::<GeospatialConfig>().default_srid(Srid::WGS84);
        })
}
```

## Usage

### Migrations

`spatial()` on a migration's transaction creates and changes tables like the framework's `schema()`, with spatial columns that have a subtype and an SRID:

```rust,no_run
use laravel::db::Transaction;
use laravel_geospatial::prelude::*;
use laravel_geospatial::{GeometryType, Srid};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.spatial()
        .create("places", |table| {
            table.id();
            table.string("name").unique();
            table.point("location").srid(Srid::WGS84).nullable();
            table.polygon("area").srid(Srid::WGS84).nullable();
            table.geometry("anything").nullable();
            table.geography("route").subtype(GeometryType::LineString).nullable();
            table.double("longitude").nullable();
            table.double("latitude").nullable();
            table.timestamps();
        })
        .await
}
```

The table has every method of the framework's blueprint, and these columns:

| Method | Column |
| --- | --- |
| `geometry(name)` | A geometry of any type, or of the type that `.subtype(..)` says |
| `point`, `line_string`, `polygon`, `multi_point`, `multi_line_string`, `multi_polygon`, `geometry_collection` | A geometry of that type |
| `geography(name)` | On PostgreSQL, a shape on the earth, which PostGIS measures in meters, SRID 4326 unless `.srid(..)` gives another geographic one. On MySQL and MariaDB, a geometry with that SRID |

A spatial column takes `.subtype(GeometryType::Point)`, `.srid(4326)`, `.nullable()`, `.comment(..)`, `.default(..)`, `.after(..)`, `.first()`, `.spatial_index()` and `.change()` in any order. Each database gets its own type:

| Column | PostgreSQL | MySQL | MariaDB |
| --- | --- | --- | --- |
| `point("location").srid(4326)` | `geometry(Point, 4326)` | `point srid 4326` | `point ref_system_id=4326` |
| `geometry("anything")` | `geometry` | `geometry` | `geometry` |
| `geography("route").subtype(GeometryType::LineString)` | `geography(LineString, 4326)` | `linestring srid 4326` | `linestring ref_system_id=4326` |

MySQL refuses a value with another SRID than its column's. PostGIS gives a value with SRID 0 the column's SRID and refuses another one, and MariaDB records the SRID without checking it.

A spatial index is the framework's: `table.spatial_index("location")`, or `.spatial_index()` on the column. PostgreSQL makes a GiST index. MySQL and MariaDB index only a column without NULL, and MySQL uses the index only when the column has an SRID.

`alter` changes a table, and `.change()` gives an existing column a new type:

```rust,no_run
# async fn migrate(tx: &mut laravel::db::Transaction<'_>) -> laravel::Result<()> {
use laravel_geospatial::prelude::*;
use laravel_geospatial::Srid;

tx.spatial()
    .alter("places", |table| {
        table.multi_polygon("area").srid(Srid::WGS84).nullable().change();
        table.line_string("path").srid(Srid::WGS84).nullable();
    })
    .await?;
# Ok(()) }
```

The database converts the values the column already holds, as far as it can: PostGIS makes a multipolygon of each polygon, while MySQL and MariaDB refuse the change as long as the column holds a polygon.

The framework writes each statement and the crate then puts each column's type where the framework wrote `geometry`. `to_sql()` returns the statements without running them. On SQLite, which has no spatial types, a spatial column is the framework's `geometry` column whatever its subtype and SRID, and a spatial index fails the migration.

### Models

A geometry is a model field like any other. Use `Option` for a column that may be NULL:

```rust
use laravel::model::model;
use laravel_geospatial::{Point, Polygon};

#[model]
pub struct Place {
    pub id: i64,
    pub name: String,
    pub location: Option<Point>,
    pub area: Option<Polygon>,
}
```

A field may be a `Point`, `LineString`, `Polygon`, `MultiPoint`, `MultiLineString`, `MultiPolygon` or `GeometryCollection`, or a `Geometry` for a column of any type. Reading a column that holds another type than the field's fails with an error such as `expected a Point, got a LineString`.

Create, read and update places as other models:

```rust,no_run
# use laravel::model::model;
# use laravel_geospatial::{Point, Polygon};
# #[model] pub struct Place { pub id: i64, pub name: String, pub location: Option<Point>, pub area: Option<Polygon> }
# async fn example() -> laravel::Result<()> {
use laravel::model::update;
use laravel_geospatial::prelude::*;
use laravel_geospatial::{LineString, Point, Polygon, Srid};

let london_eye = Place::create()
    .name("London Eye")
    .location(Point::new(51.5032973, -0.1217424).with_srid(Srid::WGS84))
    .await?;

let vatican_city = Place::create()
    .name("Vatican City")
    .area(
        Polygon::new([LineString::new([
            Point::new(41.90746728266806, 12.455363273620605),
            Point::new(41.906636872349075, 12.450309991836548),
            Point::new(41.90197359839437, 12.445632219314575),
            Point::new(41.90027269624499, 12.447413206100464),
            Point::new(41.90000118654431, 12.457906007766724),
            Point::new(41.90281205461268, 12.458517551422117),
            Point::new(41.903107507989986, 12.457584142684937),
            Point::new(41.905918239316286, 12.457734346389769),
            Point::new(41.90637337450963, 12.45572805404663),
            Point::new(41.90746728266806, 12.455363273620605),
        ])?])?
        .with_srid(Srid::WGS84),
    )
    .await?;

let mut place = Place::find_or_fail(london_eye.id).await?;
let location = place.location.expect("the London Eye has a location");
assert_eq!((location.latitude, location.longitude, location.srid), (51.5032973, -0.1217424, 4326));

update!(place {
    location: Some(Point::new(51.5033, -0.1196).with_srid(Srid::WGS84)),
})
.await?;
# let _ = vatican_city;
# Ok(()) }
```

A model is serialized with each geometry as GeoJSON, so `Json(place)` answers with `"location":{"type":"Point","coordinates":[-0.1196,51.5033]}`. A `db::FromRow` struct and `db::query!` read geometry columns the same way.

### Geometry types

| Type | Built with | Holds |
| --- | --- | --- |
| `Point` | `Point::new(latitude, longitude)` | Public fields `latitude`, `longitude` and `srid`; `x()` is the longitude and `y()` the latitude |
| `MultiPoint` | `MultiPoint::new(points)` | `points()`, at least one |
| `LineString` | `LineString::new(points)` | `points()`, at least two |
| `MultiLineString` | `MultiLineString::new(line_strings)` | `line_strings()`, at least one |
| `Polygon` | `Polygon::new(rings)` | `rings()`, at least one: `exterior()`, then the holes, `interiors()` |
| `MultiPolygon` | `MultiPolygon::new(polygons)` | `polygons()`, at least one |
| `GeometryCollection` | `GeometryCollection::new(geometries)` or `GeometryCollection::empty()` | `geometries()`, any number, of any types |
| `Geometry` | `point.into_geometry()`, `Geometry::from(point)` | One of the types above |

`Point::new` takes the latitude first, as the PHP package's `Point` does, while WKT, WKB and GeoJSON write the longitude first. For a projected system, the latitude is the y and the longitude the x.

A collection takes the SRID of its members, and `with_srid` sets the SRID of a geometry and of every geometry within it. `Srid::WGS84` (4326) and `Srid::WEB_MERCATOR` (3857) name the common ones. Indexing reads a member:

```rust
use laravel_geospatial::prelude::*;
use laravel_geospatial::{Geometry, GeometryCollection, LineString, Point, Polygon, Srid};

let square = Polygon::new([LineString::new([
    Point::new(-1.0, -1.0),
    Point::new(-1.0, 1.0),
    Point::new(1.0, 1.0),
    Point::new(1.0, -1.0),
    Point::new(-1.0, -1.0),
])?])?;
let collection = GeometryCollection::new([
    square.into_geometry(),
    Point::new(0.0, 180.0).into_geometry(),
])?
.with_srid(Srid::WGS84);

assert_eq!(collection[1], Geometry::Point(Point::new(0.0, 180.0).with_srid(4326)));
assert_eq!(collection[0].srid(), 4326);
# Ok::<(), laravel_geospatial::Error>(())
```

The constructors and readers refuse what no database stores, with an error that names the problem:

```rust
use laravel_geospatial::{LineString, Point, Polygon};

let error = LineString::new([Point::new(0.0, 0.0)]).unwrap_err();
assert_eq!(error.to_string(), "a LineString needs at least 2 points, got 1");

let open = LineString::new([
    Point::new(0.0, 0.0),
    Point::new(0.0, 1.0),
    Point::new(1.0, 1.0),
    Point::new(1.0, 0.0),
])?;
assert_eq!(
    Polygon::new([open]).unwrap_err().to_string(),
    "ring 0 of the polygon isn't closed: it starts at (0 0) and ends at (0 1)"
);
# Ok::<(), laravel_geospatial::Error>(())
```

They are: fewer members than the type needs, a ring that doesn't end where it starts or has fewer than four points, members with different SRIDs, a coordinate that isn't a finite number, a point without coordinates (only a `GeometryCollection` may be empty), and Z or M coordinates, since the types hold two dimensions.

### WKT, WKB and GeoJSON

Every geometry type writes and reads the three formats:

| Method | Gives or reads |
| --- | --- |
| `to_wkt()`, `to_ewkt()` | `POINT(-0.1217424 51.5032973)`, or PostGIS's `SRID=4326;POINT(..)` |
| `from_wkt(text)` | WKT, or EWKT with its SRID |
| `to_wkb()` | Standard WKB, little-endian, without the SRID |
| `to_ewkb()` | PostGIS's EWKB, with the SRID |
| `to_mysql_wkb()` | What MySQL and MariaDB store: the SRID, then WKB |
| `from_wkb(bytes)` | Any of the three, as bytes or as hexadecimal text |
| `to_json()`, `to_geojson()` | A GeoJSON geometry, as text or as a `serde_json::Value` |
| `to_feature_collection_json()` | A GeoJSON feature collection, with a feature for each geometry of a collection |
| `from_json(text)`, `from_geojson(value)` | A GeoJSON geometry, a feature, or a feature collection, which becomes a `GeometryCollection` |
| `coordinates()` | The GeoJSON `coordinates` |

```rust
use laravel_geospatial::prelude::*;
use laravel_geospatial::{GeometryCollection, Point};

let point = Point::from_wkt("SRID=4326;POINT(180 0)")?;
assert_eq!(point.to_json(), r#"{"type":"Point","coordinates":[180,0]}"#);
assert_eq!(Point::from_wkb(point.to_ewkb())?, point);

let collection = GeometryCollection::from_json(
    r#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[180,0]}}]}"#,
)?;
assert_eq!(collection.to_wkt(), "GEOMETRYCOLLECTION(POINT(180 0))");
# Ok::<(), laravel_geospatial::Error>(())
```

A reader called on a type fails when the input holds another type, and `Geometry` reads every type. WKT and GeoJSON without an SRID get the [default SRID](#configuration), WKB without one gets 0, and `with_srid` gives another. A reader's error names the place, such as ``invalid GeoJSON at `coordinates[1][1]`: expected a number, found a string``.

With serde, every type serializes as a GeoJSON geometry and deserializes from GeoJSON, and it can be a field of a validated request struct, so a form or a JSON request can send one:

```rust,no_run
# use laravel::model::model;
# use laravel_geospatial::Polygon;
# #[model] pub struct Place { pub id: i64, pub name: String, pub location: Option<Point>, pub area: Option<Polygon> }
use laravel::model::create;
use laravel::prelude::*;
use laravel_geospatial::Point;

#[laravel::input(fills = Place)]
#[validate(anyone)]
pub struct StorePlace {
    #[validate(required, max_length(255))]
    name: String,
    location: Point,
}

// `{"name": "Big Ben", "location": {"type": "Point", "coordinates": [-0.1246, 51.5007]}}`
pub async fn store(Valid(input): Valid<StorePlace>) -> laravel::Result<Json<Place>> {
    let place = create!(Place { ..input }).await?;

    Ok(Json(place))
}
```

A `location` that isn't GeoJSON gets a `422` answer that names the field. A geometry from a request has the [default SRID](#configuration). Whole numbers are written without a fraction, `[180,0]`, as PHP's `json_encode` writes them.

### Distances

The PHP package's scopes are methods of every query:

```rust,no_run
# use laravel::model::model;
# use laravel_geospatial::{Point, Polygon};
# #[model] pub struct Place { pub id: i64, pub name: String, pub location: Option<Point>, pub area: Option<Polygon> }
# async fn example() -> laravel::Result<()> {
use laravel_geospatial::prelude::*;
use laravel_geospatial::{Point, Srid};

let here = Point::new(51.5074, -0.1278).with_srid(Srid::WGS84);

let near = Place::query()
    .where_distance_sphere(Place::location, here, "<=", 400_000.0)
    .order_by_distance_sphere(Place::location, here, "desc")
    .get()
    .await?;
# Ok(()) }
```

| Method | SQL |
| --- | --- |
| `where_distance(column, geometry_or_column, operator, value)` | `ST_Distance(..) < ?` |
| `order_by_distance(column, geometry_or_column, "asc" or "desc")` | `order by ST_Distance(..)` |
| `where_distance_sphere(..)`, `order_by_distance_sphere(..)` | `ST_DistanceSphere` on PostgreSQL, `ST_Distance_Sphere` on MySQL and MariaDB |

The operator is one of `=`, `<>`, `!=`, `<`, `<=`, `>` and `>=`. The units of a distance depend on the database and the SRID:

| Database | `ST_Distance` | Sphere distance |
| --- | --- | --- |
| PostgreSQL | The SRID's units on the plane: degrees for 4326 | Meters, on a sphere of 6,371,008.8 m |
| MySQL | Meters on the ellipsoid for a geographic SRID such as 4326, the plane's units for SRID 0 | Meters, on a sphere of 6,371,008.8 m for SRID 4326 and of 6,370,986 m for SRID 0 |
| MariaDB | The plane's units: degrees for 4326 | Meters, on a sphere of 6,370,986 m |

For meters on every database, use the sphere methods with SRID 4326 points. 6,371,008.8 m is the mean radius of the WGS 84 ellipsoid, and MariaDB's smaller sphere makes its distances 3.6 parts per million shorter. A sphere's distance differs from the ellipsoid's by up to about 0.5%. From London (51.5074, -0.1278) to Paris (48.8566, 2.3522), PostGIS and MySQL measure 343,556.5 m on the sphere and MariaDB 343,555.3 m, while the distance on the ellipsoid is 343,923.1 m, which MySQL's `ST_Distance` gives to within 2 m.

The sphere functions need longitudes and latitudes in degrees: PostGIS refuses a projected SRID such as 3857, and MariaDB a latitude outside -90 to 90, so on MariaDB a query fails when it meets a row with such a latitude. MySQL and MariaDB measure a sphere distance between points and multipoints only, and PostGIS between geometries of every type.

### How shapes relate

| Method | Keeps the rows where |
| --- | --- |
| `where_within(column, geometry_or_column)` | The column lies within the other (`ST_Within`) |
| `where_not_within(..)` | It doesn't |
| `where_contains(..)` | The column contains the other (`ST_Contains`) |
| `where_not_contains(..)` | It doesn't |
| `where_touches(..)` | Their boundaries meet and their insides don't (`ST_Touches`) |
| `where_intersects(..)` | They share any point (`ST_Intersects`) |
| `where_crosses(..)` | The column crosses the other, as a road crosses a border (`ST_Crosses`) |
| `where_disjoint(..)` | They share no point (`ST_Disjoint`) |
| `where_overlaps(..)` | They share part of their area and neither contains the other (`ST_Overlaps`) |
| `where_equals(..)` | They are the same shape (`ST_Equals`) |
| `where_srid(column, operator, srid)` | The column's SRID compares with `srid` (`ST_SRID`) |

MariaDB's `ST_Overlaps` also keeps shapes that only touch, such as two squares with a common edge or corner, which PostgreSQL and MySQL don't keep.

```rust,no_run
# use laravel::model::model;
# use laravel_geospatial::{Point, Polygon};
# #[model] pub struct Place { pub id: i64, pub name: String, pub location: Option<Point>, pub area: Option<Polygon> }
# async fn example(square: Polygon) -> laravel::Result<()> {
use laravel_geospatial::prelude::*;
use laravel_geospatial::{Point, Srid};

let inside = Place::query().where_within(Place::location, &square).get().await?;

let around = Place::query()
    .where_contains(Place::area, Point::new(41.9029, 12.4534).with_srid(Srid::WGS84))
    .get()
    .await?;

let wgs84 = Place::query().where_srid(Place::location, "=", Srid::WGS84).count().await?;
# Ok(()) }
```

### Distances and centroids with the rows

`with_distance`, `with_distance_sphere` and `with_centroid` return each model with its value, since a model has no field for a value it doesn't store. Call them after the filters and orders:

```rust,no_run
# use laravel::model::model;
# use laravel_geospatial::{Point, Polygon};
# #[model] pub struct Place { pub id: i64, pub name: String, pub location: Option<Point>, pub area: Option<Polygon> }
# async fn example() -> laravel::Result<()> {
use laravel_geospatial::prelude::*;
use laravel_geospatial::{Point, Srid};

let here = Point::new(51.5074, -0.1278).with_srid(Srid::WGS84);

let places: Vec<(Place, f64)> = Place::query()
    .filter(Place::location.is_not_null())
    .order_by_distance_sphere(Place::location, here, "asc")
    .with_distance_sphere(Place::location, here)
    .limit(10)
    .get()
    .await?;

let middle: Option<(Place, Point)> = Place::query()
    .where_srid(Place::area, "=", Srid::WGS84)
    .with_centroid(Place::area)
    .first()
    .await?;
# Ok(()) }
```

A place without a location has no distance, which a pair can't hold, so leave such rows out, as `is_not_null()` does here. Otherwise the query fails with an error that says so. `where_srid` leaves out the places without an area too, since their SRID is NULL.

The pairs come without the relations that `with` loads. Load them on the models afterwards.

Every database computes a centroid on the plane of the geometry's coordinates. MySQL refuses one for a geographic SRID such as 4326, so there the crate asks for the centroid of the coordinates and gives it the geometry's SRID.

On a `db::table` query, the same methods add the value as a column, after every column of the table when the query selects none, as the PHP package does. `with_distance_as`, `with_distance_sphere_as` and `with_centroid_as` take the column's name, which is `distance` or `centroid` otherwise. A row without a location or an area gets NULL, so those fields are `Option`s:

```rust,no_run
# async fn example() -> laravel::Result<()> {
use laravel::db;
use laravel_geospatial::prelude::*;
use laravel_geospatial::{Point, Srid};

#[derive(db::FromRow)]
struct Nearby {
    name: String,
    meters: Option<f64>,
    middle: Option<Point>,
}

let here = Point::new(51.5074, -0.1278).with_srid(Srid::WGS84);

let rows: Vec<Nearby> = db::table("places")
    .select(["name"])
    .with_distance_sphere_as("location", here, "meters")
    .with_centroid_as("area", "middle")
    .get()
    .await?;
# Ok(()) }
```

### Columns, geometries and SQL in queries

Each side of a method is a column or a geometry:

- A name, `"location"`, or a name with its table, `"places.location"`.
- A model's typed column, `Place::location`, which names its table.
- A geometry, owned or borrowed.
- `Operand::sql(..)`: SQL that gives a geometry, written into the query as it is. Never put a request's input in it.

```rust,no_run
# use laravel::model::model;
# use laravel_geospatial::{Point, Polygon};
# #[model] pub struct Place { pub id: i64, pub name: String, pub location: Option<Point>, pub area: Option<Polygon> }
# async fn example() -> laravel::Result<()> {
use laravel_geospatial::prelude::*;
use laravel_geospatial::Operand;

// Places whose `longitude` and `latitude` number columns put them within their own area, on
// MySQL, where the point needs the area's SRID. MariaDB takes `POINT(longitude, latitude)`,
// and PostgreSQL `ST_SetSRID(ST_MakePoint(longitude, latitude), 4326)`.
let consistent = Place::query()
    .where_within(Operand::sql("ST_SRID(POINT(longitude, latitude), 4326)"), Place::area)
    .get()
    .await?;
# Ok(()) }
```

On PostgreSQL a column is cast to `geometry`, as the PHP package casts it, so a `geography` column takes the same methods. SQL isn't cast.

A method that can't be written, such as one with an unknown operator, or any spatial method on SQLite, keeps its error in the query, and the query fails with it when it runs: ``spatial queries don't run on SQLite, which has no spatial functions``.

### How geometries reach the database

Laravel Rust binds a value without knowing the database it goes to, and PostgreSQL and MySQL take geometries as different bytes. So a geometry binds as the bytes of the database of the current default connection:

| Default connection | A geometry binds as |
| --- | --- |
| PostgreSQL | EWKB, which PostGIS casts to `geometry` and to `geography` by itself |
| MySQL, MariaDB | Their own format, the SRID and then WKB, which needs no conversion function |
| SQLite, or code outside an application | EWKB. When the default connection is SQLite, the application's other connections decide if they are all PostgreSQL, or all MySQL and MariaDB |

The PHP package writes `ST_GeomFromText(.., 4326, 'axis-order=long-lat')` on MySQL 8, because MySQL reads SRID 4326 text and WKB latitude first. MySQL's own format always holds the longitude as x, so a geometry from this crate needs no axis order, and MySQL's `ST_Latitude` and `ST_Longitude` read back what you stored. `ST_GeomFromText` refuses a latitude outside -90 to 90 and a longitude outside -180 to 180 for SRID 4326, and MySQL doesn't check its own format, so the crate checks those ranges on MySQL itself. MySQL's `ST_AsText` writes SRID 4326 latitude first too, so in your own SQL ask for `ST_AsText(location, 'axis-order=long-lat')` when `from_wkt` reads the text, or read the column itself.

A model whose `#[model(connection = "..")]` is a database of the other kind than the default connection's gets bytes it refuses, with an error such as MySQL's `Cannot get geometry object from data you send to the GEOMETRY field` or PostgreSQL's `Invalid endian flag value encountered`. Run its writes in `db::using_connection("..", ..)`, which makes it the default connection for that code.

`db::query!` binds a geometry the same way. PostgreSQL can't tell a bound geometry from a geography in a function's argument, so cast it there: `ST_AsText({location}::geometry)`. On MariaDB, write `BINARY` before a bound geometry in a function's argument: `ST_AsText(BINARY {location})`. Laravel Rust sends bytes to MySQL and MariaDB as text, which MySQL's spatial functions take and nearly all of MariaDB's refuse, with `Illegal parameter data type varchar for operation 'st_astext'`. Queries from this crate's methods know their database, and write their geometries as literals for it.

### SQLite

SQLite has no spatial types, and this crate doesn't load SpatiaLite, which Laravel Rust's SQLite connections don't set up and which stores geometries in its own format. On SQLite:

- A spatial column of a migration is a `geometry` column, which holds the geometry's EWKB, so models store and read geometries, as in a test.
- The spatial methods of a query make it fail with `spatial queries don't run on SQLite`.
- A spatial index fails the migration, as the framework's own does.

### Methods for every geometry type

The PHP package adds methods to every geometry class with `Geometry::macro`. In Rust, write a trait for every type that implements `Spatial`:

```rust
use laravel_geospatial::prelude::*;
use laravel_geospatial::{LineString, Point};

trait Named {
    fn name(&self) -> &'static str;
}

impl<T: Spatial> Named for T {
    fn name(&self) -> &'static str {
        self.geometry_type().name()
    }
}

assert_eq!(Point::new(51.5032973, -0.1217424).name(), "Point");
assert_eq!(LineString::from_wkt("LINESTRING(0 0, 1 1)")?.name(), "LineString");
# Ok::<(), laravel_geospatial::Error>(())
```

### Your own geometry types

The PHP package's extended geometry classes, which `EloquentSpatial::usePoint(..)` puts in its casts, are single-field structs in Rust. Derive `Newtype`, and the struct binds and reads as the geometry it wraps:

```rust
use laravel::model::model;
use laravel::prelude::*;
use laravel_geospatial::Point;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, Newtype)]
#[serde(transparent)]
pub struct ExtendedPoint(pub Point);

impl ExtendedPoint {
    pub fn to_custom_array(self) -> [(&'static str, f64); 2] {
        [("longitude", self.0.longitude), ("latitude", self.0.latitude)]
    }
}

#[model]
pub struct Place {
    pub id: i64,
    pub name: String,
    pub location: Option<ExtendedPoint>,
}
```

A model's field type decides what a column reads as, so the PHP package's check that a stored value has the extended class happens at compile time. Implement `Deref<Target = Point>` to give the struct the point's methods.

### Factories

`FakeGeometry` gives a factory's `Faker` fake positions, which repeat in a test like the framework's own fake data:

| Method | Returns |
| --- | --- |
| `latitude()`, `longitude()` | A latitude from -90 to 90, a longitude from -180 to 180 |
| `point()` | A point anywhere on the earth, with SRID 4326 |
| `point_near(&center, meters)` | A point at most `meters` from `center` on the earth's surface, with `center`'s SRID |

```rust,no_run
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel_geospatial::Point;
use laravel_geospatial::prelude::*;

#[model]
pub struct Landmark {
    pub id: i64,
    pub name: String,
    pub position: Point,
}

#[factory(Landmark)]
pub struct LandmarkFactory;

impl LandmarkFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Landmark> {
        create!(Landmark {
            name: fake.city(),
            position: fake.point(),
        })
    }

    /// Landmarks within `meters` of `center`.
    pub fn near(self, center: Point, meters: f64) -> Self {
        self.state(move |landmark, fake| landmark.position(fake.point_near(&center, meters)))
    }
}
```

## Testing your application

Spatial columns are model columns, so test them as your other models, in tests that [`refresh_database`](https://laravel.com/rust/docs/testing). This test makes its own table in SQLite, so that it runs as it is, in a file such as `tests/places.rs`; yours would get it from your migrations. It needs the `database-sqlite` feature of `laravel-rust`:

```rust,test_harness
use laravel::Application;
use laravel::db;
use laravel::model::model;
use laravel_geospatial::prelude::*;
use laravel_geospatial::{Point, Srid};

#[model]
pub struct Place {
    pub id: i64,
    pub name: String,
    pub location: Option<Point>,
}

fn app() -> Application {
    let file = std::env::temp_dir().join(format!("geospatial-readme-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&file);

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", format!("sqlite://{}?mode=rwc", file.display()))
        .create()
}

#[laravel::test(app = app)]
async fn a_place_keeps_its_location() -> laravel::Result<()> {
    db::default_connection()?
        .spatial()
        .create("places", |table| {
            table.id();
            table.string("name");
            table.point("location").srid(Srid::WGS84).nullable();
        })
        .await?;

    let big_ben = Point::new(51.5007, -0.1246).with_srid(Srid::WGS84);
    let created = Place::create().name("Big Ben").location(big_ben).await?;
    let place = Place::find_or_fail(created.id).await?;

    assert_eq!(place.location, Some(big_ben));
    assert_eq!(
        serde_json::to_value(&place)?["location"],
        serde_json::json!({"type": "Point", "coordinates": [-0.1246, 51.5007]})
    );
    Ok(())
}
```

Distance and relation queries need PostgreSQL with PostGIS, MySQL or MariaDB: point `DB_CONNECTION` and `DATABASE_URL` of your test application at one, whose user may create databases, since `refresh_database()` makes one for each test thread. On PostgreSQL, those databases need PostGIS: see [PostgreSQL and PostGIS](#postgresql-and-postgis).

## Coming from the PHP package

| PHP | Rust |
| --- | --- |
| `$table->geometry('location', subtype: 'point', srid: 4326)` | `table.geometry("location").subtype(GeometryType::Point).srid(4326)`, or `table.point("location").srid(4326)`, in `tx.spatial().create(..)` |
| `$table->geography('area', subtype: 'polygon')` | `table.geography("area").subtype(GeometryType::Polygon)` |
| `$table->spatialIndex('location')` | `table.spatial_index("location")` |
| `use HasSpatial;` and `$casts = ['location' => Point::class]` | A `location: Point` field, or `Option<Point>`; the scopes need nothing on the model |
| `new Point(51.5, -0.12, Srid::WGS84)` | `Point::new(51.5, -0.12).with_srid(Srid::WGS84)` |
| `new LineString([$a, $b], 4326)` | `LineString::new([a, b])?.with_srid(4326)` |
| `$point->latitude`, `$point->srid` | `point.latitude`, `point.srid` |
| `$collection->getGeometries()`, `$collection[1]` | `collection.geometries()`, `collection[1]`; `points()`, `rings()`, `line_strings()`, `polygons()` on the others |
| `Point::fromWkt($wkt, 4326)` | `Point::from_wkt(wkt)?.with_srid(4326)` |
| `Polygon::fromJson($json)`, `Polygon::fromArray($array)` | `Polygon::from_json(json)?`, `Polygon::from_geojson(&value)?` |
| `Point::fromWkb($wkb)` | `Point::from_wkb(wkb)?` |
| `->toWkt()`, `->toJson()`, `->toArray()`, `->toFeatureCollectionJson()`, `->getCoordinates()` | `to_wkt()`, `to_json()`, `to_geojson()`, `to_feature_collection_json()`, `coordinates()` |
| `->toWkb()` | `to_mysql_wkb()`, which is what PHP's `toWkb` returns; `to_wkb()` is standard WKB and `to_ewkb()` PostGIS's |
| `->toSqlExpression($connection)` | Pass the geometry to a method, or bind it in `db::query!` |
| `->withDistance('location', $point, 'meters')` | `.with_distance(Place::location, point)`, which returns `(model, distance)` pairs; `with_distance_as(.., "meters")` on `db::table` |
| `->whereDistance('location', $point, '<', 1000)` | `.where_distance(Place::location, point, "<", 1000.0)` |
| `->orderByDistance('location', $point, 'desc')` | `.order_by_distance(Place::location, point, "desc")` |
| `->withDistanceSphere(..)`, `->whereDistanceSphere(..)`, `->orderByDistanceSphere(..)` | `.with_distance_sphere(..)`, `.where_distance_sphere(..)`, `.order_by_distance_sphere(..)` |
| `->whereWithin(..)`, `->whereNotWithin(..)`, `->whereContains(..)`, `->whereNotContains(..)`, `->whereTouches(..)`, `->whereIntersects(..)`, `->whereCrosses(..)`, `->whereDisjoint(..)`, `->whereOverlaps(..)`, `->whereEquals(..)` | `.where_within(..)`, `.where_not_within(..)`, `.where_contains(..)`, `.where_not_contains(..)`, `.where_touches(..)`, `.where_intersects(..)`, `.where_crosses(..)`, `.where_disjoint(..)`, `.where_overlaps(..)`, `.where_equals(..)` |
| `->whereSrid('location', '=', 4326)` | `.where_srid(Place::location, "=", 4326)` |
| `->withCentroid('area')->withCasts(['centroid' => Point::class])` | `.with_centroid(Place::area)`, which returns `(model, Point)` pairs |
| `DB::raw('POINT(longitude, latitude)')` as a scope's argument | `Operand::sql("POINT(longitude, latitude)")` |
| `EloquentSpatial::setDefaultSrid(Srid::WGS84)` | `GEOSPATIAL_DEFAULT_SRID=4326`, or `GeospatialConfig::default_srid` |
| `Geometry::macro('getName', ..)` | A trait for every `T: Spatial`, see [Methods for every geometry type](#methods-for-every-geometry-type) |
| `EloquentSpatial::usePoint(ExtendedPoint::class)` | A `Newtype` struct as the field's type, see [Your own geometry types](#your-own-geometry-types) |
| The test factories' points | `FakeGeometry`'s `point()` and `point_near(..)` |

What is different:

- The PHP package drops Z and M coordinates, and takes rings that aren't closed, which the databases then refuse. This crate refuses both with an error, so no coordinate is lost.
- A collection takes its members' SRID, and `with_srid` sets every member's. In PHP the members keep their own, and only the collection's is stored.
- A feature collection is written with `"properties":{}`, as GeoJSON wants, where PHP writes `[]`. Both are read.
- Writes on MySQL send MySQL's own format instead of `ST_GeomFromText`, which needs no axis order. The crate checks the SRID 4326 ranges that `ST_GeomFromText` checks. See [How geometries reach the database](#how-geometries-reach-the-database).
- MariaDB's `ST_GeomFromText` refuses a collection within a collection, which this crate stores, because it sends MariaDB's binary format.

Not ported, because they have no meaning in Laravel Rust:

- The Doctrine types, which only let Laravel 10's schema builder read spatial columns.
- Standalone Eloquent: the crate works wherever Laravel Rust's models do.
- `ArrayAccess` writes to a collection, `$collection[0] = $point` and `unset($collection[0])`: build a new collection from `into_geometries()`.
- `originalIsEquivalent`: Laravel Rust compares a model's columns by their bound values, which for a geometry are its bytes.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its unit tests check the formats and the SQL it writes for each database without a server, and its integration tests boot a Laravel Rust application and run every feature on SQLite:

```shell
cargo test -p laravel-geospatial
cargo clippy -p laravel-geospatial --all-targets -- -D warnings
```

The same tests run on PostgreSQL with PostGIS, MySQL and MariaDB when these variables name a database whose user may create databases, since `refresh_database()` makes one for each test thread. MySQL and MariaDB need a grant on the databases whose names start with the test database's, such as `geospatial\_tests%`, and PostgreSQL needs PostGIS in `template1`, which those databases are copies of:

```shell
LARAVEL_GEOSPATIAL_PGSQL_URL=postgres://app:secret@127.0.0.1:5432/geospatial_tests \
LARAVEL_GEOSPATIAL_MYSQL_URL=mysql://app:secret@127.0.0.1:3306/geospatial_tests \
LARAVEL_GEOSPATIAL_MARIADB_URL=mariadb://app:secret@127.0.0.1:3307/geospatial_tests \
cargo test -p laravel-geospatial
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).
