//! Spatial columns, queries and migrations in a booted application, on SQLite, PostgreSQL with
//! PostGIS, MySQL and MariaDB: what each database stores, measures and finds.

mod common;

use common::{Backend, ExtendedPlace, ExtendedPoint, Landmark, Place};
use laravel::db::{self, AssertSqlSafe, Row};
use laravel::model::update;
use laravel_geospatial::prelude::*;
use laravel_geospatial::{
    GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon, Operand, Point,
    Polygon, Srid,
};

/// Runs `scenario` inside an application on `backend`, or does nothing when the tests don't run
/// on that database.
async fn run(
    backend: Backend,
    scenario: impl AsyncFnOnce(Backend) -> laravel::Result<()>,
) -> laravel::Result<()> {
    let Some(app) = backend.app() else {
        return Ok(());
    };
    app.scope(async move || scenario(backend).await).await
}

/// Makes a test of each scenario for each database.
macro_rules! on_every_database {
    ($($scenario:ident),* $(,)?) => {
        mod sqlite {
            $(
                #[laravel::test]
                async fn $scenario() -> laravel::Result<()> {
                    super::run(super::Backend::Sqlite, super::$scenario).await
                }
            )*
        }

        mod postgres {
            $(
                #[laravel::test]
                async fn $scenario() -> laravel::Result<()> {
                    super::run(super::Backend::Postgres, super::$scenario).await
                }
            )*
        }

        mod mysql {
            $(
                #[laravel::test]
                async fn $scenario() -> laravel::Result<()> {
                    super::run(super::Backend::MySql, super::$scenario).await
                }
            )*
        }

        mod mariadb {
            $(
                #[laravel::test]
                async fn $scenario() -> laravel::Result<()> {
                    super::run(super::Backend::MariaDb, super::$scenario).await
                }
            )*
        }
    };
}

on_every_database!(
    every_type_round_trips,
    srid_4326_keeps_latitude_and_longitude_apart,
    sphere_distances_match_known_values,
    plain_distance_follows_each_database,
    filters_and_orders_by_distance,
    relations_filter_rows,
    values_come_with_models_and_rows,
    pairs_leave_out_rows_without_a_value,
    columns_and_sql_operands,
    geography_columns_take_geometry_functions,
    migrations_write_typed_columns_and_indexes,
    errors_name_the_problem,
    the_default_srid_comes_from_the_environment,
    factories_make_points,
    raw_queries_bind_geometries,
    geometries_bind_for_the_default_connections_database,
    geometries_read_as_their_rows_database_sent_them,
    custom_types_wrap_the_geometry_types,
);

fn point(latitude: f64, longitude: f64) -> Point {
    Point {
        latitude,
        longitude,
        srid: 0,
    }
}

fn wgs84(latitude: f64, longitude: f64) -> Point {
    point(latitude, longitude).with_srid(Srid::WGS84)
}

fn line(points: &[(f64, f64)]) -> LineString {
    LineString::new(
        points
            .iter()
            .map(|(latitude, longitude)| point(*latitude, *longitude)),
    )
    .expect("a valid line")
}

/// A polygon from GeoJSON's `[longitude, latitude]` positions.
fn polygon(positions: &[[f64; 2]]) -> Polygon {
    Polygon::new([LineString::new(
        positions
            .iter()
            .map(|[longitude, latitude]| point(*latitude, *longitude)),
    )
    .expect("a valid ring")])
    .expect("a valid polygon")
}

/// The PHP package's test square around (0 0).
fn square() -> Polygon {
    polygon(&[
        [-1.0, -1.0],
        [1.0, -1.0],
        [1.0, 1.0],
        [-1.0, 1.0],
        [-1.0, -1.0],
    ])
}

/// The radius of PostGIS's sphere, and MySQL's for SRID 4326: the mean radius of the WGS 84
/// ellipsoid, (2a + b) / 3.
const WGS84_MEAN_RADIUS: f64 = 6_371_008.771_415_06;

/// The radius of MariaDB's sphere, and MySQL's for SRID 0.
const MARIADB_RADIUS: f64 = 6_370_986.0;

/// The great-circle distance in meters on a sphere of `radius`, by the haversine formula.
fn haversine_on(radius: f64, a: &Point, b: &Point) -> f64 {
    let (phi1, phi2) = (a.latitude.to_radians(), b.latitude.to_radians());
    let (dphi, dlambda) = (phi2 - phi1, (b.longitude - a.longitude).to_radians());
    let h = (dphi / 2.0).sin().powi(2) + phi1.cos() * phi2.cos() * (dlambda / 2.0).sin().powi(2);
    2.0 * radius * h.sqrt().asin()
}

/// The great-circle distance between WGS 84 points, on the sphere of `backend`.
fn haversine(backend: Backend, a: &Point, b: &Point) -> f64 {
    let radius = if backend == Backend::MariaDb {
        MARIADB_RADIUS
    } else {
        WGS84_MEAN_RADIUS
    };
    haversine_on(radius, a, b)
}

fn close(actual: f64, expected: f64, relative: f64) -> bool {
    ((actual - expected) / expected).abs() <= relative
}

/// One row of raw SQL.
async fn row(sql: String) -> laravel::Result<Row> {
    Ok(db::default_connection()?
        .query(AssertSqlSafe(sql))
        .select_one()
        .await?
        .expect("the query returns a row"))
}

fn names(places: &[Place]) -> Vec<&str> {
    places.iter().map(|place| place.name.as_str()).collect()
}

