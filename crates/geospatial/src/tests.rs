//! The geometry types and their formats, without a database: the PHP package's expected
//! outputs, the bytes PostGIS and MySQL produced in probes, and every error a reader gives.

use crate::column::{Target, encode};
use crate::{
    Error, Geometry, GeometryCollection, GeometryType, LineString, MultiLineString, MultiPoint,
    MultiPolygon, Point, Polygon, Spatial, Srid,
};

fn point(latitude: f64, longitude: f64) -> Point {
    Point {
        latitude,
        longitude,
        srid: 0,
    }
}

fn line(points: &[(f64, f64)]) -> LineString {
    LineString::new(
        points
            .iter()
            .map(|(latitude, longitude)| point(*latitude, *longitude)),
    )
    .expect("a valid line")
}

/// The PHP package's test polygon: `[[180,0],[179,1],[178,2],[177,3],[180,0]]`.
fn php_polygon() -> Polygon {
    Polygon::new([line(&[
        (0.0, 180.0),
        (1.0, 179.0),
        (2.0, 178.0),
        (3.0, 177.0),
        (0.0, 180.0),
    ])])
    .expect("a valid polygon")
}

fn php_collection() -> GeometryCollection {
    GeometryCollection::new([
        php_polygon().into_geometry(),
        point(0.0, 180.0).into_geometry(),
    ])
    .expect("one SRID")
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hex"))
        .collect()
}

mod wkt {
    use super::*;

    #[test]
    fn writes_what_the_php_package_writes() {
        assert_eq!(point(0.0, 180.0).to_wkt(), "POINT(180 0)");
        assert_eq!(
            line(&[(0.0, 180.0), (1.0, 179.0)]).to_wkt(),
            "LINESTRING(180 0, 179 1)"
        );
        assert_eq!(
            MultiPoint::new([point(0.0, 180.0), point(1.0, 179.0)])
                .unwrap()
                .to_wkt(),
            "MULTIPOINT(180 0, 179 1)"
        );
        assert_eq!(
            php_polygon().to_wkt(),
            "POLYGON((180 0, 179 1, 178 2, 177 3, 180 0))"
        );
        assert_eq!(
            MultiLineString::new([line(&[(0.0, 180.0), (1.0, 179.0)])])
                .unwrap()
                .to_wkt(),
            "MULTILINESTRING((180 0, 179 1))"
        );
        assert_eq!(
            MultiPolygon::new([php_polygon()]).unwrap().to_wkt(),
            "MULTIPOLYGON(((180 0, 179 1, 178 2, 177 3, 180 0)))"
        );
        assert_eq!(
            php_collection().to_wkt(),
            "GEOMETRYCOLLECTION(POLYGON((180 0, 179 1, 178 2, 177 3, 180 0)), POINT(180 0))"
        );
        assert_eq!(
            GeometryCollection::empty().to_wkt(),
            "GEOMETRYCOLLECTION EMPTY"
        );
    }

    #[test]
    fn writes_ewkt_with_the_srid() {
        assert_eq!(
            point(0.0, 180.0).with_srid(Srid::WGS84).to_ewkt(),
            "SRID=4326;POINT(180 0)"
        );
    }

    #[test]
    fn numbers_read_back_exactly() -> Result<(), Error> {
        for value in [
            12.455363273620605,
            -0.1217424,
            1e-300,
            1.7976931348623157e308,
            -0.0,
        ] {
            let written = point(value, value).to_wkt();
            let read = Point::from_wkt(&written)?;
            assert_eq!(read.latitude.to_bits(), value.to_bits(), "{written}");
        }
        Ok(())
    }

    #[test]
    fn reads_ewkt_and_an_srid_that_overrides_it() -> Result<(), Error> {
        let read = Point::from_wkt("SRID=4326;POINT(180 0)")?;
        assert_eq!(read, point(0.0, 180.0).with_srid(4326));

        assert_eq!(
            Point::from_wkt("SRID=4326;POINT(180 0)")?
                .with_srid(3857)
                .srid,
            3857
        );
        assert_eq!(Point::from_wkt("POINT(180 0)")?.srid, 0);
        Ok(())
    }

