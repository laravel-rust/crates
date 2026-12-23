//! The cache of repository reads, the counterpart of the PHP package's `CacheableRepository`.
//!
//! Each model has a generation: a random token in the cache that every cached read of the model
//! puts in its key. Clearing the model's reads replaces the token, so every key written before
//! is never read again and expires on its own. This works across processes and servers when the
//! cache store is shared (`database` or `redis`), and needs one write to clear, where the PHP
//! package keeps a file that lists every key and forgets them one by one.

use laravel::cache;
use laravel::context::Context;
use laravel::prelude::*;
use sha2::{Digest, Sha256};

use crate::config::{CacheConfig, RepositoryConfig};

/// How long a model's generation lives without a write: long after any read it keys expired.
const GENERATION_DAYS: i64 = 30;

/// The package's settings: the application's, or the defaults outside an application or
/// without the provider.
pub(crate) fn config() -> RepositoryConfig {
    if Context::current().is_none() {
        return RepositoryConfig::default();
    }
    laravel::config()
        .get::<RepositoryConfig>()
        .cloned()
        .unwrap_or_default()
}

/// The store that holds repository reads.
pub(crate) fn store(config: &CacheConfig) -> laravel::Result<cache::Repository> {
    match &config.store {
        Some(name) => cache::store(name),
        None => cache::manager().default_store(),
    }
}

fn generation_key(model: &str) -> String {
    format!("repositories:{model}:generation")
}

/// The current generation of `model`'s cached reads, made when there's none.
pub(crate) async fn generation(store: &cache::Repository, model: &str) -> laravel::Result<String> {
    let key = generation_key(model);
    if let Some(token) = store.get::<String>(&key).await? {
        return Ok(token);
    }
    let token = laravel::str::ulid().to_string();
    if store.add(&key, &token, GENERATION_DAYS.days()).await? {
        return Ok(token);
    }
    // Another request made one first...
    Ok(store.get::<String>(&key).await?.unwrap_or(token))
}

/// Starts a new generation of `model`'s cached reads, so no read cached before is read again.
pub(crate) async fn clear(store: &cache::Repository, model: &str) -> laravel::Result<()> {
    let token = laravel::str::ulid().to_string();
    store
        .put(&generation_key(model), token, GENERATION_DAYS.days())
        .await
}

/// The key of a cached read: `{repository}@{method}-{hash}`, like the PHP package's
/// `Class@method-md5`, where the hash covers the generation and everything that decides the
/// read's models.
pub(crate) fn key(repository: &str, method: &str, generation: &str, material: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(generation.as_bytes());
    hash.update([0]);
    hash.update(method.as_bytes());
    hash.update([0]);
    hash.update(material.as_bytes());
    let digest = hash.finalize();
    let hex: String = digest
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();

    format!("repositories:{repository}@{method}-{hex}")
}

/// What a compiled query adds to the key of a read: its SQL, its values, and whatever else the
/// query builder keeps with them.
///
/// The SQL and the values alone don't tell two queries apart since Laravel Rust 0.5. A text that
/// Laravel embeds when the query runs, such as the one of `similar_to("embedding", "red shoes",
/// ..)`, isn't among the values: it waits beside them, and the `Debug` output of the SQL is the
/// one place that shows it. Two searches for different texts must not share a cached answer.
pub(crate) fn query_material(sql: &laravel::db::Sql) -> String {
    format!("{sql:?}")
}

#[cfg(test)]
mod tests {
    use laravel::config::database::{ConnectionConfig, Database};
    use laravel::db::DatabaseManager;

    use super::*;

    #[test]
    fn a_text_that_laravel_embeds_is_part_of_a_query_s_key() {
        // A PostgreSQL connection that never connects, which is all compiling a query needs.
        let connection = DatabaseManager::new(&Database::default(), std::env::temp_dir())
            .connect(ConnectionConfig::new(
                "postgres://nobody@127.0.0.1:1/nothing",
            ))
            .unwrap();
        let material = |text: &str| {
            let sql = connection
                .table("documents")
                .similar_to("embedding", text, 0.4)
                .to_sql()
                .unwrap();
            query_material(&sql)
        };

        assert_ne!(material("red shoes"), material("blue hats"));
        assert_eq!(material("red shoes"), material("red shoes"));

        let plain = |title: &str| {
            let sql = connection
                .table("posts")
                .filter(laravel::db::col("title").eq(title.to_owned()))
                .to_sql()
                .unwrap();
            query_material(&sql)
        };
        assert_ne!(plain("a"), plain("b"));
        assert_eq!(plain("a"), plain("a"));
    }

    #[test]
    fn keys_change_with_each_part() {
        let base = key("Post", "all", "g1", "select 1");
        assert!(base.starts_with("repositories:Post@all-"));
        assert_eq!(base, key("Post", "all", "g1", "select 1"));
        assert_ne!(base, key("Post", "all", "g2", "select 1"));
        assert_ne!(base, key("Post", "all", "g1", "select 2"));
        assert_ne!(base, key("Post", "find", "g1", "select 1"));
    }
}
