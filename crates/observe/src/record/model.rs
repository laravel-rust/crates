//! What is recorded: executions, the spans inside them, log lines and errors.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::histogram::{RANGES, range_of};

/// The kinds of work the recorder tells apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    /// An HTTP request.
    Request,
    /// One attempt of a queued job.
    Job,
    /// A console command.
    Command,
    /// One run of a scheduled task.
    Schedule,
    /// One run of a tick.
    Tick,
    /// Work started with `task::background`.
    Background,
    /// One advance of a workflow run.
    Workflow,
    /// One attempt of a workflow step.
    Step,
    /// A database statement.
    Query,
    /// A request sent with the HTTP client.
    Outgoing,
    /// A cache operation.
    Cache,
    /// A Redis command or pipeline.
    Redis,
    /// An email rendered or sent.
    Mail,
    /// An SMS sent.
    Sms,
    /// A view rendered.
    View,
    /// A span opened by the application's own code or by a library.
    Span,
    /// Log lines, counted by level.
    Log,
    /// Occurrences of one error.
    Error,
}

impl Kind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Job => "job",
            Self::Command => "command",
            Self::Schedule => "schedule",
            Self::Tick => "tick",
            Self::Background => "background",
            Self::Workflow => "workflow",
            Self::Step => "step",
            Self::Query => "query",
            Self::Outgoing => "outgoing",
            Self::Cache => "cache",
            Self::Redis => "redis",
            Self::Mail => "mail",
            Self::Sms => "sms",
            Self::View => "view",
            Self::Span => "span",
            Self::Log => "log",
            Self::Error => "error",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "request" => Self::Request,
            "job" => Self::Job,
            "command" => Self::Command,
            "schedule" => Self::Schedule,
            "tick" => Self::Tick,
            "background" => Self::Background,
            "workflow" => Self::Workflow,
            "step" => Self::Step,
            "query" => Self::Query,
            "outgoing" => Self::Outgoing,
            "cache" => Self::Cache,
            "redis" => Self::Redis,
            "mail" => Self::Mail,
            "sms" => Self::Sms,
            "view" => Self::View,
            "span" => Self::Span,
            "log" => Self::Log,
            "error" => Self::Error,
            _ => return None,
        })
    }

    /// Whether work of this kind is an execution of its own, with its own page.
    pub(crate) const fn is_execution(self) -> bool {
        matches!(
            self,
            Self::Request
                | Self::Job
                | Self::Command
                | Self::Schedule
                | Self::Tick
                | Self::Background
                | Self::Workflow
        )
    }
}

/// What tells one operation from another: its kind and the text that identifies it.
///
/// Two operations are equal when they are the same row in the database: the same kind and
/// the same key, or the same name when there is no key. What else they say (a method, a
/// detail) doesn't make them different, or one row would be written twice in one statement.
#[derive(Debug, Clone)]
pub(crate) struct Operation {
    pub(crate) kind: Kind,
    /// What the dashboard calls it: `GET /users/{user}`, `SendInvoice`, `SELECT orders`.
    pub(crate) name: String,
    /// The HTTP method, for requests.
    pub(crate) method: Option<String>,
    /// More than the name says: the statement behind `SELECT orders`, a span's module.
    pub(crate) detail: Option<String>,
    /// What identifies the operation when the name alone doesn't: a statement's text, an
    /// error's group.
    pub(crate) key: Option<String>,
}

impl PartialEq for Operation {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.identity() == other.identity()
    }
}

impl Eq for Operation {}

impl std::hash::Hash for Operation {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.kind.hash(state);
        self.identity().hash(state);
    }
}

impl Operation {
    /// The text that identifies the operation among those of its kind.
    fn identity(&self) -> &str {
        self.key.as_deref().unwrap_or(&self.name)
    }

    pub(crate) fn new(kind: Kind, name: impl Into<String>) -> Self {
        Self {
            kind,
            name: name.into(),
            method: None,
            detail: None,
            key: None,
        }
    }

    pub(crate) fn with_method(mut self, method: impl Into<String>) -> Self {
        self.method = Some(method.into());
        self
    }

