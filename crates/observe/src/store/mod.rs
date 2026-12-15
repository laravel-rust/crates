//! The database side: writing what was recorded, reading it back for the dashboard, and
//! clearing out what is too old.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::ObserveConfig;
use crate::record::buffer::Recorder;

pub(crate) mod instances;
pub(crate) mod prune;
pub(crate) mod read;
pub(crate) mod schema;
pub(crate) mod write;

/// The table the newest migration creates. Finding it means every migration of this version
/// has run; an application that updated the package and has not migrated yet lacks it.
pub(crate) const NEWEST_TABLE: &str = "observe_instance_rollups";

/// How often a process says that it is alive.
pub(crate) const HEARTBEAT: Duration = Duration::from_secs(30);

/// An instance that has not been heard from for this long is taken to have stopped: three
/// heartbeats.
pub(crate) const SILENT_AFTER_SECONDS: i64 = 90;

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
    /// What the database said about the application's tables, for a while.
    schema: Mutex<schema::Known>,
    /// How much of a text the package's tables turned out to hold: see [`write::Fit`].
    fit: AtomicU8,
    /// This process's row among the instances, and when it last said that it is alive.
    instance: Mutex<Option<(i64, Instant)>>,
    /// The kind of process a test says it is. Laravel knows a test as a command that runs
    /// once, and a test of what a server writes has no server to run in.
    acting: Mutex<Option<&'static str>>,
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
            schema: Mutex::new(schema::Known::default()),
            fit: AtomicU8::new(0),
            instance: Mutex::new(None),
            acting: Mutex::new(None),
        }
    }

    /// The kind of process this is. A server, a queue worker and a command that keeps
    /// running, which Laravel gives ticks to, are the processes that stay: they say that
    /// they are alive, and they are the instances of their service. A console command that
    /// runs once is none of them.
    pub(crate) fn role(&self) -> &'static str {
        if let Some(role) = *self.acting.lock().unwrap_or_else(PoisonError::into_inner) {
            return role;
        }

        match laravel::foundation::host() {
            Some(host) if host.is_server() => "server",
            Some(host) if host.is_worker() => "worker",
            Some(_) => "daemon",
            None => instances::PASSING,
        }
    }

    /// Have this process count as another kind, in a test.
    pub(crate) fn act_as(&self, role: &'static str) {
        *self.acting.lock().unwrap_or_else(PoisonError::into_inner) = Some(role);
        *self.instance.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// What of a text is written as it is.
    pub(crate) fn fit(&self) -> write::Fit {
        match self.fit.load(Ordering::Relaxed) {
            0 => write::Fit::Everything,
            1 => write::Fit::Plane,
            _ => write::Fit::Ascii,
        }
    }

    /// Write less of a text as it is from now on, after the database refused characters.
    /// Says whether there was less to go to.
    pub(crate) fn narrow(&self) -> bool {
        let narrowed = self
            .fit
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |level| {
                (level < 2).then_some(level + 1)
            })
            .is_ok();

        if narrowed {
            // Said every time: it happens twice in the life of a process at most.
            tracing::warn!(
                target: "laravel_observe",
                "The database refused characters outside the character set of the observe_* \
                 tables. laravel-observe writes `?` in their place from now on. To keep them, \
                 convert the tables to utf8mb4 (or the database to UTF-8)."
            );
        }

        narrowed
    }

    pub(crate) fn application(&self) -> &str {
        &self.recorder.settings.application
    }

    /// Whether a service is this application itself: what it records under its own name.
    /// An application that only serves the dashboard is none of the services it shows.
    pub(crate) fn owns(&self, service: &str) -> bool {
        self.config.records() && service == self.application()
    }

    /// Run work on the database where Observe's tables are: the application's default
    /// connection, or the one the settings name. Everything the work asks the database
    /// without naming a connection goes there.
    ///
    /// The work is put on the heap first. Laravel's scopes hold the future they run by
    /// value, one inside the other, and whatever runs such a future (a tick, a task in the
    /// background, a request) holds it by value again: when it is polled, each of them
    /// takes a frame several times the future's size. A write that carried its own work
    /// inside it took two megabytes of stack that way in a debug build, which is all a
    /// thread of the runtime has. A pointer costs every one of them eight bytes.
    pub(crate) fn stored<'a, F>(&'a self, work: F) -> impl Future<Output = F::Output> + 'a
    where
        F: Future + 'a,
    {
        let work = Box::pin(work);

        async move {
            match self.config.store() {
                Some(name) => laravel::db::using_connection(name.to_owned(), work).await,
                None => work.await,
            }
        }
    }

    /// Run work on the application's own database, from inside work that runs on Observe's.
    /// The application's code, such as its rule for who may open the dashboard, asks its
    /// own tables. The work is put on the heap, as [`stored`](Self::stored) says why.
    pub(crate) fn outside<'a, F>(&'a self, work: F) -> impl Future<Output = F::Output> + 'a
    where
        F: Future + 'a,
    {
        let work = Box::pin(work);

        async move {
            match self.config.store() {
                Some(_) => {
                    let own = laravel::config().database.default.clone();

                    laravel::db::using_connection(own, work).await
                }
                None => work.await,
            }
        }
    }

    /// The connection Observe's tables are on.
    pub(crate) fn connection(&self) -> laravel::Result<laravel::db::AnyConnection> {
        match self.config.store() {
            Some(name) => laravel::db::connection(name),
            None => laravel::db::default_connection(),
        }
    }

    /// Whether the package's tables exist. Once they were found this no longer asks the
    /// database; while they are missing it asks again every half minute.
    pub(crate) async fn has_tables(&self) -> bool {
        if self.tables.load(Ordering::Relaxed) {
            return true;
        }

        if self
            .looked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|at| at.elapsed() < RECHECK)
        {
            return false;
        }

        let found = match self.connection() {
            Ok(connection) => connection
                .schema()
                .has_table(NEWEST_TABLE)
                .await
                .unwrap_or(false),
            Err(_) => false,
        };

        if found {
            self.tables.store(true, Ordering::Relaxed);
        } else if let Some(reason) = self.unconnected() {
            // No migration helps when there is no connection to run it on.
            *self.looked.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
            self.warn(&format!("laravel-observe is not recording: {reason}."));
        } else {
            // Only a look that found nothing holds off the next one. A request that arrives
            // while another is still looking looks for itself, instead of being told that
            // the tables are missing: a dashboard asks for several things at once when it
            // opens, and the first of them used to be the only one that was answered.
            *self.looked.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
            self.warn(if self.config.store().is_some() {
                "laravel-observe is not recording: its tables are missing or older than this version of the package. Run the `observe:migrate` command to create them."
            } else {
                "laravel-observe is not recording: its tables are missing or older than this version of the package. Run your application's `migrate` command to create them."
            });
        }

        found
    }

    /// Why there is no connection to keep the data on, when there is none: the application
    /// has no database, or `OBSERVE_DB_CONNECTION` names a connection it does not define.
    /// A sentence without its full stop.
    pub(crate) fn unconnected(&self) -> Option<String> {
        let error = self.connection().err()?;
        let named = self.config.database_url.is_none()
            && self
                .config
                .connection
                .as_ref()
                .is_some_and(|name| !name.is_empty());

        Some(if named {
            format!(
                "{error}. `OBSERVE_DB_CONNECTION` must name a connection of the application's database configuration"
            )
        } else {
            error.to_string()
        })
    }

    /// Whether the tables were there the last time anything looked.
    pub(crate) fn knows_tables(&self) -> bool {
        self.tables.load(Ordering::Relaxed)
    }

    /// Forget that the tables exist, after a write that found them gone.
    pub(crate) fn forget_tables(&self) {
        self.tables.store(false, Ordering::Relaxed);
        *self.instance.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Count the trouble as said, by whoever is about to say it better: what would be
    /// warned of in the next five minutes is held back.
    pub(crate) fn hush(&self) {
        *self.warned.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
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
