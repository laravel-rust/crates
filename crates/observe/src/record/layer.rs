//! The `tracing` layer that sees what the application does.
//!
//! Laravel opens a span for every request, command, job attempt, scheduled task and tick,
//! and under those for every database statement, outgoing request, cache operation and
//! email. This layer turns the first group into executions and the second into the spans
//! inside them, without the application calling anything.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use serde_json::{Map, Value};
use tracing::span::{Attributes, Id, Record as Values};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, Filter};
use tracing_subscriber::registry::{LookupSpan, SpanRef};

use super::buffer::Recorder;
use super::ids;
use super::model::{
    Breakdown, Entry, ErrorRecord, Figures, Kind, LogLine, Operation, Outcome, SpanRecord, Timing,
};
use super::visit::{Collect, clip, float, number, text};

/// The target of the spans and events this package emits about its own work. Nothing
/// under them is recorded.
pub(crate) const INTERNAL_TARGET: &str = "laravel_observe::internal";

/// The target of the event that names who is using the application.
pub(crate) const IDENTIFY_TARGET: &str = "laravel_observe::identify";

/// The target of the event that says the request it is written in arrived with a trace:
/// `trace` names it, and `parent` the execution of another service that made the call, when
/// that service says so.
pub(crate) const CONTINUE_TARGET: &str = "laravel_observe::continue";

/// The target of the event that asks for nothing but to be seen: whatever is written inside
/// an execution ties that execution to its context, and this is written just before the
/// context is asked which execution is running.
pub(crate) const TIE_TARGET: &str = "laravel_observe::tie";

/// The target of the event that says the execution it is written in has ended, with
/// `duration_ms` and `failed`. Laravel says so itself in its log for a request, a command and
/// a job. For a scheduled task it only tells the application's listeners, and the package's
/// listener passes it on with this.
pub(crate) const ENDED_TARGET: &str = "laravel_observe::ended";

/// The target of the spans opened with [`measure`](crate::measure), which carry their name
/// and the place they were opened as fields.
pub(crate) const MEASURE_TARGET: &str = "laravel_observe::measure";

/// The hidden context value that carries a trace from an execution to the work it hands to
/// another process. Laravel sends a context's values along with a queued job, so the job
/// run finds here which trace it belongs to and which execution dispatched it.
pub(crate) const TRACE_KEY: &str = "observe.trace";

/// The hidden context value that marks the context a queue worker runs its jobs from. A
/// job's span starts there, before the job has a context of its own, and what happens under
/// the span in the worker's context says nothing about the job.
const OUTSIDE_KEY: &str = "observe.outside";

/// Stretches on a thread shorter than this many microseconds are not kept with a span:
/// every span has them.
const STALL_KEPT: u64 = 1_000;

/// More spans inside one another than this are not timed. Something went wrong with the
/// pairing of enters and exits by then.
const MAX_FRAMES: usize = 128;

/// One span that this thread is polling.
struct Frame {
    span: u64,
    entered: Instant,
    /// Microseconds that spans entered inside this poll have taken of it.
    inside: u64,
}

thread_local! {
    /// The spans this thread is inside right now, the outermost first. A future that is
    /// instrumented with a span enters it for every poll and leaves it when the poll
    /// returns, so the time between the two is time the span kept this thread.
    static FRAMES: RefCell<Vec<Frame>> = const { RefCell::new(Vec::new()) };
}

/// What a span that is being polled right now has spent in this poll so far: all of it, and
/// the part that was its own code.
fn in_flight(span: &Id) -> (u64, u64) {
    let span = span.into_u64();

    FRAMES
        .try_with(|frames| {
            let frames = frames.borrow();
            let Some(at) = frames.iter().position(|frame| frame.span == span) else {
                return (0, 0);
            };
            let now = Instant::now();
            let poll = micros(now.saturating_duration_since(frames[at].entered));
            // What is entered inside it right now has not been added to it yet.
            let inside = frames[at].inside
                + frames.get(at + 1).map_or(0, |next| {
                    micros(now.saturating_duration_since(next.entered))
                });

            (poll, poll.saturating_sub(inside))
        })
        .unwrap_or((0, 0))
}

/// Fields that repeat, under an OpenTelemetry or a Sentry name, what another field already
/// says. Laravel Rust 0.4 adds the `sentry.` ones to its spans.
const REPEATED_FIELDS: [&str; 17] = [
    "sentry.name",
    "sentry.op",
    "http.response.status_code",
    "url.scheme",
    "process.exit.code",
    "otel.name",
    "otel.kind",
    "otel.status_code",
    "http.request.method",
    "http.request.method_original",
    "http.route",
    "url.path",
    "messaging.system",
    "messaging.operation.name",
    "messaging.operation.type",
    "messaging.destination.name",
    "messaging.message.id",
];

/// Fields of the mail and SMS log lines that carry what a message says and who gets it.
const CONTENT_FIELDS: [&str; 7] = ["to", "from", "cc", "bcc", "subject", "html", "text"];

/// The keys under which applications commonly put the signed-in user in the context.
const USER_KEYS: [&str; 4] = ["user.id", "user_id", "auth.id", "auth_id"];

/// Records executions, spans, log lines and errors into the [`Recorder`].
pub(crate) struct ObserveLayer<F> {
    recorder: Arc<Recorder>,
    /// Which lines the application's own log level lets through. Lines below it reach this
    /// layer only as markers, and are not stored as log lines.
    lines: F,
    /// Called when a console command has finished, which is the last moment to write what
    /// a short-lived process recorded.
    command_finished: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl<F> ObserveLayer<F> {
    pub(crate) fn new(recorder: Arc<Recorder>, lines: F) -> Self {
        Self {
            recorder,
            lines,
            command_finished: None,
        }
    }

    pub(crate) fn on_command_finished(mut self, hook: impl Fn() + Send + Sync + 'static) -> Self {
        self.command_finished = Some(Arc::new(hook));
        self
    }
}

impl<F> std::fmt::Debug for ObserveLayer<F> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ObserveLayer")
            .finish_non_exhaustive()
    }
}

/// How a span is treated.
enum Class {
    /// Not recorded, with everything under it.
    Ignore,
    /// An execution of its own.
    Execution(Kind),
    /// A span inside an execution.
    Part(Kind),
}