    #[test]
    fn reads_every_spelling() -> Result<(), Error> {
        assert_eq!(
            Point::from_wkt("  point ( 1.5e1  -2 ) ")?,
            point(-2.0, 15.0)
        );
        assert_eq!(
            MultiPoint::from_wkt("MULTIPOINT((1 2), (3 4))")?,
            MultiPoint::from_wkt("MULTIPOINT(1 2, 3 4)")?
        );
        let nested = GeometryCollection::from_wkt(
            "GEOMCOLLECTION(GEOMETRYCOLLECTION(POINT(1 2)), GEOMETRYCOLLECTION EMPTY, LINESTRING(0 0, 1 1))",
        )?;
        assert_eq!(nested.len(), 3);
        assert_eq!(
            nested.to_wkt(),
            "GEOMETRYCOLLECTION(GEOMETRYCOLLECTION(POINT(1 2)), GEOMETRYCOLLECTION EMPTY, LINESTRING(0 0, 1 1))"
        );
        Ok(())
    }

    #[test]
    fn members_take_the_srid_of_the_text() -> Result<(), Error> {
        let polygon = Polygon::from_wkt("SRID=4326;POLYGON((0 0, 1 0, 1 1, 0 0))")?;

        assert!(
            polygon.rings()[0]
                .points()
                .iter()
                .all(|point| point.srid == 4326)
        );
        Ok(())
    }

    #[test]
    fn errors_name_the_problem() {
        let message = |wkt: &str| Geometry::from_wkt(wkt).unwrap_err().to_string();

        assert_eq!(
            message("POINT(1)"),
            "invalid WKT at byte 7: expected a number, found \")\""
        );
        assert_eq!(
            message("POINT(1 2"),
            "invalid WKT at byte 9: expected `)`, found the end of the text"
        );
        assert_eq!(
            message("CIRCLE(1 2)"),
            "invalid WKT at byte 0: expected a geometry type such as POINT or POLYGON, found \"CIRCLE\""
        );
        assert_eq!(
            message("POINT(1 2) x"),
            "invalid WKT at byte 11: expected the end of the text after the geometry, found \"x\""
        );
        assert_eq!(
            message("POINT(1 x)"),
            "invalid WKT at byte 8: expected a number, found \"x\""
        );
        assert_eq!(
            message("LINESTRING(1 2)"),
            "a LineString needs at least 2 points, got 1"
        );
        assert_eq!(
            message("LINESTRING EMPTY"),
            "a LineString needs at least 2 points, got 0"
        );
        assert_eq!(
            message("MULTIPOLYGON EMPTY"),
            "a MultiPolygon needs at least 1 Polygon, got 0"
        );
        assert_eq!(
            message("POLYGON((0 0, 1 0, 1 1, 0 1))"),
            "ring 0 of the polygon isn't closed: it starts at (0 0) and ends at (0 1)"
        );
        assert_eq!(
            message("POLYGON((0 0, 1 0, 0 0))"),
            "ring 0 of the polygon has 3 points; a ring needs at least 4, with the first repeated as the last"
        );
        assert_eq!(
            message("POINT EMPTY"),
            "POINT EMPTY has no coordinates; only a GeometryCollection may be empty"
        );
        assert_eq!(
            message("POINT Z (1 2 3)"),
            "the WKT has Z coordinates, and laravel-geospatial reads two-dimensional geometries only"
        );
        assert!(message("POINT(1 2 3)").contains("has Z coordinates"));
        assert!(message("POINT(1 2 3 4)").contains("has ZM coordinates"));
        assert!(message("POINTM(1 2 3)").contains("has M coordinates"));
        assert!(message("SRID=x;POINT(1 2)").contains("expected the SRID as a whole number"));
        assert!(message("POINT(1e999 2)").contains("fits in an f64"));
    }

    #[test]
    fn another_type_is_an_error() {
        assert_eq!(
            LineString::from_wkt("POINT(180 0)").unwrap_err(),
            Error::UnexpectedType {
                expected: "LineString",
                found: "Point"
            }
        );
    }

    #[test]
    fn deep_nesting_is_refused() {
        let wkt = format!(
            "{}POINT(1 2){}",
            "GEOMETRYCOLLECTION(".repeat(100),
            ")".repeat(100)
        );

        assert!(
            Geometry::from_wkt(&wkt)
                .unwrap_err()
                .to_string()
                .contains("nest more than 64")
        );
    }
}

