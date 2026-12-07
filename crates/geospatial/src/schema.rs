//! Geometry and geography columns with a subtype and an SRID, in migrations.
//!
//! Laravel Rust's blueprint has `geometry` and `geography` columns, without a subtype or an
//! SRID. A [`Table`] adds the framework's column under its own name, lets the framework write
//! every statement, then replaces the column's type in them: `geometry(Point, 4326)` on
//! PostgreSQL, `point srid 4326` on MySQL, `point ref_system_id=4326` on MariaDB. Each
//! replacement must find the column's type exactly once, or the change fails without running.
//!
//! SQLite has no spatial types: there the framework's change runs as it is, and a geometry
//! column is a column of blobs.

use std::future::IntoFuture;
use std::ops::{Deref, DerefMut};

use laravel::db::schema::{Blueprint, Change, ColumnDefinition, Schema};
use laravel::db::sqlx::AssertSqlSafe;
use laravel::db::{AnyConnection, AnyQuery, AnyTransaction, Driver, IntoExpr};

use crate::error::Error;
use crate::geometry::GeometryType;
use crate::query::quote;

/// A transaction, erased so that a change needs one lifetime.
pub(crate) trait Statements {
    fn driver(&self) -> Driver;
    fn query(&mut self, sql: String) -> AnyQuery<'_>;
    fn schema(&mut self) -> Schema<'_>;
}

impl Statements for AnyTransaction<'_> {
    fn driver(&self) -> Driver {
        Self::driver(self)
    }

    fn query(&mut self, sql: String) -> AnyQuery<'_> {
        Self::query(self, AssertSqlSafe(sql))
    }

    fn schema(&mut self) -> Schema<'_> {
        Self::schema(self)
    }
}

/// Where a change's statements run: a connection, whose statements commit as they run, or a
/// transaction, such as a migration's.
enum On<'a> {
    Connection(&'a AnyConnection),
    Transaction(&'a mut (dyn Statements + Send + 'a)),
}

impl<'a> On<'a> {
    fn driver(&self) -> Driver {
        match self {
            Self::Connection(connection) => connection.driver(),
            Self::Transaction(tx) => tx.driver(),
        }
    }

    fn query(&mut self, sql: String) -> AnyQuery<'_> {
        match self {
            Self::Connection(connection) => connection.query(AssertSqlSafe(sql)),
            Self::Transaction(tx) => tx.query(sql),
        }
    }

    fn schema(&mut self) -> Schema<'_> {
        match self {
            Self::Connection(connection) => connection.schema(),
            Self::Transaction(tx) => tx.schema(),
        }
    }

    fn into_schema(self) -> Schema<'a> {
        match self {
            Self::Connection(connection) => connection.schema(),
            Self::Transaction(tx) => tx.schema(),
        }
    }
}

/// Adds [`spatial`](Self::spatial) to a transaction, such as a migration's.
pub trait TransactionExt {
    /// The spatial schema changes, in this transaction.
    fn spatial(&mut self) -> SpatialSchema<'_>;
}

impl TransactionExt for AnyTransaction<'_> {
    fn spatial(&mut self) -> SpatialSchema<'_> {
        SpatialSchema {
            on: On::Transaction(self),
        }
    }
}

/// Adds [`spatial`](Self::spatial) to a connection.
pub trait ConnectionExt {
    /// The spatial schema changes, on this connection.
    fn spatial(&self) -> SpatialSchema<'_>;
}

impl ConnectionExt for AnyConnection {
    fn spatial(&self) -> SpatialSchema<'_> {
        SpatialSchema {
            on: On::Connection(self),
        }
    }
}

