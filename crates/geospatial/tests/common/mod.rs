//! The models, factory and databases the integration tests share.
//!
//! Every test runs on SQLite. It also runs on PostgreSQL with PostGIS when
//! `LARAVEL_GEOSPATIAL_PGSQL_URL` names a database, such as
//! `postgres://app:secret@127.0.0.1:5432/geospatial_tests`, on MySQL when
//! `LARAVEL_GEOSPATIAL_MYSQL_URL` does, such as `mysql://app:secret@127.0.0.1:3306/geospatial_tests`,
//! and on MariaDB when `LARAVEL_GEOSPATIAL_MARIADB_URL` does, such as
//! `mariadb://app:secret@127.0.0.1:3306/geospatial_tests`. The user must be allowed to create
//! databases, because each test gets a copy, named after the database with a suffix such as
//! `_unit_1`, and on PostgreSQL each copy needs PostGIS, so install it in `template1`. Without a
//! variable, the test on that database passes without doing anything.

#![allow(dead_code, missing_docs)]

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::foundation::ApplicationBuilder;
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::testing::prelude::*;
use laravel_geospatial::prelude::*;
use laravel_geospatial::{
    Geometry, GeometryCollection, GeospatialServiceProvider, LineString, MultiLineString,
    MultiPoint, MultiPolygon, Point, Polygon,
};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

/// The PHP package's test model: a column of each type.
#[model]
pub struct Place {
    pub id: i64,
    pub name: String,
    pub geometry: Option<Geometry>,
    pub point: Option<Point>,
    pub multi_point: Option<MultiPoint>,
    pub line_string: Option<LineString>,
    pub multi_line_string: Option<MultiLineString>,
    pub polygon: Option<Polygon>,
    pub multi_polygon: Option<MultiPolygon>,
    pub geometry_collection: Option<GeometryCollection>,
    pub region: Option<Point>,
    pub longitude: Option<f64>,
    pub latitude: Option<f64>,
}

/// The PHP package's extended geometry class: a type of the application's own, which stores
/// and reads as the point it wraps.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, laravel::Newtype)]
#[serde(transparent)]
pub struct ExtendedPoint(pub Point);

impl ExtendedPoint {
    /// A method the crate's `Point` doesn't have.
    pub fn to_custom_array(self) -> [(&'static str, f64); 2] {
        [
            ("longitude", self.0.longitude),
            ("latitude", self.0.latitude),
        ]
    }
}

impl std::ops::Deref for ExtendedPoint {
    type Target = Point;

    fn deref(&self) -> &Point {
        &self.0
    }
}

/// The places table, read with the extended point.
#[model(table = "places")]
pub struct ExtendedPlace {
    pub id: i64,
    pub name: String,
    pub point: Option<ExtendedPoint>,
}

/// A point on the earth, in a column with SRID 4326 and a spatial index.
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
}

/// The README's validated request: a landmark's name, and its position as GeoJSON.
#[laravel::input(fills = Landmark)]
#[validate(anyone)]
pub struct StoreLandmark {
    #[validate(required, max_length(255))]
    name: String,
    position: Point,
}

/// Stores the landmark that a request sends, and answers with it.
async fn store_landmark(Valid(input): Valid<StoreLandmark>) -> laravel::Result<Json<Landmark>> {
    let landmark = create!(Landmark { ..input }).await?;

    Ok(Json(landmark))
}

fn api(route: &mut Router) {
    route.post("/landmarks", store_landmark);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Sqlite,
    Postgres,
    MySql,
    MariaDb,
}

impl Backend {
    /// The database's URL, or `None` when the tests don't run on it.
    fn url(self) -> Option<String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);

        let variable = match self {
            // A file for each test, so that tests don't wait on each other's write locks.
            Self::Sqlite => {
                return Some(format!(
                    "sqlite://{}/geospatial-{}.sqlite?mode=rwc",
                    env!("CARGO_TARGET_TMPDIR"),
                    NEXT.fetch_add(1, Ordering::SeqCst)
                ));
            }
            Self::Postgres => "LARAVEL_GEOSPATIAL_PGSQL_URL",
            Self::MySql => "LARAVEL_GEOSPATIAL_MYSQL_URL",
            Self::MariaDb => "LARAVEL_GEOSPATIAL_MARIADB_URL",
        };
        std::env::var(variable).ok().filter(|url| !url.is_empty())
    }

    const fn connection(self) -> &'static str {
        match self {
            Self::Sqlite => "sqlite",
            Self::Postgres => "pgsql",
            Self::MySql => "mysql",
            Self::MariaDb => "mariadb",
        }
    }

    /// An application on this database, refreshed with the test migrations, or `None` when the
    /// tests don't run on it.
    pub fn app(self) -> Option<Application> {
        Some(self.configure(&self.url()?).create())
    }

    /// The same, with more environment variables.
    pub fn app_with(self, env: &[(&str, &str)]) -> Option<Application> {
        let mut builder = self.configure(&self.url()?);
        for (key, value) in env {
            builder = builder.with_env(*key, *value);
        }
        Some(builder.create())
    }

    fn configure(self, url: &str) -> ApplicationBuilder {
        Application::configure()
            .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
            .with_providers(|providers| {
                providers.add(GeospatialServiceProvider);
            })
            .with_env("DB_CONNECTION", self.connection())
            .with_env("DATABASE_URL", url)
            .with_migrations(migrations())
            .with_routing(|routing, _| {
                routing.api(api);
            })
            .refresh_database()
    }

    /// The URL of another database for a second connection, if the tests run on it.
    pub fn url_of(self) -> Option<String> {
        self.url()
    }
}