mod wkb {
    use super::*;

    /// `SRID=4326;POINT(10 50)`, as PostGIS's `geometry_send` gave it.
    const POSTGIS: &str = "0101000020e610000000000000000024400000000000004940";
    /// The same point as MySQL 8 stored it with `ST_GeomFromText(.., 4326, 'axis-order=long-lat')`.
    const MYSQL: &str = "E6100000010100000000000000000024400000000000004940";

    fn every_type() -> Vec<Geometry> {
        let lines = MultiLineString::new([
            line(&[(0.0, 0.0), (1.0, 1.0)]),
            line(&[(2.0, 2.0), (3.0, 3.0), (4.0, 4.0)]),
        ])
        .unwrap();
        // A polygon with a hole.
        let holed = Polygon::new([
            line(&[
                (0.0, 0.0),
                (0.0, 10.0),
                (10.0, 10.0),
                (10.0, 0.0),
                (0.0, 0.0),
            ]),
            line(&[(2.0, 2.0), (2.0, 4.0), (4.0, 4.0), (2.0, 2.0)]),
        ])
        .unwrap();
        vec![
            point(51.5032973, -0.1217424).into_geometry(),
            point(-0.0, 1.0e300).into_geometry(),
            line(&[(0.0, 180.0), (1.0, 179.0)]).into_geometry(),
            holed.clone().into_geometry(),
            MultiPoint::new([point(1.0, 2.0), point(3.0, 4.0)])
                .unwrap()
                .into_geometry(),
            lines.into_geometry(),
            MultiPolygon::new([holed, php_polygon()])
                .unwrap()
                .into_geometry(),
            php_collection().into_geometry(),
            GeometryCollection::empty().into_geometry(),
            GeometryCollection::new([
                GeometryCollection::new([point(1.0, 2.0).into_geometry()])
                    .unwrap()
                    .into_geometry(),
                GeometryCollection::empty().into_geometry(),
            ])
            .unwrap()
            .into_geometry(),
        ]
    }

    #[test]
    fn every_type_survives_every_format() -> Result<(), Error> {
        for srid in [0, Srid::WGS84] {
            for geometry in every_type() {
                let geometry = geometry.with_srid(srid);
                assert_eq!(Geometry::from_wkb(geometry.to_ewkb())?, geometry);
                assert_eq!(Geometry::from_wkb(geometry.to_mysql_wkb())?, geometry);
                assert_eq!(
                    Geometry::from_wkb(geometry.to_wkb())?,
                    geometry.clone().with_srid(0)
                );
                assert_eq!(
                    Geometry::from_wkt(&geometry.to_ewkt())?.to_ewkt(),
                    geometry.to_ewkt()
                );
            }
        }
        Ok(())
    }

    #[test]
    fn writes_the_bytes_postgis_and_mysql_wrote() {
        let point = point(50.0, 10.0).with_srid(Srid::WGS84);

        assert_eq!(point.to_ewkb(), unhex(POSTGIS));
        assert_eq!(point.to_mysql_wkb(), unhex(MYSQL));
        assert_eq!(
            point.to_wkb(),
            unhex(&format!("{}01000000{}", &POSTGIS[..2], &POSTGIS[18..]))
        );
    }

    #[test]
    fn reads_bytes_and_hexadecimal_text() -> Result<(), Error> {
        let expected = point(50.0, 10.0).with_srid(Srid::WGS84);

        assert_eq!(Point::from_wkb(unhex(POSTGIS))?, expected);
        assert_eq!(Point::from_wkb(POSTGIS)?, expected);
        assert_eq!(Point::from_wkb(format!("\\x{POSTGIS}"))?, expected);
        assert_eq!(Point::from_wkb(unhex(MYSQL))?, expected);
        assert_eq!(Point::from_wkb(MYSQL)?, expected);
        Ok(())
    }

    #[test]
    fn reads_big_endian_wkb() -> Result<(), Error> {
        // A big-endian line of two points.
        let mut bytes = vec![0, 0, 0, 0, 2, 0, 0, 0, 2];
        for value in [1.0_f64, 2.0, 3.0, 4.0] {
            bytes.extend(value.to_be_bytes());
        }

        assert_eq!(
            LineString::from_wkb(bytes)?,
            line(&[(2.0, 1.0), (4.0, 3.0)])
        );
        Ok(())
    }

