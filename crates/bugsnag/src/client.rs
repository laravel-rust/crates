//! The client: makes events, passes them by your callbacks, and hands them over for delivery.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::panic::{AssertUnwindSafe, Location, catch_unwind};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError, RwLock, Weak};
use std::task::{Poll, Waker};
use std::time::Instant;

use laravel::config::Config;
use laravel::context::Context;
use laravel::foundation::Host;
use laravel::http::client::Client;
use regex::Regex;
use serde_json::{Map, Value};

use crate::breadcrumb::{Breadcrumb, BreadcrumbType, clip};
use crate::config::BugsnagConfig;
use crate::event::{
    App, Device, Event, Exception, FeatureFlag, RequestInfo, Severity, SeverityReason, User,
    add_to_tab, merge_tabs,
};
use crate::pending::{self, Pending};
use crate::redact::{Matcher, Redactor};
use crate::scope::{self, Kind, Scope, ScopeData};
use crate::session::SessionTracker;
use crate::stacktrace::Paths;
use crate::testing::Recorder;
use crate::time;

/// The name of the breadcrumb a database query leaves.
pub(crate) const QUERY_BREADCRUMB: &str = "Query executed";

/// The keys of the context that hold the signed-in user's ID, when the application adds one.
const USER_ID_KEYS: [&str; 4] = ["user.id", "user_id", "auth.id", "auth_id"];

/// `panic at src/http/handlers/reports.rs:42:9: the disk is full`, as the framework writes a
/// panic it caught.
static PANIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)^panic at (.+?):(\d+):(\d+): (.*)$").expect("the pattern is valid")
});

/// The client of the application that was registered last, for code that runs outside any
/// application's context.
static LATEST: RwLock<Weak<Inner>> = RwLock::new(Weak::new());

thread_local! {
    /// The error the framework said a job failed with, where there is no scope to keep it in.
    static FAILURE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Where an application keeps its client, so that code anywhere in it can find the client.
#[derive(Debug, Default)]
pub(crate) struct Handle(OnceLock<Bugsnag>);

impl Handle {
    pub(crate) fn set(&self, client: Bugsnag) {
        let _ = self.0.set(client);
    }
}

/// The application's connection to Bugsnag.
///
/// [`BugsnagServiceProvider`](crate::BugsnagServiceProvider) makes one for the application.
/// Most of the time you use the functions of this crate, such as
/// [`notify`](crate::notify()), which find it for you. To hold on to it, inject it:
///
/// ```no_run
/// use laravel::prelude::*;
/// use laravel_bugsnag::Bugsnag;
///
/// pub async fn status(bugsnag: Inject<Bugsnag>) -> String {
///     format!("Reporting as {}", bugsnag.release_stage())
/// }
/// ```
#[derive(Clone)]
pub struct Bugsnag(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    pub(crate) config: BugsnagConfig,
    pub(crate) release_stage: String,
    pub(crate) hostname: Option<String>,
    paths: Paths,
    redactor: Redactor,
    discard: Vec<Matcher>,
    started: Instant,
    pub(crate) queue: Mutex<VecDeque<Event>>,
    /// Whether a delivery has been asked for and hasn't started yet.
    pub(crate) scheduled: AtomicBool,
    /// Held by the one delivery that is running.
    pub(crate) delivering: tokio::sync::Mutex<()>,
    pub(crate) http: OnceLock<Client>,
    pub(crate) sessions: SessionTracker,
    pub(crate) fake: Mutex<Option<Arc<Recorder>>>,
    pub(crate) dropped: AtomicU64,
}

impl fmt::Debug for Bugsnag {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Bugsnag")
            .field("release_stage", &self.0.release_stage)
            .field("notifies", &self.should_notify())
            .finish_non_exhaustive()
    }
}

/// What a build notification says about the build, besides the application's version and
/// release stage.
///
/// ```
/// use laravel_bugsnag::BuildInfo;
///
/// let build = BuildInfo::new()
///     .repository("https://github.com/acme/shop")
///     .revision("4f9c2e1")
///     .builder("deploy-bot")
///     .metadata("pipeline", "1042");
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct BuildInfo {
    /// The URL of the repository the code is in.
    pub repository: Option<String>,
    /// The commit that was built.
    pub revision: Option<String>,
    /// Where the repository is hosted, when Bugsnag can't tell from its URL: `github`,
    /// `github-enterprise`, `bitbucket`, `bitbucket-server`, `gitlab` or `gitlab-onpremise`.
    pub provider: Option<String>,
    /// Who or what made the build. Left unset, it is the user the command runs as.
    pub builder: Option<String>,
    /// Anything else about the build, as keys and values.
    pub metadata: std::collections::BTreeMap<String, String>,
    /// Whether events that arrive from now on belong to this build, until the next one.
    pub auto_assign_release: Option<bool>,
}

impl BuildInfo {
    /// A build with nothing said about it yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The URL of the repository the code is in.
    #[must_use]
    pub fn repository(mut self, repository: impl Into<String>) -> Self {
        self.repository = Some(repository.into());
        self
    }

    /// The commit that was built.
    #[must_use]
    pub fn revision(mut self, revision: impl Into<String>) -> Self {
        self.revision = Some(revision.into());
        self
    }

    /// Where the repository is hosted.
    #[must_use]
    pub fn provider(mut self, provider: impl Into<String>) -> Self {
        self.provider = Some(provider.into());
        self
    }