/// Creates and changes tables with spatial columns, from `spatial()` on a transaction or a
/// connection.
///
/// ```no_run
/// # async fn migrate(tx: &mut laravel::db::AnyTransaction<'_>) -> laravel::Result<()> {
/// use laravel_geospatial::prelude::*;
/// use laravel_geospatial::{GeometryType, Srid};
///
/// tx.spatial()
///     .create("places", |table| {
///         table.id();
///         table.string("name").unique();
///         table.geometry("location").subtype(GeometryType::Point).srid(Srid::WGS84);
///         table.polygon("area").srid(Srid::WGS84).nullable();
///         table.spatial_index("location");
///         table.timestamps();
///     })
///     .await?;
/// # Ok(()) }
/// ```
pub struct SpatialSchema<'a> {
    on: On<'a>,
}

impl std::fmt::Debug for SpatialSchema<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SpatialSchema")
            .field("driver", &self.on.driver())
            .finish_non_exhaustive()
    }
}

impl<'a> SpatialSchema<'a> {
    /// Creates a table with the columns, indexes and constraints that `define` adds, as the
    /// schema's `create` does, with spatial columns that have a subtype and an SRID.
    pub fn create(
        self,
        table: impl Into<String>,
        define: impl FnOnce(&mut Table<'_>),
    ) -> TableChange<'a> {
        TableChange::new(self.on, table.into(), true, define)
    }

    /// Changes a table, as the schema's `alter` does, with spatial columns that have a subtype
    /// and an SRID.
    pub fn alter(
        self,
        table: impl Into<String>,
        define: impl FnOnce(&mut Table<'_>),
    ) -> TableChange<'a> {
        TableChange::new(self.on, table.into(), false, define)
    }

    /// On PostgreSQL, creates the PostGIS extension if the database doesn't have it. That
    /// needs a role that may create it, such as a superuser or, for a trusted install, the
    /// database's owner. On MySQL, MariaDB and SQLite it does nothing.
    ///
    /// # Errors
    ///
    /// Returns an error when PostgreSQL refuses to create the extension.
    pub async fn ensure_postgis(mut self) -> laravel::Result<()> {
        if self.on.driver() == Driver::Postgres {
            self.on
                .query("create extension if not exists postgis".to_owned())
                .statement()
                .await?;
        }
        Ok(())
    }
}

/// A spatial column the closure added, and what its type becomes.
#[derive(Clone, Debug)]
struct ColumnPlan {
    name: String,
    geography: bool,
    subtype: Option<GeometryType>,
    srid: Option<u32>,
}

impl ColumnPlan {
    /// The type the framework writes for the column.
    fn framework_type(&self, driver: Driver) -> &'static str {
        match (self.geography, driver) {
            (false, _) => "geometry",
            (true, Driver::Postgres) => "geography(geometry, 4326)",
            (true, Driver::MariaDb) => "geometry ref_system_id=4326",
            (true, _) => "geometry srid 4326",
        }
    }

    /// The type this crate writes for the column.
    fn sql_type(&self, driver: Driver) -> String {
        let subtype = self.subtype.unwrap_or(GeometryType::Geometry);
        let srid = if self.geography {
            Some(self.srid.unwrap_or(crate::Srid::WGS84))
        } else {
            self.srid
        };
        match driver {
            Driver::Postgres => {
                let name = if self.geography {
                    "geography"
                } else {
                    "geometry"
                };
                match (subtype, srid) {
                    (GeometryType::Geometry, None) => name.to_owned(),
                    (subtype, None) => format!("{name}({})", subtype.name()),
                    (subtype, Some(srid)) => format!("{name}({}, {srid})", subtype.name()),
                }
            }
            _ => {
                let name = subtype.keyword().to_ascii_lowercase();
                match srid {
                    None => name,
                    Some(srid) if driver == Driver::MariaDb => {
                        format!("{name} ref_system_id={srid}")
                    }
                    Some(srid) => format!("{name} srid {srid}"),
                }
            }
        }
    }

    /// Puts the column's type where the framework wrote its own.
    fn swap_into(&self, statements: &mut [String], driver: Driver) -> Result<(), Error> {
        if self.subtype.is_none() && self.srid.is_none() {
            return Ok(());
        }
        let name = quote(&self.name, driver);
        let framework = self.framework_type(driver);
        let wanted = self.sql_type(driver);
        // A changed column's type follows `type` on PostgreSQL.
        let patterns = [
            format!("{name} {framework}"),
            format!("{name} type {framework}"),
        ];
        let mut found = Vec::new();
        for (index, statement) in statements.iter().enumerate() {
            for pattern in &patterns {
                let mut from = 0;
                while let Some(at) = statement[from..].find(pattern.as_str()) {
                    let start = from + at;
                    let end = start + pattern.len();
                    let ends_there = statement[end..]
                        .chars()
                        .next()
                        .is_none_or(|next| matches!(next, ' ' | ',' | ')'));
                    if ends_there {
                        found.push((index, start, pattern.len(), pattern.len() - framework.len()));
                    }
                    from = end;
                }
            }
        }
        let [(index, start, length, prefix)] = found[..] else {
            return Err(Error::Schema(format!(
                "laravel-geospatial expected the type of column `{}` once in the statements, and found it {} times: {}",
                self.name,
                found.len(),
                statements.join("; ")
            )));
        };
        let statement = &mut statements[index];
        let replacement = format!("{}{wanted}", &statement[start..start + prefix]);
        statement.replace_range(start..start + length, &replacement);
        Ok(())
    }
}

