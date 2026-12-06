//! The client: makes items, passes them by your callbacks, and hands them over for delivery.

use std::collections::VecDeque;
use std::fmt;
use std::panic::{AssertUnwindSafe, Location, catch_unwind};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError, RwLock, Weak};
use std::task::{Poll, Waker};

use laravel::config::Config;
use laravel::context::Context;
use laravel::http::client::Client;
use regex::Regex;
use serde_json::{Map, Value};

use crate::config::{CaptureIp, RollbarConfig};
use crate::item::{
    Body, Exception, Item, Message, Person, RequestInfo, Server, TelemetryEvent, TelemetryKind,
    Trace, clip,
};
use crate::level::Level;
use crate::scope::{self, Kind, Scope, ScopeData};
use crate::scrub::Scrubber;
use crate::stacktrace::Paths;
use crate::testing::Recorder;
use crate::time;

/// The keys of Laravel's context that hold the signed-in user's ID, when the application adds
/// one.
const USER_ID_KEYS: [&str; 4] = ["user.id", "user_id", "auth.id", "auth_id"];

/// The longest message kept in a telemetry event this crate makes.
const TELEMETRY_TEXT_LIMIT: usize = 1000;

/// `panic at src/http/handlers/reports.rs:42:9: the disk is full`, as the framework writes a
/// panic it caught.
static PANIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)^panic at (.+?):(\d+):(\d+): (.*)$").expect("the pattern is valid")
});

/// The client of the application that was registered last, for code that runs outside any
/// application's context.
static LATEST: RwLock<Weak<Inner>> = RwLock::new(Weak::new());

/// Work that finishes the items of logged messages, once it is safe to.
type Deferred = Box<dyn FnOnce() + Send>;

/// The items of logged messages that wait to be finished.
static DEFERRED: Mutex<Vec<Deferred>> = Mutex::new(Vec::new());

/// How many of them wait, so that the many places that look can do so cheaply.
static DEFERRED_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Keep work until it is safe to do it, and make sure something does it soon.
fn defer(work: Deferred) {
    DEFERRED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(work);
    DEFERRED_COUNT.fetch_add(1, Ordering::SeqCst);

    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn(async { settle() });
    } else {
        // Without a runtime nothing would come back for it.
        settle();
    }
}

/// Finish the items of logged messages that wait.
pub(crate) fn settle() {
    if DEFERRED_COUNT.load(Ordering::SeqCst) == 0 {
        return;
    }

    let waiting = std::mem::take(&mut *DEFERRED.lock().unwrap_or_else(PoisonError::into_inner));
    DEFERRED_COUNT.fetch_sub(waiting.len(), Ordering::SeqCst);

    for work in waiting {
        // Work that panics, in a callback of yours, doesn't stop the rest.
        let _ = catch_unwind(AssertUnwindSafe(work));
    }
}

/// Where an application keeps its client, so that code anywhere in it can find the client.
#[derive(Debug, Default)]
pub(crate) struct Handle(OnceLock<Rollbar>);

impl Handle {
    pub(crate) fn set(&self, client: Rollbar) {
        let _ = self.0.set(client);
    }
}

/// The application's connection to Rollbar.
///
/// [`RollbarServiceProvider`](crate::RollbarServiceProvider) makes one for the application.
/// Most of the time you use the functions of this crate, such as [`report`](crate::report()),
/// which find it for you. To hold on to it, inject it:
///
/// ```no_run
/// use laravel::prelude::*;
/// use laravel_rollbar::Rollbar;
///
/// pub async fn status(rollbar: Inject<Rollbar>) -> String {
///     format!("Reporting to {} as {}", rollbar.config().endpoint, rollbar.environment())
/// }
/// ```
#[derive(Clone)]
pub struct Rollbar(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    pub(crate) config: RollbarConfig,
    pub(crate) environment: String,
    server: Server,
    paths: Paths,
    pub(crate) scrubber: Scrubber,
    pub(crate) queue: Mutex<VecDeque<Item>>,
    /// Whether a delivery has been asked for and hasn't started yet.
    pub(crate) scheduled: AtomicBool,
    /// Held by the one delivery that is running.
    pub(crate) delivering: tokio::sync::Mutex<()>,
    pub(crate) http: OnceLock<Client>,
    pub(crate) fake: Mutex<Option<Arc<Recorder>>>,
    pub(crate) dropped: AtomicU64,
}