    /// Who or what made the build.
    #[must_use]
    pub fn builder(mut self, builder: impl Into<String>) -> Self {
        self.builder = Some(builder.into());
        self
    }

    /// Add one key and value about the build.
    #[must_use]
    pub fn metadata(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.metadata.insert(key.into(), value.into());
        self
    }

    /// Whether events that arrive from now on belong to this build.
    #[must_use]
    pub const fn auto_assign_release(mut self, assign: bool) -> Self {
        self.auto_assign_release = Some(assign);
        self
    }
}

impl Bugsnag {
    /// A client for an application, from its configuration.
    pub(crate) fn new(config: BugsnagConfig, app: &Config) -> Self {
        let release_stage = config
            .release_stage
            .clone()
            .unwrap_or_else(|| app.app.env.as_str().to_owned());
        let project_root = absolute(config.project_root.as_deref().unwrap_or(&app.app.base_path));
        let hostname = config
            .hostname
            .clone()
            .or_else(|| gethostname::gethostname().into_string().ok())
            .filter(|hostname| !hostname.is_empty());

        let inner = Arc::new(Inner {
            paths: Paths {
                project_root: Some(project_root),
                strip_path: config.strip_path.as_deref().map(absolute),
                send_code: config.send_code,
            },
            redactor: Redactor::new(&config.redacted_keys),
            discard: config
                .discard_classes
                .iter()
                .map(|class| Matcher::parse(class))
                .collect(),
            release_stage,
            hostname,
            started: Instant::now(),
            queue: Mutex::new(VecDeque::new()),
            scheduled: AtomicBool::new(false),
            delivering: tokio::sync::Mutex::new(()),
            http: OnceLock::new(),
            sessions: SessionTracker::default(),
            fake: Mutex::new(None),
            dropped: AtomicU64::new(0),
            config,
        });

        *LATEST.write().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(&inner);

        Self(inner)
    }

    /// The client of the application this code runs in, when the application has registered
    /// [`BugsnagServiceProvider`](crate::BugsnagServiceProvider).
    ///
    /// Outside any application, such as on a thread you started yourself, it is the client of
    /// the application that was registered last.
    #[must_use]
    pub fn current() -> Option<Self> {
        if Context::current().is_some() {
            return laravel::config()
                .get::<Handle>()
                .and_then(|handle| handle.0.get().cloned());
        }

        LATEST
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .upgrade()
            .map(Self)
    }

    /// The configuration the client was made from.
    #[must_use]
    pub fn config(&self) -> &BugsnagConfig {
        &self.0.config
    }

    /// The release stage on every event: `BUGSNAG_RELEASE_STAGE`, or else `APP_ENV`.
    #[must_use]
    pub fn release_stage(&self) -> &str {
        &self.0.release_stage
    }

    /// Whether errors are reported at all: there is an API key, and the release stage is one
    /// of `notify_release_stages` or every stage reports.
    ///
    /// While a [fake](crate::fake) is active they always are, whatever the key and the
    /// stage, so that a test sees what its application reports.
    #[must_use]
    pub fn should_notify(&self) -> bool {
        self.recorder().is_some() || (self.0.config.api_key.is_some() && self.stage_notifies())
    }

    pub(crate) fn stage_notifies(&self) -> bool {
        self.0
            .config
            .notify_release_stages
            .as_ref()
            .is_none_or(|stages| stages.iter().any(|stage| *stage == self.0.release_stage))
    }

    /// Report an error and carry on, with the severity `warning`.
    ///
    /// The error is sent to Bugsnag whatever its status, and it isn't logged. To log an error
    /// as well, call `laravel::report`, which also reaches Bugsnag.
    ///
    /// ```no_run
    /// # async fn refresh() -> laravel::Result<()> { Ok(()) }
    /// # async fn example(bugsnag: laravel_bugsnag::Bugsnag) {
    /// if let Err(error) = refresh().await {
    ///     bugsnag.notify(error);
    /// }
    /// # }
    /// ```
    #[track_caller]
    pub fn notify(&self, error: impl Into<laravel::Error>) {
        self.notify_with(error, |_| {});
    }

    /// Report an error and carry on, after changing the event it is reported as.
    ///
    /// ```no_run
    /// use laravel_bugsnag::Severity;
    ///
    /// # async fn refresh() -> laravel::Result<()> { Ok(()) }
    /// # async fn example(bugsnag: laravel_bugsnag::Bugsnag, account: i64) {
    /// if let Err(error) = refresh().await {
    ///     bugsnag.notify_with(error, |event| {
    ///         event.set_severity(Severity::Info);
    ///         event.add_metadata("account", "id", account);
    ///     });
    /// }
    /// # }
    /// ```
    #[track_caller]
    pub fn notify_with(&self, error: impl Into<laravel::Error>, change: impl FnOnce(&mut Event)) {
        if !self.should_notify() {
            return;
        }

        // An error reported just before this one goes first, and onto this one's trail.
        pending::settle();

        let error = error.into();
        let scope = scope::current();
        let mut event = self.event_for(&error, scope.as_ref());

        changed_by_hand(&mut event, change);
        self.finalize(event, scope.as_ref(), Context::current());
    }

