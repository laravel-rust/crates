//! Reading what was recorded, for the dashboard.

use std::collections::HashMap;

use laravel::db::{self, AnyRow, FromRow, col};
use laravel::time::Timestamp;

use crate::record::histogram::{BOUNDS, RANGES, column, percentile};
use crate::record::model::{Breakdown, Detail, Edge, Kind};

const MINUTE: i64 = 60;
const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

/// The widths a chart's slots can have, in seconds.
const SLOTS: [i64; 11] = [
    60, 300, 600, 900, 1_800, 3_600, 7_200, 14_400, 21_600, 43_200, 86_400,
];

/// How many slots a chart has at most.
const MAX_SLOTS: i64 = 120;

/// Figures older than this are kept per hour, so charts that reach further back can't
/// have slots narrower than an hour.
pub(crate) const FINE_SECONDS: i64 = 2 * DAY;

/// The stretch of time a view looks at, and how its charts divide it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Window {
    /// Milliseconds since the Unix epoch.
    pub(crate) from: i64,
    pub(crate) to: i64,
    /// The width of a chart slot, in seconds.
    pub(crate) slot: i64,
}

impl Window {
    /// Work out the window from what the dashboard asked for: a named range that ends
    /// now, or two moments.
    pub(crate) fn resolve(
        range: Option<&str>,
        from: Option<i64>,
        to: Option<i64>,
        now: i64,
    ) -> Self {
        let span = |seconds: i64| (now - seconds * 1_000, now);
        let (from, to) = match (from, to) {
            (Some(from), Some(to)) if from > 0 && to > from => (from, to.min(now + 60_000)),
            _ => match range {
                Some("15m") => span(15 * MINUTE),
                Some("6h") => span(6 * HOUR),
                Some("24h") => span(DAY),
                Some("7d") => span(7 * DAY),
                Some("30d") => span(30 * DAY),
                _ => span(HOUR),
            },
        };

        Self::between(from, to, now)
    }

    fn between(from: i64, to: i64, now: i64) -> Self {
        let seconds = (to - from) / 1_000;
        let mut slot = SLOTS
            .into_iter()
            .find(|slot| seconds / slot <= MAX_SLOTS)
            .unwrap_or(DAY);

        if from < now - FINE_SECONDS * 1_000 {
            slot = slot.max(HOUR);
        }

        Self { from, to, slot }
    }

    /// The window of the same length that ends where this one starts.
    pub(crate) fn before(&self) -> Self {
        Self {
            from: self.from - (self.to - self.from),
            to: self.from,
            slot: self.slot,
        }
    }

    /// The wider stretch the tape shows around this window: a day, a week or a month.
    pub(crate) fn tape(&self, now: i64) -> Self {
        let length = (self.to - self.from) / 1_000;
        let (seconds, slot) = if length <= 6 * HOUR && self.from >= now - DAY * 1_000 {
            (DAY, 600)
        } else if length <= 3 * DAY && self.from >= now - 7 * DAY * 1_000 {
            (7 * DAY, HOUR)
        } else {
            (30 * DAY, 4 * HOUR)
        };

        Self {
            from: now - seconds * 1_000,
            to: now,
            slot,
        }
    }

    /// The first second whose figures belong to the window, on a minute.
    pub(crate) fn first_second(&self) -> i64 {
        self.from.div_euclid(60_000) * 60
    }

    /// The second at which the window ends.
    pub(crate) fn last_second(&self) -> i64 {
        (self.to + 999).div_euclid(1_000)
    }

    /// The window as its figures cover it, in milliseconds. Figures are kept by the
    /// minute, so the first and the last minute count whole. A list that the figures
    /// count, as the log lines are, covers the same stretch: else the count and the list
    /// would differ by what happened in the rest of those two minutes.
    pub(crate) fn whole_minutes(&self) -> (i64, i64) {
        (
            self.first_second() * 1_000,
            (self.last_second() + 59).div_euclid(60) * 60_000,
        )
    }

    /// The start of every chart slot, in milliseconds.
    pub(crate) fn slots(&self) -> Vec<i64> {
        let first = self.from.div_euclid(self.slot * 1_000) * self.slot;
        let mut slots = Vec::new();
        let mut at = first;

        while at * 1_000 < self.to {
            slots.push(at * 1_000);
            at += self.slot;
        }

        slots
    }

    /// The chart slot a second falls in: a rollup row's, or the one a log line was written in.
    pub(crate) fn slot_of(&self, second: i64) -> usize {
        let first = self.from.div_euclid(self.slot * 1_000) * self.slot;

        usize::try_from((second - first).div_euclid(self.slot)).unwrap_or(0)
    }
}

/// The columns of a rollup row that count or add something up, beside the forty ranges.
/// Writing a row that exists adds to them, and folding minutes into an hour sums them.
pub(crate) const COUNTERS: [&str; 12] = [
    "count",
    "failed",
    "client_errors",
    "duration_sum",
    "own_sum",
    "busy_sum",
    "stalls",
    "t_query",
    "t_outgoing",
    "t_cache",
    "t_mail",
    "t_spans",
];

/// The columns of an edge row that count or add something up.
pub(crate) const EDGE_COUNTERS: [&str; 5] = [
    "count",
    "duration_sum",
    "executions",
    "repeated_executions",
    "repeated_count",
];