impl fmt::Debug for Rollbar {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Rollbar")
            .field("environment", &self.0.environment)
            .field("enabled", &self.enabled())
            .finish_non_exhaustive()
    }
}

impl Rollbar {
    /// A client for an application, from its configuration.
    pub(crate) fn new(config: RollbarConfig, app: &Config) -> Self {
        let environment = config
            .environment
            .clone()
            .unwrap_or_else(|| app.app.env.as_str().to_owned());
        let root = absolute(config.root.as_deref().unwrap_or(&app.app.base_path));
        let host = config
            .host
            .clone()
            .or_else(|| gethostname::gethostname().into_string().ok())
            .filter(|host| !host.is_empty());

        let inner = Arc::new(Inner {
            server: Server {
                host,
                root: Some(root.to_string_lossy().into_owned()),
                branch: config.branch.clone(),
            },
            paths: Paths {
                root: Some(root),
                include_code: config.include_code_context,
            },
            scrubber: Scrubber::new(&config.scrub_fields, &config.scrub_safelist),
            environment,
            queue: Mutex::new(VecDeque::new()),
            scheduled: AtomicBool::new(false),
            delivering: tokio::sync::Mutex::new(()),
            http: OnceLock::new(),
            fake: Mutex::new(None),
            dropped: AtomicU64::new(0),
            config,
        });

        *LATEST.write().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(&inner);

        Self(inner)
    }

    /// The client of the application this code runs in, when the application has registered
    /// [`RollbarServiceProvider`](crate::RollbarServiceProvider).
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
    pub fn config(&self) -> &RollbarConfig {
        &self.0.config
    }

    /// The environment on every item: `ROLLBAR_ENVIRONMENT`, or else `APP_ENV`.
    #[must_use]
    pub fn environment(&self) -> &str {
        &self.0.environment
    }

    /// Whether anything is reported: there is an access token, `ROLLBAR_ENABLED` isn't
    /// `false`, and `ROLLBAR_LEVEL` isn't `none`.
    ///
    /// While a [fake](crate::fake) is active, the token and `ROLLBAR_ENABLED` don't matter, so
    /// that a test sees what its application reports.
    #[must_use]
    pub fn enabled(&self) -> bool {
        let config = &self.0.config;

        config.level.is_some()
            && (self.recorder().is_some() || (config.enabled && config.access_token.is_some()))
    }

    /// Whether items of this level are sent when they come from logged messages or from
    /// Laravel's error handler.
    pub(crate) fn passes(&self, level: Level) -> bool {
        self.0.config.level.is_some_and(|least| level >= least)
    }

    /// Report an error with the level `error`, and carry on.
    ///
    /// The error is sent whatever its status and whatever `ROLLBAR_LEVEL`, and it isn't logged.
    /// To log it as well, call `laravel::report`, which also reaches Rollbar.
    ///
    /// ```no_run
    /// # async fn refresh() -> laravel::Result<()> { Ok(()) }
    /// # async fn example(rollbar: laravel_rollbar::Rollbar) {
    /// if let Err(error) = refresh().await {
    ///     rollbar.report(error);
    /// }
    /// # }
    /// ```
    #[track_caller]
    pub fn report(&self, error: impl Into<laravel::Error>) {
        self.report_with(error, |_| {});
    }

    /// Report an error, after changing the item it is sent as.
    ///
    /// ```no_run
    /// use laravel_rollbar::Level;
    ///
    /// # async fn refresh() -> laravel::Result<()> { Ok(()) }
    /// # async fn example(rollbar: laravel_rollbar::Rollbar, account: i64) {
    /// if let Err(error) = refresh().await {
    ///     rollbar.report_with(error, |item| {
    ///         item.level = Level::Warning;
    ///         item.add_custom("account", account);
    ///     });
    /// }
    /// # }
    /// ```
    #[track_caller]
    pub fn report_with(&self, error: impl Into<laravel::Error>, change: impl FnOnce(&mut Item)) {
        if !self.enabled() {
            return;
        }

        let error = error.into();
        let scope = scope::current();
        if !self.counts(scope.as_ref()) {
            return;
        }

        let mut item = self.item_for(&error, Level::Error, scope.as_ref());
        change(&mut item);
        self.finish(item, scope.as_ref(), Context::current());
    }

