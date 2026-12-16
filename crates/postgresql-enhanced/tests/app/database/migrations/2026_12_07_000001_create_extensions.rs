use laravel::db::Transaction;
use laravel_postgresql_enhanced::TransactionExt as _;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for extension in ["citext", "hstore", "ltree", "isn", "intarray", "btree_gist"] {
        tx.postgres().create_extension_if_not_exists(extension).await?;
    }
    Ok(())
}