/// Figures added up over some rows.
#[derive(Debug, Clone)]
pub(crate) struct Sums {
    pub(crate) count: u64,
    pub(crate) failed: u64,
    pub(crate) client_errors: u64,
    pub(crate) duration: u64,
    /// Time that was the operation's own, not spent in the spans under it.
    pub(crate) own: u64,
    /// Time on a thread.
    pub(crate) busy: u64,
    /// How often it kept a thread for too long in one stretch.
    pub(crate) stalls: u64,
    pub(crate) breakdown: Breakdown,
    pub(crate) ranges: [u64; RANGES],
}

impl Default for Sums {
    fn default() -> Self {
        Self {
            count: 0,
            failed: 0,
            client_errors: 0,
            duration: 0,
            own: 0,
            busy: 0,
            stalls: 0,
            breakdown: Breakdown::default(),
            ranges: [0; RANGES],
        }
    }
}

fn unsigned(row: &AnyRow, name: &str) -> laravel::Result<u64> {
    Ok(u64::try_from(row.try_get::<Option<i64>>(name)?.unwrap_or(0)).unwrap_or(0))
}

impl Sums {
    fn read(row: &AnyRow) -> laravel::Result<Self> {
        let mut ranges = [0; RANGES];

        for (range, total) in ranges.iter_mut().enumerate() {
            *total = unsigned(row, &column(range))?;
        }

        Ok(Self {
            count: unsigned(row, "count")?,
            failed: unsigned(row, "failed")?,
            client_errors: unsigned(row, "client_errors")?,
            duration: unsigned(row, "duration_sum")?,
            own: unsigned(row, "own_sum")?,
            busy: unsigned(row, "busy_sum")?,
            stalls: unsigned(row, "stalls")?,
            breakdown: Breakdown {
                query: unsigned(row, "t_query")?,
                outgoing: unsigned(row, "t_outgoing")?,
                cache: unsigned(row, "t_cache")?,
                mail: unsigned(row, "t_mail")?,
                spans: unsigned(row, "t_spans")?,
            },
            ranges,
        })
    }

    pub(crate) fn add(&mut self, other: &Self) {
        self.count += other.count;
        self.failed += other.failed;
        self.client_errors += other.client_errors;
        self.duration += other.duration;
        self.own += other.own;
        self.busy += other.busy;
        self.stalls += other.stalls;
        self.breakdown.query += other.breakdown.query;
        self.breakdown.outgoing += other.breakdown.outgoing;
        self.breakdown.cache += other.breakdown.cache;
        self.breakdown.mail += other.breakdown.mail;
        self.breakdown.spans += other.breakdown.spans;

        for (total, more) in self.ranges.iter_mut().zip(other.ranges) {
            *total += more;
        }
    }

    pub(crate) fn percentile(&self, share: f64) -> Option<u64> {
        percentile(&self.ranges, share)
    }

    pub(crate) fn average(&self) -> Option<u64> {
        (self.count > 0).then(|| self.duration / self.count)
    }

    /// The slowest range that has anything in it.
    pub(crate) fn top_range(&self) -> Option<usize> {
        self.ranges.iter().rposition(|count| *count > 0)
    }

    /// The upper bound of the slowest range that has anything in it.
    pub(crate) fn longest(&self) -> Option<u64> {
        let range = self.top_range()?;

        Some(if range == RANGES - 1 {
            BOUNDS[range - 1]
        } else {
            BOUNDS[range]
        })
    }
}

/// The columns that add up a rollup row's figures.
fn summed() -> Vec<db::Selection> {
    let mut columns: Vec<String> = COUNTERS.map(str::to_owned).to_vec();
    columns.extend((0..RANGES).map(column));

    columns
        .into_iter()
        .map(|name| col(&name).sum().alias(name))
        .collect()
}

/// Figures for one group of rollup rows: a moment, an operation, or both.
struct Slice {
    bucket: i64,
    operation_id: i64,
    sums: Sums,
}

impl FromRow for Slice {
    fn from_row(row: &AnyRow) -> laravel::Result<Self> {
        let names = row.column_names();
        let has = |name: &str| names.contains(&name);

        Ok(Self {
            bucket: if has("bucket") {
                row.try_get::<Option<i64>>("bucket")?.unwrap_or(0)
            } else {
                0
            },
            operation_id: if has("operation_id") {
                row.try_get("operation_id")?
            } else {
                0
            },
            sums: Sums::read(row)?,
        })
    }
}

/// Which rollup rows a question is about.
#[derive(Debug, Clone)]
pub(crate) struct Scope<'a> {
    pub(crate) application: &'a str,
    pub(crate) kind: Kind,
    pub(crate) operation: Option<i64>,
}

impl Scope<'_> {
    fn rows(&self, window: &Window) -> db::Builder {
        let mut wanted = col("application").eq(self.application)
            & col("kind").eq(self.kind.as_str())
            & col("bucket").ge(window.first_second())
            & col("bucket").lt(window.last_second());

        if let Some(operation) = self.operation {
            wanted &= col("operation_id").eq(operation);
        }

        db::table("observe_rollups").filter(wanted)
    }
}

/// Totals and a chart series for some work in a window.
#[derive(Debug, Clone, Default)]
pub(crate) struct Series {
    pub(crate) totals: Sums,
    /// One entry per chart slot.
    pub(crate) slots: Vec<Sums>,
}

