//! Writing what was recorded.

use std::collections::{HashMap, HashSet};
use std::sync::PoisonError;
use std::time::Instant;

use laravel::db::{self, Values, col};
use laravel::time::{Timestamp, ToSpan};

use super::instances::PASSING;
use super::read::{COUNTERS, EDGE_COUNTERS, Sums};
use super::{HEARTBEAT, NEWEST_TABLE, Observe};
use crate::record::buffer::{Batch, ErrorSeen, PendingLog, Tally, minute_of};
use crate::record::histogram::{RANGES, column};
use crate::record::ids::now_micros;
use crate::record::layer::LINGER;
use crate::record::model::{Detail, Edge, Entry, Figures, Kind, Operation};
use crate::record::process::{self, Usage};

// What goes into a column is cut to what the column holds. PostgreSQL, MySQL and MariaDB
// refuse a value that is too long, and one refused row fails the statement it is in.

/// Characters of a name: a route, a job, a command, a task, a function.
const NAME_LIMIT: usize = 1_000;
/// Characters of a statement's text. A `text` column holds 65,535 bytes on MySQL.
const DETAIL_LIMIT: usize = 15_000;
/// Characters of a request's path.
const PATH_LIMIT: usize = 4_000;
/// Characters of an HTTP method.
const METHOD_LIMIT: usize = 16;
/// Bytes of a log line's fields, as JSON.
const FIELDS_LIMIT: usize = 48_000;
/// Bytes of what is kept about one execution, as JSON.
const PAYLOAD_LIMIT: usize = 400_000;
/// Bytes of executions' details sent in one statement.
const INSERT_LIMIT: usize = 2_000_000;

/// The columns of a rollup row that are added up when the row already exists.
fn added_columns() -> Vec<String> {
    let mut columns: Vec<String> = COUNTERS.map(str::to_owned).to_vec();
    columns.extend((0..RANGES).map(column));
    columns
}

fn timestamp(micros: i64) -> Timestamp {
    Timestamp::from_microsecond(micros).unwrap_or(Timestamp::UNIX_EPOCH)
}

/// The kind an instance's processor time and memory are kept under, beside the kinds of
/// what it ran.
pub(crate) const PROCESS: &str = "process";

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Cut rows into portions whose sizes are powers of two, the largest first: 37 rows at
/// most 32 at a time are portions of 32, 4 and 1.
///
/// A connection prepares every statement it runs and keeps it, and a statement that writes
/// several rows is another statement for every number of rows. What a process recorded in
/// five seconds comes in any number, so each table had a hundred statements kept for it on
/// every connection, which is as many as a connection keeps, and a statement for a table as
/// wide as the figures' takes hundreds of kilobytes. SQLite holds them in the application's
/// own memory: a server's memory climbed by tens of megabytes over its first hours, and the
/// Instances page said so. In powers of two a table has eight statements at the most.
pub(crate) fn portions<T>(rows: &[T], most: usize) -> impl Iterator<Item = &[T]> {
    let whole = |count: usize| 1_usize << count.max(1).ilog2();
    let most = whole(most);
    let mut rest = rows;

    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }

        let (portion, left) = rest.split_at(most.min(whole(rest.len())));
        rest = left;

        Some(portion)
    })
}

/// Write everything recorded since the last write. Nothing here may fail the application:
/// a write that doesn't work is noted in the log, sparingly, and dropped.
pub(crate) async fn flush(observe: &Observe) {
    observe.stored(write(observe)).await;
}

async fn write(observe: &Observe) {
    // An execution that ended a moment ago may wait for a span that a driver is about to
    // let go of. It gets that moment; after it, what there is gets written.
    let waited = Instant::now();

    while observe.recorder.lingering.release(&observe.recorder) > 0 && waited.elapsed() < LINGER {
        laravel::task::sleep(2.milliseconds()).await;
    }

    let batch = observe.recorder.take();
    let usage = observe.recorder.usage(now_micros());
    // A server or a worker says that it is alive whether it did anything or not. A command
    // that recorded nothing leaves no trace.
    let stays = laravel::foundation::host().is_some();

    if (batch.is_empty() && !stays) || !observe.has_tables().await {
        return;
    }

    if !batch.is_empty() {
        write_batch(observe, &batch).await;
    }

    if !observe.knows_tables() {
        return;
    }

    if let Err(error) = write_instance(observe, &batch.tallies, &usage).await {
        observe.warn(&format!(
            "laravel-observe could not write what this process did: {}",
            brief(&error.to_string())
        ));
    }
}