async fn every_type_round_trips(_backend: Backend) -> laravel::Result<()> {
    let holed = Polygon::new([
        line(&[
            (0.0, 0.0),
            (0.0, 10.0),
            (10.0, 10.0),
            (10.0, 0.0),
            (0.0, 0.0),
        ]),
        line(&[(2.0, 2.0), (2.0, 4.0), (4.0, 4.0), (2.0, 2.0)]),
    ])?;
    let lines = MultiLineString::new([
        line(&[(0.0, 0.0), (1.0, 1.0)]),
        line(&[(2.0, 2.0), (3.0, 3.0), (4.0, 4.0)]),
    ])?;
    let polygons = MultiPolygon::new([holed.clone(), square()])?;
    let points = MultiPoint::new([point(1.0, 2.0), point(-3.5, 4.25)])?;
    // Negative zero and a coordinate near the largest f64.
    let extreme = point(-0.0, 1.0e300);
    let nested = GeometryCollection::new([
        GeometryCollection::new([point(1.0, 2.0).into_geometry()])?.into_geometry(),
        line(&[(0.0, 0.0), (1.0, 1.0)]).into_geometry(),
        holed.clone().into_geometry(),
    ])?;
    // MariaDB's `ST_GeomFromText` refuses a collection within a collection, but stores one that
    // arrives in its binary format.
    let collection = nested;
    let london_eye = wgs84(51.5032973, -0.1217424);

    let created = Place::create()
        .name("every type")
        .geometry(holed.clone().into_geometry())
        .point(extreme)
        .multi_point(points.clone())
        .line_string(line(&[(0.0, 180.0), (1.0, 179.0)]))
        .multi_line_string(lines.clone())
        .polygon(holed.clone())
        .multi_polygon(polygons.clone())
        .geometry_collection(collection.clone())
        .region(london_eye)
        .await?;
    let mut read = Place::find_or_fail(created.id).await?;

    assert_eq!(read.geometry, Some(holed.clone().into_geometry()));
    assert_eq!(read.point, Some(extreme));
    assert!(
        read.point
            .is_some_and(|point| point.latitude.is_sign_negative())
    );
    assert_eq!(read.multi_point, Some(points));
    assert_eq!(read.line_string, Some(line(&[(0.0, 180.0), (1.0, 179.0)])));
    assert_eq!(read.multi_line_string, Some(lines));
    assert_eq!(read.polygon, Some(holed.clone()));
    assert_eq!(read.multi_polygon, Some(polygons));
    assert_eq!(read.geometry_collection, Some(collection));
    assert_eq!(read.region, Some(london_eye));

    // An update writes only what changed, and NULL for `None`.
    let empty = GeometryCollection::empty();
    update!(read {
        point: Some(point(3.0, 4.0)),
        polygon: None,
        geometry: Some(empty.clone().into_geometry()),
        geometry_collection: Some(empty.clone()),
    })
    .await?;
    let again = Place::find_or_fail(created.id).await?;
    assert_eq!(again.point, Some(point(3.0, 4.0)));
    assert_eq!(again.polygon, None);
    assert_eq!(again.geometry, Some(empty.clone().into_geometry()));
    assert_eq!(again.geometry_collection, Some(empty));
    assert_eq!(again.line_string, read.line_string);

    // A model with NULL everywhere.
    let bare = Place::create().name("nothing").await?;
    let bare = Place::find_or_fail(bare.id).await?;
    assert_eq!((bare.point, bare.geometry, bare.region), (None, None, None));
    Ok(())
}

async fn srid_4326_keeps_latitude_and_longitude_apart(backend: Backend) -> laravel::Result<()> {
    if backend == Backend::Sqlite {
        return Ok(());
    }
    let london_eye = wgs84(51.5032973, -0.1217424);
    let stored = Landmark::create()
        .name("London Eye")
        .position(london_eye)
        .await?;

    // The database's own reading of the point this crate stored.
    let coordinates = match backend {
        Backend::MySql => "ST_Latitude(position), ST_Longitude(position)",
        _ => "ST_Y(position), ST_X(position)",
    };
    let read = row(format!(
        "select {coordinates} from landmarks where id = {}",
        stored.id
    ))
    .await?;
    assert_eq!(read.try_get::<f64>(0)?, 51.5032973);
    assert_eq!(read.try_get::<f64>(1)?, -0.1217424);

    // And a point the database made itself from text, in its own axis order: MySQL reads
    // SRID 4326 latitude first, the others longitude first.
    let made = match backend {
        Backend::MySql => "ST_GeomFromText('POINT(51.5032973 -0.1217424)', 4326)",
        Backend::Postgres => "ST_SetSRID(ST_MakePoint(-0.1217424, 51.5032973), 4326)",
        _ => "ST_GeomFromText('POINT(-0.1217424 51.5032973)', 4326)",
    };
    db::default_connection()?
        .query(AssertSqlSafe(format!(
            "insert into landmarks (name, position) values ('made by the database', {made})"
        )))
        .insert()
        .await?;
    let made = Landmark::query()
        .filter(Landmark::name.eq("made by the database"))
        .first_or_fail()
        .await?;
    assert_eq!(made.position, london_eye);
    Ok(())
}