/// The blueprint of a table that [`SpatialSchema::create`] creates or
/// [`alter`](SpatialSchema::alter) changes.
///
/// It has every method of Laravel Rust's [`Blueprint`], which it dereferences to. Its
/// [`geometry`](Self::geometry) and [`geography`](Self::geography) replace the blueprint's
/// with columns that take a subtype and an SRID, and [`point`](Self::point) and the methods
/// after it are geometry columns of one subtype.
pub struct Table<'b> {
    blueprint: &'b mut Blueprint,
    plan: &'b mut Vec<ColumnPlan>,
}

impl std::fmt::Debug for Table<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Table")
            .field("spatial_columns", &self.plan)
            .finish_non_exhaustive()
    }
}

impl Deref for Table<'_> {
    type Target = Blueprint;

    fn deref(&self) -> &Blueprint {
        self.blueprint
    }
}

impl DerefMut for Table<'_> {
    fn deref_mut(&mut self) -> &mut Blueprint {
        self.blueprint
    }
}

impl Table<'_> {
    fn add(
        &mut self,
        name: impl Into<String>,
        geography: bool,
        subtype: Option<GeometryType>,
    ) -> SpatialColumn<'_> {
        let name = name.into();
        let definition = if geography {
            self.blueprint.geography(name.clone())
        } else {
            self.blueprint.geometry(name.clone())
        };
        self.plan.push(ColumnPlan {
            name,
            geography,
            subtype,
            srid: None,
        });
        let plan = self
            .plan
            .last_mut()
            .unwrap_or_else(|| unreachable!("a column was just added"));
        SpatialColumn { definition, plan }
    }

    /// A `geometry` column, of any type unless [`subtype`](SpatialColumn::subtype) says one,
    /// with an SRID when [`srid`](SpatialColumn::srid) gives one.
    pub fn geometry(&mut self, name: impl Into<String>) -> SpatialColumn<'_> {
        self.add(name, false, None)
    }

    /// A `geography` column: on PostgreSQL, a shape on the earth, measured in meters, SRID
    /// 4326 unless [`srid`](SpatialColumn::srid) gives another geographic one; on MySQL and
    /// MariaDB, a geometry column with that SRID.
    pub fn geography(&mut self, name: impl Into<String>) -> SpatialColumn<'_> {
        self.add(name, true, None)
    }

    /// A geometry column of points.
    pub fn point(&mut self, name: impl Into<String>) -> SpatialColumn<'_> {
        self.add(name, false, Some(GeometryType::Point))
    }

    /// A geometry column of lines.
    pub fn line_string(&mut self, name: impl Into<String>) -> SpatialColumn<'_> {
        self.add(name, false, Some(GeometryType::LineString))
    }

    /// A geometry column of polygons.
    pub fn polygon(&mut self, name: impl Into<String>) -> SpatialColumn<'_> {
        self.add(name, false, Some(GeometryType::Polygon))
    }

    /// A geometry column of multi-points.
    pub fn multi_point(&mut self, name: impl Into<String>) -> SpatialColumn<'_> {
        self.add(name, false, Some(GeometryType::MultiPoint))
    }

    /// A geometry column of multi-line-strings.
    pub fn multi_line_string(&mut self, name: impl Into<String>) -> SpatialColumn<'_> {
        self.add(name, false, Some(GeometryType::MultiLineString))
    }

    /// A geometry column of multi-polygons.
    pub fn multi_polygon(&mut self, name: impl Into<String>) -> SpatialColumn<'_> {
        self.add(name, false, Some(GeometryType::MultiPolygon))
    }

    /// A geometry column of geometry collections.
    pub fn geometry_collection(&mut self, name: impl Into<String>) -> SpatialColumn<'_> {
        self.add(name, false, Some(GeometryType::GeometryCollection))
    }
}