    /// Send a message with a level, whatever `ROLLBAR_LEVEL`.
    ///
    /// ```no_run
    /// use laravel_rollbar::Level;
    ///
    /// # fn example(rollbar: laravel_rollbar::Rollbar) {
    /// rollbar.log(Level::Info, "The nightly export finished");
    /// # }
    /// ```
    #[track_caller]
    pub fn log(&self, level: Level, message: impl Into<String>) {
        self.log_with(level, message, |_| {});
    }

    /// Send a message with a level, after changing the item it is sent as.
    #[track_caller]
    pub fn log_with(
        &self,
        level: Level,
        message: impl Into<String>,
        change: impl FnOnce(&mut Item),
    ) {
        if !self.enabled() {
            return;
        }

        let scope = scope::current();
        if !self.counts(scope.as_ref()) {
            return;
        }

        let mut extra = Map::new();
        let caller = Location::caller();
        extra.insert(
            "location".to_owned(),
            Value::from(format!("{}:{}", caller.file(), caller.line())),
        );
        let mut item = Item::new(
            level,
            Body::Message(Message {
                body: message.into(),
                extra,
            }),
            uuid(),
            time::seconds(),
        );

        self.describe(&mut item, scope.as_ref());
        change(&mut item);
        self.finish(item, scope.as_ref(), Context::current());
    }

    /// Laravel's error handler reported an error: a request, job, command or task failed with
    /// it, or the application passed it to `laravel::report`.
    pub(crate) fn report_reported(&self, error: &laravel::Error) {
        if !self.enabled() || is_our_own(error) {
            return;
        }

        let level = if is_panic(error) {
            Level::Critical
        } else {
            Level::Error
        };
        if !self.passes(level) {
            return;
        }

        let scope = scope::current();
        if !self.counts(scope.as_ref()) {
            return;
        }

        let item = self.item_for(error, level, scope.as_ref());
        self.finish(item, scope.as_ref(), Context::current());
    }

    /// A message the application logged at a level that is sent. This runs inside the logging
    /// layer, while it handles the message, so the item goes its way once the layer is done.
    pub(crate) fn report_logged(&self, logged: Logged, scope: Option<Arc<Scope>>) {
        if !self.counts(scope.as_ref()) {
            return;
        }

        let mut extra = logged.fields;
        extra.insert("target".to_owned(), Value::from(logged.target));
        if let Some(file) = logged.file {
            let location = match logged.line {
                Some(line) => format!("{file}:{line}"),
                None => file,
            };
            extra.insert("location".to_owned(), Value::from(location));
        }

        let mut item = Item::new(
            Level::of_log(logged.level),
            Body::Message(Message {
                body: logged.message,
                extra,
            }),
            uuid(),
            time::seconds(),
        );
        self.describe(&mut item, scope.as_ref());

        // Your callbacks may log, and a delivery starts background work, neither of which may
        // happen while the layer handles a message. So the item waits for the next moment
        // that is safe: the thread leaving a span, the request ending, a flush, the fake being
        // read, or a task of its own.
        let context = Context::current();
        let client = self.clone();
        defer(Box::new(move || {
            let work = {
                let context = context.clone();
                move || client.finish(item, scope.as_ref(), context)
            };

            match context {
                // Elsewhere, the application's context has to be entered again.
                Some(context) if Context::current().is_none() => {
                    in_context(context, work);
                }
                _ => work(),
            }
        }));
    }

    /// Whether one more item may be sent for the work this code runs in.
    fn counts(&self, scope: Option<&Arc<Scope>>) -> bool {
        scope.is_none_or(|scope| scope.count_item(self.0.config.max_items))
    }