async fn sphere_distances_match_known_values(backend: Backend) -> laravel::Result<()> {
    if backend == Backend::Sqlite {
        return Ok(());
    }
    let london = wgs84(51.5074, -0.1278);
    let paris = wgs84(48.8566, 2.3522);
    let new_york = wgs84(40.7128, -74.0060);
    let los_angeles = wgs84(34.0522, -118.2437);
    Landmark::create().name("Paris").position(paris).await?;
    Landmark::create()
        .name("Los Angeles")
        .position(los_angeles)
        .await?;

    // What PostGIS's ST_DistanceSphere and MySQL's ST_Distance_Sphere gave for these points in
    // a probe; MariaDB's sphere is 22.8 m smaller, so its distances are 3.6 parts per million
    // shorter.
    let (london_paris, new_york_los_angeles, tolerance) = match backend {
        Backend::MariaDb => (343_555.305_391_292_9, 3_935_737.605_975_668, 1e-12),
        _ => (343_556.533_339_440_2, 3_935_751.673_235_364_7, 1e-12),
    };
    for (from, to, expected) in [
        (&london, "Paris", london_paris),
        (&new_york, "Los Angeles", new_york_los_angeles),
    ] {
        let (landmark, meters) = Landmark::query()
            .filter(Landmark::name.eq(to))
            .with_distance_sphere(Landmark::position, from)
            .first()
            .await?
            .expect("the landmark is there");
        assert!(
            close(meters, expected, tolerance),
            "{to}: {meters} m, expected {expected} m"
        );
        // The haversine formula on the database's sphere.
        assert!(close(
            meters,
            haversine(backend, from, &landmark.position),
            1e-12
        ));
    }

    // The same function on the database's own points gives the same number.
    let (function, make) = match backend {
        Backend::Postgres => (
            "ST_DistanceSphere",
            "ST_SetSRID(ST_MakePoint(-0.1278, 51.5074), 4326)",
        ),
        Backend::MySql => (
            "ST_Distance_Sphere",
            "ST_GeomFromText('POINT(51.5074 -0.1278)', 4326)",
        ),
        _ => (
            "ST_Distance_Sphere",
            "ST_GeomFromText('POINT(-0.1278 51.5074)', 4326)",
        ),
    };
    let own = row(format!(
        "select {function}({make}, position) from landmarks where name = 'Paris'"
    ))
    .await?
    .try_get::<f64>(0)?;
    let (_, meters) = Landmark::query()
        .filter(Landmark::name.eq("Paris"))
        .with_distance_sphere(Landmark::position, london)
        .first()
        .await?
        .expect("Paris is there");
    assert_eq!(meters, own);

    // The PHP package's own example: from (0 0) to (1 1).
    let origin = Place::create()
        .name("origin")
        .point(wgs84(0.0, 0.0))
        .await?;
    let (_, meters) = Place::query()
        .filter(Place::id.eq(origin.id))
        .with_distance_sphere(Place::point, wgs84(1.0, 1.0))
        .first()
        .await?
        .expect("the origin is there");
    let expected = match backend {
        Backend::MariaDb => 157_249.035_723_154_5,
        _ => 157_249.597_768_504_93,
    };
    assert!(close(meters, expected, 1e-12), "{meters}");
    Ok(())
}

async fn plain_distance_follows_each_database(backend: Backend) -> laravel::Result<()> {
    if backend == Backend::Sqlite {
        return Ok(());
    }
    Place::create()
        .name("origin")
        .point(wgs84(0.0, 0.0))
        .await?;
    let (_, distance) = Place::query()
        .with_distance(Place::point, wgs84(1.0, 1.0))
        .first()
        .await?
        .expect("the origin is there");

    // MySQL measures SRID 4326 on the WGS 84 ellipsoid, in meters; PostGIS and MariaDB in
    // degrees on the plane. These are the PHP package's expected values.
    match backend {
        Backend::MySql => assert_eq!(distance, 156_897.799_472_607_93),
        _ => assert_eq!(distance, std::f64::consts::SQRT_2),
    }

    if backend == Backend::MySql {
        // London to Paris on the ellipsoid, as MySQL measured it in a probe, and within two
        // meters of PostGIS's geodesic distance, 343,923.12 m.
        Landmark::create()
            .name("Paris")
            .position(wgs84(48.8566, 2.3522))
            .await?;
        let rows = db::table("landmarks")
            .select(["name"])
            .with_distance("position", wgs84(51.5074, -0.1278))
            .get::<(String, f64)>()
            .await?;
        assert_eq!(rows[0].0, "Paris");
        assert!(close(rows[0].1, 343_924.954_145_931_93, 1e-12));
        assert!((rows[0].1 - 343_923.120_090_99).abs() < 2.0);
    }
    Ok(())
}

async fn filters_and_orders_by_distance(backend: Backend) -> laravel::Result<()> {
    if backend == Backend::Sqlite {
        return Ok(());
    }
    let near = wgs84(0.0, 0.0);
    Place::create().name("near").point(near).await?;
    Place::create().name("far").point(wgs84(50.0, 50.0)).await?;

    // MySQL's distance is in meters here, and the others' in degrees.
    let limit = if backend == Backend::MySql {
        200_000.0
    } else {
        2.0
    };
    let within = Place::query()
        .where_distance(Place::point, wgs84(1.0, 1.0), "<", limit)
        .get()
        .await?;
    assert_eq!(names(&within), ["near"]);
    assert_eq!(within[0].point, Some(near));

    let within = Place::query()
        .where_distance_sphere(Place::point, wgs84(1.0, 1.0), "<", 200_000.0)
        .get()
        .await?;
    assert_eq!(names(&within), ["near"]);

    let outside = Place::query()
        .where_distance_sphere("point", wgs84(1.0, 1.0), ">=", 200_000.0)
        .get()
        .await?;
    assert_eq!(names(&outside), ["far"]);

    for (direction, expected) in [("asc", ["near", "far"]), ("DESC", ["far", "near"])] {
        let ordered = Place::query()
            .order_by_distance(Place::point, wgs84(1.0, 1.0), direction)
            .get()
            .await?;
        assert_eq!(names(&ordered), expected);
        let ordered = Place::query()
            .order_by_distance_sphere("places.point", wgs84(1.0, 1.0), direction)
            .get()
            .await?;
        assert_eq!(names(&ordered), expected);
    }
    Ok(())
}

