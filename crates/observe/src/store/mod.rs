//! The database side: writing what was recorded, reading it back for the dashboard, and
//! clearing out what is too old.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::ObserveConfig;
use crate::record::buffer::Recorder;

pub(crate) mod prune;
pub(crate) mod read;
pub(crate) mod write;

/// How long to wait before looking for the tables again when they were missing.
const RECHECK: Duration = Duration::from_secs(30);

/// How long a process trusts what it knows about an operation's row.
const REMEMBER: Duration = Duration::from_secs(6 * 3_600);

/// How long to stay quiet after telling the log that writing failed.
const QUIET: Duration = Duration::from_secs(300);

/// The package's shared state inside an application.
#[derive(Debug)]
pub(crate) struct Observe {
    pub(crate) recorder: Arc<Recorder>,
    pub(crate) config: ObserveConfig,
    /// The row of each operation already seen by this process, by its hash, and when it
    /// was looked up.
    operations: Mutex<HashMap<String, (i64, Instant)>>,
    /// Whether the package's tables were found.
    tables: AtomicBool,
    looked: Mutex<Option<Instant>>,
    warned: Mutex<Option<Instant>>,
}

impl Observe {
    pub(crate) fn new(recorder: Arc<Recorder>, config: ObserveConfig) -> Self {
        Self {
            recorder,
            config,
            operations: Mutex::new(HashMap::new()),
            tables: AtomicBool::new(false),
            looked: Mutex::new(None),
            warned: Mutex::new(None),
        }
    }

    pub(crate) fn application(&self) -> &str {
        &self.recorder.settings.application
    }

    /// Whether the package's tables exist. Once they were found this no longer asks the
    /// database; while they are missing it asks again every half minute.
    pub(crate) async fn has_tables(&self) -> bool {
        if self.tables.load(Ordering::Relaxed) {
            return true;
        }

        {
            let mut looked = self.looked.lock().unwrap_or_else(PoisonError::into_inner);

            if looked.is_some_and(|at| at.elapsed() < RECHECK) {
                return false;
            }

            *looked = Some(Instant::now());
        }

        let found = match laravel::db::default_connection() {
            Ok(connection) => connection
                .schema()
                .has_table("observe_rollups")
                .await
                .unwrap_or(false),
            Err(_) => false,
        };

        if found {
            self.tables.store(true, Ordering::Relaxed);
        } else {
            self.warn("laravel-observe is not recording: its tables are missing. Run your application's `migrate` command to create them.");
        }

        found
    }

    /// Forget that the tables exist, after a write that found them gone.
    pub(crate) fn forget_tables(&self) {
        self.tables.store(false, Ordering::Relaxed);
        self.operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Say something in the application's log, at most once every five minutes.
    pub(crate) fn warn(&self, message: &str) {
        let mut warned = self.warned.lock().unwrap_or_else(PoisonError::into_inner);

        if warned.is_some_and(|at| at.elapsed() < QUIET) {
            return;
        }

        *warned = Some(Instant::now());
        tracing::warn!(target: "laravel_observe", "{message}");
    }

    /// The row of an operation, when this process looked it up not long ago. Rows of
    /// operations that stopped happening are cleared out in time, so what a process knows
    /// goes stale.
    fn known(&self, hash: &str) -> Option<i64> {
        self.operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(hash)
            .filter(|(_, learned)| learned.elapsed() < REMEMBER)
            .map(|(id, _)| *id)
    }

    fn learn(&self, found: impl IntoIterator<Item = (String, i64)>) {
        let now = Instant::now();

        self.operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(found.into_iter().map(|(hash, id)| (hash, (id, now))));
    }
}