/// The figures of some work, slot by slot.
pub(crate) async fn series(scope: &Scope<'_>, window: &Window) -> laravel::Result<Series> {
    let mut selected = vec![db::Selection::from("bucket")];
    selected.extend(summed());

    let slices: Vec<Slice> = scope
        .rows(window)
        .select(selected)
        .group_by(["bucket"])
        .get()
        .await?;
    let mut series = Series {
        totals: Sums::default(),
        slots: vec![Sums::default(); window.slots().len()],
    };

    for slice in slices {
        series.totals.add(&slice.sums);

        if let Some(slot) = series.slots.get_mut(window.slot_of(slice.bucket)) {
            slot.add(&slice.sums);
        }
    }

    Ok(series)
}

/// The figures of some operations of one kind, slot by slot: what a list shows once a
/// search has narrowed it down.
pub(crate) async fn series_of(
    scope: &Scope<'_>,
    window: &Window,
    operations: &[i64],
) -> laravel::Result<Series> {
    let mut selected = vec![db::Selection::from("bucket")];
    selected.extend(summed());

    let mut series = Series {
        totals: Sums::default(),
        slots: vec![Sums::default(); window.slots().len()],
    };

    for chunk in operations.chunks(200) {
        let slices: Vec<Slice> = scope
            .rows(window)
            .filter(col("operation_id").is_in(chunk.to_vec()))
            .select(selected.clone())
            .group_by(["bucket"])
            .get()
            .await?;

        for slice in slices {
            series.totals.add(&slice.sums);

            if let Some(slot) = series.slots.get_mut(window.slot_of(slice.bucket)) {
                slot.add(&slice.sums);
            }
        }
    }

    Ok(series)
}

/// The totals of some work in a window, without a series.
pub(crate) async fn totals(scope: &Scope<'_>, window: &Window) -> laravel::Result<Sums> {
    let slices: Vec<Slice> = scope
        .rows(window)
        .select(summed())
        .group_by(["kind"])
        .get()
        .await?;

    Ok(slices
        .into_iter()
        .next()
        .map(|slice| slice.sums)
        .unwrap_or_default())
}

/// The per-minute figures of one hour (by its first second), added up per operation, for
/// folding them into the hour's own row.
pub(crate) async fn minutes_of_hour(
    application: &str,
    hour: i64,
) -> laravel::Result<Vec<(i64, String, Sums)>> {
    let mut selected = vec![
        db::Selection::from("operation_id"),
        db::Selection::from("kind"),
    ];
    selected.extend(summed());

    let rows: Vec<Folded> = db::table("observe_rollups")
        .filter(
            col("application").eq(application)
                & col("period").eq(60)
                & col("bucket").ge(hour)
                & col("bucket").lt(hour + 3_600),
        )
        .select(selected)
        .group_by(["operation_id", "kind"])
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .map(|row| (row.operation_id, row.kind, row.sums))
        .collect())
}

/// What one kind of execution ran of one operation, added up over some rows.
#[derive(Debug, Clone, Default)]
pub(crate) struct EdgeSums {
    pub(crate) parent_id: i64,
    pub(crate) child_id: i64,
    pub(crate) child_kind: String,
    pub(crate) edge: Edge,
}

impl FromRow for EdgeSums {
    fn from_row(row: &AnyRow) -> laravel::Result<Self> {
        let names = row.column_names();
        let has = |name: &str| names.contains(&name);

        Ok(Self {
            parent_id: if has("parent_id") {
                row.try_get("parent_id")?
            } else {
                0
            },
            child_id: if has("child_id") {
                row.try_get("child_id")?
            } else {
                0
            },
            child_kind: if has("child_kind") {
                row.try_get("child_kind")?
            } else {
                String::new()
            },
            edge: Edge {
                count: unsigned(row, "count")?,
                duration_sum: unsigned(row, "duration_sum")?,
                executions: unsigned(row, "executions")?,
                repeated_executions: unsigned(row, "repeated_executions")?,
                repeated_count: unsigned(row, "repeated_count")?,
            },
        })
    }
}

/// The columns that add up an edge row's figures.
fn edge_summed() -> Vec<db::Selection> {
    EDGE_COUNTERS
        .into_iter()
        .map(|name| col(name).sum().alias(name))
        .collect()
}

/// The per-minute edges of one hour (by its first second), added up per pair, for folding
/// them into the hour's own rows.
pub(crate) async fn edge_minutes_of_hour(
    application: &str,
    hour: i64,
) -> laravel::Result<Vec<EdgeSums>> {
    let mut selected = vec![
        db::Selection::from("parent_id"),
        db::Selection::from("child_id"),
        db::Selection::from("child_kind"),
    ];
    selected.extend(edge_summed());

    db::table("observe_edges")
        .filter(
            col("application").eq(application)
                & col("period").eq(60)
                & col("bucket").ge(hour)
                & col("bucket").lt(hour + 3_600),
        )
        .select(selected)
        .group_by(["parent_id", "child_id", "child_kind"])
        .get()
        .await
}

/// Which side of an edge a question starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    /// What an execution ran: its statements, functions, calls.
    Parent,
    /// What ran an operation: the routes, jobs and commands it is part of.
    Child,
}