async fn relations_filter_rows(backend: Backend) -> laravel::Result<()> {
    if backend == Backend::Sqlite {
        return Ok(());
    }
    let inside = wgs84(0.0, 0.0);
    let outside = wgs84(50.0, 50.0);
    Place::create().name("inside").point(inside).await?;
    Place::create().name("outside").point(outside).await?;
    let square = square().with_srid(Srid::WGS84);

    let found = Place::query()
        .where_within(Place::point, &square)
        .get()
        .await?;
    assert_eq!(names(&found), ["inside"]);
    let found = Place::query()
        .where_not_within(Place::point, &square)
        .get()
        .await?;
    assert_eq!(names(&found), ["outside"]);
    let found = Place::query()
        .where_intersects(Place::point, &square)
        .get()
        .await?;
    assert_eq!(names(&found), ["inside"]);
    let found = Place::query()
        .where_equals(Place::point, inside)
        .get()
        .await?;
    assert_eq!(names(&found), ["inside"]);

    // A corner of this square is (0 0).
    let corner = polygon(&[
        [-1.0, -1.0],
        [0.0, -1.0],
        [0.0, 0.0],
        [-1.0, 0.0],
        [-1.0, -1.0],
    ])
    .with_srid(Srid::WGS84);
    let found = Place::query()
        .where_touches(Place::point, &corner)
        .get()
        .await?;
    assert_eq!(names(&found), ["inside"]);

    let small = polygon(&[
        [-1.0, -1.0],
        [-0.5, -1.0],
        [-0.5, -0.5],
        [-1.0, -0.5],
        [-1.0, -1.0],
    ])
    .with_srid(Srid::WGS84);
    Place::create()
        .name("on the corner")
        .point(wgs84(-1.0, -1.0))
        .await?;
    let found = Place::query()
        .where_disjoint(Place::point, &small)
        .order_by(Place::id.asc())
        .get()
        .await?;
    assert_eq!(names(&found), ["inside", "outside"]);

    let area = Place::create().name("area").polygon(square.clone()).await?;
    let found = Place::query()
        .where_contains(Place::polygon, inside)
        .get()
        .await?;
    assert_eq!(names(&found), ["area"]);
    let found = Place::query()
        .where_contains(Place::polygon, outside)
        .get()
        .await?;
    assert!(found.is_empty());
    let found = Place::query()
        .where_not_contains(Place::polygon, outside)
        .get()
        .await?;
    assert_eq!(names(&found), ["area"]);
    let found = Place::query()
        .where_not_contains(Place::polygon, inside)
        .get()
        .await?;
    assert!(found.is_empty());

    Place::create()
        .name("crossing")
        .line_string(line(&[(0.0, 0.0), (0.0, 2.0)]).with_srid(Srid::WGS84))
        .await?;
    Place::create()
        .name("far line")
        .line_string(line(&[(50.0, 50.0), (50.0, 52.0)]).with_srid(Srid::WGS84))
        .await?;
    let found = Place::query()
        .where_crosses(Place::line_string, &square)
        .get()
        .await?;
    assert_eq!(names(&found), ["crossing"]);

    let overlapping = small.clone();
    let apart = polygon(&[
        [-10.0, -10.0],
        [-5.0, -10.0],
        [-5.0, -5.0],
        [-10.0, -5.0],
        [-10.0, -10.0],
    ])
    .with_srid(Srid::WGS84);
    Place::create()
        .name("overlapping")
        .polygon(overlapping)
        .await?;
    Place::create().name("apart").polygon(apart).await?;
    let kite = polygon(&[
        [-0.75, -0.75],
        [1.0, -1.0],
        [1.0, 1.0],
        [-1.0, 1.0],
        [-0.75, -0.75],
    ])
    .with_srid(Srid::WGS84);
    let found = Place::query()
        .where_overlaps(Place::polygon, &kite)
        .get()
        .await?;
    assert_eq!(names(&found), ["overlapping"]);

    // SRIDs: the column takes any.
    Place::create()
        .name("no srid")
        .point(point(5.0, 5.0))
        .await?;
    let found = Place::query()
        .where_srid(Place::point, "=", 0)
        .get()
        .await?;
    assert_eq!(names(&found), ["no srid"]);
    let found = Place::query()
        .where_srid(Place::point, "=", Srid::WGS84)
        .order_by(Place::id.asc())
        .get()
        .await?;
    assert_eq!(names(&found), ["inside", "outside", "on the corner"]);
    let _ = area;
    Ok(())
}

/// A row of a table query with a distance.
#[derive(Debug, db::FromRow)]
struct Distanced {
    id: i64,
    name: String,
    distance: f64,
}

#[derive(Debug, db::FromRow)]
struct Far {
    name: String,
    far: f64,
}

#[derive(Debug, db::FromRow)]
struct Centered {
    name: String,
    middle: Point,
}

