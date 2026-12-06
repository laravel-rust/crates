use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use laravel::config::Env;

use crate::handler::{self, Handler};

/// How chunks are received, where they are kept and when they are thrown away.
///
/// [`ChunkUploadServiceProvider`](crate::ChunkUploadServiceProvider) reads it from the
/// environment. Change it in your application's `with_config` callback:
///
/// ```
/// use std::time::Duration;
///
/// use laravel_chunk_upload::{ChunkUploadConfig, Dropzone};
///
/// let mut config = ChunkUploadConfig::default();
/// assert_eq!(config.disk, "local");
/// assert_eq!(config.directory, "chunks");
///
/// config.clear_after = Duration::from_secs(60 * 60);
/// config.max_file_size = Some(10 * 1024 * 1024 * 1024);
/// config.naming.session = false;
/// config.naming.browser = true;
///
/// // Only accept uploads from Dropzone.
/// config.clear_handlers().handler(Dropzone);
/// assert_eq!(config.handler_names(), ["dropzone"]);
/// ```
#[derive(Clone)]
pub struct ChunkUploadConfig {
    /// The disk that keeps the chunks. It has to be a local disk, because a chunk is written
    /// the moment it arrives and the file is put together on the spot. The finished file can go
    /// to any disk. Default `local`.
    pub disk: String,

    /// The folder on [`disk`](Self::disk) that keeps the chunks. Default `chunks`.
    pub directory: String,

    /// How long a chunk may wait for the rest of its file. `uploads:clear` deletes the chunks
    /// of an upload that hasn't received one for this long, and finished files nobody
    /// collected. Default three hours.
    pub clear_after: Duration,

    /// Whether and when the scheduler runs `uploads:clear`.
    pub schedule: ClearSchedule,

    /// What keeps one visitor's chunks apart from another's.
    pub naming: Naming,

    /// The largest file an upload may add up to, in bytes. `None` accepts any size. Default
    /// 2 GB.
    pub max_file_size: Option<u64>,

    /// The most chunks one file may be cut into. Default 10,000.
    pub max_chunks: u32,

    /// Whether each stored chunk and each assembled file is written to the log, at the `info`
    /// level. Default `false`.
    pub logging: bool,

    handlers: Vec<Arc<dyn Handler>>,
}

/// Whether and when the scheduler runs `uploads:clear`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClearSchedule {
    /// Whether the scheduler clears old chunks at all. Default `true`.
    pub enabled: bool,

    /// When it does, as a five-field cron expression in UTC. Default `25 * * * *`, the 25th
    /// minute of every hour.
    pub cron: String,
}

/// What keeps one visitor's chunks apart from another's, so two people who upload a file with
/// the same name at the same time each get their own file.
///
/// With both switched off, nothing keeps visitors apart but the key you pass to
/// [`PendingReceive::key`](crate::PendingReceive::key), so pass one on every route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Naming {
    /// Use the visitor's session. The browser library has to send cookies. A request without a
    /// session, such as one on an `api` route, falls back to [`browser`](Self::browser).
    /// Default `true`.
    pub session: bool,

    /// Use the visitor's IP address and browser. Two people behind one address with the same
    /// browser share chunks, so prefer the session, or a key of your own with
    /// [`PendingReceive::key`](crate::PendingReceive::key). Default `false`.
    pub browser: bool,
}

impl Default for ChunkUploadConfig {
    fn default() -> Self {
        Self {
            disk: "local".to_owned(),
            directory: "chunks".to_owned(),
            clear_after: Duration::from_secs(3 * 60 * 60),
            schedule: ClearSchedule::default(),
            naming: Naming::default(),
            max_file_size: Some(2 * 1024 * 1024 * 1024),
            max_chunks: 10_000,
            logging: false,
            handlers: handler::defaults(),
        }
    }
}

impl Default for ClearSchedule {
    fn default() -> Self {
        Self {
            enabled: true,
            cron: "25 * * * *".to_owned(),
        }
    }
}

impl Default for Naming {
    fn default() -> Self {
        Self {
            session: true,
            browser: false,
        }
    }
}

impl fmt::Debug for ChunkUploadConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChunkUploadConfig")
            .field("disk", &self.disk)
            .field("directory", &self.directory)
            .field("clear_after", &self.clear_after)
            .field("schedule", &self.schedule)
            .field("naming", &self.naming)
            .field("max_file_size", &self.max_file_size)
            .field("max_chunks", &self.max_chunks)
            .field("logging", &self.logging)
            .field("handlers", &self.handler_names())
            .finish()
    }
}

impl ChunkUploadConfig {
    /// Read the `CHUNK_UPLOAD_*` variables. A variable that isn't set keeps its default.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();

        let megabytes = env.get::<u64>("CHUNK_UPLOAD_MAX_FILE_SIZE").unwrap_or(2048);

        Self {
            disk: text(env, "CHUNK_UPLOAD_DISK").unwrap_or(defaults.disk),
            directory: text(env, "CHUNK_UPLOAD_DIRECTORY").unwrap_or(defaults.directory),
            clear_after: Duration::from_secs(
                env.get::<u64>("CHUNK_UPLOAD_CLEAR_AFTER").unwrap_or(180) * 60,
            ),
            schedule: ClearSchedule {
                enabled: env
                    .get::<bool>("CHUNK_UPLOAD_SCHEDULE")
                    .unwrap_or(defaults.schedule.enabled),
                cron: text(env, "CHUNK_UPLOAD_SCHEDULE_CRON").unwrap_or(defaults.schedule.cron),
            },
            naming: Naming {
                session: env
                    .get::<bool>("CHUNK_UPLOAD_USE_SESSION")
                    .unwrap_or(defaults.naming.session),
                browser: env
                    .get::<bool>("CHUNK_UPLOAD_USE_BROWSER")
                    .unwrap_or(defaults.naming.browser),
            },
            max_file_size: (megabytes > 0).then(|| megabytes.saturating_mul(1024 * 1024)),
            max_chunks: env
                .get::<u32>("CHUNK_UPLOAD_MAX_CHUNKS")
                .filter(|chunks| *chunks > 0)
                .unwrap_or(defaults.max_chunks),
            logging: env
                .get::<bool>("CHUNK_UPLOAD_LOGGING_ENABLED")
                .unwrap_or(defaults.logging),
            handlers: defaults.handlers,
        }
    }

    /// Add a handler for a browser library of your own. It is asked after the built-in ones.
    pub fn handler(&mut self, handler: impl Handler) -> &mut Self {
        self.handlers.push(Arc::new(handler));
        self
    }

    /// Forget every handler, the built-in ones included, so that only the handlers you add
    /// next are asked. A request no handler recognizes is taken as a whole file.
    pub fn clear_handlers(&mut self) -> &mut Self {
        self.handlers.clear();
        self
    }

    /// The names of the handlers, in the order they are asked.
    #[must_use]
    pub fn handler_names(&self) -> Vec<&'static str> {
        self.handlers.iter().map(|handler| handler.name()).collect()
    }

    pub(crate) fn registered(&self) -> &[Arc<dyn Handler>] {
        &self.handlers
    }
}

fn text(env: &Env, name: &str) -> Option<String> {
    env.get::<String>(name)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}