/// The edges on one side of some operations in a window, added up per pair.
pub(crate) async fn edges(
    application: &str,
    side: Side,
    operations: &[i64],
    window: &Window,
) -> laravel::Result<Vec<EdgeSums>> {
    if operations.is_empty() {
        return Ok(Vec::new());
    }

    let column = match side {
        Side::Parent => "parent_id",
        Side::Child => "child_id",
    };
    let mut selected = vec![
        db::Selection::from("parent_id"),
        db::Selection::from("child_id"),
        db::Selection::from("child_kind"),
    ];
    selected.extend(edge_summed());
    let mut found = Vec::new();

    for chunk in operations.chunks(200) {
        let rows: Vec<EdgeSums> = db::table("observe_edges")
            .filter(
                col("application").eq(application)
                    & col(column).is_in(chunk.to_vec())
                    & col("bucket").ge(window.first_second())
                    & col("bucket").lt(window.last_second()),
            )
            .select(selected.clone())
            .group_by(["parent_id", "child_id", "child_kind"])
            .get()
            .await?;

        found.extend(rows);
    }

    Ok(found)
}

/// How often the operations of one kind were repeated inside executions in a window, per
/// operation: the executions that ran them, and those that ran them over and over.
pub(crate) async fn repeated(
    application: &str,
    kind: Kind,
    window: &Window,
) -> laravel::Result<HashMap<i64, Edge>> {
    let mut selected = vec![db::Selection::from("child_id")];
    selected.extend(edge_summed());

    let rows: Vec<EdgeSums> = db::table("observe_edges")
        .filter(
            col("application").eq(application)
                & col("child_kind").eq(kind.as_str())
                & col("bucket").ge(window.first_second())
                & col("bucket").lt(window.last_second()),
        )
        .select(selected)
        .group_by(["child_id"])
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .map(|row| (row.child_id, row.edge))
        .collect())
}

/// Some operations' rows, by their identifiers.
pub(crate) async fn operations_by_id(
    application: &str,
    ids: &[i64],
) -> laravel::Result<HashMap<i64, OperationRow>> {
    let mut found = HashMap::new();

    for chunk in ids.chunks(200) {
        let rows: Vec<OperationRow> = db::table("observe_operations")
            .select(OPERATION_COLUMNS)
            .filter(col("application").eq(application) & col("id").is_in(chunk.to_vec()))
            .get()
            .await?;

        found.extend(rows.into_iter().map(|row| (row.id, row)));
    }

    Ok(found)
}

struct Folded {
    operation_id: i64,
    kind: String,
    sums: Sums,
}

impl FromRow for Folded {
    fn from_row(row: &AnyRow) -> laravel::Result<Self> {
        Ok(Self {
            operation_id: row.try_get("operation_id")?,
            kind: row.try_get("kind")?,
            sums: Sums::read(row)?,
        })
    }
}

/// The figures of every operation of one kind in a window, with when each was last seen
/// (seconds since the epoch).
pub(crate) async fn by_operation(
    scope: &Scope<'_>,
    window: &Window,
) -> laravel::Result<Vec<(i64, Sums, i64)>> {
    let mut selected = vec![
        db::Selection::from("operation_id"),
        col("bucket").max().alias("bucket"),
    ];
    selected.extend(summed());

    let slices: Vec<Slice> = scope
        .rows(window)
        .select(selected)
        .group_by(["operation_id"])
        .get()
        .await?;

    Ok(slices
        .into_iter()
        .map(|slice| (slice.operation_id, slice.sums, slice.bucket))
        .collect())
}

/// How often each of some operations ran, slot by slot.
pub(crate) async fn counts(
    scope: &Scope<'_>,
    window: &Window,
    operations: &[i64],
) -> laravel::Result<HashMap<i64, Vec<u64>>> {
    let slots = window.slots().len();
    let mut counts: HashMap<i64, Vec<u64>> =
        operations.iter().map(|id| (*id, vec![0; slots])).collect();

    if operations.is_empty() {
        return Ok(counts);
    }

    let rows: Vec<(i64, i64, Option<i64>)> = scope
        .rows(window)
        .filter(col("operation_id").is_in(operations.to_vec()))
        .select((
            col("operation_id"),
            col("bucket"),
            col("count").sum().alias("count"),
        ))
        .group_by(["operation_id", "bucket"])
        .get()
        .await?;

    for (operation, bucket, count) in rows {
        if let Some(slot) = counts
            .get_mut(&operation)
            .and_then(|slots| slots.get_mut(window.slot_of(bucket)))
        {
            *slot += u64::try_from(count.unwrap_or(0)).unwrap_or(0);
        }
    }

    Ok(counts)
}

/// An operation's row.
#[derive(Debug, Clone, db::FromRow)]
pub(crate) struct OperationRow {
    pub(crate) id: i64,
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) method: Option<String>,
    pub(crate) detail: Option<String>,
}

const OPERATION_COLUMNS: [&str; 5] = ["id", "kind", "name", "method", "detail"];

/// The rows of some operations, by identifier.
pub(crate) async fn operations(
    application: &str,
    ids: &[i64],
) -> laravel::Result<HashMap<i64, OperationRow>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    let rows: Vec<OperationRow> = db::table("observe_operations")
        .select(OPERATION_COLUMNS)
        .filter(col("application").eq(application) & col("id").is_in(ids.to_vec()))
        .get()
        .await?;

    Ok(rows.into_iter().map(|row| (row.id, row)).collect())
}