async fn values_come_with_models_and_rows(backend: Backend) -> laravel::Result<()> {
    if backend == Backend::Sqlite {
        return Ok(());
    }
    let created = Place::create()
        .name("square")
        .polygon(square())
        .point(point(0.0, 0.0))
        .await?;

    let (place, centroid) = Place::query()
        .with_centroid(Place::polygon)
        .first()
        .await?
        .expect("the square is there");
    assert_eq!(place.id, created.id);
    assert_eq!(place.polygon, Some(square()));
    assert_eq!(centroid, point(0.0, 0.0));

    let rows = db::table("places")
        .select(["name"])
        .with_centroid_as("polygon", "middle")
        .get::<Centered>()
        .await?;
    assert_eq!(rows[0].name, "square");
    assert_eq!(rows[0].middle, point(0.0, 0.0));

    // A geographic SRID, for which MySQL computes no centroid by itself: every database gives
    // the centroid of the coordinates, with the SRID.
    let earth = Place::create()
        .name("earth square")
        .polygon(
            polygon(&[
                [10.0, 50.0],
                [12.0, 50.0],
                [12.0, 51.0],
                [10.0, 51.0],
                [10.0, 50.0],
            ])
            .with_srid(Srid::WGS84),
        )
        .await?;
    let (_, centroid) = Place::query()
        .filter(Place::id.eq(earth.id))
        .with_centroid(Place::polygon)
        .first()
        .await?
        .expect("the square is there");
    assert_eq!(centroid.srid, Srid::WGS84);
    assert!((centroid.latitude - 50.5).abs() < 1e-9, "{centroid:?}");
    assert!((centroid.longitude - 11.0).abs() < 1e-9, "{centroid:?}");
    Place::query()
        .filter(Place::id.eq(earth.id))
        .delete()
        .await?;

    // Without a selection, the table query reads every column, then the distance.
    let rows = db::table("places")
        .with_distance("point", point(3.0, 4.0))
        .get::<Distanced>()
        .await?;
    assert_eq!((rows[0].id, rows[0].name.as_str()), (created.id, "square"));
    assert_eq!(rows[0].distance, 5.0);
    let rows = db::table("places")
        .with_distance_as("point", point(3.0, 4.0), "far")
        .get::<Far>()
        .await?;
    assert_eq!((rows[0].name.as_str(), rows[0].far), ("square", 5.0));

    let pairs = Place::query()
        .with_distance(Place::point, point(3.0, 4.0))
        .filter(Place::name.eq("square"))
        .get()
        .await?;
    assert_eq!(pairs.len(), 1);
    assert_eq!((pairs[0].0.id, pairs[0].1), (created.id, 5.0));

    // The PHP package's column against itself, by name and with its table.
    let (_, zero) = Place::query()
        .with_distance("point", "point")
        .first()
        .await?
        .expect("a row");
    assert_eq!(zero, 0.0);
    let (_, zero) = Place::query()
        .with_distance("places.point", "places.point")
        .first()
        .await?
        .expect("a row");
    assert_eq!(zero, 0.0);
    Ok(())
}

async fn pairs_leave_out_rows_without_a_value(backend: Backend) -> laravel::Result<()> {
    if backend == Backend::Sqlite {
        return Ok(());
    }
    Place::create()
        .name("located")
        .point(wgs84(1.0, 1.0))
        .await?;
    Place::create().name("nowhere").await?;
    let here = wgs84(0.0, 0.0);

    // A NULL point has no distance, which the error says, instead of a decoding error.
    let error = Place::query()
        .order_by(Place::id.asc())
        .with_distance_sphere(Place::point, here)
        .get()
        .await
        .expect_err("a place without a point has no distance");
    assert!(
        error.to_string().contains("its geometry column is NULL"),
        "{error}"
    );

    let pairs = Place::query()
        .filter(Place::point.is_not_null())
        .with_distance_sphere(Place::point, here)
        .get()
        .await?;
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].0.name, "located");
    Ok(())
}

async fn columns_and_sql_operands(backend: Backend) -> laravel::Result<()> {
    if backend == Backend::Sqlite {
        return Ok(());
    }
    Place::create()
        .name("square")
        .polygon(square())
        .longitude(0.0)
        .latitude(0.0)
        .await?;
    Place::create()
        .name("elsewhere")
        .polygon(square())
        .longitude(30.0)
        .latitude(30.0)
        .await?;

    // A point that SQL makes from two number columns, as the PHP package's test does.
    let point = match backend {
        Backend::Postgres => Operand::sql("ST_MakePoint(longitude, latitude)"),
        _ => Operand::sql("POINT(longitude, latitude)"),
    };
    let found = Place::query().where_within(point, "polygon").get().await?;
    assert_eq!(names(&found), ["square"]);

    // A model's typed column is qualified with its table.
    let found = Place::query()
        .where_within(Operand::from(Place::point), Place::polygon)
        .get()
        .await?;
    assert!(found.is_empty());
    Ok(())
}

async fn geography_columns_take_geometry_functions(backend: Backend) -> laravel::Result<()> {
    if backend == Backend::Sqlite {
        return Ok(());
    }
    let paris = wgs84(48.8566, 2.3522);
    let london = wgs84(51.5074, -0.1278);
    Place::create().name("Paris").region(paris).await?;

    // On PostgreSQL the column is a geography, which the methods cast to geometry.
    let (place, meters) = Place::query()
        .where_distance_sphere(Place::region, london, "<", 400_000.0)
        .with_distance_sphere(Place::region, london)
        .first()
        .await?
        .expect("Paris is within 400 km");
    assert_eq!(place.region, Some(paris));
    let tolerance = if backend == Backend::MariaDb {
        1e-5
    } else {
        1e-9
    };
    assert!(close(meters, 343_556.533_339_440_2, tolerance));

    let found = Place::query()
        .where_within(Place::region, square().with_srid(Srid::WGS84))
        .get()
        .await?;
    assert!(found.is_empty());
    Ok(())
}