/// Write the figures, the executions and the log lines of a batch.
async fn write_batch(observe: &Observe, batch: &Batch) {
    // The figures are what the charts are made of. They are written together or not at
    // all, and get a second try right away: most failures are another process holding a
    // row for a moment.
    let mut written = write_figures(observe, batch).await;

    if written.is_err() {
        written = write_figures(observe, batch).await;
    }

    // A database that refuses a text for its characters refuses it every time. The
    // characters are what gives way: see [`Fit`].
    while matches!(&written, Err(error) if refuses_text(error)) && observe.narrow() {
        written = write_figures(observe, batch).await;
    }

    let (ids, errors) = match written {
        Ok(written) => written,
        Err(error) => {
            if !observe.has_tables_now().await {
                observe.forget_tables();
                return;
            }

            // Recent figures get another chance with the next write. Older ones would grow
            // without end while a database stays away.
            let recent = minute_of(now_micros()) - 600;
            observe.recorder.give_back(
                batch
                    .figures
                    .iter()
                    .filter(|((minute, _), _)| *minute >= recent)
                    .map(|(key, figures)| (key.clone(), figures.clone())),
                batch
                    .edges
                    .iter()
                    .filter(|((minute, _, _), _)| *minute >= recent)
                    .map(|(key, edge)| (key.clone(), *edge)),
            );
            observe.warn(&format!(
                "laravel-observe could not write what it recorded: {}",
                brief(&error.to_string())
            ));

            // Single executions and log lines don't wait for the figures.
            let operations = batch.entries.iter().map(|entry| &entry.operation);

            match observe.operation_ids(operations).await {
                Ok(ids) => (ids, HashMap::new()),
                Err(_) => return,
            }
        }
    };

    if let Err(error) = write_entries(observe, &batch.entries, &ids, &errors).await {
        observe.warn(&format!(
            "laravel-observe could not write the executions it recorded: {}",
            brief(&error.to_string())
        ));
    }

    if let Err(error) = write_logs(observe, &batch.logs).await {
        observe.warn(&format!(
            "laravel-observe could not write the log lines it recorded: {}",
            brief(&error.to_string())
        ));
    }
}

/// What an instance's row for one minute becomes when it is written again: what the process
/// did and the processor time it used add up, and the most memory it held is the newest
/// count of it.
fn instance_updates() -> Values {
    let mut updates = Values::new();

    for name in ["count", "failed", "client_errors", "duration_sum", "cpu"] {
        updates = updates.set(
            name,
            col(format!("observe_instance_rollups.{name}")) + db::excluded(name),
        );
    }

    updates
        .set("memory", db::excluded("memory"))
        .set("resident", db::excluded("resident"))
}

/// Say that this process is alive, and write what it ran and what it used since the last
/// write.
async fn write_instance(
    observe: &Observe,
    tallies: &HashMap<(i64, Kind), Tally>,
    usage: &[(i64, Usage)],
) -> laravel::Result<()> {
    let id = observe.instance_id().await?;

    // A command has its row, for where it ran. What it ran and used is on its execution:
    // figures by the minute are for the processes that stay.
    if observe.role() == PASSING {
        return Ok(());
    }

    let row = |kind: &str, minute: i64| {
        Values::new()
            .set("application", observe.application())
            .set("instance_id", id)
            .set("kind", kind)
            .set("bucket", minute)
    };
    let mut keys: Vec<&(i64, Kind)> = tallies.keys().collect();
    keys.sort_unstable_by_key(|(minute, kind)| (*minute, kind.as_str()));

    let mut rows: Vec<Values> = keys
        .into_iter()
        .map(|key| {
            let tally = tallies[key];

            row(key.1.as_str(), key.0)
                .set("count", signed(tally.count))
                .set("failed", signed(tally.failed))
                .set("client_errors", signed(tally.client_errors))
                .set("duration_sum", signed(tally.duration_sum))
                .set("cpu", 0_i64)
                .set("memory", 0_i64)
                .set("resident", 0_i64)
        })
        .collect();

    rows.extend(usage.iter().map(|(minute, used)| {
        row(PROCESS, *minute)
            .set("count", 0_i64)
            .set("failed", 0_i64)
            .set("client_errors", 0_i64)
            .set("duration_sum", 0_i64)
            .set("cpu", signed(used.cpu))
            .set("memory", signed(used.memory))
            .set("resident", signed(used.resident))
    }));

    for chunk in portions(&rows, 64) {
        db::table("observe_instance_rollups")
            .upsert(
                chunk.to_vec(),
                ["instance_id", "kind", "bucket"],
                instance_updates(),
            )
            .await?;
    }

    Ok(())
}