/// One operation of this application.
pub(crate) async fn operation(application: &str, id: i64) -> laravel::Result<Option<OperationRow>> {
    db::table("observe_operations")
        .select(OPERATION_COLUMNS)
        .filter(col("application").eq(application) & col("id").eq(id))
        .first()
        .await
}

/// An execution's row.
#[derive(Debug, Clone, db::FromRow)]
pub(crate) struct EntryRow {
    pub(crate) application: String,
    pub(crate) uid: String,
    pub(crate) trace_id: String,
    pub(crate) parent_uid: Option<String>,
    pub(crate) instance: Option<String>,
    pub(crate) release: Option<String>,
    pub(crate) kind: String,
    pub(crate) operation_id: i64,
    pub(crate) name: String,
    pub(crate) method: Option<String>,
    pub(crate) path: Option<String>,
    pub(crate) status: Option<i64>,
    pub(crate) failed: bool,
    pub(crate) duration: i64,
    pub(crate) started_at: Timestamp,
    pub(crate) user_key: Option<String>,
    pub(crate) error_id: Option<i64>,
    pub(crate) error: Option<String>,
    pub(crate) span_count: i64,
    pub(crate) log_count: i64,
    pub(crate) busy: i64,
    pub(crate) stall: i64,
}

const ENTRY_COLUMNS: [&str; 22] = [
    "application",
    "uid",
    "trace_id",
    "parent_uid",
    "instance",
    "release",
    "kind",
    "operation_id",
    "name",
    "method",
    "path",
    "status",
    "failed",
    "duration",
    "started_at",
    "user_key",
    "error_id",
    "error",
    "span_count",
    "log_count",
    "busy",
    "stall",
];

/// How a list of executions is ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    Latest,
    Slowest,
}

/// Which executions a list shows.
#[derive(Debug, Clone, Default)]
pub(crate) struct EntryFilter {
    pub(crate) kind: Option<Kind>,
    pub(crate) operation: Option<i64>,
    pub(crate) error: Option<i64>,
    pub(crate) trace: Option<String>,
    pub(crate) user: Option<String>,
    pub(crate) failed: bool,
    /// At least this long, in microseconds.
    pub(crate) longer_than: Option<i64>,
    /// What a search asks of them.
    pub(crate) matching: Option<db::Condition>,
}

fn moment(milliseconds: i64) -> Timestamp {
    Timestamp::from_millisecond(milliseconds).unwrap_or(Timestamp::UNIX_EPOCH)
}

/// The condition a list of executions puts on the table.
fn entries_wanted(
    application: &str,
    window: Option<&Window>,
    filter: &EntryFilter,
) -> db::Condition {
    let mut wanted = col("application").eq(application);

    if let Some(window) = window {
        wanted = wanted
            & col("started_at").ge(moment(window.from))
            & col("started_at").lt(moment(window.to));
    }

    if let Some(kind) = filter.kind {
        wanted &= col("kind").eq(kind.as_str());
    }

    if let Some(operation) = filter.operation {
        wanted &= col("operation_id").eq(operation);
    }

    if let Some(error) = filter.error {
        wanted &= col("error_id").eq(error);
    }

    if let Some(trace) = &filter.trace {
        wanted &= col("trace_id").eq(trace.as_str());
    }

    if let Some(user) = &filter.user {
        wanted &= col("user_key").eq(user.as_str());
    }

    if filter.failed {
        wanted &= col("failed").eq(true);
    }

    if let Some(duration) = filter.longer_than {
        wanted &= col("duration").ge(duration);
    }

    if let Some(matching) = &filter.matching {
        wanted &= matching.clone();
    }

    wanted
}

/// Single executions that match, in a window: `limit` of them, after the first `offset`.
pub(crate) async fn entries(
    application: &str,
    window: Option<&Window>,
    filter: &EntryFilter,
    order: Order,
    limit: u64,
    offset: u64,
) -> laravel::Result<Vec<EntryRow>> {
    let query = db::table("observe_entries")
        .select(ENTRY_COLUMNS)
        .filter(entries_wanted(application, window, filter))
        .limit(limit)
        .offset(offset);

    // Always down to the row, so that a later page starts where the one before it ended.
    match order {
        Order::Latest => {
            query
                .order_by(col("started_at").desc())
                .order_by(col("id").desc())
                .get()
                .await
        }
        Order::Slowest => {
            query
                .order_by(col("duration").desc())
                .order_by(col("id").desc())
                .get()
                .await
        }
    }
}

/// How many single executions match, in a window.
pub(crate) async fn count_entries(
    application: &str,
    window: Option<&Window>,
    filter: &EntryFilter,
) -> laravel::Result<u64> {
    db::table("observe_entries")
        .filter(entries_wanted(application, window, filter))
        .count()
        .await
}

/// The longest execution that was kept, among those that match.
pub(crate) async fn longest_entry(
    application: &str,
    window: &Window,
    kind: Kind,
    operation: Option<i64>,
) -> laravel::Result<Option<u64>> {
    let mut wanted = col("application").eq(application)
        & col("kind").eq(kind.as_str())
        & col("started_at").ge(moment(window.from))
        & col("started_at").lt(moment(window.to));

    if let Some(operation) = operation {
        wanted &= col("operation_id").eq(operation);
    }

    let longest: Option<i64> = db::table("observe_entries")
        .filter(wanted)
        .max("duration")
        .await?;

    Ok(longest.and_then(|duration| u64::try_from(duration).ok()))
}