    #[test]
    fn errors_name_the_problem() {
        let message = |bytes: Vec<u8>| Geometry::from_wkb(bytes).unwrap_err().to_string();
        let ewkb = unhex(POSTGIS);

        assert_eq!(
            message(ewkb[..20].to_vec()),
            "invalid WKB at byte 17: expected a coordinate, found the end of the bytes"
        );
        assert_eq!(
            message([ewkb.clone(), vec![0]].concat()),
            "invalid WKB at byte 25: expected the end of the geometry, found 1 more bytes"
        );
        assert_eq!(
            message(vec![2, 1, 0, 0, 0]),
            "invalid WKB at byte 0: expected a byte order, 0 or 1, found 0x02"
        );
        assert_eq!(
            message(vec![1, 9, 0, 0, 0]),
            "invalid WKB at byte 1: expected a geometry type from 1 to 7, found 9"
        );
        // A line that says it has four billion points.
        assert_eq!(
            message(vec![1, 2, 0, 0, 0, 255, 255, 255, 255]),
            "invalid WKB at byte 5: the geometry says it has 4294967295 points, more than its remaining 0 bytes hold"
        );
        // PostGIS's 3D point, `SRID=4326;POINT(1 2 3)`.
        assert!(
            message(unhex(
                "01010000a0e6100000000000000000f03f00000000000000400000000000000840"
            ))
            .contains("has Z coordinates")
        );
        // An ISO WKB `POINT Z`.
        assert!(message(vec![1, 0xE9, 3, 0, 0]).contains("has Z coordinates"));
        // PostGIS's `POINT EMPTY`.
        assert_eq!(
            message(unhex("0101000000000000000000f87f000000000000f87f")),
            "POINT EMPTY has no coordinates; only a GeometryCollection may be empty"
        );
        // A line in a MultiPoint.
        let mut multi = vec![1, 4, 0, 0, 0, 1, 0, 0, 0];
        multi.extend(line(&[(0.0, 0.0), (1.0, 1.0)]).to_wkb());
        assert_eq!(
            message(multi),
            "invalid WKB at byte 9: expected a Point in the MultiPoint, found a LineString"
        );
    }

    #[test]
    fn another_type_is_an_error() {
        assert_eq!(
            LineString::from_wkb(point(0.0, 180.0).to_wkb()).unwrap_err(),
            Error::UnexpectedType {
                expected: "LineString",
                found: "Point"
            }
        );
    }

    #[test]
    fn deep_nesting_is_refused() {
        let mut bytes = Vec::new();
        for _ in 0..100 {
            bytes.extend([1, 7, 0, 0, 0, 1, 0, 0, 0]);
        }
        bytes.extend(point(1.0, 2.0).to_wkb());

        assert!(
            Geometry::from_wkb(bytes)
                .unwrap_err()
                .to_string()
                .contains("nest more than 64")
        );
    }
}

mod geojson {
    use super::*;

    #[test]
    fn writes_what_the_php_package_writes() {
        assert_eq!(
            point(0.0, 180.0).to_json(),
            r#"{"type":"Point","coordinates":[180,0]}"#
        );
        assert_eq!(
            php_collection().to_json(),
            r#"{"type":"GeometryCollection","geometries":[{"type":"Polygon","coordinates":[[[180,0],[179,1],[178,2],[177,3],[180,0]]]},{"type":"Point","coordinates":[180,0]}]}"#
        );
        // The PHP package writes `"properties":[]`, which GeoJSON readers take for an array.
        assert_eq!(
            php_collection().to_feature_collection_json(),
            r#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{},"geometry":{"type":"Polygon","coordinates":[[[180,0],[179,1],[178,2],[177,3],[180,0]]]}},{"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[180,0]}}]}"#
        );
        assert_eq!(
            point(1.5, 0.5).to_feature_collection_json(),
            r#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[0.5,1.5]}}]}"#
        );
    }

