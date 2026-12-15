//! What has been recorded and not yet written to the database.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::model::{Edge, Entry, ErrorRecord, Figures, Kind, LogLine, Operation, Outcome};
use super::process::{Meter, Usage};
use crate::config::Place;

/// How many executions wait for the next write, at most. Beyond it the oldest are dropped;
/// their figures are still counted.
const MAX_ENTRIES: usize = 4_000;

/// How many log lines wait for the next write, at most.
const MAX_LOGS: usize = 20_000;

/// How many pairs of an execution and something it ran wait for the next write, at most.
const MAX_EDGES: usize = 20_000;

/// A statement that runs at least this often inside one execution looks like one query per
/// row of another query's result.
pub(crate) const REPEATED: u64 = 5;

/// The settings the recorder works with, taken from the configuration once.
#[derive(Debug, Clone)]
pub(crate) struct Settings {
    pub(crate) application: String,
    pub(crate) instance: String,
    pub(crate) release: Option<String>,
    /// Where the process runs: its cluster, namespace, pod, container and node.
    pub(crate) place: Place,
    /// The share of ordinary executions kept one by one. Failed and slow ones are always kept.
    pub(crate) sample_rate: f64,
    /// Executions at least this long, in microseconds, are always kept.
    pub(crate) slow: u64,
    /// A stretch on a thread at least this long, in microseconds, without yielding is a
    /// stall. Zero switches the check off.
    pub(crate) blocking: u64,
    pub(crate) max_spans: usize,
    pub(crate) max_logs: usize,
    pub(crate) record_logs: bool,
    /// Requests whose path starts with one of these are not recorded.
    pub(crate) ignored_paths: Vec<String>,
    /// Commands with one of these names are not recorded. A trailing `*` matches a prefix.
    pub(crate) ignored_commands: Vec<String>,
}

impl Settings {
    pub(crate) fn ignores_path(&self, path: &str) -> bool {
        self.ignored_paths.iter().any(|prefix| {
            path == prefix
                || path
                    .strip_prefix(prefix.as_str())
                    .is_some_and(|rest| rest.starts_with('/') || prefix.ends_with('/'))
        })
    }

    /// Whether a stretch on a thread of this many microseconds is a stall.
    pub(crate) const fn stalls(&self, stretch: u64) -> bool {
        self.blocking > 0 && stretch >= self.blocking
    }

    pub(crate) fn ignores_command(&self, name: &str) -> bool {
        self.ignored_commands
            .iter()
            .any(|pattern| match pattern.strip_suffix('*') {
                Some(prefix) => name.starts_with(prefix),
                None => name == pattern,
            })
    }
}

/// A log line waiting to be written, with the execution it belongs to.
#[derive(Debug, Clone)]
pub(crate) struct PendingLog {
    pub(crate) line: LogLine,
    pub(crate) entry_uid: Option<String>,
}

/// An error seen since the last write.
#[derive(Debug, Clone)]
pub(crate) struct ErrorSeen {
    pub(crate) record: ErrorRecord,
    pub(crate) count: u64,
    pub(crate) first_at: i64,
    pub(crate) last_at: i64,
    pub(crate) entry_uid: Option<String>,
}

/// What this process ran of one kind in one minute.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) count: u64,
    pub(crate) failed: u64,
    pub(crate) client_errors: u64,
    pub(crate) duration_sum: u64,
}

/// Everything recorded since the last write.
#[derive(Debug, Default)]
pub(crate) struct Batch {
    pub(crate) entries: Vec<Entry>,
    /// What this process ran, per minute and kind of execution: the figures above are of
    /// every process of the application together, these are of this one alone.
    pub(crate) tallies: HashMap<(i64, Kind), Tally>,
    /// Figures per minute (seconds since the Unix epoch) and operation.
    pub(crate) figures: HashMap<(i64, Operation), Figures>,
    /// What executions ran, per minute, kind of execution and operation.
    pub(crate) edges: HashMap<(i64, Operation, Operation), Edge>,
    pub(crate) logs: Vec<PendingLog>,
    pub(crate) errors: HashMap<String, ErrorSeen>,
    pub(crate) dropped_entries: u64,
    pub(crate) dropped_logs: u64,
}

impl Batch {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
            && self.figures.is_empty()
            && self.edges.is_empty()
            && self.logs.is_empty()
            && self.errors.is_empty()
    }
}