    /// Report something that isn't a Rust error, as a name and a message.
    ///
    /// Bugsnag groups events by the name, so keep the details in the message.
    ///
    /// ```no_run
    /// # fn example(bugsnag: laravel_bugsnag::Bugsnag, sku: &str) {
    /// bugsnag.notify_error("StockMismatch", format!("{sku} is sold out in the warehouse"));
    /// # }
    /// ```
    #[track_caller]
    pub fn notify_error(&self, name: impl Into<String>, message: impl Into<String>) {
        self.notify_error_with(name, message, |_| {});
    }

    /// Report a name and a message, after changing the event they are reported as.
    #[track_caller]
    pub fn notify_error_with(
        &self,
        name: impl Into<String>,
        message: impl Into<String>,
        change: impl FnOnce(&mut Event),
    ) {
        if !self.should_notify() {
            return;
        }

        pending::settle();

        let scope = scope::current();
        let exception = Exception {
            error_class: name.into(),
            message: message.into(),
            stacktrace: vec![self.0.paths.frame_at(Location::caller())],
        };
        let mut event = Event::new(
            vec![exception],
            Severity::Warning,
            SeverityReason::handled_error(),
        );

        self.describe(&mut event, scope.as_ref());
        changed_by_hand(&mut event, change);
        self.finalize(event, scope.as_ref(), Context::current());
    }

    /// Count a session for the request, job or command this code runs in. Requests are counted
    /// for you when `auto_capture_sessions` is on.
    pub fn start_session(&self) {
        if let Some(scope) = scope::current() {
            self.start_session_in(&scope);
        }
    }

    pub(crate) fn start_session_in(&self, scope: &Arc<Scope>) {
        if !self.should_notify() {
            return;
        }

        let minute = time::minute(time::now());
        if !scope.start_session(laravel::str::uuid().to_string(), minute.clone()) {
            return;
        }

        if let Some(recorder) = self.recorder() {
            recorder.session_started();
            return;
        }

        self.0.sessions.count(minute, 1);
        if self.0.sessions.due() {
            self.kick(Context::current());
        }
    }

    /// The framework reported an error. Whether it failed what the application was doing is
    /// known a moment later, so the event waits for that.
    pub(crate) fn report(&self, error: &laravel::Error) {
        if !self.should_notify() || is_our_own(error) {
            return;
        }

        // An error reported before this one didn't fail the work, or this one wouldn't have
        // followed it. It goes first, and onto this one's trail.
        pending::settle();

        let scope = scope::current();
        let signature = signature(error);
        let mut event = self.event_for(error, scope.as_ref());

        if is_panic(error) {
            event.mark_unhandled(SeverityReason::unhandled_panic());
        } else if scope::any_failed() || was_announced(scope.as_ref(), &signature) {
            event.mark_unhandled(SeverityReason::unhandled_exception());
        }

        let settled = event.unhandled;
        let pending = Pending::new(self.clone(), event, scope, signature);

        if settled {
            pending.finish();
        } else {
            pending::hold(pending);
        }
    }

    /// The framework said that work failed with this error, and reports it next.
    pub(crate) fn announce_failure(error: &laravel::Error) {
        let signature = signature(error);

        match scope::current() {
            Some(scope) => scope.lock().failure = Some(signature),
            None => {
                let _ = FAILURE.try_with(|failure| *failure.borrow_mut() = Some(signature));
            }
        }
    }