/// One execution, with what it did.
pub(crate) async fn entry(
    application: &str,
    uid: &str,
) -> laravel::Result<Option<(EntryRow, Detail)>> {
    let row: Option<EntryRow> = db::table("observe_entries")
        .select(ENTRY_COLUMNS)
        .filter(col("application").eq(application) & col("uid").eq(uid))
        .first()
        .await?;

    let Some(row) = row else {
        return Ok(None);
    };

    let payload: Option<String> = db::table("observe_entry_details")
        .filter(col("uid").eq(uid))
        .value("payload")
        .await?;
    let detail = payload
        .and_then(|payload| serde_json::from_str(&payload).ok())
        .unwrap_or_default();

    Ok(Some((row, detail)))
}

/// The executions that were kept of a trace, whichever service ran them, oldest first.
/// A trace's identifier is the same in every service the trace passed through.
pub(crate) async fn trace(trace_id: &str, limit: u64) -> laravel::Result<Vec<EntryRow>> {
    db::table("observe_entries")
        .select(ENTRY_COLUMNS)
        .filter(col("trace_id").eq(trace_id))
        .order_by(col("started_at").asc())
        .order_by(col("id").asc())
        .limit(limit)
        .get()
        .await
}

/// A request or a job that was handed to a service by an execution: which service ran it,
/// which execution handed it over, and how it went.
#[derive(Debug, Clone, db::FromRow)]
pub(crate) struct HandedRow {
    pub(crate) application: String,
    pub(crate) kind: String,
    pub(crate) parent_uid: Option<String>,
    pub(crate) failed: bool,
    pub(crate) duration: i64,
}

/// The newest requests and jobs of some services that were kept in a window and say which
/// execution they came from: `limit` of them at most.
pub(crate) async fn handed(
    applications: &[String],
    window: &Window,
    limit: u64,
) -> laravel::Result<Vec<HandedRow>> {
    if applications.is_empty() {
        return Ok(Vec::new());
    }

    db::table("observe_entries")
        .select(["application", "kind", "parent_uid", "failed", "duration"])
        .filter(
            col("application").is_in(applications.to_vec())
                & col("kind").is_in([Kind::Request.as_str(), Kind::Job.as_str()])
                & col("started_at").ge(moment(window.from))
                & col("started_at").lt(moment(window.to))
                & col("parent_uid").is_not_null(),
        )
        .order_by(col("started_at").desc())
        .limit(limit)
        .get()
        .await
}

/// Which service ran each of some executions, for those that were kept.
pub(crate) async fn owners(uids: &[String]) -> laravel::Result<HashMap<String, String>> {
    #[derive(db::FromRow)]
    struct Owner {
        uid: String,
        application: String,
    }

    let mut owners = HashMap::with_capacity(uids.len());

    for some in uids.chunks(500) {
        let rows: Vec<Owner> = db::table("observe_entries")
            .select(["uid", "application"])
            .filter(col("uid").is_in(some.to_vec()))
            .get()
            .await?;

        owners.extend(rows.into_iter().map(|row| (row.uid, row.application)));
    }

    Ok(owners)
}

/// An error group's row.
#[derive(Debug, Clone, db::FromRow)]
pub(crate) struct ErrorRow {
    pub(crate) id: i64,
    pub(crate) operation_id: i64,
    pub(crate) type_name: String,
    pub(crate) message: String,
    pub(crate) location: Option<String>,
    pub(crate) state: String,
    pub(crate) occurrences: i64,
    pub(crate) first_seen_at: Timestamp,
    pub(crate) last_seen_at: Timestamp,
    pub(crate) first_release: Option<String>,
    pub(crate) last_release: Option<String>,
    pub(crate) last_entry_uid: Option<String>,
}

const ERROR_COLUMNS: [&str; 12] = [
    "id",
    "operation_id",
    "type_name",
    "message",
    "location",
    "state",
    "occurrences",
    "first_seen_at",
    "last_seen_at",
    "first_release",
    "last_release",
    "last_entry_uid",
];

/// The error groups in some state (or any), most recently seen first.
pub(crate) async fn errors(
    application: &str,
    state: Option<&str>,
    limit: u64,
) -> laravel::Result<Vec<ErrorRow>> {
    let mut wanted = col("application").eq(application);

    if let Some(state) = state {
        wanted &= col("state").eq(state);
    }

    db::table("observe_errors")
        .select(ERROR_COLUMNS)
        .filter(wanted)
        .order_by(col("last_seen_at").desc())
        .limit(limit)
        .get()
        .await
}

/// One error group.
pub(crate) async fn error(application: &str, id: i64) -> laravel::Result<Option<ErrorRow>> {
    db::table("observe_errors")
        .select(ERROR_COLUMNS)
        .filter(col("application").eq(application) & col("id").eq(id))
        .first()
        .await
}

/// How many error groups are open, and how many of those were first seen in the window.
pub(crate) async fn open_errors(application: &str, window: &Window) -> laravel::Result<(u64, u64)> {
    let open = || col("application").eq(application) & col("state").eq("open");
    let all = db::table("observe_errors").filter(open()).count().await?;
    let fresh = db::table("observe_errors")
        .filter(open() & col("first_seen_at").ge(moment(window.from)))
        .count()
        .await?;

    Ok((all, fresh))
}