/// A spatial column of a [`Table`]: its subtype and SRID, and the modifiers of a column.
///
/// The methods every column has, such as `nullable` and `comment`, come in any order. Others
/// of Laravel Rust's [`ColumnDefinition`], which it dereferences to, come last.
pub struct SpatialColumn<'c> {
    definition: &'c mut ColumnDefinition,
    plan: &'c mut ColumnPlan,
}

impl std::fmt::Debug for SpatialColumn<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SpatialColumn")
            .field("plan", &self.plan)
            .finish_non_exhaustive()
    }
}

impl Deref for SpatialColumn<'_> {
    type Target = ColumnDefinition;

    fn deref(&self) -> &ColumnDefinition {
        self.definition
    }
}

impl DerefMut for SpatialColumn<'_> {
    fn deref_mut(&mut self) -> &mut ColumnDefinition {
        self.definition
    }
}

impl SpatialColumn<'_> {
    /// The one type of geometry the column holds, such as [`GeometryType::Point`]. SQLite
    /// ignores it.
    pub fn subtype(&mut self, subtype: GeometryType) -> &mut Self {
        self.plan.subtype = (subtype != GeometryType::Geometry).then_some(subtype);
        self
    }

    /// The SRID of every value in the column, such as [`Srid::WGS84`](crate::Srid::WGS84).
    /// On MySQL, a spatial index is used only on a column with an SRID. SQLite ignores it.
    pub fn srid(&mut self, srid: u32) -> &mut Self {
        self.plan.srid = Some(srid);
        self
    }

    /// Allows NULL in the column. MySQL and MariaDB index only columns without NULL.
    pub fn nullable(&mut self) -> &mut Self {
        self.definition.nullable();
        self
    }

    /// A comment on the column.
    pub fn comment(&mut self, comment: impl Into<String>) -> &mut Self {
        self.definition.comment(comment);
        self
    }

    /// A default value, such as `db::raw!(..)` SQL that gives a geometry.
    pub fn default(&mut self, value: impl IntoExpr) -> &mut Self {
        self.definition.default(value);
        self
    }

    /// On MySQL and MariaDB, puts the column after `column`.
    pub fn after(&mut self, column: impl Into<String>) -> &mut Self {
        self.definition.after(column);
        self
    }

    /// On MySQL and MariaDB, puts the column first.
    pub fn first(&mut self) -> &mut Self {
        self.definition.first();
        self
    }

    /// A spatial index on the column: GiST on PostgreSQL, `spatial index` on MySQL and MariaDB.
    /// SQLite has none, so the change fails there.
    pub fn spatial_index(&mut self) -> &mut Self {
        self.definition.spatial_index();
        self
    }

    /// Changes an existing column to this type, in [`SpatialSchema::alter`].
    pub fn change(&mut self) -> &mut Self {
        self.definition.change();
        self
    }
}

