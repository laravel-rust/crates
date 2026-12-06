use laravel::db::{AnyTransaction, col};
use laravel_postgresql_enhanced::{Parallel, TransactionExt as _, Volatility};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.postgres()
        .create_domain("price", "numeric(9, 2)")
        .check(col("VALUE").ge(0))
        .await?;

    tx.postgres()
        .create_function("sales_tax")
        .parameter("subtotal", "numeric")
        .returns("numeric")
        .language("sql:expression")
        .body("subtotal * 0.06")
        .volatility(Volatility::Immutable)
        .parallel(Parallel::Safe)
        .await?;

    tx.postgres()
        .create_function("touch_updated_at")
        .returns("trigger")
        .language("plpgsql")
        .body("begin new.updated_at := now(); return new; end;")
        .await?;

    tx.postgres()
        .create_function("count_projects")
        .returns("trigger")
        .language("plpgsql")
        .body("begin insert into project_counts (inserted) select count(*) from new_projects; return null; end;")
        .await
}