impl Observe {
    /// This process's row among the instances. The first call of a process writes the row,
    /// with where the process runs and what it may use; every later one touches it once in a
    /// while, to say that the process is still alive.
    async fn instance_id(&self) -> laravel::Result<i64> {
        let known = *self.instance.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Timestamp::now();
        let settings = &self.recorder.settings;
        let mine = || {
            col("application").eq(settings.application.as_str())
                & col("instance").eq(clip(&settings.instance, 128))
        };

        if let Some((id, beat)) = known {
            if beat.elapsed() >= HEARTBEAT {
                db::table("observe_instances")
                    .filter(col("id").eq(id))
                    .update(Values::new().set("seen_at", now))
                    .await?;
                *self.instance.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some((id, Instant::now()));
            }

            return Ok(id);
        }

        let limits = process::limits();
        let place = &settings.place;
        let short = |text: &Option<String>, limit| text.as_deref().map(|text| clip(text, limit));
        let about = Values::new()
            .set("role", self.role())
            .set("cluster", short(&place.cluster, 128))
            .set("namespace", short(&place.namespace, 128))
            .set("pod", short(&place.pod, 191))
            .set("container", short(&place.container, 128))
            .set("node", short(&place.node, 191))
            .set("host", short(&crate::config::host_name(), 191))
            .set("pid", i64::from(std::process::id()))
            .set("release", short(&settings.release, 64))
            .set("environment", clip(laravel::config().app.env.as_str(), 32))
            .set("version", env!("CARGO_PKG_VERSION"))
            .set("cpus", limits.cpus.map(i64::from))
            .set("cpu_limit", limits.cpu_limit.map(i64::from))
            .set("memory_limit", limits.memory_limit.map(signed))
            .set("started_at", now)
            .set("seen_at", now);

        // A name that an earlier process ran under, as a fixed `OBSERVE_INSTANCE` is after
        // a restart, is this process's from now on. A command is the exception: one that
        // runs under the name of a server or a worker, as it does where `OBSERVE_INSTANCE`
        // is set for a whole container, leaves that row to the process that stays.
        db::table("observe_instances")
            .insert_or_ignore(
                about
                    .clone()
                    .set("application", settings.application.as_str())
                    .set("instance", clip(&settings.instance, 128)),
            )
            .await?;

        if self.role() == PASSING {
            db::table("observe_instances")
                .filter(mine() & (col("role").eq(PASSING) | col("role").is_null()))
                .update(about)
                .await?;
        } else {
            db::table("observe_instances")
                .filter(mine())
                .update(about)
                .await?;
        }

        let id: Option<i64> = db::table("observe_instances")
            .filter(mine())
            .value("id")
            .await?;
        let id = id.ok_or_else(|| laravel::Error::msg("the row of this instance is missing"))?;

        *self.instance.lock().unwrap_or_else(PoisonError::into_inner) = Some((id, Instant::now()));

        Ok(id)
    }
}