    pub(crate) fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Identify the operation by `key` instead of by its name.
    pub(crate) fn keyed_by(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// The hash that finds this operation's row.
    pub(crate) fn hash(&self) -> String {
        super::ids::hash(&[self.kind.as_str(), self.identity()])
    }
}

/// How one piece of work ended, for the figures.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Outcome {
    pub(crate) duration: u64,
    pub(crate) failed: bool,
    pub(crate) client_error: bool,
    /// The part of the duration that was its own: not spent in the spans under it.
    pub(crate) own: u64,
    /// How long it was on a thread: the time inside its polls, with the spans under it.
    pub(crate) busy: u64,
    /// Whether it once kept a thread for longer than the settings allow without yielding.
    pub(crate) stalled: bool,
}

/// What the runtime saw of one span: how long it was on a thread, and for how long at most
/// in one stretch of its own code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Timing {
    /// Microseconds inside its polls, with the spans under it.
    pub(crate) busy: u64,
    /// The longest single poll, in microseconds, without what spans under it took of it.
    pub(crate) stall: u64,
}

/// Where an execution's time went, by kind of span, in microseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Breakdown {
    pub(crate) query: u64,
    pub(crate) outgoing: u64,
    pub(crate) cache: u64,
    pub(crate) mail: u64,
    pub(crate) spans: u64,
}

impl Breakdown {
    pub(crate) fn add(&mut self, kind: Kind, duration: u64) {
        match kind {
            Kind::Query => self.query += duration,
            Kind::Outgoing => self.outgoing += duration,
            Kind::Cache | Kind::Redis => self.cache += duration,
            Kind::Mail | Kind::Sms => self.mail += duration,
            Kind::Span | Kind::View | Kind::Step => self.spans += duration,
            _ => {}
        }
    }

    fn merge(&mut self, other: &Self) {
        self.query += other.query;
        self.outgoing += other.outgoing;
        self.cache += other.cache;
        self.mail += other.mail;
        self.spans += other.spans;
    }

    /// Everything that was spent in spans.
    pub(crate) const fn total(&self) -> u64 {
        self.query + self.outgoing + self.cache + self.mail + self.spans
    }
}

/// The figures for one operation in one minute.
#[derive(Debug, Clone)]
pub(crate) struct Figures {
    pub(crate) count: u64,
    pub(crate) failed: u64,
    pub(crate) client_errors: u64,
    pub(crate) duration_sum: u64,
    /// Time that was the operation's own, not spent in the spans under it.
    pub(crate) own_sum: u64,
    /// Time on a thread.
    pub(crate) busy_sum: u64,
    /// How many times it kept a thread for too long in one stretch.
    pub(crate) stalls: u64,
    pub(crate) breakdown: Breakdown,
    pub(crate) ranges: [u32; RANGES],
}

impl Default for Figures {
    fn default() -> Self {
        Self {
            count: 0,
            failed: 0,
            client_errors: 0,
            duration_sum: 0,
            own_sum: 0,
            busy_sum: 0,
            stalls: 0,
            breakdown: Breakdown::default(),
            ranges: [0; RANGES],
        }
    }
}

impl Figures {
    pub(crate) fn add(&mut self, outcome: Outcome, breakdown: Option<&Breakdown>) {
        self.count += 1;
        self.failed += u64::from(outcome.failed);
        self.client_errors += u64::from(outcome.client_error);
        self.duration_sum += outcome.duration;
        self.own_sum += outcome.own;
        self.busy_sum += outcome.busy;
        self.stalls += u64::from(outcome.stalled);
        self.ranges[range_of(outcome.duration)] += 1;

        if let Some(breakdown) = breakdown {
            self.breakdown.merge(breakdown);
        }
    }

    /// Add the figures of the same operation from elsewhere.
    pub(crate) fn merge(&mut self, other: &Self) {
        self.count += other.count;
        self.failed += other.failed;
        self.client_errors += other.client_errors;
        self.duration_sum += other.duration_sum;
        self.own_sum += other.own_sum;
        self.busy_sum += other.busy_sum;
        self.stalls += other.stalls;
        self.breakdown.merge(&other.breakdown);

        for (total, more) in self.ranges.iter_mut().zip(other.ranges) {
            *total += more;
        }
    }
}