    /// The item for an error.
    fn item_for(&self, error: &laravel::Error, level: Level, scope: Option<&Arc<Scope>>) -> Item {
        let mut item = Item::new(
            level,
            Body::Trace(self.traces_of(error)),
            uuid(),
            time::seconds(),
        );
        item.original = Some(error.clone());
        self.describe(&mut item, scope);

        item
    }

    /// An error and its causes, the error itself first.
    fn traces_of(&self, error: &laravel::Error) -> Vec<Trace> {
        let paths = &self.0.paths;
        let message = error.to_string();

        let first = if is_panic(error) {
            // A caught panic says where it happened in its message. The place it was caught at
            // says nothing.
            match PANIC.captures(&message) {
                Some(found) => trace(
                    "Panic",
                    &found[4],
                    vec![paths.frame(
                        &found[1],
                        found[2].parse().unwrap_or(0),
                        found[3].parse().ok(),
                        None,
                    )],
                ),
                None => trace(
                    "Panic",
                    message.strip_prefix("panic: ").unwrap_or(&message),
                    Vec::new(),
                ),
            }
        } else {
            let mut frames = error
                .backtrace()
                .map(|backtrace| paths.frames_of(&backtrace.to_string()))
                .unwrap_or_default();
            if frames.is_empty()
                && let Some(location) = error.location()
            {
                frames.push(paths.frame_at(location));
            }

            trace(error.type_name(), &message, frames)
        };

        let mut traces = vec![first];
        traces.extend(
            error
                .chain()
                .skip(1)
                .map(|cause| trace(&class_of(cause), &cause.to_string(), Vec::new())),
        );

        traces
    }

    /// Add what is known about the application, the server, and the work the item happened
    /// in.
    fn describe(&self, item: &mut Item, scope: Option<&Arc<Scope>>) {
        let config = &self.0.config;

        self.0.environment.clone_into(&mut item.environment);
        item.code_version.clone_from(&config.code_version);
        item.server = self.0.server.clone();
        item.custom.clone_from(&config.custom);

        let values = if Context::current().is_some() {
            laravel::context::all()
        } else {
            Map::new()
        };
        item.context_person = person_of(&values);
        item.custom.extend(values);

        if let Some(scope) = scope {
            let data = scope.lock();

            work_custom(&data, &mut item.custom);
            item.custom.extend(
                data.custom
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone())),
            );

            item.request = data.request.clone().map(|mut request| {
                if request.route.is_none() {
                    request.route = text(&data.fields, "route");
                }
                request
            });
            item.context = data.context.clone().or_else(|| context_of(&data));
            item.person.clone_from(&data.person);

