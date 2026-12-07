use laravel::db::{AnyTransaction, Driver};
use laravel_geospatial::prelude::*;
use laravel_geospatial::{GeometryType, Srid};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    let indexed = tx.driver() != Driver::Sqlite;
    tx.spatial().ensure_postgis().await?;
    // The PHP package's test table: a column of each type, without an SRID.
    tx.spatial()
        .create("places", |table| {
            table.id();
            table.string("name");
            table.geometry("geometry").nullable();
            table.point("point").nullable();
            table.multi_point("multi_point").nullable();
            table.line_string("line_string").nullable();
            table.multi_line_string("multi_line_string").nullable();
            table.polygon("polygon").nullable();
            table.multi_polygon("multi_polygon").nullable();
            table.geometry_collection("geometry_collection").nullable();
            table
                .geography("region")
                .subtype(GeometryType::Point)
                .nullable();
            table.double("longitude").nullable();
            table.double("latitude").nullable();
        })
        .await?;
    // Points on the earth, with an SRID and a spatial index.
    tx.spatial()
        .create("landmarks", |table| {
            table.id();
            table.string("name");
            table.point("position").srid(Srid::WGS84);
            if indexed {
                table.spatial_index("position");
            }
        })
        .await?;
    Ok(())
}