    #[test]
    fn serde_writes_and_reads_geojson() -> Result<(), serde_json::Error> {
        let vatican = Polygon::from_json(
            r#"{"type":"Polygon","coordinates":[[[12.455363273620605,41.90746728266806],[12.450309991836548,41.906636872349075],[12.445632219314575,41.90197359839437],[12.455363273620605,41.90746728266806]]]}"#,
        )
        .unwrap();

        let json = serde_json::to_string(&vatican)?;
        assert_eq!(serde_json::from_str::<Polygon>(&json)?, vatican);
        assert_eq!(vatican.exterior().points()[0].latitude, 41.90746728266806);
        Ok(())
    }

    #[test]
    fn negative_zero_keeps_its_sign() -> Result<(), Error> {
        let json = point(-0.0, 0.0).to_json();
        assert_eq!(json, r#"{"type":"Point","coordinates":[0,-0.0]}"#);
        assert!(Point::from_json(&json)?.latitude.is_sign_negative());
        Ok(())
    }

    #[test]
    fn reads_features_and_feature_collections() -> Result<(), Error> {
        assert_eq!(
            Point::from_json(
                r#"{"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[180,0]}}"#
            )?,
            point(0.0, 180.0)
        );
        // As the PHP package writes it, with `"properties":[]`.
        let written = r#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":[],"geometry":{"type":"Polygon","coordinates":[[[180,0],[179,1],[178,2],[177,3],[180,0]]]}},{"type":"Feature","properties":[],"geometry":{"type":"Point","coordinates":[180,0]}}]}"#;
        assert_eq!(GeometryCollection::from_json(written)?, php_collection());
        assert_eq!(
            GeometryCollection::from_json(written)?
                .with_srid(Srid::WGS84)
                .srid(),
            4326
        );
        Ok(())
    }

    #[test]
    fn coordinates_are_the_geojson_ones() {
        assert_eq!(point(0.0, 180.0).coordinates(), serde_json::json!([180, 0]));
        assert_eq!(
            php_collection().coordinates(),
            serde_json::json!([
                [[[180, 0], [179, 1], [178, 2], [177, 3], [180, 0]]],
                [180, 0]
            ])
        );
    }

    #[test]
    fn errors_name_the_place_in_the_document() {
        let message = |json: &str| Geometry::from_json(json).unwrap_err().to_string();

        assert!(message("invalid-value").starts_with("invalid GeoJSON: the text isn't JSON"));
        assert_eq!(
            message("{}"),
            "invalid GeoJSON: expected a `type` member, such as \"Point\" or \"Feature\""
        );
        assert_eq!(
            message(r#"{"type":"InvalidGeometryType","coordinates":[0,180]}"#),
            "invalid GeoJSON at `type`: \"InvalidGeometryType\" isn't a GeoJSON type; expected one of Point, LineString, Polygon, MultiPoint, MultiLineString, MultiPolygon, GeometryCollection, Feature or FeatureCollection"
        );
        assert_eq!(
            message(r#"{"type":"Point","coordinates":[]}"#),
            "a GeoJSON position with no numbers has no coordinates; only a GeometryCollection may be empty"
        );
        assert_eq!(
            message(r#"{"type":"LineString","coordinates":[[1,2],[3,"x"]]}"#),
            "invalid GeoJSON at `coordinates[1][1]`: expected a number, found a string"
        );
        assert_eq!(
            message(
                r#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":null}]}"#
            ),
            "invalid GeoJSON at `features[0].geometry`: the feature has no geometry"
        );
        assert!(message(r#"{"type":"Point","coordinates":[1,2,3]}"#).contains("has Z coordinates"));
        assert_eq!(
            LineString::from_json(r#"{"type":"Point","coordinates":[0,180]}"#).unwrap_err(),
            Error::UnexpectedType {
                expected: "LineString",
                found: "Point"
            }
        );
    }

    #[test]
    fn serde_errors_name_the_problem() {
        let error =
            serde_json::from_str::<LineString>(r#"{"type":"LineString","coordinates":[[1,2]]}"#)
                .unwrap_err();

        assert_eq!(
            error.to_string(),
            "a LineString needs at least 2 points, got 1"
        );
    }

    #[test]
    fn a_coordinate_that_is_not_a_number_is_a_serde_error() {
        let error = serde_json::to_string(&point(f64::NAN, 0.0)).unwrap_err();

        assert!(error.to_string().contains("isn't a finite number"));
    }
}

mod construction {
    use super::*;

    #[test]
    fn collections_check_their_members() {
        assert_eq!(
            LineString::new([point(0.0, 0.0)]).unwrap_err().to_string(),
            "a LineString needs at least 2 points, got 1"
        );
        assert_eq!(
            MultiPoint::new([]).unwrap_err().to_string(),
            "a MultiPoint needs at least 1 point, got 0"
        );
        assert_eq!(
            Polygon::new([]).unwrap_err().to_string(),
            "a Polygon needs at least 1 ring, got 0"
        );
        assert!(
            GeometryCollection::new(Vec::<Geometry>::new())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn members_with_different_srids_are_an_error() {
        let error =
            LineString::new([point(0.0, 0.0).with_srid(4326), point(1.0, 1.0)]).unwrap_err();

        assert_eq!(
            error.to_string(),
            "the members of the LineString have different SRIDs, 4326 and 0; give them one SRID or set the LineString's with `with_srid`"
        );
    }

    #[test]
    fn a_collection_takes_its_members_srid_and_gives_its_own() {
        let line = LineString::new([
            point(0.0, 0.0).with_srid(4326),
            point(1.0, 1.0).with_srid(4326),
        ])
        .unwrap();
        assert_eq!(line.srid(), 4326);

        let line = line.with_srid(3857);
        assert!(line.points().iter().all(|point| point.srid == 3857));

        let collection = php_collection().with_srid(Srid::WGS84);
        assert_eq!(collection[0].srid(), 4326);
        assert_eq!(collection.geometry_type(), GeometryType::GeometryCollection);
    }

    #[test]
    fn index_reads_members() {
        let collection = php_collection();

        assert_eq!(collection[1], point(0.0, 180.0).into_geometry());
        assert_eq!(php_polygon()[0][1], point(1.0, 179.0));
    }

    #[test]
    fn points_are_latitude_first_and_x_is_the_longitude() {
        let london_eye = Point::new(51.5032973, -0.1217424);

        assert_eq!((london_eye.y(), london_eye.x()), (51.5032973, -0.1217424));
        assert_eq!(london_eye.srid, 0);
    }
}

mod binding {
    use super::*;
    use crate::geometry::sealed::Sealed;

    #[test]
    fn each_database_gets_its_own_bytes() -> Result<(), Error> {
        let point = point(50.0, 10.0).with_srid(Srid::WGS84);

        assert_eq!(encode(point.view(), Target::Postgres)?, point.to_ewkb());
        assert_eq!(encode(point.view(), Target::MySql)?, point.to_mysql_wkb());
        assert_eq!(encode(point.view(), Target::MariaDb)?, point.to_mysql_wkb());
        assert_eq!(encode(point.view(), Target::Other)?, point.to_ewkb());
        Ok(())
    }

    #[test]
    fn mysql_gets_the_srid_4326_ranges_checked() {
        let out_of_range = |latitude: f64, longitude: f64| {
            let point = super::point(latitude, longitude).with_srid(Srid::WGS84);
            encode(point.view(), Target::MySql)
                .err()
                .map(|error| error.to_string())
        };

        assert_eq!(
            out_of_range(91.0, 0.0).as_deref(),
            Some("latitude 91 is out of range for SRID 4326, which takes -90 to 90")
        );
        assert_eq!(
            out_of_range(0.0, 181.0).as_deref(),
            Some("longitude 181 is out of range for SRID 4326, which takes -180 to 180")
        );
        assert_eq!(out_of_range(90.0, 180.0), None);
        assert_eq!(out_of_range(-90.0, -180.0), None);
        // Other SRIDs and MariaDB aren't checked.
        assert!(encode(super::point(91.0, 0.0).view(), Target::MySql).is_ok());
        assert!(
            encode(
                super::point(91.0, 0.0).with_srid(4326).view(),
                Target::MariaDb
            )
            .is_ok()
        );
    }

    #[test]
    fn coordinates_that_are_not_numbers_are_refused() {
        let point = point(f64::NAN, 0.0);

        assert_eq!(
            encode(point.view(), Target::Postgres)
                .unwrap_err()
                .to_string(),
            "latitude NaN isn't a finite number"
        );
    }
}
