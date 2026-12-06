//! What has been recorded and not yet written to the database.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::model::{Entry, ErrorRecord, Figures, Kind, LogLine, Operation, Outcome};

/// How many executions wait for the next write, at most. Beyond it the oldest are dropped;
/// their figures are still counted.
const MAX_ENTRIES: usize = 4_000;

/// How many log lines wait for the next write, at most.
const MAX_LOGS: usize = 20_000;

/// The settings the recorder works with, taken from the configuration once.
#[derive(Debug, Clone)]
pub(crate) struct Settings {
    pub(crate) application: String,
    pub(crate) instance: String,
    pub(crate) release: Option<String>,
    /// The share of ordinary executions kept one by one. Failed and slow ones are always kept.
    pub(crate) sample_rate: f64,
    /// Executions at least this long, in microseconds, are always kept.
    pub(crate) slow: u64,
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

/// Everything recorded since the last write.
#[derive(Debug, Default)]
pub(crate) struct Batch {
    pub(crate) entries: Vec<Entry>,
    /// Figures per minute (seconds since the Unix epoch) and operation.
    pub(crate) figures: HashMap<(i64, Operation), Figures>,
    pub(crate) logs: Vec<PendingLog>,
    pub(crate) errors: HashMap<String, ErrorSeen>,
    pub(crate) dropped_entries: u64,
    pub(crate) dropped_logs: u64,
}

impl Batch {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
            && self.figures.is_empty()
            && self.logs.is_empty()
            && self.errors.is_empty()
    }
}

/// Collects what the layer sees, in memory, until the next write.
#[derive(Debug)]
pub(crate) struct Recorder {
    pub(crate) settings: Settings,
    pending: Mutex<Batch>,
    /// Counts ordinary executions, to keep an even share of them.
    seen: AtomicU64,
}

/// The start of the minute a moment (microseconds since the epoch) falls in, in seconds.
pub(crate) fn minute_of(micros: i64) -> i64 {
    micros.div_euclid(60_000_000) * 60
}

impl Recorder {
    pub(crate) fn new(settings: Settings) -> Self {
        Self {
            settings,
            pending: Mutex::new(Batch::default()),
            seen: AtomicU64::new(0),
        }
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
        };

        let mut pending = self.pending();

        pending
            .figures
            .entry((minute, entry.operation.clone()))
            .or_default()
            .add(outcome, Some(&entry.breakdown));

        for (operation, figures) in children {
            merge(
                pending.figures.entry((minute, operation)).or_default(),
                &figures,
            );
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
    pub(crate) fn give_back(&self, figures: HashMap<(i64, Operation), Figures>) {
        let mut pending = self.pending();

        for (key, values) in figures {
            merge(pending.figures.entry(key).or_default(), &values);
        }
    }
}

fn merge(into: &mut Figures, from: &Figures) {
    into.count += from.count;
    into.failed += from.failed;
    into.client_errors += from.client_errors;
    into.duration_sum += from.duration_sum;
    into.breakdown.query += from.breakdown.query;
    into.breakdown.outgoing += from.breakdown.outgoing;
    into.breakdown.cache += from.breakdown.cache;
    into.breakdown.mail += from.breakdown.mail;
    into.breakdown.spans += from.breakdown.spans;

    for (total, more) in into.ranges.iter_mut().zip(from.ranges) {
        *total += more;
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
    use crate::record::model::Breakdown;

    pub(crate) fn settings() -> Settings {
        Settings {
            application: "app".to_owned(),
            instance: "test".to_owned(),
            release: None,
            sample_rate: 1.0,
            slow: 1_000_000,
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
                failed: false,
                client_error: false,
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
        recorder.give_back(batch.figures);

        let figures = recorder.take().figures;
        assert_eq!(
            figures.values().map(|figures| figures.count).sum::<u64>(),
            2
        );
    }
}