/// The start of a text, as long as a column holds.
fn clip(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// The start of an error's message. A database error carries its whole statement, which for
/// a batch of rows runs to thousands of characters.
fn brief(message: &str) -> String {
    const LIMIT: usize = 300;

    if message.chars().count() <= LIMIT {
        return message.to_owned();
    }

    let mut brief: String = message.chars().take(LIMIT).collect();
    brief.push_str("...");
    brief
}

impl Observe {
    /// Ask the database whether the tables are still there.
    async fn has_tables_now(&self) -> bool {
        match self.connection() {
            Ok(connection) => connection
                .schema()
                .has_table(NEWEST_TABLE)
                .await
                .unwrap_or(true),
            Err(_) => true,
        }
    }

    /// The row of every given operation, creating the rows that don't exist yet.
    async fn operation_ids(
        &self,
        operations: impl IntoIterator<Item = &Operation>,
    ) -> laravel::Result<HashMap<String, i64>> {
        let fit = self.fit();
        let mut ids = HashMap::new();
        let mut missing: HashMap<String, &Operation> = HashMap::new();

        for operation in operations {
            let hash = operation.hash();

            match self.known(&hash) {
                Some(id) => {
                    ids.insert(hash, id);
                }
                None => {
                    missing.insert(hash, operation);
                }
            }
        }

        let hashes: Vec<String> = missing.keys().cloned().collect();

        for chunk in portions(&hashes, 128) {
            let now = Timestamp::now();
            let rows: Vec<Values> = chunk
                .iter()
                .map(|hash| {
                    let operation = missing[hash];

                    Values::new()
                        .set("application", self.application())
                        .set("kind", operation.kind.as_str())
                        .set("hash", hash.as_str())
                        .set("name", fit.clip(&operation.name, NAME_LIMIT))
                        .set(
                            "method",
                            operation
                                .method
                                .as_deref()
                                .map(|method| fit.clip(method, METHOD_LIMIT)),
                        )
                        .set(
                            "detail",
                            operation
                                .detail
                                .as_deref()
                                .map(|detail| fit.clip(detail, DETAIL_LIMIT)),
                        )
                        .set("created_at", now)
                })
                .collect();

            // Another process may have created some of them in the meantime.
            db::table("observe_operations")
                .insert_or_ignore(rows)
                .await?;

            let found: Vec<(i64, String)> = db::table("observe_operations")
                .select(["id", "hash"])
                .filter(
                    col("application").eq(self.application()) & col("hash").is_in(chunk.to_vec()),
                )
                .get()
                .await?;

            self.learn(found.iter().map(|(id, hash)| (hash.clone(), *id)));
            ids.extend(found.into_iter().map(|(id, hash)| (hash, id)));
        }

        Ok(ids)
    }
}

/// The row of each operation and of each error group, by its hash.
type Rows = (HashMap<String, i64>, HashMap<String, i64>);

/// Write the figures, what executions ran and the errors seen: everything that adds to rows
/// that may exist. It happens together or not at all, so that a write that fails halfway
/// can be tried again without counting anything twice.
async fn write_figures(observe: &Observe, batch: &Batch) -> laravel::Result<Rows> {
    let operations: HashSet<&Operation> = batch
        .figures
        .keys()
        .map(|(_, operation)| operation)
        .chain(batch.entries.iter().map(|entry| &entry.operation))
        .chain(
            batch
                .edges
                .keys()
                .flat_map(|(_, parent, child)| [parent, child]),
        )
        .collect();
    let ids = observe.operation_ids(operations).await?;

    let errors = db::transaction(async |_| {
        write_rollups(observe, &batch.figures, &ids).await?;
        write_edges(observe, &batch.edges, &ids).await?;
        write_errors(observe, &batch.errors, &ids).await
    })
    .await?;

    Ok((ids, errors))
}

/// What an existing rollup row becomes when the same row is written again: the sum of both.
pub(crate) fn rollup_updates() -> Values {
    let mut updates = Values::new();

    for name in added_columns() {
        updates = updates.set(
            &name,
            col(format!("observe_rollups.{name}")) + db::excluded(name.as_str()),
        );
    }

    updates
}

/// A rollup row for one operation and one period.
pub(crate) fn rollup_row(
    application: &str,
    kind: &str,
    operation: i64,
    period: i64,
    bucket: i64,
    sums: &Sums,
) -> Values {
    let mut row = Values::new()
        .set("application", application)
        .set("kind", kind)
        .set("operation_id", operation)
        .set("period", period)
        .set("bucket", bucket)
        .set("count", signed(sums.count))
        .set("failed", signed(sums.failed))
        .set("client_errors", signed(sums.client_errors))
        .set("duration_sum", signed(sums.duration))
        .set("own_sum", signed(sums.own))
        .set("busy_sum", signed(sums.busy))
        .set("stalls", signed(sums.stalls))
        .set("t_query", signed(sums.breakdown.query))
        .set("t_outgoing", signed(sums.breakdown.outgoing))
        .set("t_cache", signed(sums.breakdown.cache))
        .set("t_mail", signed(sums.breakdown.mail))
        .set("t_spans", signed(sums.breakdown.spans));

    for (range, count) in sums.ranges.iter().enumerate() {
        row = row.set(column(range), signed(*count));
    }

    row
}

async fn write_rollups(
    observe: &Observe,
    figures: &HashMap<(i64, Operation), Figures>,
    ids: &HashMap<String, i64>,
) -> laravel::Result<()> {
    let updates = rollup_updates();
    // One row per operation and minute, whatever the batch held: a statement that names a
    // row twice is refused by PostgreSQL.
    let mut merged: HashMap<(i64, i64), (&'static str, Sums)> = HashMap::new();

    for ((minute, operation), figures) in figures {
        let Some(id) = ids.get(&operation.hash()) else {
            continue;
        };

        merged
            .entry((*minute, *id))
            .or_insert_with(|| (operation.kind.as_str(), Sums::default()))
            .1
            .add(&Sums {
                count: figures.count,
                failed: figures.failed,
                client_errors: figures.client_errors,
                duration: figures.duration_sum,
                own: figures.own_sum,
                busy: figures.busy_sum,
                stalls: figures.stalls,
                breakdown: figures.breakdown,
                ranges: figures.ranges.map(u64::from),
            });
    }

    // Every process writes its rows in the same order, so that two of them writing the
    // same rows at once wait for each other instead of blocking each other for good.
    let mut keys: Vec<(i64, i64)> = merged.keys().copied().collect();
    keys.sort_unstable();
    let rows: Vec<Values> = keys
        .into_iter()
        .map(|(minute, id)| {
            let (kind, sums) = &merged[&(minute, id)];

            rollup_row(observe.application(), kind, id, 60, minute, sums)
        })
        .collect();

    for chunk in portions(&rows, 64) {
        db::table("observe_rollups")
            .upsert(
                chunk.to_vec(),
                ["operation_id", "period", "bucket"],
                updates.clone(),
            )
            .await?;
    }

    Ok(())
}

/// What an existing edge row becomes when the same row is written again: the sum of both.
pub(crate) fn edge_updates() -> Values {
    let mut updates = Values::new();

    for name in EDGE_COUNTERS {
        updates = updates.set(
            name,
            col(format!("observe_edges.{name}")) + db::excluded(name),
        );
    }

    updates
}

/// An edge row: what one kind of execution ran of one operation in one period.
pub(crate) fn edge_row(
    application: &str,
    (parent, child, child_kind): (i64, i64, &str),
    period: i64,
    bucket: i64,
    edge: &Edge,
) -> Values {
    Values::new()
        .set("application", application)
        .set("parent_id", parent)
        .set("child_id", child)
        .set("child_kind", child_kind)
        .set("period", period)
        .set("bucket", bucket)
        .set("count", signed(edge.count))
        .set("duration_sum", signed(edge.duration_sum))
        .set("executions", signed(edge.executions))
        .set("repeated_executions", signed(edge.repeated_executions))
        .set("repeated_count", signed(edge.repeated_count))
}

async fn write_edges(
    observe: &Observe,
    edges: &HashMap<(i64, Operation, Operation), Edge>,
    ids: &HashMap<String, i64>,
) -> laravel::Result<()> {
    let mut merged: HashMap<(i64, i64, i64), (&'static str, Edge)> = HashMap::new();

    for ((minute, parent, child), edge) in edges {
        let (Some(parent), Some(child_id)) = (ids.get(&parent.hash()), ids.get(&child.hash()))
        else {
            continue;
        };

        merged
            .entry((*minute, *parent, *child_id))
            .or_insert_with(|| (child.kind.as_str(), Edge::default()))
            .1
            .merge(edge);
    }

    let mut keys: Vec<(i64, i64, i64)> = merged.keys().copied().collect();
    keys.sort_unstable();
    let rows: Vec<Values> = keys
        .into_iter()
        .map(|(minute, parent, child)| {
            let (kind, edge) = &merged[&(minute, parent, child)];

            edge_row(
                observe.application(),
                (parent, child, kind),
                60,
                minute,
                edge,
            )
        })
        .collect();
    let updates = edge_updates();

    for chunk in portions(&rows, 128) {
        db::table("observe_edges")
            .upsert(
                chunk.to_vec(),
                ["parent_id", "child_id", "period", "bucket"],
                updates.clone(),
            )
            .await?;
    }

    Ok(())
}

/// Write the errors seen, and return the row of each group by its hash.
async fn write_errors(
    observe: &Observe,
    errors: &HashMap<String, ErrorSeen>,
    ids: &HashMap<String, i64>,
) -> laravel::Result<HashMap<String, i64>> {
    let fit = observe.fit();

    if errors.is_empty() {
        return Ok(HashMap::new());
    }

    let release = observe.recorder.settings.release.clone();
    let rows: Vec<Values> = errors
        .values()
        .map(|seen| {
            let operation = Operation::new(Kind::Error, seen.record.type_name.clone())
                .keyed_by(seen.record.hash.clone());

            Values::new()
                .set("application", observe.application())
                .set("hash", seen.record.hash.as_str())
                .set(
                    "operation_id",
                    ids.get(&operation.hash()).copied().unwrap_or_default(),
                )
                .set("type_name", fit.clip(&seen.record.type_name, 255))
                .set("message", fit.clip(&seen.record.message, DETAIL_LIMIT))
                .set(
                    "location",
                    seen.record
                        .location
                        .as_deref()
                        .map(|location| fit.clip(location, 512)),
                )
                .set("state", "open")
                .set("occurrences", signed(seen.count))
                .set("first_seen_at", timestamp(seen.first_at))
                .set("last_seen_at", timestamp(seen.last_at))
                .set("first_release", release.clone())
                .set("last_release", release.clone())
                .set("last_entry_uid", seen.entry_uid.clone())
        })
        .collect();

    let updates = Values::new()
        .set(
            "occurrences",
            col("observe_errors.occurrences") + db::excluded("occurrences"),
        )
        .set("message", db::excluded("message"))
        .set("last_seen_at", db::excluded("last_seen_at"))
        .set("last_release", db::excluded("last_release"));

    for portion in portions(&rows, 32) {
        db::table("observe_errors")
            .upsert(portion.to_vec(), ["application", "hash"], updates.clone())
            .await?;
    }

    let hashes: Vec<String> = errors.keys().cloned().collect();
    let these = |hashes: &[String]| {
        col("application").eq(observe.application()) & col("hash").is_in(hashes.to_vec())
    };

    // An error that was marked as resolved and happens again is open again.
    for portion in portions(&hashes, 32) {
        db::table("observe_errors")
            .filter(these(portion) & col("state").eq("resolved"))
            .update(
                Values::new()
                    .set("state", "open")
                    .set("resolved_at", None::<Timestamp>),
            )
            .await?;
    }

    for seen in errors.values() {
        if let Some(uid) = &seen.entry_uid {
            db::table("observe_errors")
                .filter(
                    col("application").eq(observe.application())
                        & col("hash").eq(seen.record.hash.as_str()),
                )
                .update(Values::new().set("last_entry_uid", uid.as_str()))
                .await?;
        }
    }

    let mut found = HashMap::new();

    for portion in portions(&hashes, 32) {
        let rows: Vec<(i64, String)> = db::table("observe_errors")
            .select(["id", "hash"])
            .filter(these(portion))
            .get()
            .await?;

        found.extend(rows.into_iter().map(|(id, hash)| (hash, id)));
    }

    Ok(found)
}

/// How much of a text the package's tables hold as it is.
///
/// A table that is not in UTF-8 refuses text with characters outside its character set: a
/// MariaDB database created with its `latin1` default, a MySQL table in the three-byte
/// `utf8`, a PostgreSQL database in `LATIN1`. One such character in one log line would cost
/// everything that is written with it. So the first time the database refuses a text for its
/// characters, they are written as `?` from then on: first the ones `utf8` lacks, and if that
/// is not enough, everything outside ASCII.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fit {
    /// Every character.
    Everything,
    /// The Basic Multilingual Plane: what three bytes of UTF-8 can say.
    Plane,
    /// ASCII.
    Ascii,
}

impl Fit {
    const fn keeps(self, character: char) -> bool {
        match self {
            Self::Everything => true,
            Self::Plane => (character as u32) <= 0xFFFF,
            Self::Ascii => character.is_ascii(),
        }
    }

    /// Text cut to what a column holds, without the NUL characters PostgreSQL refuses.
    fn clip(self, text: &str, limit: usize) -> String {
        text.chars()
            .filter(|character| *character != '\0')
            .take(limit)
            .map(|character| {
                if self.keeps(character) {
                    character
                } else {
                    '?'
                }
            })
            .collect()
    }

    /// Text of any length. JSON stays JSON: what is replaced stands inside its strings.
    fn whole(self, text: &str) -> String {
        if self == Self::Everything || text.is_ascii() {
            return text.to_owned();
        }

        text.chars()
            .map(|character| {
                if self.keeps(character) {
                    character
                } else {
                    '?'
                }
            })
            .collect()
    }
}

/// Whether a database refused a statement for the characters of a text in it.
fn refuses_text(error: &laravel::Error) -> bool {
    let message = error.to_string();

    // MySQL and MariaDB (1366), PostgreSQL (22P05).
    message.contains("Incorrect string value") || message.contains("has no equivalent in encoding")
}

/// Insert rows in one statement, made again for what the tables hold each time the database
/// refuses their characters. One statement, so that trying again repeats nothing.
async fn insert_fitting(
    observe: &Observe,
    table: &'static str,
    rows: impl Fn(Fit) -> Vec<Values>,
) -> laravel::Result<()> {
    loop {
        let rows = rows(observe.fit());

        if rows.is_empty() {
            return Ok(());
        }

        match db::table(table).insert(rows).await {
            Ok(_) => return Ok(()),
            Err(error) if refuses_text(&error) && observe.narrow() => {}
            Err(error) => return Err(error),
        }
    }
}

/// What is kept about an execution beside its row, as JSON that fits. When it is too much,
/// the details of its spans go first, then the later spans and log lines.
fn payload(entry: &Entry) -> String {
    let mut detail = Detail {
        attrs: entry.attrs.clone(),
        spans: entry.spans.clone(),
        dropped_spans: entry.dropped_spans,
        logs: entry.logs.clone(),
        errors: entry.errors.clone(),
        breakdown: entry.breakdown,
        stall_span: entry.stall_span,
    };
    let write = |detail: &Detail| serde_json::to_string(detail).unwrap_or_else(|_| "{}".to_owned());
    let mut text = write(&detail);

    if text.len() <= PAYLOAD_LIMIT {
        return text;
    }

    for span in detail.spans.iter_mut().skip(40) {
        span.attrs.clear();
    }
    text = write(&detail);

    while text.len() > PAYLOAD_LIMIT && (detail.spans.len() > 20 || detail.logs.len() > 20) {
        if detail.spans.len() > 20 {
            let kept = (detail.spans.len() / 2).max(20);
            detail.dropped_spans += u32::try_from(detail.spans.len() - kept).unwrap_or(u32::MAX);
            detail.spans.truncate(kept);
        }

        if detail.logs.len() > 20 {
            let kept = (detail.logs.len() / 2).max(20);
            detail.logs.truncate(kept);
        }

        text = write(&detail);
    }

    if text.len() > PAYLOAD_LIMIT {
        for span in &mut detail.spans {
            span.attrs.clear();
        }
        for line in &mut detail.logs {
            line.fields.clear();
        }
        detail.attrs.clear();
        text = write(&detail);
    }

    text
}

/// A log line's fields as JSON that fits its column: the largest fields go first.
fn fields_text(fields: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    if fields.is_empty() {
        return None;
    }

    let mut text = serde_json::to_string(fields).unwrap_or_default();

    if text.len() <= FIELDS_LIMIT {
        return Some(text);
    }

    let mut kept = fields.clone();
    let mut sizes: Vec<(usize, String)> = fields
        .iter()
        .map(|(name, value)| (value.to_string().len(), name.clone()))
        .collect();
    sizes.sort();

    while text.len() > FIELDS_LIMIT {
        let (_, largest) = sizes.pop()?;

        kept.remove(&largest);
        kept.insert("observe.dropped".to_owned(), true.into());
        text = serde_json::to_string(&kept).unwrap_or_default();
    }

    Some(text)
}

async fn write_entries(
    observe: &Observe,
    entries: &[Entry],
    ids: &HashMap<String, i64>,
    errors: &HashMap<String, i64>,
) -> laravel::Result<()> {
    let settings = &observe.recorder.settings;

    for chunk in portions(entries, 32) {
        let rows = |fit: Fit| -> Vec<Values> {
            chunk
                .iter()
                .filter_map(|entry| {
                    let operation = ids.get(&entry.operation.hash())?;
                    let error = entry.errors.last();

                    Some(
                        Values::new()
                            .set("uid", entry.uid.as_str())
                            .set("trace_id", entry.trace_id.as_str())
                            .set("parent_uid", entry.parent_uid.clone())
                            .set("application", settings.application.as_str())
                            .set("instance", fit.clip(&settings.instance, 128))
                            .set(
                                "release",
                                settings
                                    .release
                                    .as_deref()
                                    .map(|release| fit.clip(release, 64)),
                            )
                            .set("kind", entry.operation.kind.as_str())
                            .set("operation_id", *operation)
                            .set("name", fit.clip(&entry.operation.name, NAME_LIMIT))
                            .set(
                                "method",
                                entry
                                    .operation
                                    .method
                                    .as_deref()
                                    .map(|method| fit.clip(method, METHOD_LIMIT)),
                            )
                            .set(
                                "path",
                                entry.path.as_deref().map(|path| fit.clip(path, PATH_LIMIT)),
                            )
                            .set("status", entry.status.map(i64::from))
                            .set("failed", entry.failed)
                            .set("duration", signed(entry.duration))
                            .set("busy", signed(entry.busy))
                            .set("stall", signed(entry.stall))
                            .set("started_at", timestamp(entry.started_at))
                            .set(
                                "user_key",
                                entry.user.as_deref().map(|user| fit.clip(user, 191)),
                            )
                            .set(
                                "error_id",
                                error.and_then(|error| errors.get(&error.hash).copied()),
                            )
                            .set(
                                "error",
                                error.map(|error| fit.clip(&error.message, DETAIL_LIMIT)),
                            )
                            .set(
                                "span_count",
                                i64::try_from(entry.spans.len()).unwrap_or(i64::MAX)
                                    + i64::from(entry.dropped_spans),
                            )
                            .set(
                                "log_count",
                                i64::try_from(entry.logs.len()).unwrap_or(i64::MAX),
                            ),
                    )
                })
                .collect()
        };

        insert_fitting(observe, "observe_entries", rows).await?;
    }

    // What executions did is sent a few megabytes at a time: a database takes only so much
    // in one statement.
    let send = async |group: &[(&Entry, String)]| -> laravel::Result<()> {
        for portion in portions(group, 32) {
            insert_fitting(observe, "observe_entry_details", |fit| {
                portion
                    .iter()
                    .map(|(entry, payload)| {
                        Values::new()
                            .set("uid", entry.uid.as_str())
                            .set("application", settings.application.as_str())
                            .set("payload", fit.whole(payload))
                            .set("started_at", timestamp(entry.started_at))
                    })
                    .collect()
            })
            .await?;
        }

        Ok(())
    };
    let mut group: Vec<(&Entry, String)> = Vec::new();
    let mut size = 0;

    for entry in entries
        .iter()
        .filter(|entry| ids.contains_key(&entry.operation.hash()))
    {
        let payload = payload(entry);

        if !group.is_empty() && (size + payload.len() > INSERT_LIMIT || group.len() >= 50) {
            send(&group).await?;
            group.clear();
            size = 0;
        }

        size += payload.len();
        group.push((entry, payload));
    }

    if !group.is_empty() {
        send(&group).await?;
    }

    Ok(())
}

async fn write_logs(observe: &Observe, logs: &[PendingLog]) -> laravel::Result<()> {
    let settings = &observe.recorder.settings;

    for chunk in portions(logs, 128) {
        insert_fitting(observe, "observe_logs", |fit| {
            chunk
                .iter()
                .map(|pending| {
                    let fields = fields_text(&pending.line.fields).map(|fields| fit.whole(&fields));

                    Values::new()
                        .set("application", settings.application.as_str())
                        .set("instance", fit.clip(&settings.instance, 128))
                        .set("entry_uid", pending.entry_uid.clone())
                        .set("level", i64::from(pending.line.level))
                        .set("target", fit.clip(&pending.line.target, 191))
                        .set("message", fit.clip(&pending.line.message, DETAIL_LIMIT))
                        .set("fields", fields)
                        .set("logged_at", timestamp(pending.line.time))
                })
                .collect()
        })
        .await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Fit, brief, refuses_text};

    #[test]
    fn text_gives_way_to_what_the_tables_hold() {
        let text = "caf\u{e9} \u{65e5}\u{672c} \u{1f680}\0 ok";

        assert_eq!(
            Fit::Everything.clip(text, 100),
            "caf\u{e9} \u{65e5}\u{672c} \u{1f680} ok"
        );
        assert_eq!(
            Fit::Plane.clip(text, 100),
            "caf\u{e9} \u{65e5}\u{672c} ? ok"
        );
        assert_eq!(Fit::Ascii.clip(text, 100), "caf? ?? ? ok");
        // The limit counts characters, replaced or not.
        assert_eq!(Fit::Ascii.clip(text, 6), "caf? ?");

        // JSON stays JSON.
        let json = "{\"name\":\"\u{65e5}\u{672c}\",\"emoji\":\"\u{1f680}\"}";
        assert_eq!(Fit::Everything.whole(json), json);
        assert_eq!(
            Fit::Plane.whole(json),
            "{\"name\":\"\u{65e5}\u{672c}\",\"emoji\":\"?\"}"
        );
        assert_eq!(Fit::Ascii.whole(json), r#"{"name":"??","emoji":"?"}"#);
        assert!(serde_json::from_str::<serde_json::Value>(&Fit::Ascii.whole(json)).is_ok());
    }

    #[test]
    fn a_refusal_for_characters_is_told_from_other_failures() {
        let refused = |message: &str| refuses_text(&laravel::Error::msg(message.to_owned()));

        assert!(refused(
            "Incorrect string value: '\\xE6\\x97\\xA5' for column `shop`.`observe_errors`.`message` at row 1"
        ));
        assert!(refused(
            r#"character with byte sequence 0xe6 0x97 0xa5 in encoding "UTF8" has no equivalent in encoding "LATIN1""#
        ));
        assert!(!refused("database is locked"));
        assert!(!refused("Deadlock found when trying to get lock"));
    }

    #[test]
    fn a_long_error_is_cut_short() {
        assert_eq!(brief("no such table"), "no such table");

        let long = format!("syntax error near {}", "?, ".repeat(2_000));
        let cut = brief(&long);

        assert_eq!(cut.chars().count(), 303);
        assert!(cut.starts_with("syntax error near ?, "));
        assert!(cut.ends_with("..."));
    }
}

#[cfg(test)]
mod size {
    use std::sync::Arc;

    use super::*;

    fn size<F: Future>(_: &F) -> usize {
        std::mem::size_of::<F>()
    }

    #[test]
    fn rows_are_cut_into_portions_of_powers_of_two_the_largest_first() {
        let sizes = |count: usize, most: usize| -> Vec<usize> {
            let rows: Vec<usize> = (0..count).collect();
            let cut: Vec<&[usize]> = portions(&rows, most).collect();

            // Nothing is lost, repeated or out of order.
            assert_eq!(cut.concat(), rows);

            cut.iter().map(|portion| portion.len()).collect()
        };

        assert_eq!(sizes(0, 64), Vec::<usize>::new());
        assert_eq!(sizes(1, 64), [1]);
        assert_eq!(sizes(37, 32), [32, 4, 1]);
        assert_eq!(sizes(37, 64), [32, 4, 1]);
        assert_eq!(sizes(64, 64), [64]);
        assert_eq!(sizes(200, 64), [64, 64, 64, 8]);
        // A limit that is no power of two is the power below it.
        assert_eq!(sizes(250, 100), [64, 64, 64, 32, 16, 8, 2]);
        assert_eq!(sizes(3, 0), [1, 1, 1]);

        // However many rows come, a table sees eight sizes at the most.
        let seen: std::collections::BTreeSet<usize> =
            (0..=1_000).flat_map(|count| sizes(count, 128)).collect();
        assert_eq!(
            seen.into_iter().collect::<Vec<_>>(),
            [1, 2, 4, 8, 16, 32, 64, 128]
        );
    }

    /// A tick, a task in the background and a request each hold the future they run by
    /// value, inside Laravel's scopes that hold it by value again, and polling it takes a
    /// frame several times its size at every one of them. The write once carried its work
    /// inside it, 23 kB of it, and a console command of a debug build ended in a stack
    /// overflow when it wrote what it had recorded. What is handed over is a pointer.
    #[test]
    fn what_laravel_is_given_to_run_is_a_pointer_to_the_work() {
        let config = crate::ObserveConfig::default();
        let recorder = Arc::new(crate::record::buffer::Recorder::new(config.settings()));
        let observe = Observe::new(recorder, config);

        let write = size(&flush(&observe));
        let clear = size(&observe.stored(crate::store::prune::prune(&observe)));
        let apart = size(&observe.outside(crate::store::prune::prune(&observe)));

        assert!(write <= 512, "the write is {write} bytes");
        assert!(clear <= 512, "clearing old data is {clear} bytes");
        assert!(
            apart <= 512,
            "work on the application's own database is {apart} bytes"
        );
    }
}