/// What one kind of execution did with one operation in one minute: a route and a statement
/// it runs, a job and a function it calls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Edge {
    /// How many times the operation ran inside these executions.
    pub(crate) count: u64,
    pub(crate) duration_sum: u64,
    /// How many executions ran it at least once.
    pub(crate) executions: u64,
    /// How many executions ran it so often that it looks like one query per row.
    pub(crate) repeated_executions: u64,
    /// How many times it ran in those executions.
    pub(crate) repeated_count: u64,
}

impl Edge {
    pub(crate) fn merge(&mut self, other: &Self) {
        self.count += other.count;
        self.duration_sum += other.duration_sum;
        self.executions += other.executions;
        self.repeated_executions += other.repeated_executions;
        self.repeated_count += other.repeated_count;
    }
}

/// A span inside an execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SpanRecord {
    pub(crate) id: u32,
    pub(crate) parent: Option<u32>,
    pub(crate) kind: Kind,
    pub(crate) name: String,
    /// Microseconds after the execution started.
    pub(crate) start: u64,
    pub(crate) duration: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) failed: bool,
    /// Microseconds on a thread, with the spans under it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) busy: u64,
    /// The longest stretch of its own code on a thread without yielding, in microseconds.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) stall: u64,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub(crate) attrs: Map<String, Value>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// A log line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LogLine {
    /// Microseconds since the Unix epoch.
    pub(crate) time: i64,
    /// Microseconds after the execution started, inside one.
    #[serde(default)]
    pub(crate) offset: u64,
    /// 1 is an error, 2 a warning, 3 info, 4 debug, 5 trace.
    pub(crate) level: u8,
    pub(crate) target: String,
    pub(crate) message: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub(crate) fields: Map<String, Value>,
    /// The span it was written in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) span: Option<u32>,
}

/// An error that was reported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ErrorRecord {
    pub(crate) hash: String,
    pub(crate) type_name: String,
    pub(crate) message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) location: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) causes: Vec<String>,
    /// Microseconds after the execution started.
    #[serde(default)]
    pub(crate) offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) span: Option<u32>,
}

impl ErrorRecord {
    /// Errors of one type from one place are one group, whatever their message says:
    /// messages often carry an identifier or a count.
    pub(crate) fn group(type_name: &str, location: Option<&str>, message: &str) -> String {
        match location {
            Some(location) => super::ids::hash(&[type_name, location]),
            None => super::ids::hash(&[type_name, &shape(message)]),
        }
    }
}

/// A message with its numbers and quoted parts taken out, so that messages that differ only
/// in an identifier fall into one group.
fn shape(message: &str) -> String {
    let mut shaped = String::with_capacity(message.len());
    let mut quote: Option<char> = None;
    let mut digits = false;

    for character in message.chars().take(300) {
        if let Some(open) = quote {
            if character == open {
                quote = None;
                shaped.push('?');
            }
        } else if character == '\'' || character == '"' || character == '`' {
            quote = Some(character);
        } else if character.is_ascii_digit() {
            if !digits {
                shaped.push('#');
            }
            digits = true;
            continue;
        } else {
            shaped.push(character);
        }

        digits = false;
    }

    shaped
}

/// One execution, finished.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub(crate) uid: String,
    pub(crate) trace_id: String,
    pub(crate) parent_uid: Option<String>,
    pub(crate) operation: Operation,
    pub(crate) path: Option<String>,
    pub(crate) status: Option<u16>,
    pub(crate) failed: bool,
    pub(crate) client_error: bool,
    /// Microseconds since the Unix epoch.
    pub(crate) started_at: i64,
    pub(crate) duration: u64,
    pub(crate) user: Option<String>,
    pub(crate) attrs: Map<String, Value>,
    pub(crate) spans: Vec<SpanRecord>,
    pub(crate) dropped_spans: u32,
    pub(crate) logs: Vec<LogLine>,
    pub(crate) errors: Vec<ErrorRecord>,
    pub(crate) breakdown: Breakdown,
    /// Microseconds on a thread, with everything under it.
    pub(crate) busy: u64,
    /// The longest stretch one piece of its code kept a thread without yielding.
    pub(crate) stall: u64,
    /// The span that stretch was in. `None` is the execution's own code.
    pub(crate) stall_span: Option<u32>,
    /// The longest stretch the execution's own code kept a thread, outside the spans under
    /// it. A function under it that blocks is that function's finding, not the handler's.
    pub(crate) own_stall: u64,
}