/// A table change from [`SpatialSchema`], which runs when you `.await` it.
#[must_use = "a schema change runs only when you `.await` it"]
pub struct TableChange<'a>(Inner<'a>);

enum Inner<'a> {
    /// SQLite: the framework's change as it is.
    Framework(Change<'a>),
    /// The framework's statements with this crate's types.
    Statements {
        on: On<'a>,
        statements: laravel::Result<Vec<String>>,
    },
}

impl std::fmt::Debug for TableChange<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Inner::Framework(change) => formatter.debug_tuple("TableChange").field(change).finish(),
            Inner::Statements { statements, .. } => formatter
                .debug_tuple("TableChange")
                .field(statements)
                .finish(),
        }
    }
}

impl<'a> TableChange<'a> {
    fn new(
        mut on: On<'a>,
        table: String,
        create: bool,
        define: impl FnOnce(&mut Table<'_>),
    ) -> Self {
        let driver = on.driver();
        let mut plan = Vec::new();
        let define = |blueprint: &mut Blueprint| {
            define(&mut Table {
                blueprint,
                plan: &mut plan,
            });
        };
        if driver == Driver::Sqlite {
            let schema = on.into_schema();
            return Self(Inner::Framework(if create {
                schema.create(table, define)
            } else {
                schema.alter(table, define)
            }));
        }
        let statements = {
            let schema = on.schema();
            let change = if create {
                schema.create(table, define)
            } else {
                schema.alter(table, define)
            };
            change.to_sql()
        };
        let statements = statements.and_then(|mut statements| {
            for column in &plan {
                column.swap_into(&mut statements, driver)?;
            }
            Ok(statements)
        });
        Self(Inner::Statements { on, statements })
    }

    /// The statements the change runs, in order, without running them.
    ///
    /// # Errors
    ///
    /// Returns an error when the framework can't write the change for the database, or this
    /// crate can't find a column's type in it. On SQLite, the framework's errors for changes it
    /// makes from the table's current definition.
    pub fn to_sql(&self) -> laravel::Result<Vec<String>> {
        match &self.0 {
            Inner::Framework(change) => change.to_sql(),
            Inner::Statements { statements, .. } => statements.clone(),
        }
    }
}

impl<'a> IntoFuture for TableChange<'a> {
    type Output = laravel::Result<()>;
    type IntoFuture = std::pin::Pin<Box<dyn Future<Output = laravel::Result<()>> + Send + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        match self.0 {
            Inner::Framework(change) => Box::pin(change.into_future()),
            Inner::Statements { mut on, statements } => Box::pin(async move {
                for statement in statements? {
                    on.query(statement).statement().await?;
                }
                Ok(())
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(geography: bool, subtype: Option<GeometryType>, srid: Option<u32>) -> ColumnPlan {
        ColumnPlan {
            name: "location".to_owned(),
            geography,
            subtype,
            srid,
        }
    }

    #[test]
    fn types_follow_each_database() {
        let point = plan(false, Some(GeometryType::Point), Some(4326));
        assert_eq!(point.sql_type(Driver::Postgres), "geometry(Point, 4326)");
        assert_eq!(point.sql_type(Driver::MySql), "point srid 4326");
        assert_eq!(point.sql_type(Driver::MariaDb), "point ref_system_id=4326");

        let any = plan(false, None, Some(3857));
        assert_eq!(any.sql_type(Driver::Postgres), "geometry(Geometry, 3857)");
        assert_eq!(any.sql_type(Driver::MySql), "geometry srid 3857");

        let polygons = plan(false, Some(GeometryType::MultiPolygon), None);
        assert_eq!(
            polygons.sql_type(Driver::Postgres),
            "geometry(MultiPolygon)"
        );
        assert_eq!(polygons.sql_type(Driver::MariaDb), "multipolygon");

        let geography = plan(true, Some(GeometryType::LineString), None);
        assert_eq!(
            geography.sql_type(Driver::Postgres),
            "geography(LineString, 4326)"
        );
        assert_eq!(geography.sql_type(Driver::MySql), "linestring srid 4326");
    }
}

#[cfg(test)]
mod statements {
    use laravel::config::database::{ConnectionConfig, Database};
    use laravel::db::DatabaseManager;

    use super::*;
    use crate::Srid;

    fn connection(url: &str) -> AnyConnection {
        DatabaseManager::new(&Database::default(), "/tmp")
            .connect(ConnectionConfig::new(url))
            .expect("the URL names a driver")
    }

    fn create(url: &str) -> Vec<String> {
        connection(url)
            .spatial()
            .create("places", |table| {
                table.id();
                table.point("location").srid(Srid::WGS84).spatial_index();
                table
                    .geography("area")
                    .subtype(GeometryType::Polygon)
                    .nullable();
                table.geometry("anything").nullable();
            })
            .to_sql()
            .expect("the change compiles")
    }

    fn alter(url: &str) -> Vec<String> {
        connection(url)
            .spatial()
            .alter("places", |table| {
                table.line_string("route").srid(3857).nullable();
                table
                    .multi_polygon("area")
                    .srid(Srid::WGS84)
                    .nullable()
                    .change();
            })
            .to_sql()
            .expect("the change compiles")
    }

    #[test]
    fn postgres_gets_typed_columns() {
        let url = "postgres://app:secret@127.0.0.1:5441/x";
        assert_eq!(
            create(url),
            [
                "create table \"places\" (\"id\" bigserial not null primary key, \"location\" geometry(Point, 4326) not null, \"area\" geography(Polygon, 4326) null, \"anything\" geometry null)",
                "create index \"places_location_spatialindex\" on \"places\" using gist (\"location\")",
            ]
        );
        let statements = alter(url);
        assert_eq!(
            statements[0],
            "alter table \"places\" add column \"route\" geometry(LineString, 3857) null"
        );
        assert!(statements[1].starts_with(
            "alter table \"places\" alter column \"area\" type geometry(MultiPolygon, 4326), "
        ));
    }

    #[test]
    fn mysql_gets_subtypes_with_srid() {
        let url = "mysql://app:secret@127.0.0.1:3310/x";
        assert_eq!(
            create(url),
            [
                "create table `places` (`id` bigint unsigned not null auto_increment primary key, `location` point srid 4326 not null, `area` polygon srid 4326 null, `anything` geometry null)",
                "alter table `places` add spatial index `places_location_spatialindex`(`location`)",
            ]
        );
        assert_eq!(
            alter(url),
            [
                "alter table `places` add `route` linestring srid 3857 null",
                "alter table `places` modify `area` multipolygon srid 4326 null",
            ]
        );
    }

    #[test]
    fn mariadb_gets_ref_system_id() {
        let url = "mariadb://app:secret@127.0.0.1:3312/x";
        assert_eq!(
            create(url)[0],
            "create table `places` (`id` bigint unsigned not null auto_increment primary key, `location` point ref_system_id=4326 not null, `area` polygon ref_system_id=4326 null, `anything` geometry null)"
        );
        assert_eq!(
            alter(url)[1],
            "alter table `places` modify `area` multipolygon ref_system_id=4326 null"
        );
    }

    #[test]
    fn sqlite_keeps_the_framework_columns() {
        let statements = connection("sqlite::memory:")
            .spatial()
            .create("places", |table| {
                table.id();
                table.point("location").srid(Srid::WGS84);
            })
            .to_sql()
            .expect("the change compiles");

        assert_eq!(
            statements,
            [
                "create table `places` (`id` integer primary key autoincrement not null, `location` geometry not null)"
            ]
        );
    }

    #[test]
    fn sqlite_refuses_spatial_indexes() {
        let error = connection("sqlite::memory:")
            .spatial()
            .create("places", |table| {
                table.point("location").spatial_index();
            })
            .to_sql()
            .expect_err("SQLite has no spatial index");

        assert!(
            error
                .to_string()
                .contains("spatial indexes don't run on SQLite")
        );
    }
}