/// Change an error group's state. Returns whether the group exists.
pub(crate) async fn set_error_state(
    application: &str,
    id: i64,
    state: &str,
) -> laravel::Result<bool> {
    let resolved = (state == "resolved").then(Timestamp::now);
    let changed = db::table("observe_errors")
        .filter(col("application").eq(application) & col("id").eq(id))
        .update(
            db::Values::new()
                .set("state", state)
                .set("resolved_at", resolved),
        )
        .await?;

    Ok(changed > 0)
}

/// How many different users met an error in a window.
pub(crate) async fn users_affected(
    application: &str,
    error: i64,
    window: &Window,
) -> laravel::Result<u64> {
    let counted: Option<i64> = db::table("observe_entries")
        .filter(
            col("application").eq(application)
                & col("error_id").eq(error)
                & col("started_at").ge(moment(window.from))
                & col("started_at").lt(moment(window.to))
                & col("user_key").is_not_null(),
        )
        .select([col("user_key").count_distinct().alias("users")])
        .value("users")
        .await?;

    Ok(counted
        .and_then(|users| u64::try_from(users).ok())
        .unwrap_or(0))
}

/// A log line's row.
#[derive(Debug, Clone, db::FromRow)]
pub(crate) struct LogRow {
    pub(crate) id: i64,
    pub(crate) instance: Option<String>,
    pub(crate) entry_uid: Option<String>,
    pub(crate) level: i64,
    pub(crate) target: String,
    pub(crate) message: String,
    pub(crate) fields: Option<String>,
    pub(crate) logged_at: Timestamp,
}

/// Which log lines a list shows.
#[derive(Debug, Clone, Default)]
pub(crate) struct LogFilter {
    /// This level and more severe ones: 1 is an error, 5 a trace line.
    pub(crate) level: Option<i64>,
    pub(crate) entry: Option<String>,
    /// Only lines older than the line with this identifier.
    pub(crate) before: Option<i64>,
    /// What a search asks of them.
    pub(crate) matching: Option<db::Condition>,
}

/// The condition a list of log lines puts on the table.
fn logs_wanted(application: &str, window: Option<&Window>, filter: &LogFilter) -> db::Condition {
    let mut wanted = col("application").eq(application);

    if let Some(window) = window {
        let (from, to) = window.whole_minutes();

        wanted = wanted & col("logged_at").ge(moment(from)) & col("logged_at").lt(moment(to));
    }

    if let Some(level) = filter.level {
        wanted &= col("level").le(level);
    }

    if let Some(entry) = &filter.entry {
        wanted &= col("entry_uid").eq(entry.as_str());
    }

    if let Some(before) = filter.before {
        wanted &= col("id").lt(before);
    }

    if let Some(matching) = &filter.matching {
        wanted &= matching.clone();
    }

    wanted
}

/// Log lines that match, newest first.
pub(crate) async fn logs(
    application: &str,
    window: Option<&Window>,
    filter: &LogFilter,
    limit: u64,
) -> laravel::Result<Vec<LogRow>> {
    db::table("observe_logs")
        .select([
            "id",
            "instance",
            "entry_uid",
            "level",
            "target",
            "message",
            "fields",
            "logged_at",
        ])
        .filter(logs_wanted(application, window, filter))
        .order_by(col("id").desc())
        .limit(limit)
        .get()
        .await
}

/// The level and the moment of the log lines that match, newest first: what a chart of
/// them needs, and nothing else.
pub(crate) async fn log_marks(
    application: &str,
    window: &Window,
    filter: &LogFilter,
    limit: u64,
) -> laravel::Result<Vec<(i64, Timestamp)>> {
    db::table("observe_logs")
        .select((col("level"), col("logged_at")))
        .filter(logs_wanted(application, Some(window), filter))
        .order_by(col("id").desc())
        .limit(limit)
        .get()
        .await
}

/// How many log lines match, in a window.
pub(crate) async fn count_logs(
    application: &str,
    window: &Window,
    filter: &LogFilter,
) -> laravel::Result<u64> {
    db::table("observe_logs")
        .filter(logs_wanted(application, Some(window), filter))
        .count()
        .await
}

/// Every service that has recorded anything into this database, by name.
pub(crate) async fn services() -> laravel::Result<Vec<String>> {
    let mut names: Vec<String> = db::table("observe_operations")
        .distinct()
        .pluck("application")
        .await?;

    names.sort_by_key(|name| name.to_lowercase());

    Ok(names)
}

