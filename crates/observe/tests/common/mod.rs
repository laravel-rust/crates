//! What the test files share: the database they run on.
//!
//! Each test has a SQLite file of its own, unless `LARAVEL_OBSERVE_TEST_DATABASE_URL` names
//! a PostgreSQL, MySQL or MariaDB database, such as
//! `postgres://app:secret@127.0.0.1:5432/observe_tests` or
//! `mariadb://app:secret@127.0.0.1:3306/observe_tests`:
//!
//! ```shell
//! LARAVEL_OBSERVE_TEST_DATABASE_URL=postgres://... cargo test -p laravel-observe
//! ```
//!
//! Laravel gives every thread of the tests a database of its own beside that one, named
//! after it (`observe_tests_1`, `observe_tests_2`), and empties it before each test. The
//! user in the address needs leave to create those.
//!
//! The tests of a database of Observe's own (`tests/store.rs`) keep its tables in a second
//! database, named after the first with `_store` at its end: `observe_tests_store`. On a
//! server it has to exist before the tests run. On SQLite it is another file.

use std::sync::atomic::{AtomicUsize, Ordering};

fn shared() -> Option<String> {
    std::env::var("LARAVEL_OBSERVE_TEST_DATABASE_URL")
        .ok()
        .filter(|url| !url.is_empty())
}

/// The connection the tests use, for `DB_CONNECTION`.
pub fn connection() -> &'static str {
    match shared() {
        Some(url) if url.starts_with("postgres") => "pgsql",
        Some(url) if url.starts_with("mariadb") => "mariadb",
        Some(_) => "mysql",
        None => "sqlite",
    }
}

/// The name a statement's span gives the database, in its `db.system.name`.
#[allow(dead_code)]
pub fn system() -> &'static str {
    match connection() {
        "pgsql" => "postgresql",
        other => other,
    }
}

/// The database's address, for `DATABASE_URL`. On SQLite it is a file no other test of this
/// run uses; `name` tells the files of one test file from another's.
pub fn database_url(name: &str) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    shared().unwrap_or_else(|| {
        format!(
            "sqlite://{}/{name}-{}-{}.sqlite?mode=rwc",
            env!("CARGO_TARGET_TMPDIR"),
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        )
    })
}

/// The address of a database beside the application's, for Observe alone. On SQLite it is a
/// file of its own for every call. On a server it is the database named after the one the
/// tests are given, with `_store` at its end.
#[allow(dead_code)]
pub fn store_url() -> String {
    match shared() {
        Some(url) => {
            let (address, options) = match url.split_once('?') {
                Some((address, options)) => (address.to_owned(), format!("?{options}")),
                None => (url, String::new()),
            };

            format!("{address}_store{options}")
        }
        None => database_url("observe-store"),
    }
}

/// A name no other test, and no earlier run of the tests, records under.
#[allow(dead_code)]
pub fn service(of: &str) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    format!(
        "{of} {}-{}-{}",
        std::process::id(),
        laravel::time::Timestamp::now().as_millisecond(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

/// Create Observe's tables in a store the way a deployment does: from an application of its
/// own, with no test around it. Laravel runs a test in a transaction, and MySQL ends a
/// transaction when a table is created.
#[allow(dead_code)]
pub async fn migrate_store(url: &str) {
    use laravel::testing::prelude::*;

    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(laravel_observe::ObserveServiceProvider);
        })
        .with_env("DB_CONNECTION", connection())
        .with_env("DATABASE_URL", database_url("observe-app"))
        .with_env("OBSERVE_DATABASE_URL", url)
        .create();
    let migrated = app.command("observe:migrate").await;

    migrated.assert_successful();

    // On a database server an earlier run of the tests has made the tables already.
    if connection() == "sqlite" {
        migrated
            .assert_error_output_contains(
                "Migrating `2026_12_06_100001_create_observe_operations_table`",
            )
            .assert_error_output_contains("migrations ran on the `observe` connection");
    }
}

/// Take everything some services recorded out of a store again: nothing that is written
/// to a store runs in a test's transaction, so nothing is rolled back.
#[allow(dead_code)]
pub async fn forget(app: &laravel::Application, services: &[&str]) -> laravel::Result<()> {
    use laravel::db::{self, col};

    let services: Vec<String> = services.iter().map(|name| (*name).to_owned()).collect();

    app.scope(async || {
        for table in [
            "observe_operations",
            "observe_rollups",
            "observe_entries",
            "observe_entry_details",
            "observe_logs",
            "observe_errors",
            "observe_edges",
            "observe_instances",
            "observe_instance_rollups",
        ] {
            db::connection("observe")?
                .table(table)
                .filter(col("application").is_in(services.clone()))
                .delete()
                .await?;
        }

        Ok::<_, laravel::Error>(())
    })
    .await
}
