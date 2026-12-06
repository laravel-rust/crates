//! Writing what was recorded.

use std::collections::{HashMap, HashSet};

use laravel::db::{self, Values, col};
use laravel::time::Timestamp;

use super::Observe;
use super::read::Sums;
use crate::record::buffer::{Batch, ErrorSeen, PendingLog, minute_of};
use crate::record::histogram::{RANGES, column};
use crate::record::ids::now_micros;
use crate::record::model::{Detail, Entry, Figures, Kind, Operation};

/// The columns of a rollup row that are added up when the row already exists.
fn added_columns() -> Vec<String> {
    let mut columns: Vec<String> = [
        "count",
        "failed",
        "client_errors",
        "duration_sum",
        "t_query",
        "t_outgoing",
        "t_cache",
        "t_mail",
        "t_spans",
    ]
    .map(str::to_owned)
    .to_vec();
    columns.extend((0..RANGES).map(column));
    columns
}

fn timestamp(micros: i64) -> Timestamp {
    Timestamp::from_microsecond(micros).unwrap_or(Timestamp::UNIX_EPOCH)
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Write everything recorded since the last write. Nothing here may fail the application:
/// a write that doesn't work is noted in the log, sparingly, and dropped.
pub(crate) async fn flush(observe: &Observe) {
    let batch = observe.recorder.take();

    if batch.is_empty() || !observe.has_tables().await {
        return;
    }

    if let Err(error) = write(observe, &batch).await {
        // Recent figures get another chance with the next write. Older ones would grow
        // without end while a database stays away.
        let recent = minute_of(now_micros()) - 600;
        observe.recorder.give_back(
            batch
                .figures
                .into_iter()
                .filter(|((minute, _), _)| *minute >= recent)
                .collect(),
        );

        if !observe.has_tables_now().await {
            observe.forget_tables();
        }

        observe.warn(&format!(
            "laravel-observe could not write what it recorded: {}",
            brief(&error.to_string())
        ));
    }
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
        match db::default_connection() {
            Ok(connection) => connection
                .schema()
                .has_table("observe_rollups")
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

        for chunk in hashes.chunks(200) {
            let now = Timestamp::now();
            let rows: Vec<Values> = chunk
                .iter()
                .map(|hash| {
                    let operation = missing[hash];

                    Values::new()
                        .set("application", self.application())
                        .set("kind", operation.kind.as_str())
                        .set("hash", hash.as_str())
                        .set("name", operation.name.as_str())
                        .set("method", operation.method.clone())
                        .set("detail", operation.detail.clone())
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

async fn write(observe: &Observe, batch: &Batch) -> laravel::Result<()> {
    let operations: HashSet<&Operation> = batch
        .figures
        .keys()
        .map(|(_, operation)| operation)
        .chain(batch.entries.iter().map(|entry| &entry.operation))
        .collect();
    let ids = observe.operation_ids(operations).await?;

    write_figures(observe, &batch.figures, &ids).await?;
    let errors = write_errors(observe, &batch.errors, &ids).await?;
    write_entries(observe, &batch.entries, &ids, &errors).await?;
    write_logs(observe, &batch.logs).await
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

async fn write_figures(
    observe: &Observe,
    figures: &HashMap<(i64, Operation), Figures>,
    ids: &HashMap<String, i64>,
) -> laravel::Result<()> {
    let updates = rollup_updates();
    let rows: Vec<Values> = figures
        .iter()
        .filter_map(|((minute, operation), figures)| {
            let id = ids.get(&operation.hash())?;
            let sums = Sums {
                count: figures.count,
                failed: figures.failed,
                client_errors: figures.client_errors,
                duration: figures.duration_sum,
                breakdown: figures.breakdown,
                ranges: figures.ranges.map(u64::from),
            };

            Some(rollup_row(
                observe.application(),
                operation.kind.as_str(),
                *id,
                60,
                *minute,
                &sums,
            ))
        })
        .collect();

    for chunk in rows.chunks(100) {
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

/// Write the errors seen, and return the row of each group by its hash.
async fn write_errors(
    observe: &Observe,
    errors: &HashMap<String, ErrorSeen>,
    ids: &HashMap<String, i64>,
) -> laravel::Result<HashMap<String, i64>> {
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
                .set("type_name", clip(&seen.record.type_name, 255))
                .set("message", seen.record.message.as_str())
                .set(
                    "location",
                    seen.record
                        .location
                        .as_deref()
                        .map(|location| clip(location, 512)),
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

    db::table("observe_errors")
        .upsert(rows, ["application", "hash"], updates)
        .await?;

    let hashes: Vec<String> = errors.keys().cloned().collect();
    let these = || col("application").eq(observe.application()) & col("hash").is_in(hashes.clone());

    // An error that was marked as resolved and happens again is open again.
    db::table("observe_errors")
        .filter(these() & col("state").eq("resolved"))
        .update(
            Values::new()
                .set("state", "open")
                .set("resolved_at", None::<Timestamp>),
        )
        .await?;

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

    let found: Vec<(i64, String)> = db::table("observe_errors")
        .select(["id", "hash"])
        .filter(these())
        .get()
        .await?;

    Ok(found.into_iter().map(|(id, hash)| (hash, id)).collect())
}

fn clip(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

async fn write_entries(
    observe: &Observe,
    entries: &[Entry],
    ids: &HashMap<String, i64>,
    errors: &HashMap<String, i64>,
) -> laravel::Result<()> {
    let settings = &observe.recorder.settings;

    for chunk in entries.chunks(50) {
        let rows: Vec<Values> = chunk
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
                        .set("instance", clip(&settings.instance, 128))
                        .set(
                            "release",
                            settings.release.as_deref().map(|release| clip(release, 64)),
                        )
                        .set("kind", entry.operation.kind.as_str())
                        .set("operation_id", *operation)
                        .set("name", entry.operation.name.as_str())
                        .set("method", entry.operation.method.clone())
                        .set("path", entry.path.clone())
                        .set("status", entry.status.map(i64::from))
                        .set("failed", entry.failed)
                        .set("duration", signed(entry.duration))
                        .set("started_at", timestamp(entry.started_at))
                        .set(
                            "user_key",
                            entry.user.as_deref().map(|user| clip(user, 191)),
                        )
                        .set(
                            "error_id",
                            error.and_then(|error| errors.get(&error.hash).copied()),
                        )
                        .set("error", error.map(|error| error.message.clone()))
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
            .collect();

        db::table("observe_entries").insert(rows).await?;
    }

    for chunk in entries.chunks(20) {
        let rows: Vec<Values> = chunk
            .iter()
            .filter(|entry| ids.contains_key(&entry.operation.hash()))
            .map(|entry| {
                let detail = Detail {
                    attrs: entry.attrs.clone(),
                    spans: entry.spans.clone(),
                    dropped_spans: entry.dropped_spans,
                    logs: entry.logs.clone(),
                    errors: entry.errors.clone(),
                    breakdown: entry.breakdown,
                };

                Values::new()
                    .set("uid", entry.uid.as_str())
                    .set("application", settings.application.as_str())
                    .set(
                        "payload",
                        serde_json::to_string(&detail).unwrap_or_else(|_| "{}".to_owned()),
                    )
                    .set("started_at", timestamp(entry.started_at))
            })
            .collect();

        db::table("observe_entry_details").insert(rows).await?;
    }

    Ok(())
}

async fn write_logs(observe: &Observe, logs: &[PendingLog]) -> laravel::Result<()> {
    let settings = &observe.recorder.settings;

    for chunk in logs.chunks(200) {
        let rows: Vec<Values> = chunk
            .iter()
            .map(|pending| {
                let fields = (!pending.line.fields.is_empty())
                    .then(|| serde_json::to_string(&pending.line.fields).unwrap_or_default());

                Values::new()
                    .set("application", settings.application.as_str())
                    .set("instance", clip(&settings.instance, 128))
                    .set("entry_uid", pending.entry_uid.clone())
                    .set("level", i64::from(pending.line.level))
                    .set("target", clip(&pending.line.target, 191))
                    .set("message", pending.line.message.as_str())
                    .set("fields", fields)
                    .set("logged_at", timestamp(pending.line.time))
            })
            .collect();

        db::table("observe_logs").insert(rows).await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::brief;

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
