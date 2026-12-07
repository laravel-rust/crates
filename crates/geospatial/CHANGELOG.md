# Changelog

All notable changes to `laravel-geospatial` are documented here.

## 0.1.1

Fixes from installing 0.1.0 from crates.io into a new application and running every README example on PostgreSQL with PostGIS, MySQL and MariaDB:

- A model query's `with_distance`, `with_distance_sphere` or `with_centroid` on a row whose geometry column is NULL now fails with an error that says so and how to leave such rows out, instead of a decoding error that suggested an `Option` the pairs can't have. The README's example of these pairs leaves out the places without a location, which made it fail before.
- The README says that some examples use `serde`, with its `derive` feature, and `serde_json`, with the `cargo add` command for them.
- The README's migration has the `longitude` and `latitude` columns that its SQL example reads.
- The README says what `.change()` does with the values a column holds: PostGIS makes multipolygons of polygons, while MySQL and MariaDB refuse the change.

## 0.1.0

First release, the counterpart of [matanyadaev/laravel-eloquent-spatial](https://github.com/MatanYadaev/laravel-eloquent-spatial) 4.8 for PHP:

- `Point`, `MultiPoint`, `LineString`, `MultiLineString`, `Polygon`, `MultiPolygon` and `GeometryCollection`, each with an SRID, and `Geometry` for any of them. The constructors check the members, the rings and the SRIDs, and every error names the problem.
- WKT and PostGIS's EWKT, standard WKB, PostGIS's EWKB and MySQL's stored format, as bytes or hexadecimal text, and GeoJSON geometries, features and feature collections, written as the PHP package writes them, and serde as GeoJSON.
- Geometry fields on `#[model]` structs, nullable with `Option`, which bind as the bytes of the default connection's database and read any of the formats, on PostgreSQL with PostGIS, MySQL, MariaDB and SQLite. On MySQL, SRID 4326 values keep the longitude as x without an axis order, and their ranges are checked as `ST_GeomFromText` checks them.
- Every scope of the PHP package on the query builder, through `SpatialQuery`: `where_distance`, `order_by_distance`, their `_sphere` variants, `where_within`, `where_not_within`, `where_contains`, `where_not_contains`, `where_touches`, `where_intersects`, `where_crosses`, `where_disjoint`, `where_overlaps`, `where_equals` and `where_srid`, written for each database. `with_distance`, `with_distance_sphere` and `with_centroid` return `(model, value)` pairs from model queries and add a column to `db::table` queries. `with_centroid` also works on MySQL for a geographic SRID such as 4326, which MySQL's `ST_Centroid` refuses.
- `spatial()` on transactions and connections for migrations: `geometry` and `geography` columns with a subtype and an SRID, `point` and the other typed columns, and the framework's spatial indexes, on each database.
- `GeospatialServiceProvider` with `GEOSPATIAL_DEFAULT_SRID`, and `FakeGeometry` for factories.