    /// A message the application logged at a level that is reported.
    pub(crate) fn notify_log(&self, log: Logged, scope: Option<Arc<Scope>>) {
        let (level, severity) = match log.level {
            tracing::Level::ERROR => ("error", Severity::Error),
            tracing::Level::WARN => ("warning", Severity::Warning),
            _ => ("info", Severity::Info),
        };

        let stacktrace = log
            .file
            .as_deref()
            .map(|file| {
                self.0
                    .paths
                    .frame(file, log.line.unwrap_or(0), None, log.module.as_deref())
            })
            .into_iter()
            .collect();
        let exception = Exception {
            error_class: format!("Log {level}"),
            message: log.message,
            stacktrace,
        };
        let mut event = Event::new(vec![exception], severity, SeverityReason::log(level));

        self.describe(&mut event, scope.as_ref());
        add_to_tab(
            &mut event.metadata,
            "log",
            "target".to_owned(),
            Value::from(log.target),
        );
        for (key, value) in log.fields {
            add_to_tab(&mut event.metadata, "log", key, value);
        }

        // This runs inside the logging layer, while it handles the message. Your callbacks may
        // log too, so the event goes its way once the layer is done with this one.
        let context = Context::current();
        let client = self.clone();
        let finish = move || {
            let work = {
                let context = context.clone();
                move || client.finalize(event, scope.as_ref(), context)
            };

            match context {
                // In a task of its own, the application's context has to be entered again.
                Some(context) if Context::current().is_none() => {
                    in_context(context, work);
                }
                _ => work(),
            }
        };

        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(async move { finish() });
            }
            Err(_) => finish(),
        }
    }

    /// The event for an error, as it would be reported if the application carried on.
    fn event_for(&self, error: &laravel::Error, scope: Option<&Arc<Scope>>) -> Event {
        let mut event = Event::new(
            self.exceptions_of(error),
            Severity::Warning,
            SeverityReason::handled_exception(),
        );
        event.original = Some(error.clone());
        self.describe(&mut event, scope);

        event
    }

    /// An error and its causes, outermost first.
    fn exceptions_of(&self, error: &laravel::Error) -> Vec<Exception> {
        let paths = &self.0.paths;
        let message = error.to_string();

        let first = if is_panic(error) {
            // A caught panic says where it happened in its message. The place it was caught at
            // says nothing.
            match PANIC.captures(&message) {
                Some(found) => Exception {
                    error_class: "Panic".to_owned(),
                    message: found[4].to_owned(),
                    stacktrace: vec![paths.frame(
                        &found[1],
                        found[2].parse().unwrap_or(0),
                        found[3].parse().ok(),
                        None,
                    )],
                },
                None => Exception {
                    error_class: "Panic".to_owned(),
                    message: message
                        .strip_prefix("panic: ")
                        .unwrap_or(&message)
                        .to_owned(),
                    stacktrace: Vec::new(),
                },
            }
        } else {
            let mut stacktrace = error
                .backtrace()
                .map(|backtrace| paths.frames_of(&backtrace.to_string()))
                .unwrap_or_default();
            if stacktrace.is_empty()
                && let Some(location) = error.location()
            {
                stacktrace.push(paths.frame_at(location));
            }

            Exception {
                error_class: error.type_name().to_owned(),
                message,
                stacktrace,
            }
        };

        let mut exceptions = vec![first];
        exceptions.extend(error.chain().skip(1).map(|cause| Exception {
            error_class: class_of(cause),
            message: cause.to_string(),
            stacktrace: Vec::new(),
        }));

        exceptions
    }

    /// Add what is known about the application, the machine, and the work the error happened
    /// in.
    fn describe(&self, event: &mut Event, scope: Option<&Arc<Scope>>) {
        let config = &self.0.config;
        let in_application = Context::current().is_some();
        let mut kind = Kind::Other;
        let mut of_scope = Map::new();

        event.feature_flags.clone_from(&config.feature_flags);

        if let Some(scope) = scope {
            let data = scope.lock();
            kind = data.kind;

            let kept: Vec<&Breadcrumb> = data
                .breadcrumbs
                .iter()
                .filter(|breadcrumb| config.query || !is_query(breadcrumb))
                .collect();
            let skipped = kept.len().saturating_sub(config.max_breadcrumbs);
            event.breadcrumbs = kept.into_iter().skip(skipped).cloned().collect();

            if config.callbacks {
                event.request.clone_from(&data.request);
                work_metadata(&data, &mut event.metadata);
            }
            event.context = data.context.clone().or_else(|| context_of(&data));
            event.user.clone_from(&data.user);
            for flag in &data.feature_flags {
                event.add_feature_flag(flag.clone());
            }
            of_scope.clone_from(&data.metadata);
        }

        let values = if in_application && (config.callbacks || config.user) {
            laravel::context::all()
        } else {
            Map::new()
        };

        if config.user && event.user.is_none() {
            let id = USER_ID_KEYS
                .iter()
                .find_map(|key| values.get(*key))
                .map(|id| match id {
                    Value::String(id) => id.clone(),
                    other => other.to_string(),
                })
                .or_else(|| {
                    event
                        .request
                        .as_ref()
                        .and_then(|request| request.client_ip.clone())
                });

            event.user = id.map(User::new);
        }
        if config.callbacks && !values.is_empty() {
            event
                .metadata
                .insert("Laravel Context".to_owned(), Value::Object(values));
        }

        event.app = App {
            version: config.app_version.clone(),
            release_stage: self.0.release_stage.clone(),
            kind: config
                .app_type
                .clone()
                .or_else(|| app_type(kind, in_application).map(str::to_owned)),
            duration: u64::try_from(self.0.started.elapsed().as_millis()).ok(),
            binary_arch: binary_arch().map(str::to_owned),
        };
        event.device = Device {
            hostname: self.0.hostname.clone(),
            os_name: Some(std::env::consts::OS.to_owned()),
            time: Some(time::iso(time::now())),
        };

        let rustc = env!("LARAVEL_BUGSNAG_RUSTC");
        if !rustc.is_empty() {
            add_to_tab(
                &mut event.metadata,
                "device",
                "rustVersion".to_owned(),
                Value::from(rustc),
            );
        }
        add_to_tab(
            &mut event.metadata,
            "device",
            "laravelRustVersion".to_owned(),
            Value::from(laravel::VERSION),
        );

        // What your own code attached comes last, so it wins.
        merge_tabs(&mut event.metadata, &of_scope);
    }

    /// Pass an event by the callbacks and hand it over for delivery, unless something
    /// discards it.
    pub(crate) fn finalize(
        &self,
        mut event: Event,
        scope: Option<&Arc<Scope>>,
        context: Option<Context>,
    ) {
        if self.discards(&event) {
            return;
        }

        let severity = event.severity;
        for callback in &self.0.config.on_error {
            // A callback that panics doesn't cost the event.
            if matches!(
                catch_unwind(AssertUnwindSafe(|| callback(&mut event))),
                Ok(false)
            ) {
                return;
            }
        }
        if event.severity != severity {
            event.severity_reason = SeverityReason::callback_set();
        }

        if let Some(scope) = scope {
            event.session = scope.count_event(event.unhandled);
            // Later events of the same request or job show this one on their trail.
            scope.leave(
                Breadcrumb::new(event.error_class(), BreadcrumbType::Error)
                    .with("message", clip(event.message()))
                    .with("severity", event.severity.as_str())
                    .with("unhandled", event.unhandled),
            );
        }

        event.prepare(&self.0.redactor);

        if let Some(recorder) = self.recorder() {
            recorder.record(event);
            return;
        }

        {
            let mut queue = self.0.queue.lock().unwrap_or_else(PoisonError::into_inner);

            if queue.len() >= self.0.config.queue_size {
                self.0.dropped.fetch_add(1, Ordering::Relaxed);
                return;
            }
            queue.push_back(event);
        }

        self.kick(context);
    }

    fn discards(&self, event: &Event) -> bool {
        event.exceptions.iter().any(|exception| {
            self.0
                .discard
                .iter()
                .any(|class| class.is(&exception.error_class))
        })
    }

    /// Start a delivery in the background, unless one is about to start. The application
    /// waits for it when it shuts down.
    pub(crate) fn kick(&self, context: Option<Context>) {
        if self.recorder().is_some() || self.0.scheduled.swap(true, Ordering::SeqCst) {
            return;
        }

        let client = self.clone();
        let start = move || {
            laravel::task::background(async move {
                client.deliver(false).await;
                Ok(())
            })
            .is_ok()
        };

        let started = if Context::current().is_some() {
            start()
        } else {
            // Where an event is settled as its span ends, the application's context is no
            // longer at hand. The one the error was reported in still is.
            context
                .and_then(|context| in_context(context, start))
                .unwrap_or(false)
        };

        if !started {
            // Nothing can deliver right now: no application, no runtime, or the application
            // is shutting down. The next tick, or `flush`, delivers what waits.
            self.0.scheduled.store(false, Ordering::SeqCst);
        }
    }

    pub(crate) fn recorder(&self) -> Option<Arc<Recorder>> {
        self.0
            .fake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Let the code that reports an error change its event, and note a changed severity.
fn changed_by_hand(event: &mut Event, change: impl FnOnce(&mut Event)) {
    let severity = event.severity;
    change(event);

    if event.severity != severity {
        event.severity_reason = SeverityReason::user_specified();
    }
}

/// A logged message, as the logging layer hands it over.
#[derive(Debug)]
pub(crate) struct Logged {
    pub(crate) level: tracing::Level,
    pub(crate) message: String,
    pub(crate) target: String,
    pub(crate) fields: Map<String, Value>,
    pub(crate) file: Option<String>,
    pub(crate) line: Option<u32>,
    pub(crate) module: Option<String>,
}

/// Run `work` now, on this thread, with an application's context at hand.
///
/// The context is entered through `Context::scope`, which is a future. The work inside it
/// never waits, so one poll finishes it.
fn in_context<R>(context: Context, work: impl FnOnce() -> R) -> Option<R> {
    let scoped = pin!(context.scope(async move { work() }));
    let mut poll = std::task::Context::from_waker(Waker::noop());

    match scoped.poll(&mut poll) {
        Poll::Ready(output) => Some(output),
        Poll::Pending => None,
    }
}

/// An absolute path, with links resolved when the path exists.
fn absolute(path: &Path) -> PathBuf {
    std::fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

/// Whether an error is a panic the framework caught.
fn is_panic(error: &laravel::Error) -> bool {
    error.type_name().ends_with("errors::panic::Panic")
}

/// Whether an error came out of this crate. Reporting it could go round in circles.
fn is_our_own(error: &laravel::Error) -> bool {
    let from_here =
        |file: &str| file.contains("laravel-bugsnag-") || file.contains("crates/bugsnag/src");

    error
        .location()
        .is_some_and(|location| from_here(location.file()))
        || (is_panic(error)
            && PANIC
                .captures(&error.to_string())
                .is_some_and(|found| from_here(&found[1])))
}

/// What tells one reported error from another: its type, where it was made, and its message.
pub(crate) fn signature(error: &laravel::Error) -> String {
    format!(
        "{}|{}|{error}",
        error.type_name(),
        error
            .location()
            .map(ToString::to_string)
            .unwrap_or_default()
    )
}

/// Whether the framework said, a moment ago, that work failed with this error.
fn was_announced(scope: Option<&Arc<Scope>>, signature: &str) -> bool {
    let in_scope = scope.is_some_and(|scope| {
        let mut data = scope.lock();

        if data.failure.as_deref() == Some(signature) {
            data.failure = None;
            true
        } else {
            false
        }
    });

    in_scope
        || FAILURE
            .try_with(|failure| {
                let mut failure = failure.borrow_mut();

                if failure.as_deref() == Some(signature) {
                    *failure = None;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false)
}

/// A name for a cause, whose type Rust doesn't tell: the type or variant its debug output
/// starts with, such as `ParseIntError` or `Declined`.
fn class_of(cause: &(dyn std::error::Error + 'static)) -> String {
    // An I/O error's debug output starts with how it was made, such as `Os`, not what it is.
    if cause.is::<std::io::Error>() {
        return "std::io::Error".to_owned();
    }

    let debug = format!("{cause:?}");
    let name: String = debug
        .chars()
        .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
        .collect();
    let rest = &debug[name.len()..];

    let looks_like_a_type = name.len() > 1
        && name.starts_with(|first: char| first.is_ascii_uppercase())
        && (rest.is_empty() || rest.starts_with([' ', '(', '{']));

    if looks_like_a_type {
        name
    } else {
        "Error".to_owned()
    }
}

fn is_query(breadcrumb: &Breadcrumb) -> bool {
    breadcrumb.kind == BreadcrumbType::Process && breadcrumb.name == QUERY_BREADCRUMB
}

/// The kind of work the process was doing.
fn app_type(kind: Kind, in_application: bool) -> Option<&'static str> {
    match kind {
        Kind::Request => Some("HTTP"),
        Kind::Job => Some("Queue"),
        Kind::Command | Kind::ScheduledTask => Some("Console"),
        Kind::Tick | Kind::Other if in_application => {
            if Context::current().is_some_and(|context| context.is_request()) {
                return Some("HTTP");
            }

            process_type()
        }
        Kind::Tick | Kind::Other => None,
    }
}

/// What the process is for: the server, a queue worker, or a command. Outside of an
/// application nothing is known.
pub(crate) fn process_type() -> Option<&'static str> {
    Context::current()?;

    Some(match laravel::foundation::host() {
        Some(Host::Server) => "HTTP",
        Some(Host::Worker { .. }) => "Queue",
        Some(Host::Command(_)) | None => "Console",
    })
}

/// The processor architecture, in the words Bugsnag knows.
fn binary_arch() -> Option<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Some("x86_64"),
        "x86" => Some("x86"),
        "aarch64" => Some("arm64"),
        "arm" => Some("arm32"),
        _ => None,
    }
}

fn text(fields: &Map<String, Value>, key: &str) -> Option<String> {
    match fields.get(key)? {
        Value::String(text) if text.is_empty() => None,
        Value::String(text) => Some(text.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

/// What the application was doing, in a few words.
fn context_of(data: &ScopeData) -> Option<String> {
    match data.kind {
        Kind::Request => {
            let request = data.request.as_ref();
            let method = text(&data.fields, "method").or_else(|| request?.http_method.clone())?;
            let place = text(&data.fields, "route")
                .or_else(|| text(&data.fields, "path"))
                .or_else(|| request?.url.as_deref().map(path_of))?;

            Some(format!("{method} {place}"))
        }
        Kind::Job => text(&data.fields, "job"),
        Kind::Command => text(&data.fields, "command"),
        Kind::ScheduledTask => text(&data.fields, "task"),
        Kind::Tick => text(&data.fields, "tick"),
        // A workflow or one of its steps: `workflow users.onboard`, `step charge card`.
        Kind::Other => text(&data.fields, "otel.name"),
    }
}

/// The path of a URL, without its query string.
fn path_of(url: &str) -> String {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = after_scheme
        .find('/')
        .map_or("/", |start| &after_scheme[start..]);

    path.split(['?', '#']).next().unwrap_or("/").to_owned()
}

/// The tab that says which request, job, command or task the error happened in.
fn work_metadata(data: &ScopeData, metadata: &mut Map<String, Value>) {
    let mut put = |tab: &str, key: &str, value: Option<Value>| {
        if let Some(value) = value {
            add_to_tab(metadata, tab, key.to_owned(), value);
        }
    };
    let field = |key: &str| {
        data.fields
            .get(key)
            .filter(|value| !value.is_null())
            .cloned()
    };

    match data.kind {
        Kind::Request => {
            if let Some(request) = &data.request {
                put("request", "id", request.id.clone().map(Value::from));
                if !request.params.is_empty() {
                    put(
                        "request",
                        "params",
                        Some(Value::Object(request.params.clone())),
                    );
                }
            }
            put("request", "id", field("id"));
            put(
                "request",
                "route",
                field("route").filter(|route| route != ""),
            );
        }
        Kind::Job => {
            put("job", "name", field("job"));
            put("job", "id", field("id"));
            put("job", "queue", field("queue"));
            put("job", "connection", field("connection"));
            put("job", "attempts", field("attempt"));
        }
        Kind::Command => put("command", "name", field("command")),
        Kind::ScheduledTask => put("task", "description", field("task")),
        Kind::Tick => put("tick", "name", field("tick")),
        Kind::Other => {}
    }
}

/// Report an error and carry on, with the severity `warning`.
///
/// The error is sent to Bugsnag whatever its status, and it isn't logged. To log an error as
/// well, call `laravel::report`, which also reaches Bugsnag. Nothing happens when the
/// application doesn't report, for instance because it has no API key.
///
/// ```no_run
/// # async fn refresh_rates() -> laravel::Result<()> { Ok(()) }
/// # async fn example() {
/// if let Err(error) = refresh_rates().await {
///     laravel_bugsnag::notify(error);
/// }
/// # }
/// ```
#[track_caller]
pub fn notify(error: impl Into<laravel::Error>) {
    if let Some(client) = Bugsnag::current() {
        client.notify(error);
    }
}

/// Report an error and carry on, after changing the event it is reported as.
///
/// ```no_run
/// use laravel_bugsnag::Severity;
///
/// # async fn refresh_rates() -> laravel::Result<()> { Ok(()) }
/// # async fn example(provider: &str) {
/// if let Err(error) = refresh_rates().await {
///     laravel_bugsnag::notify_with(error, |event| {
///         event.set_severity(Severity::Info);
///         event.add_metadata("rates", "provider", provider);
///     });
/// }
/// # }
/// ```
#[track_caller]
pub fn notify_with(error: impl Into<laravel::Error>, change: impl FnOnce(&mut Event)) {
    if let Some(client) = Bugsnag::current() {
        client.notify_with(error, change);
    }
}

/// Report something that isn't a Rust error, as a name and a message.
///
/// Bugsnag groups events by the name, so keep the details in the message.
///
/// ```no_run
/// # fn example(sku: &str) {
/// laravel_bugsnag::notify_error("StockMismatch", format!("{sku} is sold out in the warehouse"));
/// # }
/// ```
#[track_caller]
pub fn notify_error(name: impl Into<String>, message: impl Into<String>) {
    if let Some(client) = Bugsnag::current() {
        client.notify_error(name, message);
    }
}

/// Report a name and a message, after changing the event they are reported as.
#[track_caller]
pub fn notify_error_with(
    name: impl Into<String>,
    message: impl Into<String>,
    change: impl FnOnce(&mut Event),
) {
    if let Some(client) = Bugsnag::current() {
        client.notify_error_with(name, message, change);
    }
}

/// Leave a breadcrumb on the trail of the request, job or command this code runs in. Every
/// error reported later in the same request, job or command shows it.
///
/// ```no_run
/// laravel_bugsnag::leave_breadcrumb("Coupon applied");
/// ```
pub fn leave_breadcrumb(name: impl Into<String>) {
    leave_breadcrumb_with(Breadcrumb::new(name, BreadcrumbType::Manual));
}

/// Leave a breadcrumb with a type and metadata of your choosing.
///
/// ```no_run
/// use laravel_bugsnag::{Breadcrumb, BreadcrumbType};
///
/// laravel_bugsnag::leave_breadcrumb_with(
///     Breadcrumb::new("Cart updated", BreadcrumbType::State).with("items", 3),
/// );
/// ```
pub fn leave_breadcrumb_with(breadcrumb: Breadcrumb) {
    if let Some(scope) = scope::current() {
        scope.leave(breadcrumb.fitted());
    }
}

/// Say who is using the application, for every error reported later in the same request, job
/// or command.
///
/// ```no_run
/// use laravel_bugsnag::User;
///
/// laravel_bugsnag::set_user(User::new(42).name("Sara Lee").email("sara@example.com"));
/// ```
pub fn set_user(user: User) {
    if let Some(scope) = scope::current() {
        scope.lock().user = Some(user);
    }
}

/// Say what the application is doing, in place of the request's route or the job's name.
pub fn set_context(context: impl Into<String>) {
    if let Some(scope) = scope::current() {
        scope.lock().context = Some(context.into());
    }
}

/// Add one value to a tab of every event reported later in the same request, job or command.
///
/// ```no_run
/// laravel_bugsnag::add_metadata("account", "plan", "pro");
/// ```
pub fn add_metadata(tab: &str, key: impl Into<String>, value: impl Into<Value>) {
    if let Some(scope) = scope::current() {
        add_to_tab(&mut scope.lock().metadata, tab, key.into(), value.into());
    }
}

/// Remove a tab you added with [`add_metadata`].
pub fn clear_metadata(tab: &str) {
    if let Some(scope) = scope::current() {
        scope.lock().metadata.remove(tab);
    }
}

/// Say that a feature flag is switched on, for every event reported later in the same request,
/// job or command.
///
/// ```no_run
/// laravel_bugsnag::add_feature_flag("new-checkout", None);
/// laravel_bugsnag::add_feature_flag("pricing", Some("b"));
/// ```
pub fn add_feature_flag(name: impl Into<String>, variant: Option<&str>) {
    if let Some(scope) = scope::current() {
        let flag = FeatureFlag {
            name: name.into(),
            variant: variant.map(str::to_owned),
        };
        let mut data = scope.lock();

        data.feature_flags
            .retain(|existing| existing.name != flag.name);
        data.feature_flags.push(flag);
    }
}

/// Take back a feature flag you added with [`add_feature_flag`].
pub fn clear_feature_flag(name: &str) {
    if let Some(scope) = scope::current() {
        scope.lock().feature_flags.retain(|flag| flag.name != name);
    }
}

/// Take back every feature flag you added with [`add_feature_flag`].
pub fn clear_feature_flags() {
    if let Some(scope) = scope::current() {
        scope.lock().feature_flags.clear();
    }
}

/// Count a session for the request, job or command this code runs in. Requests are counted
/// for you when `auto_capture_sessions` is on.
pub fn start_session() {
    if let Some(client) = Bugsnag::current() {
        client.start_session();
    }
}

/// Wait until everything reported so far has been sent, or given up on.
///
/// The application does this by itself: events are sent in the background, and the server,
/// queue workers and commands wait for that when they stop. Call it where you can't rely on
/// that, such as in a long-running command of your own that should send as it goes.
///
/// ```no_run
/// # async fn example() {
/// laravel_bugsnag::flush().await;
/// # }
/// ```
pub async fn flush() {
    if let Some(client) = Bugsnag::current() {
        client.flush().await;
    }
}

/// The request details an event carries.
pub(crate) fn request_info(request: &laravel::http::Request) -> RequestInfo {
    let mut headers = std::collections::BTreeMap::new();
    for (name, value) in request.headers() {
        let value = value.to_str().unwrap_or("[not text]");

        headers
            .entry(name.as_str().to_owned())
            .and_modify(|existing: &mut String| {
                existing.push_str(", ");
                existing.push_str(value);
            })
            .or_insert_with(|| value.to_owned());
    }

    let mut params = Map::new();
    for (name, value) in crate::redact::query_pairs(request.uri().query().unwrap_or_default()) {
        params.insert(name, Value::from(value));
    }

    RequestInfo {
        client_ip: Some(request.ip().to_string()),
        headers,
        http_method: Some(request.method().as_str().to_owned()),
        url: Some(request.full_url()),
        referer: request.header("referer").map(str::to_owned),
        params,
        id: request.id().map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Declined {
        #[expect(dead_code, reason = "only its debug output is read")]
        reason: &'static str,
    }

    impl fmt::Display for Declined {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("The card was declined")
        }
    }

    impl std::error::Error for Declined {}

    #[derive(Debug)]
    struct Unit;

    impl fmt::Display for Unit {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("unit")
        }
    }

    impl std::error::Error for Unit {}

    #[test]
    fn a_cause_is_named_after_what_its_debug_output_starts_with() {
        assert_eq!(class_of(&Declined { reason: "stolen" }), "Declined");
        assert_eq!(class_of(&Unit), "Unit");
        assert_eq!(
            class_of(&"12a".parse::<u32>().unwrap_err()),
            "ParseIntError"
        );
        assert_eq!(
            class_of(&std::io::Error::from(std::io::ErrorKind::NotFound)),
            "std::io::Error"
        );

        // Debug output that is a sentence names no type.
        let sentence: Box<dyn std::error::Error + Send + Sync> = "the gateway timed out".into();
        assert_eq!(class_of(&*sentence), "Error");
    }

    #[test]
    fn a_caught_panic_says_where_it_happened() {
        let found = PANIC
            .captures("panic at src/http/handlers/reports.rs:42:9: the disk is full\nand more")
            .unwrap();

        assert_eq!(&found[1], "src/http/handlers/reports.rs");
        assert_eq!(&found[2], "42");
        assert_eq!(&found[3], "9");
        assert_eq!(&found[4], "the disk is full\nand more");
        assert!(PANIC.captures("panic: no place").is_none());
    }

    #[test]
    fn a_url_gives_its_path() {
        assert_eq!(
            path_of("https://example.com/orders/5?page=2#top"),
            "/orders/5"
        );
        assert_eq!(path_of("https://example.com"), "/");
        assert_eq!(path_of("/orders/5?x=1"), "/orders/5");
    }

    #[test]
    fn a_request_is_named_by_its_method_and_route() {
        let mut data = ScopeData {
            kind: Kind::Request,
            ..ScopeData::default()
        };
        assert_eq!(context_of(&data), None);

        data.request = Some(RequestInfo {
            http_method: Some("POST".to_owned()),
            url: Some("https://example.com/orders/5/pay?retry=1".to_owned()),
            ..RequestInfo::default()
        });
        assert_eq!(context_of(&data).as_deref(), Some("POST /orders/5/pay"));

        data.fields.insert("method".to_owned(), Value::from("POST"));
        data.fields
            .insert("path".to_owned(), Value::from("/orders/5/pay"));
        data.fields.insert("route".to_owned(), Value::from(""));
        assert_eq!(context_of(&data).as_deref(), Some("POST /orders/5/pay"));

        data.fields
            .insert("route".to_owned(), Value::from("/orders/{order}/pay"));
        assert_eq!(
            context_of(&data).as_deref(),
            Some("POST /orders/{order}/pay")
        );
    }

    #[test]
    fn other_work_is_named_by_what_it_is() {
        let named = |kind: Kind, key: &str, value: &str| {
            let mut data = ScopeData {
                kind,
                ..ScopeData::default()
            };
            data.fields.insert(key.to_owned(), Value::from(value));

            context_of(&data)
        };

        assert_eq!(
            named(Kind::Job, "job", "app::jobs::SendInvoice").as_deref(),
            Some("app::jobs::SendInvoice")
        );
        assert_eq!(
            named(Kind::Command, "command", "reports:nightly").as_deref(),
            Some("reports:nightly")
        );
        assert_eq!(
            named(Kind::ScheduledTask, "task", "prune sessions").as_deref(),
            Some("prune sessions")
        );
        assert_eq!(
            named(Kind::Other, "otel.name", "step charge card").as_deref(),
            Some("step charge card")
        );
        assert_eq!(named(Kind::Other, "job", "x"), None);
    }

    #[test]
    fn a_job_brings_its_details() {
        let mut data = ScopeData {
            kind: Kind::Job,
            ..ScopeData::default()
        };
        data.fields
            .insert("job".to_owned(), Value::from("app::jobs::SendInvoice"));
        data.fields
            .insert("queue".to_owned(), Value::from("default"));
        data.fields
            .insert("connection".to_owned(), Value::from("database"));
        data.fields.insert("attempt".to_owned(), Value::from(3));
        data.fields.insert(
            "otel.name".to_owned(),
            Value::from("app::jobs::SendInvoice"),
        );

        let mut metadata = Map::new();
        work_metadata(&data, &mut metadata);

        assert_eq!(
            Value::Object(metadata),
            serde_json::json!({
                "job": {
                    "name": "app::jobs::SendInvoice",
                    "queue": "default",
                    "connection": "database",
                    "attempts": 3,
                },
            })
        );
    }
}