fn classify(metadata: &Metadata<'_>) -> Class {
    let target = metadata.target();

    match (target, metadata.name()) {
        ("laravel::request", "request") => Class::Execution(Kind::Request),
        ("laravel::console", "command") => Class::Execution(Kind::Command),
        ("laravel::queue", "job") => Class::Execution(Kind::Job),
        ("laravel::schedule", "scheduled_task") => Class::Execution(Kind::Schedule),
        ("laravel::tick", "tick") => Class::Execution(Kind::Tick),
        ("laravel::workflow", "workflow") => Class::Execution(Kind::Workflow),
        ("laravel::workflow", "step") => Class::Part(Kind::Step),
        ("laravel::http::client", "http_client") => Class::Part(Kind::Outgoing),
        ("laravel::db", "db_query") => Class::Part(Kind::Query),
        ("laravel::cache", "cache") => Class::Part(Kind::Cache),
        ("laravel::redis", "redis") => Class::Part(Kind::Redis),
        ("laravel::mail", "mail") => Class::Part(Kind::Mail),
        ("laravel::sms", "sms") => Class::Part(Kind::Sms),
        ("laravel::untraced", _) => Class::Ignore,
        (_, "background") if target == "laravel::task" || target.starts_with("laravel::task::") => {
            Class::Execution(Kind::Background)
        }
        _ if target.starts_with(INTERNAL_TARGET) => Class::Ignore,
        _ => Class::Part(Kind::Span),
    }
}

/// Marks a span that is not recorded, with everything under it.
struct Ignored;

/// What an execution leaves on its span for the work it starts: enough to tie that work to
/// it, also after the execution has ended.
#[derive(Clone)]
struct Link {
    uid: String,
    trace_id: String,
}

/// An execution being recorded. Empty once it has ended.
struct Root(Option<Box<RootState>>);

struct RootState {
    uid: String,
    trace_id: String,
    parent_uid: Option<String>,
    kind: Kind,
    started_at: i64,
    started: Instant,
    fields: Map<String, Value>,
    failed: bool,
    user: Option<String>,
    spans: Vec<SpanRecord>,
    /// How many span identifiers have been handed out.
    issued: u32,
    dropped_spans: u32,
    children: HashMap<Operation, Figures>,
    breakdown: Breakdown,
    logs: Vec<LogLine>,
    errors: Vec<ErrorRecord>,
    /// The longest stretch a span under it kept a thread, and which span that was.
    stall: u64,
    stall_span: Option<u32>,
    /// Whether the execution's context has yet to learn which trace this is.
    untied: bool,
    /// Whether the execution took the trace of a request from another service.
    continued: bool,
    /// How many spans of drivers under it are still open.
    pending: u32,
    /// What its context shared when it ended, and how long it took: both are only known
    /// at that moment and in that place.
    shared: Map<String, Value>,
    duration: Option<u64>,
}

/// A span inside an execution, or outside any.
struct Child {
    /// The span of the execution it belongs to.
    root: Option<Id>,
    /// Its identifier inside the execution. Zero when the execution keeps no more spans.
    index: u32,
    /// The nearest span above it that is kept.
    parent: Option<u32>,
    kind: Kind,
    started_at: i64,
    started: Instant,
    /// Microseconds after the execution started.
    offset: u64,
    fields: Map<String, Value>,
    failed: bool,
    /// The time its own children took, to know how much was its own.
    children: u64,
}

/// What a new span or an event finds above it.
enum Scope {
    /// Nothing that is being recorded.
    Outside,
    /// Something that is not recorded.
    Ignored,
    /// An execution that is being recorded.
    Live { root: Id, parent: Option<u32> },
    /// An execution that has ended, while its span is still open.
    Ended(Link),
}

fn scope_of<S>(span: &SpanRef<'_, S>) -> Scope
where
    S: for<'lookup> LookupSpan<'lookup>,
{
    let extensions = span.extensions();

    if extensions.get::<Ignored>().is_some() {
        return Scope::Ignored;
    }

    if let Some(Root(state)) = extensions.get::<Root>() {
        if state.is_some() {
            return Scope::Live {
                root: span.id(),
                parent: Some(0),
            };
        }

        if let Some(link) = extensions.get::<Link>() {
            return Scope::Ended(link.clone());
        }
    }

    match extensions.get::<Child>() {
        Some(Child {
            root: Some(root),
            index,
            parent,
            ..
        }) => Scope::Live {
            root: root.clone(),
            parent: if *index == 0 { *parent } else { Some(*index) },
        },
        _ => Scope::Outside,
    }
}

fn micros(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

/// The moment an execution that is not tied to its context yet is looked at.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Moment {
    /// Its span has just been made.
    Created,
    /// Something happens under its span.
    Inside,
}

/// The trace and the execution a context carried along, when it is what an execution
/// would have written there.
pub(crate) fn carried(value: &str) -> Option<(String, String)> {
    let (trace, parent) = value.split_once(':')?;
    let sound = trace.len() == 32
        && trace.bytes().all(|byte| byte.is_ascii_hexdigit())
        && parent.len() == 26
        && parent.bytes().all(|byte| byte.is_ascii_alphanumeric());

    sound.then(|| (trace.to_owned(), parent.to_owned()))
}

/// Whether spans of this kind are a driver's: made by Laravel around one piece of work, and
/// closed as soon as that work is done, if sometimes from a thread of the driver's own.
const fn is_prompt(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Query | Kind::Cache | Kind::Redis | Kind::Mail | Kind::Sms | Kind::Outgoing
    )
}

/// A span that has closed, on its way into its execution.
struct Closing {
    index: u32,
    parent: Option<u32>,
    kind: Kind,
    offset: u64,
    /// Its duration without the spans under it.
    own: u64,
    failed: bool,
    operation: Operation,
    attrs: Map<String, Value>,
    outcome: Outcome,
    timing: Timing,
}

impl Closing {
    fn add_to(self, state: &mut RootState) {
        // An execution started inside another one counts itself.
        if !self.kind.is_execution() {
            state
                .children
                .entry(self.operation.clone())
                .or_default()
                .add(self.outcome, None);
        }

        state.breakdown.add(self.kind, self.own);

        if self.timing.stall > state.stall {
            state.stall = self.timing.stall;
            // A span that isn't listed points at the nearest one above it that is.
            state.stall_span = if self.index == 0 {
                self.parent.filter(|parent| *parent != 0)
            } else {
                Some(self.index)
            };
        }

        if self.index == 0 {
            state.dropped_spans += 1;
        } else {
            state.spans.push(SpanRecord {
                id: self.index,
                parent: self.parent,
                kind: self.kind,
                name: self.operation.name,
                start: self.offset,
                duration: self.outcome.duration,
                failed: self.failed,
                busy: self.timing.busy,
                stall: if self.timing.stall >= STALL_KEPT {
                    self.timing.stall
                } else {
                    0
                },
                attrs: self.attrs,
            });
        }
    }
}

/// An execution that has ended, with what it takes to record it.
type Kept = (Box<RootState>, Ending, Timing);