/// Which kinds of work have been recorded at all, and when the first figures are from
/// (seconds since the epoch).
pub(crate) async fn recorded(application: &str) -> laravel::Result<(Vec<String>, Option<i64>)> {
    let kinds: Vec<String> = db::table("observe_operations")
        .filter(col("application").eq(application))
        .distinct()
        .pluck("kind")
        .await?;
    let first: Option<i64> = db::table("observe_rollups")
        .filter(col("application").eq(application))
        .min("bucket")
        .await?;

    Ok((kinds, first))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_796_500_000_000;

    #[test]
    fn a_named_range_ends_now() {
        let window = Window::resolve(Some("1h"), None, None, NOW);
        assert_eq!(
            (window.from, window.to, window.slot),
            (NOW - 3_600_000, NOW, 60)
        );
        assert_eq!(Window::resolve(None, None, None, NOW), window);
        assert_eq!(Window::resolve(Some("nonsense"), None, None, NOW), window);

        assert_eq!(Window::resolve(Some("15m"), None, None, NOW).slot, 60);
        assert_eq!(Window::resolve(Some("6h"), None, None, NOW).slot, 300);
        assert_eq!(Window::resolve(Some("24h"), None, None, NOW).slot, 900);
        assert_eq!(Window::resolve(Some("7d"), None, None, NOW).slot, 7_200);
        assert_eq!(Window::resolve(Some("30d"), None, None, NOW).slot, 21_600);
    }

    #[test]
    fn the_figures_of_a_window_cover_whole_minutes() {
        let minute = 1_796_496_360_000;
        assert_eq!(minute % 60_000, 0);

        // From twenty and a half seconds past a minute, for a quarter of an hour.
        let window = Window::resolve(None, Some(minute + 20_500), Some(minute + 920_500), NOW);
        assert_eq!(window.whole_minutes(), (minute, minute + 960_000));

        // A window that starts and ends on a minute covers just that.
        let window = Window::resolve(None, Some(minute), Some(minute + 900_000), NOW);
        assert_eq!(window.whole_minutes(), (minute, minute + 900_000));

        // Every slot of a chart lies inside it, and it inside the slots.
        let window = Window::resolve(None, Some(minute + 20_500), Some(minute + 920_500), NOW);
        let (from, to) = window.whole_minutes();
        let slots = window.slots();
        assert!(slots[0] <= from);
        assert!(slots[slots.len() - 1] + window.slot * 1_000 >= to);
        assert_eq!(window.slot_of(from / 1_000), 0);
        assert_eq!(window.slot_of((to - 1) / 1_000), slots.len() - 1);
    }

    #[test]
    fn two_moments_make_a_window_of_their_own() {
        let window = Window::resolve(
            Some("1h"),
            Some(NOW - 7_200_000),
            Some(NOW - 3_600_000),
            NOW,
        );
        assert_eq!((window.from, window.to), (NOW - 7_200_000, NOW - 3_600_000));

        // Moments that make no sense fall back to the named range.
        assert_eq!(
            Window::resolve(Some("1h"), Some(NOW), Some(NOW - 5), NOW).from,
            NOW - 3_600_000
        );

        // A short window far in the past can only be as fine as the figures kept for it.
        let old = Window::resolve(
            None,
            Some(NOW - 5 * DAY * 1_000),
            Some(NOW - 5 * DAY * 1_000 + 3_600_000),
            NOW,
        );
        assert_eq!(old.slot, HOUR);
    }

    #[test]
    fn slots_cover_the_window_on_round_times() {
        let window = Window::resolve(Some("15m"), None, None, NOW);
        let slots = window.slots();

        assert!(slots.len() == 15 || slots.len() == 16, "{}", slots.len());
        assert!(slots.iter().all(|slot| slot % 60_000 == 0));
        assert!(slots[0] <= window.from && slots[slots.len() - 1] < window.to);
        assert_eq!(window.slot_of(window.first_second()), 0);
        assert_eq!(window.slot_of(slots[3] / 1_000 + 59), 3);
    }

    #[test]
    fn the_window_before_has_the_same_length() {
        let window = Window::resolve(Some("6h"), None, None, NOW);
        let before = window.before();

        assert_eq!(before.to, window.from);
        assert_eq!(before.to - before.from, window.to - window.from);
    }

    #[test]
    fn the_tape_shows_more_than_the_window() {
        let hour = Window::resolve(Some("1h"), None, None, NOW);
        assert_eq!(
            (hour.tape(NOW).to - hour.tape(NOW).from, hour.tape(NOW).slot),
            (DAY * 1_000, 600)
        );

        let day = Window::resolve(Some("24h"), None, None, NOW);
        assert_eq!(
            (day.tape(NOW).to - day.tape(NOW).from, day.tape(NOW).slot),
            (7 * DAY * 1_000, HOUR)
        );

        let month = Window::resolve(Some("30d"), None, None, NOW);
        assert_eq!(month.tape(NOW).slot, 4 * HOUR);

        // An hour picked from three days ago needs the week to be seen on the tape.
        let old = Window::resolve(
            None,
            Some(NOW - 3 * DAY * 1_000),
            Some(NOW - 3 * DAY * 1_000 + 3_600_000),
            NOW,
        );
        assert_eq!(old.tape(NOW).slot, HOUR);
    }

    #[test]
    fn sums_answer_with_percentiles_and_the_longest_range() {
        let mut sums = Sums::default();
        assert_eq!(
            (sums.average(), sums.percentile(0.5), sums.longest()),
            (None, None, None)
        );

        sums.count = 4;
        sums.duration = 8_000;
        sums.ranges[5] = 3;
        sums.ranges[12] = 1;

        assert_eq!(sums.average(), Some(2_000));
        assert_eq!(sums.longest(), Some(20_000));
        assert!(
            sums.percentile(0.5)
                .is_some_and(|value| (1_000..=1_500).contains(&value))
        );

        let mut total = Sums::default();
        total.add(&sums);
        total.add(&sums);
        assert_eq!((total.count, total.ranges[5]), (8, 6));
    }
}