            if config.telemetry {
                let skipped = data
                    .telemetry
                    .len()
                    .saturating_sub(config.telemetry_max_events);
                item.telemetry = data.telemetry.iter().skip(skipped).cloned().collect();
            }
        }
    }

    /// Note the item on the trail of the work, then send it on its way, or keep it until the
    /// request is over when the request's person is still to be found.
    pub(crate) fn finish(&self, item: Item, scope: Option<&Arc<Scope>>, context: Option<Context>) {
        if let Some(scope) = scope {
            if self.0.config.telemetry {
                // Later items of the same request, job or command show this one on their trail.
                let kind = if item.class().is_some() {
                    TelemetryKind::Error
                } else {
                    TelemetryKind::Log
                };
                scope.record(
                    TelemetryEvent::new(kind, item.level, time::milliseconds())
                        .with("message", clip(item.message(), TELEMETRY_TEXT_LIMIT))
                        .with("uuid", item.uuid.as_str()),
                );
            }

            let mut data = scope.lock();
            if data.holding {
                data.held.push(item);
                return;
            }
        }

        self.send(item, context);
    }

    /// Pass an item by the callbacks, take out what mustn't leave, and hand it over for
    /// delivery, unless a callback drops it.
    pub(crate) fn send(&self, mut item: Item, context: Option<Context>) {
        if item.person.is_none() {
            item.person = item.context_person.take();
        }

        for callback in &self.0.config.before_send {
            // A callback that panics doesn't cost the item.
            if matches!(
                catch_unwind(AssertUnwindSafe(|| callback(&mut item))),
                Ok(false)
            ) {
                return;
            }
        }

        let config = &self.0.config;
        item.limit_person(config.capture_username, config.capture_email);
        item.scrub(&self.0.scrubber);

        if let Some(recorder) = self.recorder() {
            recorder.record(item);
            return;
        }

        {
            let mut queue = self.0.queue.lock().unwrap_or_else(PoisonError::into_inner);

            if queue.len() >= self.0.config.queue_size {
                self.0.dropped.fetch_add(1, Ordering::Relaxed);
                return;
            }
            queue.push_back(item);
        }

        self.kick(context);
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
                client.deliver().await;
                Ok(())
            })
            .is_ok()
        };

        let started = if Context::current().is_some() {
            start()
        } else {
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

    /// The request details an item carries.
    pub(crate) fn request_info(&self, request: &laravel::http::Request) -> RequestInfo {
        let config = &self.0.config;
        let mut info = RequestInfo {
            url: Some(request.url()),
            method: Some(request.method().as_str().to_owned()),
            route: request.current_route().map(|route| route.uri().to_owned()),
            request_id: request.id().map(str::to_owned),
            user_ip: match config.capture_ip {
                CaptureIp::Full => Some(request.ip().to_string()),
                CaptureIp::Anonymize => Some(anonymize(request.ip())),
                CaptureIp::Off => None,
            },
            ..RequestInfo::default()
        };

        if config.capture_headers {
            for (name, value) in request.headers() {
                let value = value.to_str().unwrap_or("[not text]");

                info.headers
                    .entry(name.as_str().to_owned())
                    .and_modify(|existing: &mut String| {
                        existing.push_str(", ");
                        existing.push_str(value);
                    })
                    .or_insert_with(|| value.to_owned());
            }
        }

        if config.capture_query
            && let Some(query) = request.uri().query().filter(|query| !query.is_empty())
        {
            info.query_string = Some(query.to_owned());
            for (name, value) in crate::scrub::query_pairs(query) {
                info.query.insert(name, value);
            }
        }

        info
    }
}

fn trace(class: &str, message: &str, frames: Vec<crate::item::Frame>) -> Trace {
    Trace {
        exception: Exception {
            class: class.to_owned(),
            message: message.to_owned(),
            description: None,
        },
        frames,
    }
}

/// A new occurrence ID.
fn uuid() -> String {
    laravel::str::uuid().to_string()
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
}

/// Run `work` now, on this thread, with an application's context at hand.
///
/// The context is entered through `Context::scope`, which is a future. The work inside it
/// never waits, so one poll finishes it.
pub(crate) fn in_context<R>(context: Context, work: impl FnOnce() -> R) -> Option<R> {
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

/// An IP address with its last part zeroed, as the PHP SDK anonymizes one.
fn anonymize(ip: std::net::IpAddr) -> String {
    match ip.to_canonical() {
        std::net::IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            format!("{a}.{b}.{c}.0")
        }
        std::net::IpAddr::V6(ip) => {
            let segments = ip.segments();
            format!(
                "{:x}:{:x}:{:x}:0:0:0:0:0",
                segments[0], segments[1], segments[2]
            )
        }
    }
}

/// Whether an error is a panic the framework caught.
fn is_panic(error: &laravel::Error) -> bool {
    error.type_name().ends_with("errors::panic::Panic")
}