/// How long an execution that has ended waits for the spans of drivers under it, before it
/// is recorded without them.
pub(crate) const LINGER: std::time::Duration = std::time::Duration::from_millis(250);

/// How many executions wait at once. One more is recorded as it is.
const MAX_LINGERING: usize = 2_000;

/// What became of a span that closed after its execution ended.
enum Settled {
    /// The execution doesn't wait for anything.
    Absent,
    /// The span is with its execution, which waits for more.
    Waiting,
    /// The span was the last one its execution waited for.
    Complete(Box<Kept>),
}

/// Executions that have ended while a driver's span under them was still open.
#[derive(Default)]
pub(crate) struct Lingering {
    kept: std::sync::Mutex<HashMap<String, (Kept, Instant)>>,
}

impl std::fmt::Debug for Lingering {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Lingering")
            .field("kept", &self.kept().len())
            .finish()
    }
}

impl Lingering {
    fn kept(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Kept, Instant)>> {
        // A panic while holding the lock leaves the map usable: every change is one insert
        // or one removal.
        self.kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Keep an execution until its spans have closed. Hands it back when too many wait.
    fn keep(&self, state: Box<RootState>, ending: Ending, timing: Timing) -> Result<(), Kept> {
        let mut kept = self.kept();

        if kept.len() >= MAX_LINGERING {
            return Err((state, ending, timing));
        }

        kept.insert(state.uid.clone(), ((state, ending, timing), Instant::now()));

        Ok(())
    }

    /// Give a span that has closed to the execution that waits for it.
    fn settle(&self, uid: &str, closing: &mut Option<Closing>) -> Settled {
        let mut kept = self.kept();
        let Some(((state, _, _), _)) = kept.get_mut(uid) else {
            return Settled::Absent;
        };

        if let Some(closing) = closing.take() {
            closing.add_to(state);
        }

        state.pending = state.pending.saturating_sub(1);

        if state.pending > 0 {
            return Settled::Waiting;
        }

        kept.remove(uid).map_or(Settled::Absent, |(kept, _)| {
            Settled::Complete(Box::new(kept))
        })
    }

    /// Record the executions that have waited long enough. Returns how many still wait.
    pub(crate) fn release(&self, recorder: &Recorder) -> usize {
        let (due, waiting) = {
            let mut kept = self.kept();
            let due: Vec<String> = kept
                .iter()
                .filter(|(_, (_, since))| since.elapsed() >= LINGER)
                .map(|(uid, _)| uid.clone())
                .collect();
            let due: Vec<Kept> = due
                .iter()
                .filter_map(|uid| kept.remove(uid))
                .map(|(kept, _)| kept)
                .collect();

            (due, kept.len())
        };

        for (state, ending, timing) in due {
            conclude(recorder, *state, ending, timing);
        }

        waiting
    }
}

/// Hand an execution that has ended to the recorder.
fn conclude(recorder: &Recorder, mut state: RootState, ending: Ending, timing: Timing) {
    let duration = state
        .duration
        .or(ending.duration)
        .unwrap_or_else(|| micros(state.started.elapsed()));
    let status = ending.status.or_else(|| {
        number(&state.fields, "http.response.status_code").and_then(|code| u16::try_from(code).ok())
    });
    let exit_code = number(&state.fields, "process.exit.code");
    let failed = ending.failed.unwrap_or(false)
        || state.failed
        || status.is_some_and(|code| code >= 500)
        || exit_code.is_some_and(|code| code != 0);
    let operation = execution_operation(state.kind, &state.fields, status);
    let path = (state.kind == Kind::Request)
        .then(|| text(&state.fields, "path"))
        .flatten();
    let shared = std::mem::take(&mut state.shared);
    let user = state
        .user
        .take()
        .or_else(|| USER_KEYS.iter().find_map(|key| text(&shared, key)));

    let mut attrs: Map<String, Value> = state
        .fields
        .into_iter()
        .filter(|(name, _)| {
            !REPEATED_FIELDS.contains(&name.as_str())
                && !matches!(name.as_str(), "method" | "path" | "route")
        })
        .collect();

    if !shared.is_empty() {
        attrs.insert("context".to_owned(), Value::Object(shared));
    }

    state.spans.sort_by_key(|span| (span.start, span.id));

    // The longest stretch on a thread: in the execution's own code, or in a span under it.
    let (stall, stall_span) = if timing.stall >= state.stall {
        (timing.stall, None)
    } else {
        (state.stall, state.stall_span)
    };

    recorder.record_entry(
        Entry {
            uid: state.uid,
            trace_id: state.trace_id,
            parent_uid: state.parent_uid,
            operation,
            path,
            status,
            failed,
            client_error: status.is_some_and(|code| (400..500).contains(&code)),
            started_at: state.started_at,
            duration,
            user,
            attrs,
            spans: state.spans,
            dropped_spans: state.dropped_spans,
            logs: state.logs,
            errors: state.errors,
            breakdown: state.breakdown,
            busy: timing.busy,
            stall,
            stall_span: stall_span.filter(|_| stall >= STALL_KEPT),
            own_stall: timing.stall,
        },
        state.children,
    );
}

/// How much of an execution is left out.
enum Skip {
    Nothing,
    /// The execution itself, but not what runs inside it.
    Itself,
    /// The execution and everything inside it.
    Everything,
}

/// What a span gets when it joins a live execution.
struct Joined {
    index: u32,
    offset: u64,
}

/// How an execution ended, when Laravel said so itself.
#[derive(Default)]
struct Ending {
    duration: Option<u64>,
    status: Option<u16>,
    failed: Option<bool>,
}

impl<F> ObserveLayer<F> {
    /// Take a place in a live execution: a span identifier and the offset from its start.
    /// `kind` is what takes the place, when it is a span that will close.
    fn join<S>(
        &self,
        context: &Context<'_, S>,
        root: &Id,
        at: Instant,
        kind: Option<Kind>,
    ) -> Option<Joined>
    where
        S: Subscriber + for<'lookup> LookupSpan<'lookup>,
    {
        let span = context.span(root)?;
        let mut extensions = span.extensions_mut();
        let Root(Some(state)) = extensions.get_mut::<Root>()? else {
            return None;
        };

        if kind.is_some_and(is_prompt) {
            state.pending += 1;
        }

        let index = if (state.issued as usize) < self.recorder.settings.max_spans {
            state.issued += 1;
            state.issued
        } else {
            0
        };

        Some(Joined {
            index,
            offset: micros(at.saturating_duration_since(state.started)),
        })
    }

