//! A geometry as a field of a validated request struct, in a booted application on SQLite,
//! PostgreSQL with PostGIS, MySQL and MariaDB.
//!
//! The crate makes a geometry such a field with a hidden part of Laravel's validation, which
//! can change without a word in the upgrade guide. These requests say so when it does.

mod common;

use common::{Backend, Landmark};
use laravel::testing::prelude::*;
use laravel_geospatial::prelude::*;
use laravel_geospatial::{Point, Srid};

/// The README's request: a form or a JSON request sends a geometry as GeoJSON.
async fn a_request_sends_a_geometry(backend: Backend) -> laravel::Result<()> {
    // The landmarks' column has SRID 4326, and a geometry from a request has the default SRID.
    let Some(app) = backend.app_with(&[("GEOSPATIAL_DEFAULT_SRID", "4326")]) else {
        return Ok(());
    };

    app.post("/api/landmarks")
        .json(json!({
            "name": "Big Ben",
            "position": {"type": "Point", "coordinates": [-0.1246, 51.5007]},
        }))
        .await
        .assert_status(200)
        .assert_json(json!({
            "name": "Big Ben",
            "position": {"type": "Point", "coordinates": [-0.1246, 51.5007]},
        }));

    // What isn't GeoJSON is a 422 that names the field, and nothing is stored.
    for position in [
        json!("here"),
        json!({"type": "Point", "coordinates": ["west", 51.5007]}),
        json!({"type": "LineString", "coordinates": [[0.0, 0.0], [1.0, 1.0]]}),
    ] {
        app.post("/api/landmarks")
            .json(json!({"name": "Nowhere", "position": position}))
            .await
            .assert_status(422)
            .assert_invalid(&["position"])
            .assert_valid(&["name"]);
    }

    app.scope(async move || {
        let stored = Landmark::query().get().await?;
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].name, "Big Ben");
        assert_eq!(
            stored[0].position,
            Point::new(51.5007, -0.1246).with_srid(Srid::WGS84)
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn sqlite() -> laravel::Result<()> {
    a_request_sends_a_geometry(Backend::Sqlite).await
}

#[laravel::test]
async fn postgres() -> laravel::Result<()> {
    a_request_sends_a_geometry(Backend::Postgres).await
}

#[laravel::test]
async fn mysql() -> laravel::Result<()> {
    a_request_sends_a_geometry(Backend::MySql).await
}

#[laravel::test]
async fn mariadb() -> laravel::Result<()> {
    a_request_sends_a_geometry(Backend::MariaDb).await
}
