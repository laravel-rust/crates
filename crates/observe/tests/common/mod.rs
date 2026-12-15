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