    /// The link an execution left on its span.
    fn link<S>(context: &Context<'_, S>, root: &Id) -> Option<Link>
    where
        S: Subscriber + for<'lookup> LookupSpan<'lookup>,
    {
        context.span(root)?.extensions().get::<Link>().cloned()
    }

    /// Change a live execution.
    fn with_root<S>(context: &Context<'_, S>, root: &Id, change: impl FnOnce(&mut RootState))
    where
        S: Subscriber + for<'lookup> LookupSpan<'lookup>,
    {
        let Some(span) = context.span(root) else {
            return;
        };

        if let Some(Root(Some(state))) = span.extensions_mut().get_mut::<Root>() {
            change(state);
        }
    }

    /// Tie an execution to its context, so that the work it hands to another process stays
    /// on its trace. Laravel sends a context's values along with a queued job: the context
    /// is told which trace and which execution this is, and a job that finds those in its
    /// own context joins that trace, under that execution.
    ///
    /// Where an execution's context starts is Laravel's choice, and it differs by kind:
    ///
    /// - A command and a scheduled task start their span inside their context, so the
    ///   context is there when the span is made.
    /// - A request starts its context inside its span. It is the only request context
    ///   there can be under that span.
    /// - A job starts its context inside its span too, and the span is made in the
    ///   worker's context. That one is marked, to tell the two apart later.
    ///
    /// A request and a job are tied by the first thing that is seen inside their context: a
    /// span, a log line, a field recorded on their own span. Laravel says nothing inside a
    /// job's context before the job's own code runs, so a job that dispatches another job
    /// before it does anything else that leaves a trace hands on what it was given: the
    /// second job is then on the right trace, under the execution that dispatched the first.
    fn tie<S>(context: &Context<'_, S>, root: &Id, moment: Moment)
    where
        S: Subscriber + for<'lookup> LookupSpan<'lookup>,
    {
        let Some(span) = context.span(root) else {
            return;
        };

        let waiting = match span.extensions().get::<Root>() {
            Some(Root(Some(state))) if state.untied => {
                Some((state.kind, state.uid.clone(), state.trace_id.clone()))
            }
            _ => None,
        };
        let Some((kind, uid, own_trace)) = waiting else {
            return;
        };

        // Nothing from here to the end of the function may run while the span's own data
        // is held: reading and writing a context can log, and a log line looks at the span
        // it is written in.
        let Some(current) = laravel::context::Context::current() else {
            return;
        };

        let from = match (kind, moment) {
            (Kind::Command | Kind::Schedule, _) => None,
            (Kind::Request, Moment::Inside) if current.is_request() => None,
            (Kind::Job, Moment::Created) => {
                if laravel::context::get_hidden::<bool>(OUTSIDE_KEY) != Some(true) {
                    laravel::context::add_hidden(OUTSIDE_KEY, true);
                }

                return;
            }
            (Kind::Job, Moment::Inside) => {
                if laravel::context::get_hidden::<bool>(OUTSIDE_KEY) == Some(true) {
                    return;
                }

                laravel::context::get_hidden::<String>(TRACE_KEY)
                    .as_deref()
                    .and_then(carried)
                    .filter(|(_, parent)| *parent != uid)
            }
            _ => return,
        };
        let trace = from.as_ref().map_or(own_trace, |(trace, _)| trace.clone());

        laravel::context::add_hidden(TRACE_KEY, format!("{trace}:{uid}"));

        let mut extensions = span.extensions_mut();

        if let Some(Root(Some(state))) = extensions.get_mut::<Root>() {
            state.untied = false;

            if let Some((trace, parent)) = from {
                state.trace_id = trace;
                state.parent_uid = Some(parent);
            }
        }

        if let Some(link) = extensions.get_mut::<Link>() {
            link.trace_id = trace;
        }
    }

    /// Put a request on the trace it arrived with: the trace of whoever called this
    /// service, and under the execution that made the call when that is known. Work the
    /// request hands on from here, to a queue or to another service, stays on that trace.
    ///
    /// Only a request that started a trace of its own a moment ago takes another: one that
    /// runs inside another execution of this process is on that one's trace already.
    fn continue_trace<S>(context: &Context<'_, S>, root: &Id, trace: String, parent: Option<String>)
    where
        S: Subscriber + for<'lookup> LookupSpan<'lookup>,
    {
        let Some(span) = context.span(root) else {
            return;
        };

        let tied = {
            let mut extensions = span.extensions_mut();
            let Some(Root(Some(state))) = extensions.get_mut::<Root>() else {
                return;
            };

            if state.kind != Kind::Request || state.parent_uid.is_some() || state.continued {
                return;
            }

            state.trace_id.clone_from(&trace);
            state.parent_uid = parent.filter(|parent| *parent != state.uid);
            state.continued = true;

            let tied = (!state.untied).then(|| state.uid.clone());

            if let Some(link) = extensions.get_mut::<Link>() {
                link.trace_id.clone_from(&trace);
            }

            tied
        };

        // The request's context was told of the trace the request started with. Tell it of
        // this one, now that the span's own data is no longer held: writing a context can
        // log, and a log line looks at the span it is written in.
        if let Some(uid) = tied
            && laravel::context::Context::current().is_some_and(|current| current.is_request())
        {
            laravel::context::add_hidden(TRACE_KEY, format!("{trace}:{uid}"));
        }
    }

    /// Whether an execution is left out: the dashboard's own requests, commands the
    /// application chose to ignore, and this package's own ticks.
    fn skips(&self, kind: Kind, fields: &Map<String, Value>) -> Skip {
        let settings = &self.recorder.settings;
        let whole = |skipped: bool| {
            if skipped {
                Skip::Everything
            } else {
                Skip::Nothing
            }
        };

        match kind {
            Kind::Request => {
                whole(text(fields, "path").is_some_and(|path| settings.ignores_path(&path)))
            }
            Kind::Command => match text(fields, "command") {
                // The scheduler's run is only the frame around the tasks it starts, which
                // are executions of their own.
                Some(name) if name == "schedule:run" => Skip::Itself,
                Some(name) => whole(settings.ignores_command(&name)),
                None => Skip::Nothing,
            },
            Kind::Tick => {
                whole(text(fields, "tick").is_some_and(|name| name.starts_with("observe:")))
            }
            _ => Skip::Nothing,
        }
    }

    /// End an execution and hand it to the recorder.
    fn finish<S>(&self, context: &Context<'_, S>, root: &Id, ending: Ending)
    where
        S: Subscriber + for<'lookup> LookupSpan<'lookup>,
    {
        let Some(span) = context.span(root) else {
            return;
        };

        let (state, mut timing) = {
            let mut extensions = span.extensions_mut();
            let state = match extensions.get_mut::<Root>() {
                Some(Root(state)) => state.take(),
                None => None,
            };

            (
                state,
                extensions
                    .get_mut::<Timing>()
                    .map(|timing| *timing)
                    .unwrap_or_default(),
            )
        };

        // Laravel says an execution has ended from inside it, so the poll that says so is
        // still going on.
        let (poll, own) = in_flight(root);
        timing.busy += poll;
        timing.stall = timing.stall.max(own);

        let Some(mut state) = state else {
            return;
        };

        // The context is where an application keeps who is signed in, when it keeps it at
        // all. It is here now, and may be gone by the time the execution is recorded.
        state.shared = laravel::context::Context::current()
            .map(|_| laravel::context::all())
            .unwrap_or_default();
        state.duration = Some(
            ending
                .duration
                .unwrap_or_else(|| micros(state.started.elapsed())),
        );

        // A driver that does its work on a thread of its own, as SQLite's does, lets go of
        // a statement's span a moment after the statement has answered. An execution that
        // ends in that moment waits for the span, so that it is recorded with everything
        // that happened in it.
        let kept = if state.pending > 0 {
            self.recorder.lingering.keep(state, ending, timing)
        } else {
            Err((state, ending, timing))
        };

        if let Err((state, ending, timing)) = kept {
            conclude(&self.recorder, *state, ending, timing);
        }
    }

    /// A span inside an execution has closed.
    fn close<S>(&self, context: &Context<'_, S>, span: &SpanRef<'_, S>, child: Child)
    where
        S: Subscriber + for<'lookup> LookupSpan<'lookup>,
    {
        let duration = micros(child.started.elapsed());
        let (operation, attrs) = describe(child.kind, span.metadata(), &child.fields);
        // Only the application's own code is judged by how long it keeps a thread. A database
        // driver, a mail transport or an HTTP client may do its work on a thread of its own,
        // inside the span: that is the thread doing its job, not the runtime being held up.
        let timing = if matches!(child.kind, Kind::Span | Kind::Step) {
            span.extensions()
                .get::<Timing>()
                .copied()
                .unwrap_or_default()
        } else {
            Timing::default()
        };
        let outcome = Outcome {
            duration,
            failed: child.failed,
            client_error: false,
            own: duration.saturating_sub(child.children),
            busy: timing.busy,
            stalled: self.recorder.settings.stalls(timing.stall),
        };

        // The span above learns how long this one took, to know its own share.
        if let Some(parent) = span.parent()
            && let Some(above) = parent.extensions_mut().get_mut::<Child>()
        {
            above.children += duration;
        }

        let prompt = is_prompt(child.kind);
        let root = child.root.as_ref().and_then(|root| context.span(root));
        let mut closing = Some(Closing {
            index: child.index,
            parent: child.parent,
            kind: child.kind,
            offset: child.offset,
            own: duration.saturating_sub(child.children),
            failed: child.failed,
            operation: operation.clone(),
            attrs,
            outcome,
            timing,
        });

        if let Some(root) = &root {
            let mut extensions = root.extensions_mut();

            if let Some(Root(Some(state))) = extensions.get_mut::<Root>() {
                if let Some(closing) = closing.take() {
                    closing.add_to(state);
                }

                if prompt {
                    state.pending = state.pending.saturating_sub(1);
                }

                return;
            }
        }

        // The execution has ended. When it waits for this span, the span still goes where it
        // belongs, and the execution is recorded once the last one it waits for is there.
        if prompt
            && let Some(uid) = root
                .as_ref()
                .and_then(|root| root.extensions().get::<Link>().map(|link| link.uid.clone()))
        {
            match self.recorder.lingering.settle(&uid, &mut closing) {
                Settled::Absent => {}
                Settled::Waiting => return,
                Settled::Complete(kept) => {
                    let (state, ending, timing) = *kept;
                    conclude(&self.recorder, *state, ending, timing);

                    return;
                }
            }
        }

        // A span that outlived its execution still belongs in the figures. One that never
        // had an execution doesn't: a queue worker asking for the next job, a pool warming
        // up. Those say nothing about what the application's own work costs.
        if child.root.is_some() && !child.kind.is_execution() {
            self.recorder
                .record_span(operation, outcome, child.started_at);
        }
    }
}

/// The operation an execution belongs to.
fn execution_operation(kind: Kind, fields: &Map<String, Value>, status: Option<u16>) -> Operation {
    let named =
        |field: &str, fallback: &str| text(fields, field).unwrap_or_else(|| fallback.to_owned());

    match kind {
        Kind::Request => {
            let method = text(fields, "method").unwrap_or_else(|| "GET".to_owned());
            // A request that matched no route has no pattern to group by. Its path would
            // make every probing bot an operation of its own.
            let route = text(fields, "route").unwrap_or_else(|| {
                if status == Some(404) {
                    "(not found)".to_owned()
                } else {
                    "(no route)".to_owned()
                }
            });

            Operation::new(kind, format!("{method} {route}")).with_method(method)
        }
        Kind::Job => Operation::new(kind, named("job", "job")),
        Kind::Command => Operation::new(kind, named("command", "command")),
        Kind::Schedule => Operation::new(kind, named("task", "scheduled task")),
        Kind::Tick => Operation::new(kind, named("tick", "tick")),
        Kind::Workflow => Operation::new(kind, named("workflow.name", "workflow")),
        _ => Operation::new(kind, kind.as_str()),
    }
}

/// The operation a span belongs to, and what is kept about this one span.
fn describe(
    kind: Kind,
    metadata: &Metadata<'_>,
    fields: &Map<String, Value>,
) -> (Operation, Map<String, Value>) {
    let keep = |names: &[&str]| -> Map<String, Value> {
        names
            .iter()
            .filter_map(|name| {
                fields
                    .get(*name)
                    .filter(|value| !value.is_null())
                    .map(|value| ((*name).to_owned(), value.clone()))
            })
            .collect()
    };

    match kind {
        Kind::Query => {
            let name = text(fields, "otel.name").unwrap_or_else(|| "query".to_owned());
            let operation = match text(fields, "db.query.text") {
                Some(statement) => {
                    let shape = statement_shape(&statement);
                    Operation::new(kind, name)
                        .with_detail(shape.clone())
                        .keyed_by(shape)
                }
                None => Operation::new(kind, name),
            };

            (operation, keep(&["db.query.text", "db.system.name"]))
        }
        Kind::Outgoing => {
            let method = text(fields, "method").unwrap_or_else(|| "GET".to_owned());
            let mut host =
                text(fields, "server.address").unwrap_or_else(|| "unknown host".to_owned());

            // A port that isn't the usual one tells two services on one host apart.
            if let Some(port) =
                number(fields, "server.port").filter(|port| !matches!(port, 80 | 443))
            {
                host = format!("{host}:{port}");
            }

            (
                Operation::new(kind, format!("{method} {host}")).with_method(method),
                keep(&[
                    "url.full",
                    "http.response.status_code",
                    "http.request.resend_count",
                ]),
            )
        }
        Kind::Cache => (
            Operation::new(
                kind,
                text(fields, "otel.name").unwrap_or_else(|| "cache".to_owned()),
            ),
            keep(&["cache.store", "cache.key", "cache.hit"]),
        ),
        Kind::Redis => (
            Operation::new(
                kind,
                text(fields, "db.operation.name").unwrap_or_else(|| "redis".to_owned()),
            ),
            Map::new(),
        ),
        Kind::Mail => (
            Operation::new(
                kind,
                text(fields, "otel.name").unwrap_or_else(|| "mail".to_owned()),
            ),
            keep(&[
                "mail.mailable",
                "mail.mailer",
                "mail.transport",
                "mail.recipients",
            ]),
        ),
        Kind::Sms => (
            Operation::new(
                kind,
                text(fields, "otel.name").unwrap_or_else(|| "sms.send".to_owned()),
            ),
            keep(&["sms.driver"]),
        ),
        Kind::Step => (
            Operation::new(
                kind,
                text(fields, "workflow.step").unwrap_or_else(|| "step".to_owned()),
            ),
            keep(&["workflow.name", "workflow.attempt"]),
        ),
        Kind::Span => {
            let mut attrs: Map<String, Value> = fields
                .iter()
                .filter(|(name, value)| {
                    !REPEATED_FIELDS.contains(&name.as_str()) && !value.is_null()
                })
                .take(24)
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            // A span opened with `measure` says its own name and where it was opened.
            if metadata.target() == MEASURE_TARGET {
                attrs.remove("name");
                let name = text(fields, "name").unwrap_or_else(|| "measure".to_owned());
                let operation =
                    Operation::new(kind, name.clone()).keyed_by(format!("measure::{name}"));

                return match text(fields, "code.location") {
                    Some(location) => (operation.with_detail(format!("\n{location}")), attrs),
                    None => (operation, attrs),
                };
            }

            let module = metadata.target();
            let location = match (metadata.file(), metadata.line()) {
                (Some(file), Some(line)) => Some(format!("{file}:{line}")),
                _ => None,
            };
            attrs.insert("code.module".to_owned(), Value::from(module));

            if let Some(location) = &location {
                attrs.insert("code.location".to_owned(), Value::from(location.as_str()));
            }

            // Two functions of one name in two modules are two operations. The detail is the
            // module, and on a second line the place in the source.
            (
                Operation::new(kind, metadata.name())
                    .with_detail(match &location {
                        Some(location) => format!("{module}\n{location}"),
                        None => module.to_owned(),
                    })
                    .keyed_by(format!("{module}::{}", metadata.name())),
                attrs,
            )
        }
        _ => (execution_operation(kind, fields, None), Map::new()),
    }
}

/// A statement with every list of placeholders shortened to one, so that `in (?, ?)` and
/// `in (?, ?, ?)` are the same operation, and so are inserts of two rows and of twenty.
pub(crate) fn statement_shape(statement: &str) -> String {
    let characters: Vec<char> = statement.chars().collect();
    let mut shape = String::with_capacity(statement.len());
    let mut at = 0;

    // The end of a placeholder that starts here: `?`, `$12` or `:3`.
    let placeholder = |from: usize| -> Option<usize> {
        match characters.get(from)? {
            '?' => Some(from + 1),
            '$' | ':' => {
                let digits = characters[from + 1..]
                    .iter()
                    .take_while(|character| character.is_ascii_digit())
                    .count();
                (digits > 0).then_some(from + 1 + digits)
            }
            _ => None,
        }
    };
    // A parenthesised list of placeholders that starts here, `(?, ?)`: where it ends and
    // whether it holds more than one.
    let row = |from: usize| -> Option<(usize, bool)> {
        if characters.get(from) != Some(&'(') {
            return None;
        }

        let mut end = placeholder(from + 1)?;
        let mut several = false;

        loop {
            let mut next = end;
            while characters.get(next) == Some(&' ') {
                next += 1;
            }

            match characters.get(next) {
                Some(')') => return Some((next + 1, several)),
                Some(',') => {
                    next += 1;
                    while characters.get(next) == Some(&' ') {
                        next += 1;
                    }
                    end = placeholder(next)?;
                    several = true;
                }
                _ => return None,
            }
        }
    };
    // Whatever follows a comma and spaces.
    let after_comma = |from: usize| -> Option<usize> {
        let mut next = from;
        while characters.get(next) == Some(&' ') {
            next += 1;
        }

        if characters.get(next) != Some(&',') {
            return None;
        }

        next += 1;
        while characters.get(next) == Some(&' ') {
            next += 1;
        }

        Some(next)
    };

    while at < characters.len() {
        // `(?, ?, ?)` becomes `(?, ...)`, and `(?, ?), (?, ?)` becomes `(?, ...), ...`.
        if let Some((mut end, several)) = row(at) {
            let mut repeated = false;

            while let Some((more, _)) = after_comma(end).and_then(row) {
                end = more;
                repeated = true;
            }

            shape.push_str(if several { "(?, ...)" } else { "(?)" });
            if repeated {
                shape.push_str(", ...");
            }
            at = end;
            continue;
        }

        // `?, ?, ?` becomes `?, ...`.
        if let Some(mut end) = placeholder(at) {
            let mut repeated = false;

            while let Some(more) = after_comma(end).and_then(placeholder) {
                end = more;
                repeated = true;
            }

            shape.push('?');
            if repeated {
                shape.push_str(", ...");
            }
            at = end;
            continue;
        }

        shape.push(characters[at]);
        at += 1;
    }

    shape
}

const fn level_number(level: Level) -> u8 {
    match level {
        Level::ERROR => 1,
        Level::WARN => 2,
        Level::INFO => 3,
        Level::DEBUG => 4,
        Level::TRACE => 5,
    }
}

impl<S, F> Layer<S> for ObserveLayer<F>
where
    S: Subscriber + for<'lookup> LookupSpan<'lookup>,
    F: Filter<S> + 'static,
{
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        let Some(span) = context.span(id) else {
            return;
        };

        let class = classify(span.metadata());
        let above = span
            .parent()
            .map_or(Scope::Outside, |parent| scope_of(&parent));

        if matches!(class, Class::Ignore) || matches!(above, Scope::Ignored) {
            span.extensions_mut().insert(Ignored);
            return;
        }

        // The first thing that happens under an execution is the moment to tie it to its
        // context: before anything else here looks at which trace it is on.
        if let Scope::Live { root, .. } = &above {
            Self::tie(&context, root, Moment::Inside);
        }

        let mut collect = Collect::default();
        attributes.record(&mut collect);
        let fields = collect.fields;
        let started = Instant::now();
        let started_at = ids::now_micros();

        // A place in the execution above, when there is a live one.
        let place = |kind: Kind, fields: Map<String, Value>| -> Child {
            let joined = match &above {
                Scope::Live { root, parent } => self
                    .join(&context, root, started, Some(kind))
                    .map(|joined| (root.clone(), *parent, joined)),
                _ => None,
            };

            match joined {
                Some((root, parent, joined)) => Child {
                    root: Some(root),
                    index: joined.index,
                    parent,
                    kind,
                    started_at,
                    started,
                    offset: joined.offset,
                    fields,
                    failed: false,
                    children: 0,
                },
                None => Child {
                    root: None,
                    index: 0,
                    parent: None,
                    kind,
                    started_at,
                    started,
                    offset: 0,
                    fields,
                    failed: false,
                    children: 0,
                },
            }
        };

        match class {
            Class::Ignore => {}
            Class::Part(kind) => {
                let mut extensions = span.extensions_mut();
                extensions.insert(Timing::default());
                extensions.insert(place(kind, fields));
            }
            Class::Execution(kind) => {
                match self.skips(kind, &fields) {
                    Skip::Nothing => {}
                    Skip::Itself => return,
                    Skip::Everything => {
                        span.extensions_mut().insert(Ignored);
                        return;
                    }
                }

                // Work started by another execution carries on that execution's trace.
                let from = match &above {
                    Scope::Live { root, .. } => Self::link(&context, root),
                    Scope::Ended(link) => Some(link.clone()),
                    _ => None,
                };
                let inside =
                    matches!(above, Scope::Live { .. }).then(|| place(kind, fields.clone()));
                let link = Link {
                    uid: ids::uid(),
                    trace_id: from
                        .as_ref()
                        .map_or_else(ids::trace_id, |link| link.trace_id.clone()),
                };

                // An execution that hands work to another process says so through its
                // context. One that started inside another execution shares that one's
                // context, and leaves it alone; a scheduled task always has its own.
                let untied = match kind {
                    Kind::Request | Kind::Command | Kind::Job => from.is_none(),
                    Kind::Schedule => true,
                    _ => false,
                };
                let state = RootState {
                    uid: link.uid.clone(),
                    trace_id: link.trace_id.clone(),
                    parent_uid: from.map(|link| link.uid),
                    kind,
                    started_at,
                    started,
                    fields,
                    failed: false,
                    user: None,
                    spans: Vec::new(),
                    issued: 0,
                    dropped_spans: 0,
                    children: HashMap::new(),
                    breakdown: Breakdown::default(),
                    logs: Vec::new(),
                    errors: Vec::new(),
                    stall: 0,
                    stall_span: None,
                    untied,
                    continued: false,
                    pending: 0,
                    shared: Map::new(),
                    duration: None,
                };

                {
                    let mut extensions = span.extensions_mut();
                    extensions.insert(link);
                    extensions.insert(Timing::default());
                    extensions.insert(Root(Some(Box::new(state))));

                    if let Some(child) = inside.filter(|child| child.root.is_some()) {
                        extensions.insert(child);
                    }
                }

                if untied {
                    Self::tie(&context, id, Moment::Created);
                }
            }
        }
    }

    fn on_record(&self, id: &Id, values: &Values<'_>, context: Context<'_, S>) {
        let Some(span) = context.span(id) else {
            return;
        };

        let mut extensions = span.extensions_mut();

        if extensions.get_mut::<Ignored>().is_some() {
            return;
        }

        let mut collect = Collect::default();
        values.record(&mut collect);
        let failed = collect
            .fields
            .get("otel.status_code")
            .and_then(Value::as_str)
            == Some("error");

        if let Some(child) = extensions.get_mut::<Child>() {
            child.failed |= failed;
            child.fields.extend(collect.fields.clone());
        }

        let untied = match extensions.get_mut::<Root>() {
            Some(Root(Some(state))) => {
                state.failed |= failed;
                state.fields.extend(collect.fields);
                state.untied
            }
            _ => false,
        };
        drop(extensions);

        // Laravel records a request's route on its span from inside the request: the first
        // moment, for a request, at which its context is there to be tied.
        if untied {
            Self::tie(&context, id, Moment::Inside);
        }
    }

    #[expect(clippy::too_many_lines)]
    fn on_event(&self, event: &Event<'_>, context: Context<'_, S>) {
        let metadata = event.metadata();
        let target = metadata.target();

        if target.starts_with(INTERNAL_TARGET) {
            return;
        }

        let scope = context
            .event_span(event)
            .map_or(Scope::Outside, |span| scope_of(&span));

        if matches!(scope, Scope::Ignored) {
            return;
        }

        let mut collect = Collect::default();
        event.record(&mut collect);
        let message = collect.message.take().unwrap_or_default();
        let mut fields = collect.fields;
        let live = match &scope {
            Scope::Live { root, parent } => Some((root, *parent)),
            _ => None,
        };

        if let Some((root, _)) = live {
            Self::tie(&context, root, Moment::Inside);
        }

        if target == IDENTIFY_TARGET {
            if let Some((root, _)) = live {
                let user = text(&fields, "user");
                Self::with_root(&context, root, |state| state.user = user);
            }

            return;
        }

        if target == TIE_TARGET {
            return;
        }

        if target == CONTINUE_TARGET {
            if let (Some((root, _)), Some(trace)) = (live, text(&fields, "trace")) {
                let parent = text(&fields, "parent").filter(|parent| !parent.is_empty());
                Self::continue_trace(&context, root, trace, parent);
            }

            return;
        }

        // Laravel's own lines that say an execution has ended. They end it here too, with
        // Laravel's figures, because the span itself can stay open for work that outlives it.
        let seconds = |fields: &Map<String, Value>| {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            float(fields, "duration_ms")
                .filter(|ms| *ms >= 0.0)
                .map(|ms| (ms * 1000.0) as u64)
        };

        match target {
            "laravel::request"
                if fields.contains_key("status") && fields.contains_key("duration_ms") =>
            {
                if let Some((root, _)) = live {
                    self.finish(
                        &context,
                        root,
                        Ending {
                            duration: seconds(&fields),
                            status: number(&fields, "status")
                                .and_then(|code| u16::try_from(code).ok()),
                            failed: None,
                        },
                    );
                }

                return;
            }
            "laravel::console" if message == "Command finished" => {
                if let Some((root, _)) = live {
                    self.finish(
                        &context,
                        root,
                        Ending {
                            duration: seconds(&fields),
                            status: None,
                            failed: number(&fields, "exit_code").map(|code| code != 0),
                        },
                    );
                }

                if let Some(hook) = &self.command_finished {
                    hook();
                }

                return;
            }
            "laravel::queue" if message == "Job processed" => {
                if let Some((root, _)) = live {
                    let outcome = text(&fields, "outcome");

                    Self::with_root(&context, root, |state| {
                        if let Some(outcome) = &outcome {
                            state
                                .fields
                                .insert("outcome".to_owned(), Value::from(outcome.as_str()));
                        }
                    });
                    self.finish(
                        &context,
                        root,
                        Ending {
                            duration: seconds(&fields),
                            status: None,
                            failed: outcome
                                .map(|outcome| matches!(outcome.as_str(), "failed" | "retrying")),
                        },
                    );
                }

                return;
            }
            ENDED_TARGET => {
                if let Some((root, _)) = live {
                    self.finish(
                        &context,
                        root,
                        Ending {
                            duration: seconds(&fields),
                            status: None,
                            failed: fields.get("failed").and_then(Value::as_bool),
                        },
                    );
                }

                return;
            }
            "laravel::view" if message == "View rendered" => {
                if let (Some((root, parent)), Some(duration)) = (live, seconds(&fields)) {
                    let name = text(&fields, "view").unwrap_or_else(|| "view".to_owned());

                    if let Some(joined) = self.join(&context, root, Instant::now(), None) {
                        Self::with_root(&context, root, |state| {
                            let operation = Operation::new(Kind::View, name.clone());
                            let outcome = Outcome {
                                duration,
                                own: duration,
                                ..Outcome::default()
                            };

                            state
                                .children
                                .entry(operation)
                                .or_default()
                                .add(outcome, None);
                            state.breakdown.add(Kind::View, duration);

                            if joined.index == 0 {
                                state.dropped_spans += 1;
                            } else {
                                state.spans.push(SpanRecord {
                                    id: joined.index,
                                    parent,
                                    kind: Kind::View,
                                    name,
                                    start: joined.offset.saturating_sub(duration),
                                    duration,
                                    failed: false,
                                    busy: 0,
                                    stall: 0,
                                    attrs: Map::new(),
                                });
                            }
                        });
                    }
                }

                return;
            }
            _ => {}
        }

        let now = ids::now_micros();
        let offset_in = |state: &RootState| micros(state.started.elapsed());

        if target == "laravel::errors" && *metadata.level() == Level::ERROR {
            let type_name = text(&fields, "type").unwrap_or_else(|| "error".to_owned());
            let location = text(&fields, "location");
            let causes = text(&fields, "causes")
                .and_then(|causes| serde_json::from_str::<Vec<String>>(&causes).ok())
                .unwrap_or_default();
            let mut error = ErrorRecord {
                hash: ErrorRecord::group(&type_name, location.as_deref(), &message),
                type_name,
                message: clip(&message).to_owned(),
                location,
                causes,
                offset: 0,
                span: live.and_then(|(_, parent)| parent),
            };

            let mut attached = false;

            if let Some((root, _)) = live {
                Self::with_root(&context, root, |state| {
                    error.offset = offset_in(state);
                    state.errors.push(error.clone());
                    attached = true;
                });
            }

            if !attached {
                self.recorder.record_error(&error, now);
            }
        }

        if !self.recorder.settings.record_logs || !self.lines.enabled(metadata, &context) {
            return;
        }

        if matches!(target, "laravel::mail" | "laravel::sms") {
            fields.retain(|name, _| !CONTENT_FIELDS.contains(&name.as_str()));
        }

        let mut line = LogLine {
            time: now,
            offset: 0,
            level: level_number(*metadata.level()),
            target: target.to_owned(),
            message: clip(&message).to_owned(),
            fields,
            span: live.and_then(|(_, parent)| parent),
        };

        if let Some((root, _)) = live {
            let limit = self.recorder.settings.max_logs;
            let mut kept = None;

            Self::with_root(&context, root, |state| {
                line.offset = offset_in(state);

                if state.logs.len() < limit {
                    state.logs.push(line.clone());
                    kept = Some(());
                }
            });

            if kept.is_some() {
                return;
            }
        }

        self.recorder.record_log(line);
    }

    fn on_enter(&self, id: &Id, _context: Context<'_, S>) {
        let _ = FRAMES.try_with(|frames| {
            let mut frames = frames.borrow_mut();

            if frames.len() < MAX_FRAMES {
                frames.push(Frame {
                    span: id.into_u64(),
                    entered: Instant::now(),
                    inside: 0,
                });
            }
        });
    }

    fn on_exit(&self, id: &Id, context: Context<'_, S>) {
        let span = id.into_u64();
        let left = FRAMES
            .try_with(|frames| {
                let mut frames = frames.borrow_mut();
                // This span's frame is the last one, unless an exit went missing above it.
                let at = frames.iter().rposition(|frame| frame.span == span)?;
                frames.truncate(at + 1);
                let frame = frames.pop()?;
                let poll = micros(frame.entered.elapsed());

                match frames.last_mut() {
                    // Entered again inside itself: one stretch of the same span, which the
                    // outer frame counts.
                    Some(above) if above.span == span => {
                        above.inside += frame.inside;
                        None
                    }
                    Some(above) => {
                        above.inside += poll;
                        Some((poll, poll.saturating_sub(frame.inside)))
                    }
                    None => Some((poll, poll.saturating_sub(frame.inside))),
                }
            })
            .ok()
            .flatten();

        if let Some((poll, own)) = left
            && let Some(span) = context.span(id)
            && let Some(timing) = span.extensions_mut().get_mut::<Timing>()
        {
            timing.busy += poll;
            timing.stall = timing.stall.max(own);
        }
    }

    fn on_close(&self, id: Id, context: Context<'_, S>) {
        let Some(span) = context.span(&id) else {
            return;
        };

        let (child, state) = {
            let mut extensions = span.extensions_mut();

            if extensions.get_mut::<Ignored>().is_some() {
                return;
            }

            let state = extensions
                .get_mut::<Root>()
                .and_then(|Root(state)| state.take());
            let timing = extensions
                .get_mut::<Timing>()
                .map(|timing| *timing)
                .unwrap_or_default();

            (
                extensions.remove::<Child>(),
                state.map(|state| (state, timing)),
            )
        };

        if let Some((mut state, timing)) = state {
            state.shared = laravel::context::Context::current()
                .map(|_| laravel::context::all())
                .unwrap_or_default();
            conclude(&self.recorder, *state, Ending::default(), timing);
        }

        if let Some(child) = child {
            self.close(&context, &span, child);
        }
    }
}

#[cfg(test)]
#[path = "layer_tests.rs"]
mod tests;
