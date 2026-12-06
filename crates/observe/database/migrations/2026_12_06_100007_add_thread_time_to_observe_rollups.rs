use laravel::db::AnyTransaction;

/// Three more figures per operation and period: the time that was the operation's own, the
/// time it was on a thread, and how often it kept a thread for too long in one stretch.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("observe_rollups", |table| {
            table.big_integer("own_sum").default(0);
            table.big_integer("busy_sum").default(0);
            table.big_integer("stalls").default(0);
        })
        .await
}