/// Collects what the layer sees, in memory, until the next write.
#[derive(Debug)]
pub(crate) struct Recorder {
    pub(crate) settings: Settings,
    /// Executions that have ended and wait for a span under them to close.
    pub(crate) lingering: super::layer::Lingering,
    pending: Mutex<Batch>,
    /// Counts ordinary executions, to keep an even share of them.
    seen: AtomicU64,
    /// The processor time and memory of the process, between one write and the next.
    meter: Mutex<Meter>,
}

/// The start of the minute a moment (microseconds since the epoch) falls in, in seconds.
pub(crate) fn minute_of(micros: i64) -> i64 {
    micros.div_euclid(60_000_000) * 60
}

impl Recorder {
    pub(crate) fn new(settings: Settings) -> Self {
        Self {
            settings,
            lingering: super::layer::Lingering::default(),
            pending: Mutex::new(Batch::default()),
            seen: AtomicU64::new(0),
            meter: Mutex::new(Meter::default()),
        }
    }

    /// Read what the process uses, when the operating system says, and hand over what the
    /// readings so far add up to, per minute.
    pub(crate) fn usage(&self, now: i64) -> Vec<(i64, Usage)> {
        let minute = minute_of(now);
        let mut meter = self
            .meter
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if let Some(reading) = super::process::read() {
            meter.note(minute, reading);
        }

        meter.take(minute)
    }

    fn pending(&self) -> MutexGuard<'_, Batch> {
        // A panic while holding the lock leaves the data usable: every change is one push
        // or one addition.
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether an execution is kept on its own, beyond its figures.
    fn keeps(&self, entry: &Entry) -> bool {
        if entry.failed || !entry.errors.is_empty() || entry.duration >= self.settings.slow {
            return true;
        }

        let rate = self.settings.sample_rate;

        if rate >= 1.0 {
            return true;
        }

        if rate <= 0.0 {
            return false;
        }

        // Keep the executions on which the running total of the rate crosses a whole
        // number: an even share, without a random number generator.
        let seen = self.seen.fetch_add(1, Ordering::Relaxed);
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss
        )]
        let (before, after) = (
            (seen as f64 * rate) as u64,
            ((seen + 1) as f64 * rate) as u64,
        );

        after > before
    }

    /// Record a finished execution: its figures, the figures of what it did, its errors, and
    /// the execution itself when it is kept.
    pub(crate) fn record_entry(&self, entry: Entry, children: HashMap<Operation, Figures>) {
        let minute = minute_of(entry.started_at);
        let keep = self.keeps(&entry);
        let outcome = Outcome {
            duration: entry.duration,
            failed: entry.failed,
            client_error: entry.client_error,
            own: entry.duration.saturating_sub(entry.breakdown.total()),
            busy: entry.busy,
            stalled: self.settings.stalls(entry.own_stall),
        };

        let mut pending = self.pending();

        let tally = pending
            .tallies
            .entry((minute, entry.operation.kind))
            .or_default();
        tally.count += 1;
        tally.failed += u64::from(entry.failed);
        tally.client_errors += u64::from(entry.client_error);
        tally.duration_sum += entry.duration;

        pending
            .figures
            .entry((minute, entry.operation.clone()))
            .or_default()
            .add(outcome, Some(&entry.breakdown));

        for (operation, figures) in children {
            let key = (minute, entry.operation.clone(), operation.clone());

            if pending.edges.len() < MAX_EDGES || pending.edges.contains_key(&key) {
                let repeated = operation.kind == Kind::Query && figures.count >= REPEATED;

                pending.edges.entry(key).or_default().merge(&Edge {
                    count: figures.count,
                    duration_sum: figures.duration_sum,
                    executions: 1,
                    repeated_executions: u64::from(repeated),
                    repeated_count: if repeated { figures.count } else { 0 },
                });
            }

            pending
                .figures
                .entry((minute, operation))
                .or_default()
                .merge(&figures);
        }

        for error in &entry.errors {
            note_error(
                &mut pending,
                error,
                entry.started_at,
                keep.then(|| entry.uid.clone()),
            );
        }

        // Log lines are stored whether or not the execution itself is kept.
        for line in &entry.logs {
            push_log(&mut pending, line.clone(), keep.then(|| entry.uid.clone()));
        }

        if !keep {
            return;
        }

        if pending.entries.len() >= MAX_ENTRIES {
            pending.entries.remove(0);
            pending.dropped_entries += 1;
        }

        pending.entries.push(entry);
    }

    /// Record a span that ran outside any execution, or after its execution had ended.
    pub(crate) fn record_span(&self, operation: Operation, outcome: Outcome, at: i64) {
        self.pending()
            .figures
            .entry((minute_of(at), operation))
            .or_default()
            .add(outcome, None);
    }

    /// Record a log line written outside any execution.
    pub(crate) fn record_log(&self, line: LogLine) {
        push_log(&mut self.pending(), line, None);
    }

    /// Record an error reported outside any execution.
    pub(crate) fn record_error(&self, error: &ErrorRecord, at: i64) {
        note_error(&mut self.pending(), error, at, None);
    }

    /// Take everything recorded so far.
    pub(crate) fn take(&self) -> Batch {
        std::mem::take(&mut *self.pending())
    }

    /// Put back the figures of a batch that could not be written, so a short outage of the
    /// database doesn't leave a hole in the charts. Single executions and log lines are not
    /// kept: they would only pile up.
    pub(crate) fn give_back(
        &self,
        figures: impl IntoIterator<Item = ((i64, Operation), Figures)>,
        edges: impl IntoIterator<Item = ((i64, Operation, Operation), Edge)>,
    ) {
        let mut pending = self.pending();

        for (key, values) in figures {
            pending.figures.entry(key).or_default().merge(&values);
        }

        for (key, values) in edges {
            pending.edges.entry(key).or_default().merge(&values);
        }
    }
}