async fn migrations_write_typed_columns_and_indexes(backend: Backend) -> laravel::Result<()> {
    match backend {
        Backend::Sqlite => {
            let definition =
                row("select sql from sqlite_master where name = 'landmarks'".to_owned())
                    .await?
                    .try_get::<String>(0)?;
            assert!(
                definition.contains("`position` geometry not null"),
                "{definition}"
            );
        }
        Backend::Postgres => {
            let types = db::default_connection()?
                .query(AssertSqlSafe(
                    "select attname::text, format_type(atttypid, atttypmod) from pg_attribute \
                     where attrelid in ('places'::regclass, 'landmarks'::regclass) and atttypid in \
                     ('geometry'::regtype, 'geography'::regtype) order by attrelid, attnum"
                        .to_owned(),
                ))
                .select()
                .await?
                .iter()
                .map(|row| Ok((row.try_get::<String>(0)?, row.try_get::<String>(1)?)))
                .collect::<laravel::Result<Vec<_>>>()?;
            let types: Vec<(&str, &str)> = types
                .iter()
                .map(|(a, b)| (a.as_str(), b.as_str()))
                .collect();
            assert_eq!(
                types,
                [
                    ("geometry", "geometry"),
                    ("point", "geometry(Point)"),
                    ("multi_point", "geometry(MultiPoint)"),
                    ("line_string", "geometry(LineString)"),
                    ("multi_line_string", "geometry(MultiLineString)"),
                    ("polygon", "geometry(Polygon)"),
                    ("multi_polygon", "geometry(MultiPolygon)"),
                    ("geometry_collection", "geometry(GeometryCollection)"),
                    ("region", "geography(Point,4326)"),
                    ("position", "geometry(Point,4326)"),
                ]
            );
            let index = row(
                "select indexdef from pg_indexes where indexname = 'landmarks_position_spatialindex'"
                    .to_owned(),
            )
            .await?
            .try_get::<String>(0)?;
            assert!(index.contains("USING gist (\"position\")"), "{index}");
        }
        Backend::MySql | Backend::MariaDb => {
            let created = row("show create table landmarks".to_owned())
                .await?
                .try_get::<String>(1)?;
            if backend == Backend::MySql {
                assert!(
                    created.contains("`position` point NOT NULL /*!80003 SRID 4326 */"),
                    "{created}"
                );
            } else {
                // MariaDB keeps the SRID out of `show create table`, and leaves the column's
                // name out of its catalog, so this reads the table's only geometry column.
                assert!(created.contains("`position` point NOT NULL"), "{created}");
                let column = row(
                    "select SRID, GEOMETRY_TYPE from information_schema.GEOMETRY_COLUMNS \
                     where F_TABLE_SCHEMA = database() and F_TABLE_NAME = 'landmarks'"
                        .to_owned(),
                )
                .await?;
                assert_eq!(
                    (column.try_get::<i64>(0)?, column.try_get::<i64>(1)?),
                    (4326, 1)
                );
            }
            assert!(
                created.contains("SPATIAL KEY `landmarks_position_spatialindex` (`position`)"),
                "{created}"
            );
            let places = row("show create table places".to_owned())
                .await?
                .try_get::<String>(1)?;
            assert!(
                places.contains("`multi_polygon` multipolygon DEFAULT NULL"),
                "{places}"
            );
        }
    }
    Ok(())
}

async fn errors_name_the_problem(backend: Backend) -> laravel::Result<()> {
    // A column holding another type than the field.
    Place::create()
        .name("line")
        .line_string(line(&[(0.0, 0.0), (1.0, 1.0)]))
        .await?;
    let read = row("select line_string from places".to_owned()).await?;
    let error = read.try_get::<Point>(0).unwrap_err().to_string();
    assert!(
        error.contains("expected a Point, got a LineString"),
        "{error}"
    );

    if backend == Backend::Sqlite {
        let error = Place::query()
            .where_within(Place::point, square())
            .get()
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("spatial queries don't run on SQLite"),
            "{error}"
        );
        let error = db::table("places")
            .with_distance("point", point(0.0, 0.0))
            .exists()
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("spatial queries don't run on SQLite"),
            "{error}"
        );
        return Ok(());
    }

    let error = Place::query()
        .where_distance(Place::point, point(0.0, 0.0), "=>", 1.0)
        .get()
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("`=>` isn't a comparison operator"),
        "{error}"
    );
    let error = Place::query()
        .order_by_distance(Place::point, point(0.0, 0.0), "upwards")
        .get()
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("`upwards` isn't an order direction"),
        "{error}"
    );

    // A latitude that SRID 4326 doesn't have.
    let created = Landmark::create()
        .name("beyond the pole")
        .position(wgs84(91.0, 0.0))
        .await;
    match backend {
        Backend::MySql => {
            let error = created.unwrap_err().to_string();
            assert!(
                error.contains("latitude 91 is out of range for SRID 4326"),
                "{error}"
            );
        }
        _ => assert!(created.is_ok()),
    }

    // A point with another SRID than the column's: MySQL refuses SRID 0 too, while PostGIS
    // gives such a point the column's SRID.
    let created = Landmark::create()
        .name("no srid")
        .position(point(1.0, 2.0))
        .await;
    match backend {
        Backend::MySql => {
            let error = created.unwrap_err().to_string();
            assert!(
                error.contains("The SRID of the geometry does not match the SRID of the column"),
                "{error}"
            );
        }
        // The created model holds the row PostgreSQL returned.
        Backend::Postgres => assert_eq!(created?.position.srid, 4326),
        _ => assert!(created.is_ok()),
    }
    let mercator = Landmark::create()
        .name("mercator")
        .position(point(1.0, 2.0).with_srid(Srid::WEB_MERCATOR))
        .await;
    match backend {
        Backend::Postgres => {
            let error = mercator.unwrap_err().to_string();
            assert!(
                error.contains("Geometry SRID (3857) does not match column SRID (4326)"),
                "{error}"
            );
        }
        Backend::MySql => assert!(mercator.is_err()),
        _ => {}
    }
    Ok(())
}