/// Whether an error came out of this crate. Reporting it could go round in circles.
fn is_our_own(error: &laravel::Error) -> bool {
    let from_here =
        |file: &str| file.contains("laravel-rollbar-") || file.contains("crates/rollbar/src");

    error
        .location()
        .is_some_and(|location| from_here(location.file()))
        || (is_panic(error)
            && PANIC
                .captures(&error.to_string())
                .is_some_and(|found| from_here(&found[1])))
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

/// The person Laravel's context names, if it names one.
fn person_of(values: &Map<String, Value>) -> Option<Person> {
    let id = USER_ID_KEYS.iter().find_map(|key| text(values, key))?;
    let mut person = Person::new(id);
    person.email = text(values, "user.email");
    person.username = text(values, "user.username");

    Some(person)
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
            let method = text(&data.fields, "method").or_else(|| request?.method.clone())?;
            let place = request
                .and_then(|request| request.route.clone())
                .or_else(|| text(&data.fields, "route"))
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

/// The custom data that says which job, command or task the item happened in.
fn work_custom(data: &ScopeData, custom: &mut Map<String, Value>) {
    let field = |key: &str| {
        data.fields
            .get(key)
            .filter(|value| !value.is_null() && value.as_str() != Some(""))
            .cloned()
    };
    let mut put = |name: &str, entries: &[(&str, &str)]| {
        let details: Map<String, Value> = entries
            .iter()
            .filter_map(|(key, from)| field(from).map(|value| ((*key).to_owned(), value)))
            .collect();

        if !details.is_empty() {
            custom.insert(name.to_owned(), Value::Object(details));
        }
    };

    match data.kind {
        Kind::Job => put(
            "job",
            &[
                ("name", "job"),
                ("id", "id"),
                ("queue", "queue"),
                ("connection", "connection"),
                ("attempt", "attempt"),
            ],
        ),
        Kind::Command => put("command", &[("name", "command")]),
        Kind::ScheduledTask => put("scheduled_task", &[("description", "task")]),
        Kind::Tick => put("tick", &[("name", "tick")]),
        Kind::Request | Kind::Other => {}
    }
}

/// Report an error with the level `error`, and carry on.
///
/// The error is sent whatever its status and whatever `ROLLBAR_LEVEL`, and it isn't logged.
/// To log it as well, call `laravel::report`, which also reaches Rollbar. Nothing happens
/// when the application doesn't report, for instance because it has no access token.
///
/// ```no_run
/// # async fn refresh_rates() -> laravel::Result<()> { Ok(()) }
/// # async fn example() {
/// if let Err(error) = refresh_rates().await {
///     laravel_rollbar::report(error);
/// }
/// # }
/// ```
#[track_caller]
pub fn report(error: impl Into<laravel::Error>) {
    if let Some(client) = Rollbar::current() {
        client.report(error);
    }
}

/// Report an error, after changing the item it is sent as.
///
/// ```no_run
/// use laravel_rollbar::Level;
///
/// # async fn refresh_rates() -> laravel::Result<()> { Ok(()) }
/// # async fn example(provider: &str) {
/// if let Err(error) = refresh_rates().await {
///     laravel_rollbar::report_with(error, |item| {
///         item.level = Level::Warning;
///         item.add_custom("provider", provider);
///         item.fingerprint = Some("rates-refresh".to_owned());
///     });
/// }
/// # }
/// ```
#[track_caller]
pub fn report_with(error: impl Into<laravel::Error>, change: impl FnOnce(&mut Item)) {
    if let Some(client) = Rollbar::current() {
        client.report_with(error, change);
    }
}

/// Send a message with a level, whatever `ROLLBAR_LEVEL`.
///
/// ```no_run
/// use laravel_rollbar::Level;
///
/// laravel_rollbar::log(Level::Info, "The nightly export finished");
/// ```
#[track_caller]
pub fn log(level: Level, message: impl Into<String>) {
    if let Some(client) = Rollbar::current() {
        client.log(level, message);
    }
}

/// Send a message with a level, after changing the item it is sent as.
///
/// ```no_run
/// use laravel_rollbar::Level;
///
/// # fn example(rows: usize) {
/// laravel_rollbar::log_with(Level::Warning, "The import skipped rows", |item| {
///     item.add_custom("skipped", rows);
/// });
/// # }
/// ```
#[track_caller]
pub fn log_with(level: Level, message: impl Into<String>, change: impl FnOnce(&mut Item)) {
    if let Some(client) = Rollbar::current() {
        client.log_with(level, message, change);
    }
}

/// Send a message with the level `critical`.
#[track_caller]
pub fn critical(message: impl Into<String>) {
    log(Level::Critical, message);
}

/// Send a message with the level `error`.
#[track_caller]
pub fn error(message: impl Into<String>) {
    log(Level::Error, message);
}

/// Send a message with the level `warning`.
#[track_caller]
pub fn warning(message: impl Into<String>) {
    log(Level::Warning, message);
}

/// Send a message with the level `info`.
#[track_caller]
pub fn info(message: impl Into<String>) {
    log(Level::Info, message);
}

/// Send a message with the level `debug`.
#[track_caller]
pub fn debug(message: impl Into<String>) {
    log(Level::Debug, message);
}

/// Say who is using the application, for every item reported later in the same request, job
/// or command.
///
/// ```no_run
/// use laravel_rollbar::Person;
///
/// laravel_rollbar::set_person(Person::new(42).username("sara").email("sara@example.com"));
/// ```
pub fn set_person(person: Person) {
    if let Some(scope) = scope::current() {
        scope.lock().person = Some(person);
    }
}

/// Say where in the application the work happens, in place of the request's route or the
/// job's name. Rollbar searches items by the start of their context.
pub fn set_context(context: impl Into<String>) {
    if let Some(scope) = scope::current() {
        scope.lock().context = Some(context.into());
    }
}

/// Add one value to the custom data of every item reported later in the same request, job or
/// command.
///
/// ```no_run
/// laravel_rollbar::add_custom("plan", "pro");
/// ```
pub fn add_custom(key: impl Into<String>, value: impl Into<Value>) {
    if let Some(scope) = scope::current() {
        scope.lock().custom.insert(key.into(), value.into());
    }
}

/// Take back a value you added with [`add_custom`].
pub fn remove_custom(key: &str) {
    if let Some(scope) = scope::current() {
        scope.lock().custom.remove(key);
    }
}

/// Wait until everything reported so far has been sent, or given up on.
///
/// The application does this by itself: items are sent in the background, and the server,
/// queue workers and commands wait for that when they stop. Call it where you can't rely on
/// that, such as in a long-running command of your own that should send as it goes.
///
/// ```no_run
/// # async fn example() {
/// laravel_rollbar::flush().await;
/// # }
/// ```
pub async fn flush() {
    if let Some(client) = Rollbar::current() {
        client.flush().await;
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

    #[test]
    fn a_cause_is_named_after_what_its_debug_output_starts_with() {
        assert_eq!(class_of(&Declined { reason: "stolen" }), "Declined");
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
    }

    #[test]
    fn a_request_is_named_by_its_method_and_route() {
        let mut data = ScopeData {
            kind: Kind::Request,
            ..ScopeData::default()
        };
        assert_eq!(context_of(&data), None);

        data.request = Some(RequestInfo {
            method: Some("POST".to_owned()),
            url: Some("https://example.com/orders/5/pay".to_owned()),
            ..RequestInfo::default()
        });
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

        let mut custom = Map::new();
        work_custom(&data, &mut custom);

        assert_eq!(
            Value::Object(custom),
            serde_json::json!({
                "job": {
                    "name": "app::jobs::SendInvoice",
                    "queue": "default",
                    "connection": "database",
                    "attempt": 3,
                },
            })
        );
    }

    #[test]
    fn laravels_context_can_name_the_person() {
        let mut values = Map::new();
        assert_eq!(person_of(&values), None);

        values.insert("tenant".to_owned(), Value::from("acme"));
        values.insert("user.id".to_owned(), Value::from(7));
        values.insert("user.email".to_owned(), Value::from("sara@example.com"));

        assert_eq!(
            person_of(&values),
            Some(Person {
                id: "7".to_owned(),
                username: None,
                email: Some("sara@example.com".to_owned()),
            })
        );
    }

    #[test]
    fn an_address_is_anonymized_as_the_php_sdk_does() {
        assert_eq!(anonymize([203, 0, 113, 9].into()), "203.0.113.0");
        assert_eq!(
            anonymize("2001:db8:85a3::8a2e:370:7334".parse().unwrap()),
            "2001:db8:85a3:0:0:0:0:0"
        );
        // An IPv4 address in IPv6 form is anonymized as IPv4.
        assert_eq!(
            anonymize("::ffff:203.0.113.5".parse().unwrap()),
            "203.0.113.0"
        );
    }
}