fn push_log(pending: &mut Batch, line: LogLine, entry_uid: Option<String>) {
    // Lines are counted by level, like every other kind of work.
    let level = match line.level {
        1 => "error",
        2 => "warning",
        3 => "info",
        4 => "debug",
        _ => "trace",
    };

    pending
        .figures
        .entry((minute_of(line.time), Operation::new(Kind::Log, level)))
        .or_default()
        .add(Outcome::default(), None);

    if pending.logs.len() >= MAX_LOGS {
        pending.logs.remove(0);
        pending.dropped_logs += 1;
    }

    pending.logs.push(PendingLog { line, entry_uid });
}

fn note_error(pending: &mut Batch, error: &ErrorRecord, at: i64, entry_uid: Option<String>) {
    let operation =
        Operation::new(Kind::Error, error.type_name.clone()).keyed_by(error.hash.clone());

    pending
        .figures
        .entry((minute_of(at), operation))
        .or_default()
        .add(Outcome::default(), None);

    let seen = pending
        .errors
        .entry(error.hash.clone())
        .or_insert_with(|| ErrorSeen {
            record: error.clone(),
            count: 0,
            first_at: at,
            last_at: at,
            entry_uid: None,
        });

    seen.count += 1;
    seen.first_at = seen.first_at.min(at);

    if at >= seen.last_at {
        seen.last_at = at;
        seen.record = error.clone();

        if entry_uid.is_some() {
            seen.entry_uid = entry_uid;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::Map;

    use super::*;
    use crate::record::model::{Breakdown, Edge};

    pub(crate) fn settings() -> Settings {
        Settings {
            application: "app".to_owned(),
            instance: "test".to_owned(),
            release: None,
            place: Place::default(),
            sample_rate: 1.0,
            slow: 1_000_000,
            blocking: 50_000,
            max_spans: 500,
            max_logs: 200,
            record_logs: true,
            ignored_paths: vec!["/observe".to_owned()],
            ignored_commands: vec!["migrate*".to_owned(), "db:seed".to_owned()],
        }
    }

    pub(crate) fn entry(name: &str, duration: u64, failed: bool) -> Entry {
        Entry {
            uid: crate::record::ids::uid(),
            trace_id: crate::record::ids::trace_id(),
            parent_uid: None,
            operation: Operation::new(Kind::Request, name).with_method("GET"),
            path: Some("/".to_owned()),
            status: Some(if failed { 500 } else { 200 }),
            failed,
            client_error: false,
            started_at: 1_796_500_000_000_000,
            duration,
            user: None,
            attrs: Map::new(),
            spans: Vec::new(),
            dropped_spans: 0,
            logs: Vec::new(),
            errors: Vec::new(),
            breakdown: Breakdown::default(),
            busy: 0,
            stall: 0,
            stall_span: None,
            own_stall: 0,
        }
    }

    #[test]
    fn paths_and_commands_are_ignored_by_prefix() {
        let settings = settings();

        assert!(settings.ignores_path("/observe"));
        assert!(settings.ignores_path("/observe/api/meta"));
        assert!(!settings.ignores_path("/observer"));
        assert!(!settings.ignores_path("/"));
        assert!(settings.ignores_command("migrate"));
        assert!(settings.ignores_command("migrate:fresh"));
        assert!(settings.ignores_command("db:seed"));
        assert!(!settings.ignores_command("db:seeder"));
        assert!(!settings.ignores_command("reports:generate"));
    }

    #[test]
    fn an_execution_is_counted_and_kept() {
        let recorder = Recorder::new(settings());
        let mut children = HashMap::new();
        let mut query = Figures::default();
        query.add(
            Outcome {
                duration: 900,
                ..Outcome::default()
            },
            None,
        );
        children.insert(Operation::new(Kind::Query, "SELECT users"), query);

        recorder.record_entry(entry("GET /", 4_000, false), children);
        recorder.record_entry(entry("GET /", 6_000, true), HashMap::new());

        let batch = recorder.take();
        assert_eq!(batch.entries.len(), 2);

        let minute = minute_of(1_796_500_000_000_000);
        let requests = &batch.figures[&(
            minute,
            Operation::new(Kind::Request, "GET /").with_method("GET"),
        )];
        assert_eq!(
            (requests.count, requests.failed, requests.duration_sum),
            (2, 1, 10_000)
        );
        assert_eq!(
            batch.figures[&(minute, Operation::new(Kind::Query, "SELECT users"))].count,
            1
        );

        assert!(recorder.take().is_empty());
    }

    #[test]
    fn only_a_share_of_ordinary_executions_is_kept() {
        let recorder = Recorder::new(Settings {
            sample_rate: 0.25,
            ..settings()
        });

        for _ in 0..100 {
            recorder.record_entry(entry("GET /", 4_000, false), HashMap::new());
        }

        // Failed and slow ones are kept whatever the share.
        recorder.record_entry(entry("GET /", 4_000, true), HashMap::new());
        recorder.record_entry(entry("GET /", 2_000_000, false), HashMap::new());

        let batch = recorder.take();
        assert_eq!(batch.entries.len(), 27);
        assert_eq!(
            batch
                .figures
                .values()
                .map(|figures| figures.count)
                .sum::<u64>(),
            102
        );

        let none = Recorder::new(Settings {
            sample_rate: 0.0,
            ..settings()
        });
        none.record_entry(entry("GET /", 4_000, false), HashMap::new());
        assert!(none.take().entries.is_empty());
    }

    #[test]
    fn errors_are_grouped_and_counted() {
        let recorder = Recorder::new(settings());
        let error = ErrorRecord {
            hash: "h".repeat(32),
            type_name: "app::Timeout".to_owned(),
            message: "order 1 timed out".to_owned(),
            location: Some("src/pay.rs:10:5".to_owned()),
            causes: Vec::new(),
            offset: 0,
            span: None,
        };

        let mut first = entry("GET /pay", 9_000, true);
        first.errors.push(error.clone());
        let uid = first.uid.clone();
        recorder.record_entry(first, HashMap::new());
        recorder.record_error(
            &ErrorRecord {
                message: "order 2 timed out".to_owned(),
                ..error
            },
            1_796_500_000_000_000 + 5,
        );

        let batch = recorder.take();
        let seen = &batch.errors[&"h".repeat(32)];
        assert_eq!(seen.count, 2);
        assert_eq!(seen.record.message, "order 2 timed out");
        assert_eq!(seen.entry_uid.as_deref(), Some(uid.as_str()));

        let errors: u64 = batch
            .figures
            .iter()
            .filter(|((_, operation), _)| operation.kind == Kind::Error)
            .map(|(_, figures)| figures.count)
            .sum();
        assert_eq!(errors, 2);
    }

    #[test]
    fn figures_that_could_not_be_written_are_put_back() {
        let recorder = Recorder::new(settings());
        recorder.record_entry(entry("GET /", 4_000, false), HashMap::new());

        let batch = recorder.take();
        recorder.record_entry(entry("GET /", 4_000, false), HashMap::new());
        recorder.give_back(batch.figures, batch.edges);

        let figures = recorder.take().figures;
        assert_eq!(
            figures.values().map(|figures| figures.count).sum::<u64>(),
            2
        );
    }

    fn query(name: &str, runs: u64, each: u64) -> (Operation, Figures) {
        let mut figures = Figures::default();

        for _ in 0..runs {
            figures.add(
                Outcome {
                    duration: each,
                    own: each,
                    ..Outcome::default()
                },
                None,
            );
        }

        (Operation::new(Kind::Query, name).keyed_by(name), figures)
    }

    #[test]
    fn what_an_execution_ran_is_kept_as_edges() {
        let recorder = Recorder::new(settings());
        let route = Operation::new(Kind::Request, "GET /orders").with_method("GET");

        // The first request runs one statement once and another one per row.
        recorder.record_entry(
            entry("GET /orders", 9_000, false),
            HashMap::from([
                query("select * from orders", 1, 400),
                query("select * from items where order_id = ?", 12, 50),
            ]),
        );
        // The second runs the per-row statement only four times: below what counts as repeated.
        recorder.record_entry(
            entry("GET /orders", 5_000, false),
            HashMap::from([query("select * from items where order_id = ?", 4, 50)]),
        );

        let batch = recorder.take();
        let edge = |statement: &str| {
            batch
                .edges
                .iter()
                .find(|((_, parent, child), _)| {
                    *parent == route && child.key.as_deref() == Some(statement)
                })
                .map(|(_, edge)| *edge)
                .unwrap()
        };

        assert_eq!(batch.edges.len(), 2);
        assert_eq!(
            edge("select * from orders"),
            Edge {
                count: 1,
                duration_sum: 400,
                executions: 1,
                repeated_executions: 0,
                repeated_count: 0,
            }
        );
        assert_eq!(
            edge("select * from items where order_id = ?"),
            Edge {
                count: 16,
                duration_sum: 800,
                executions: 2,
                repeated_executions: 1,
                repeated_count: 12,
            }
        );

        // Edges that could not be written come back with the figures.
        recorder.give_back(batch.figures, batch.edges);
        let again = recorder.take();
        assert_eq!(again.edges.len(), 2);
        assert!(!again.is_empty());
    }

    #[test]
    fn only_statements_count_as_repeated() {
        let recorder = Recorder::new(settings());
        let mut figures = Figures::default();

        for _ in 0..30 {
            figures.add(Outcome::default(), None);
        }

        recorder.record_entry(
            entry("GET /", 1_000, false),
            HashMap::from([(Operation::new(Kind::Cache, "cache.get"), figures)]),
        );

        let batch = recorder.take();
        let edge = batch.edges.values().next().unwrap();
        assert_eq!((edge.count, edge.repeated_executions), (30, 0));
    }

    #[test]
    fn an_execution_knows_its_own_time_and_whether_it_stalled() {
        let recorder = Recorder::new(settings());
        let mut slow = entry("GET /report", 80_000, false);
        slow.breakdown.add(Kind::Query, 30_000);
        slow.busy = 61_000;
        slow.stall = 55_000;
        slow.own_stall = 55_000;
        recorder.record_entry(slow, HashMap::new());

        // A stretch in a function under the handler is the function's, not the handler's.
        let mut under = entry("GET /report", 90_000, false);
        under.busy = 70_000;
        under.stall = 65_000;
        under.stall_span = Some(3);
        under.own_stall = 1_000;
        recorder.record_entry(under, HashMap::new());

        let mut quick = entry("GET /report", 20_000, false);
        quick.busy = 900;
        quick.stall = 49_999;
        quick.own_stall = 49_999;
        recorder.record_entry(quick, HashMap::new());

        let batch = recorder.take();
        let figures = batch.figures.values().next().unwrap();

        assert_eq!(figures.count, 3);
        assert_eq!(figures.own_sum, 50_000 + 90_000 + 20_000);
        assert_eq!(figures.busy_sum, 61_900 + 70_000);
        assert_eq!(figures.stalls, 1);
    }

    #[test]
    fn stalls_can_be_switched_off() {
        let off = Settings {
            blocking: 0,
            ..settings()
        };

        assert!(!off.stalls(10_000_000));
        assert!(settings().stalls(50_000));
        assert!(!settings().stalls(49_999));
    }
}