async fn the_default_srid_comes_from_the_environment(backend: Backend) -> laravel::Result<()> {
    assert_eq!(Point::new(1.0, 2.0).srid, 0);
    let Some(app) = backend.app_with(&[("GEOSPATIAL_DEFAULT_SRID", "4326")]) else {
        return Ok(());
    };
    app.scope(async || {
        assert_eq!(Point::new(1.0, 2.0).srid, 4326);
        assert_eq!(GeometryCollection::empty().srid(), 4326);
        assert_eq!(
            Point::from_json(r#"{"type":"Point","coordinates":[1,2]}"#)?.srid,
            4326
        );
        assert_eq!(Point::from_wkt("POINT(1 2)")?.srid, 4326);
        assert_eq!(Point::from_wkt("SRID=3857;POINT(1 2)")?.srid, 3857);
        let parsed: Point = serde_json::from_str(r#"{"type":"Point","coordinates":[1,2]}"#)?;
        assert_eq!(parsed.srid, 4326);
        Ok::<_, laravel::Error>(())
    })
    .await?;
    Ok(())
}

async fn factories_make_points(backend: Backend) -> laravel::Result<()> {
    let landmarks = Landmark::factory().count(5).create().await?;
    for landmark in &landmarks {
        let position = landmark.position;
        assert_eq!(position.srid, 4326);
        assert!((-90.0..=90.0).contains(&position.latitude));
        assert!((-180.0..=180.0).contains(&position.longitude));
    }

    let paris = wgs84(48.8566, 2.3522);
    let near = Landmark::factory()
        .state(move |landmark, fake| landmark.position(fake.point_near(&paris, 5_000.0)))
        .count(20)
        .create()
        .await?;
    // The faker measures on the mean radius of WGS 84, as PostGIS does. A millimeter covers
    // rounding.
    for landmark in &near {
        assert!(haversine_on(WGS84_MEAN_RADIUS, &paris, &landmark.position) <= 5_000.001);
    }
    if backend != Backend::Sqlite {
        let within = Landmark::query()
            .where_distance_sphere(Landmark::position, paris, "<=", 5_000.001)
            .count()
            .await?;
        assert_eq!(within, 20);
    }
    Ok(())
}

async fn raw_queries_bind_geometries(backend: Backend) -> laravel::Result<()> {
    let london_eye = wgs84(51.5032973, -0.1217424);
    // PostgreSQL needs the parameter's type, which its functions don't settle.
    let row = match backend {
        Backend::Postgres => {
            db::query!("select {london_eye}::geometry as g")
                .select_one()
                .await?
        }
        _ => db::query!("select {london_eye} as g").select_one().await?,
    }
    .expect("one row");
    assert_eq!(row.try_get::<Point>("g")?, london_eye);

    db::query!("insert into landmarks (name, position) values ('raw', {london_eye})")
        .insert()
        .await?;
    let stored: Point = db::query!("select position from landmarks where name = 'raw'")
        .scalar()
        .await?
        .expect("the row is there");
    assert_eq!(stored, london_eye);

    // A bound geometry as the argument of a spatial function, as the README writes it for each
    // database. PostgreSQL needs the cast, because it can't tell a geometry from a geography
    // there. MariaDB needs `BINARY`: Laravel Rust sends bytes to MySQL and MariaDB as text,
    // which MySQL's spatial functions take and most of MariaDB's refuse. The refusal is checked
    // too, so that this says so when Laravel Rust sends bytes as bytes again.
    let text = match backend {
        Backend::Sqlite => return Ok(()),
        Backend::Postgres => {
            db::query!("select ST_AsText({london_eye}::geometry)")
                .scalar::<String>()
                .await?
        }
        // MySQL writes SRID 4326 text latitude first unless it is asked not to.
        Backend::MySql => {
            db::query!("select ST_AsText({london_eye}, 'axis-order=long-lat')")
                .scalar::<String>()
                .await?
        }
        Backend::MariaDb => {
            let refused = db::query!("select ST_AsText({london_eye})")
                .scalar::<String>()
                .await
                .expect_err("MariaDB refuses a bound geometry that arrives as text");
            assert!(
                refused
                    .to_string()
                    .contains("Illegal parameter data type varchar for operation 'st_astext'"),
                "{refused}"
            );
            db::query!("select ST_AsText(BINARY {london_eye})")
                .scalar::<String>()
                .await?
        }
    };
    assert_eq!(text.as_deref(), Some("POINT(-0.1217424 51.5032973)"));
    Ok(())
}

/// What a connection received for a bound point, as hexadecimal text.
async fn received(connection: &db::Connection, point: &Point) -> laravel::Result<String> {
    let hex = match connection.driver() {
        db::Driver::Postgres => {
            db::query!(connection, "select upper(encode({point}, 'hex'))")
                .scalar::<String>()
                .await?
        }
        _ => {
            db::query!(connection, "select hex({point})")
                .scalar::<String>()
                .await?
        }
    };
    Ok(hex.expect("one value"))
}

async fn geometries_bind_for_the_default_connections_database(
    backend: Backend,
) -> laravel::Result<()> {
    let point = wgs84(50.0, 10.0);
    let ewkb = "0101000020E610000000000000000024400000000000004940";
    let mysql = "E6100000010100000000000000000024400000000000004940";
    let own = received(&db::default_connection()?, &point).await?;
    assert_eq!(
        own,
        if matches!(backend, Backend::MySql | Backend::MariaDb) {
            mysql
        } else {
            ewkb
        }
    );

    // With SQLite as the default, the format of the application's other connections.
    if backend == Backend::Sqlite {
        let manager = db::manager();
        for (variable, expected) in [
            ("LARAVEL_GEOSPATIAL_MYSQL_URL", mysql),
            ("LARAVEL_GEOSPATIAL_PGSQL_URL", ewkb),
        ] {
            let Some(url) = std::env::var(variable).ok().filter(|url| !url.is_empty()) else {
                continue;
            };
            manager.add_connection(
                "spatial",
                laravel::config::database::ConnectionConfig::new(url),
            );
            let spatial = db::connection("spatial")?;
            assert_eq!(received(&spatial, &point).await?, expected);
            manager.remove_connection("spatial");
        }
    }
    Ok(())
}

/// SQL for a point at latitude 50 and longitude 10 with SRID 4326 that the database makes
/// itself, in its own geometry type where it has one.
fn made_by(driver: db::Driver) -> &'static str {
    match driver {
        db::Driver::Postgres => "select ST_SetSRID(ST_MakePoint(10, 50), 4326) as g",
        // MySQL reads SRID 4326 text latitude first.
        db::Driver::MySql => "select ST_GeomFromText('POINT(50 10)', 4326) as g",
        db::Driver::MariaDb => "select ST_GeomFromText('POINT(10 50)', 4326) as g",
        // SQLite has no geometries: a blob of EWKB.
        db::Driver::Sqlite => "select x'0101000020E610000000000000000024400000000000004940' as g",
    }
}

/// The point that `connection`'s database makes, and how its row starts in `Debug` output.
async fn made_on(connection: &db::Connection) -> laravel::Result<(Point, String)> {
    let row = connection
        .query(AssertSqlSafe(made_by(connection.driver()).to_owned()))
        .select_one()
        .await?
        .expect("the query returns a row");
    let shown = format!("{row:?}");
    Ok((
        row.try_get("g")?,
        shown
            .chars()
            .take_while(|c| *c != '{' && *c != ' ')
            .collect(),
    ))
}

/// PostGIS and MySQL both call the column's type `geometry`, and send different bytes for it.
/// A geometry is read as the database of its row sent it, whatever the default connection is.
async fn geometries_read_as_their_rows_database_sent_them(backend: Backend) -> laravel::Result<()> {
    let point = wgs84(50.0, 10.0);
    let (read, shown) = made_on(&db::default_connection()?).await?;
    assert_eq!(read, point);
    // A row keeps its database to itself, and the crate tells by the start of the row's
    // `Debug` output. This says so when the framework changes it.
    let database = match backend {
        Backend::Sqlite => "Row(Sqlite(",
        Backend::Postgres => "Row(Postgres(",
        Backend::MySql | Backend::MariaDb => "Row(MySql(",
    };
    assert!(shown.starts_with(database), "{shown}");

    // One geometry's MySQL bytes are also EWKB, of another point: a point with SRID 8192, which
    // MariaDB takes and MySQL has no reference system for. Read as its database sent it, it is
    // itself.
    if backend == Backend::MariaDb {
        let row = row("select ST_GeomFromText('POINT(10 50)', 8192) as g".to_owned()).await?;
        let read: Point = row.try_get("g")?;
        assert_eq!(
            read,
            Point {
                latitude: 50.0,
                longitude: 10.0,
                srid: 8192
            }
        );
    }

    // With SQLite as the default connection, a row of each other database.
    if backend == Backend::Sqlite {
        let manager = db::manager();
        for other in [Backend::Postgres, Backend::MySql, Backend::MariaDb] {
            let Some(url) = other.url_of() else {
                continue;
            };
            manager.add_connection(
                "spatial",
                laravel::config::database::ConnectionConfig::new(url),
            );
            let spatial = db::connection("spatial")?;
            assert_eq!(made_on(&spatial).await?.0, point);
            manager.remove_connection("spatial");
        }
    }
    Ok(())
}

async fn custom_types_wrap_the_geometry_types(backend: Backend) -> laravel::Result<()> {
    let london_eye = ExtendedPoint(wgs84(51.5032973, -0.1217424));
    let created = ExtendedPlace::create()
        .name("London Eye")
        .point(london_eye)
        .await?;
    let read = ExtendedPlace::find_or_fail(created.id).await?;

    assert_eq!(read.point, Some(london_eye));
    let point = read.point.expect("the point is there");
    assert_eq!(
        point.to_custom_array(),
        [("longitude", -0.1217424), ("latitude", 51.5032973)]
    );
    // The wrapped point's own methods, through `Deref`.
    assert_eq!(point.to_wkt(), "POINT(-0.1217424 51.5032973)");
    // As JSON, the model's column is the point's GeoJSON.
    assert_eq!(
        serde_json::to_value(&read)?["point"],
        serde_json::json!({"type": "Point", "coordinates": [-0.1217424, 51.5032973]})
    );
    // The same row, read as the crate's point.
    let place = Place::find_or_fail(created.id).await?;
    assert_eq!(place.point, Some(london_eye.0));
    if backend != Backend::Sqlite {
        let found = ExtendedPlace::query()
            .where_equals(ExtendedPlace::point, london_eye.0)
            .get()
            .await?;
        assert_eq!(found.len(), 1);
    }
    Ok(())
}
