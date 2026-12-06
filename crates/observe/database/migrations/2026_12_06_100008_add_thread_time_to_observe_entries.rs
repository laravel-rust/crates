use laravel::db::AnyTransaction;

/// For single executions: how long each was on a thread, and the longest stretch one piece
/// of its code kept a thread without yielding.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("observe_entries", |table| {
            table.big_integer("busy").default(0);
            table.big_integer("stall").default(0);
        })
        .await
}