/// What is stored about an execution beside its row: what it did.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Detail {
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub(crate) attrs: Map<String, Value>,
    #[serde(default)]
    pub(crate) spans: Vec<SpanRecord>,
    #[serde(default)]
    pub(crate) dropped_spans: u32,
    #[serde(default)]
    pub(crate) logs: Vec<LogLine>,
    #[serde(default)]
    pub(crate) errors: Vec<ErrorRecord>,
    #[serde(default)]
    pub(crate) breakdown: Breakdown,
    /// The span that kept a thread the longest. `None` is the execution's own code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) stall_span: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_with_one_name_are_different_operations() {
        let first = Operation::new(Kind::Query, "SELECT orders")
            .keyed_by("select * from orders where id = ?");
        let second = Operation::new(Kind::Query, "SELECT orders")
            .keyed_by("select * from orders where user_id = ?");

        assert_ne!(first.hash(), second.hash());
        assert_eq!(first.hash(), first.clone().hash());

        // Without a key the name decides, whatever the detail says.
        let span = Operation::new(Kind::Span, "price").with_detail("app::cart");
        assert_eq!(span.hash(), Operation::new(Kind::Span, "price").hash());
        assert_ne!(span.hash(), Operation::new(Kind::Cache, "price").hash());
    }

    #[test]
    fn operations_are_equal_exactly_when_they_are_the_same_row() {
        use std::collections::HashMap;

        let here = Operation::new(Kind::Span, "load")
            .with_detail("app::users\nsrc/users.rs:10")
            .keyed_by("app::users::load");
        let there = Operation::new(Kind::Span, "load")
            .with_detail("app::users\nsrc/users.rs:42")
            .keyed_by("app::users::load");
        let other = Operation::new(Kind::Span, "load")
            .with_detail("app::orders\nsrc/orders.rs:7")
            .keyed_by("app::orders::load");

        assert_eq!(here, there);
        assert_eq!(here.hash(), there.hash());
        assert_ne!(here, other);
        assert_ne!(here.hash(), other.hash());

        // One row, one entry: figures of both call sites add up in one place.
        let mut figures: HashMap<Operation, u64> = HashMap::new();
        for operation in [here, there, other] {
            *figures.entry(operation).or_default() += 1;
        }
        assert_eq!(figures.len(), 2);

        // A method or a detail alone doesn't make another operation, and a kind does.
        assert_eq!(
            Operation::new(Kind::Request, "GET /").with_method("GET"),
            Operation::new(Kind::Request, "GET /")
        );
        assert_ne!(
            Operation::new(Kind::Request, "GET /"),
            Operation::new(Kind::Span, "GET /")
        );
    }

    #[test]
    fn figures_add_up() {
        let mut figures = Figures::default();
        let mut breakdown = Breakdown::default();
        breakdown.add(Kind::Query, 400);
        breakdown.add(Kind::Redis, 50);
        breakdown.add(Kind::Request, 9_999);

        figures.add(
            Outcome {
                duration: 1_200,
                failed: false,
                client_error: false,
                ..Outcome::default()
            },
            Some(&breakdown),
        );
        figures.add(
            Outcome {
                duration: 900_000,
                failed: true,
                client_error: false,
                ..Outcome::default()
            },
            None,
        );
        figures.add(
            Outcome {
                duration: 150,
                failed: false,
                client_error: true,
                ..Outcome::default()
            },
            Some(&breakdown),
        );

        assert_eq!(figures.count, 3);
        assert_eq!(figures.own_sum, 0);
        assert_eq!(figures.failed, 1);
        assert_eq!(figures.client_errors, 1);
        assert_eq!(figures.duration_sum, 901_350);
        assert_eq!(
            figures.breakdown,
            Breakdown {
                query: 800,
                cache: 100,
                ..Breakdown::default()
            }
        );
        assert_eq!(figures.ranges[range_of(1_200)], 1);
        assert_eq!(figures.ranges[range_of(900_000)], 1);
        assert_eq!(figures.ranges[0], 1);
    }

    #[test]
    fn errors_group_by_type_and_place_or_by_the_shape_of_their_message() {
        let here = ErrorRecord::group(
            "app::Timeout",
            Some("src/pay.rs:10:5"),
            "order 12 timed out",
        );
        assert_eq!(
            here,
            ErrorRecord::group(
                "app::Timeout",
                Some("src/pay.rs:10:5"),
                "order 98 timed out"
            )
        );
        assert_ne!(
            here,
            ErrorRecord::group(
                "app::Timeout",
                Some("src/pay.rs:11:5"),
                "order 12 timed out"
            )
        );

        let unplaced = ErrorRecord::group("Panic", None, "order 12 has no 'total' field");
        assert_eq!(
            unplaced,
            ErrorRecord::group("Panic", None, "order 345 has no 'price' field")
        );
        assert_ne!(
            unplaced,
            ErrorRecord::group("Panic", None, "cart 12 has no 'total' field")
        );
    }

    #[test]
    fn kinds_round_trip_through_their_names() {
        for kind in [
            Kind::Request,
            Kind::Job,
            Kind::Query,
            Kind::Outgoing,
            Kind::Span,
            Kind::Log,
            Kind::Error,
            Kind::View,
        ] {
            assert_eq!(Kind::parse(kind.as_str()), Some(kind));
        }

        assert_eq!(Kind::parse("other"), None);
        assert!(Kind::Request.is_execution());
        assert!(!Kind::Query.is_execution());
    }

    #[test]
    fn own_time_thread_time_and_stalls_add_up() {
        let mut figures = Figures::default();
        figures.add(
            Outcome {
                duration: 10_000,
                own: 4_000,
                busy: 2_500,
                stalled: true,
                ..Outcome::default()
            },
            None,
        );
        figures.add(
            Outcome {
                duration: 6_000,
                own: 6_000,
                busy: 100,
                ..Outcome::default()
            },
            None,
        );

        assert_eq!(
            (figures.own_sum, figures.busy_sum, figures.stalls),
            (10_000, 2_600, 1)
        );

        let mut total = Figures::default();
        total.merge(&figures);
        total.merge(&figures);

        assert_eq!(total.count, 4);
        assert_eq!(
            (total.own_sum, total.busy_sum, total.stalls),
            (20_000, 5_200, 2)
        );
        assert_eq!(total.ranges.iter().sum::<u32>(), 4);
    }

    #[test]
    fn edges_add_up() {
        let mut edge = Edge::default();
        let once = Edge {
            count: 7,
            duration_sum: 700,
            executions: 1,
            repeated_executions: 1,
            repeated_count: 7,
        };
        edge.merge(&once);
        edge.merge(&Edge {
            count: 1,
            duration_sum: 90,
            executions: 1,
            ..Edge::default()
        });

        assert_eq!(
            edge,
            Edge {
                count: 8,
                duration_sum: 790,
                executions: 2,
                repeated_executions: 1,
                repeated_count: 7,
            }
        );
    }

    #[test]
    fn spans_keep_their_thread_time_only_when_there_is_some() {
        let span = SpanRecord {
            id: 1,
            parent: Some(0),
            kind: Kind::Span,
            name: "price".to_owned(),
            start: 10,
            duration: 500,
            failed: false,
            busy: 0,
            stall: 0,
            attrs: Map::new(),
        };
        let quiet = serde_json::to_string(&span).unwrap();
        assert!(!quiet.contains("busy") && !quiet.contains("stall"));

        let busy = SpanRecord {
            busy: 480,
            stall: 2_000,
            ..span.clone()
        };
        let text = serde_json::to_string(&busy).unwrap();
        assert!(text.contains("\"busy\":480") && text.contains("\"stall\":2000"));
        assert_eq!(serde_json::from_str::<SpanRecord>(&text).unwrap(), busy);
        // What 0.1 stored has neither field.
        assert_eq!(serde_json::from_str::<SpanRecord>(&quiet).unwrap(), span);
    }
}
