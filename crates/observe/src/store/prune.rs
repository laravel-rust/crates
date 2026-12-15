//! Clearing out what is too old, and folding minutes into hours.
//!
//! Single executions and log lines are kept for a few days. The figures behind the charts
//! are kept much longer, per minute for the last two days and per hour before that, so a
//! month of history stays small.

use std::collections::HashSet;

use laravel::db::{self, Values, col};
use laravel::time::Timestamp;

use super::Observe;
use super::read::{self, FINE_SECONDS};
use super::write::{edge_row, edge_updates, rollup_row, rollup_updates};
use crate::record::ids::now_micros;

/// How many rows one delete statement removes at most, so that no statement holds the
/// database for long.
const STEP: i64 = 5_000;

/// How many hours of figures one run folds at most.
const MAX_HOURS: usize = 240;

/// How long a process that started clearing keeps others from doing the same, in seconds.
const LEASE_SECONDS: i64 = 50 * 60;

/// What one run cleared out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Pruned {
    pub(crate) entries: u64,
    pub(crate) logs: u64,
    pub(crate) figures: u64,
    pub(crate) hours_folded: u64,
    pub(crate) errors: u64,
    pub(crate) operations: u64,
}

fn seconds(at: i64) -> Timestamp {
    Timestamp::from_second(at).unwrap_or(Timestamp::UNIX_EPOCH)
}

/// Try to become the one process that clears out old data for a while. Several servers and
/// workers share one database; folding the same hour twice would count it twice.
pub(crate) async fn lease(observe: &Observe, application: &str) -> laravel::Result<bool> {
    let name = format!("prune:{application}");
    let name = name.chars().take(64).collect::<String>();
    let now = now_micros() / 1_000_000;

    db::table("observe_state")
        .insert_or_ignore(Values::new().set("name", name.as_str()))
        .await?;

    let taken = db::table("observe_state")
        .filter(
            col("name").eq(name.as_str())
                & (col("expires_at").is_null() | col("expires_at").lt(seconds(now))),
        )
        .update(
            Values::new()
                .set(
                    "owner",
                    observe
                        .recorder
                        .settings
                        .instance
                        .chars()
                        .take(128)
                        .collect::<String>(),
                )
                .set("expires_at", seconds(now + LEASE_SECONDS)),
        )
        .await?;

    Ok(taken > 0)
}

/// Delete this application's rows of a table that are older than a moment, a step at a time.
async fn delete_older(
    table: &str,
    column: &str,
    application: &str,
    before: Timestamp,
) -> laravel::Result<u64> {
    let old = || col("application").eq(application) & col(column).lt(before);
    let first: Option<i64> = db::table(table).filter(old()).min("id").await?;
    let last: Option<i64> = db::table(table).filter(old()).max("id").await?;
    let (Some(mut from), Some(last)) = (first, last) else {
        return Ok(0);
    };
    let mut deleted = 0;

    while from <= last {
        let to = from + STEP - 1;
        deleted += db::table(table)
            .filter(old() & col("id").ge(from) & col("id").le(to))
            .delete()
            .await?;
        from = to + 1;
    }

    Ok(deleted)
}

/// Fold the per-minute figures that are older than two days into one row per hour.
async fn fold(application: &str, now: i64) -> laravel::Result<u64> {
    let until = (now - FINE_SECONDS).div_euclid(3_600) * 3_600;
    let oldest: Option<i64> = db::table("observe_rollups")
        .filter(col("application").eq(application) & col("period").eq(60) & col("bucket").lt(until))
        .min("bucket")
        .await?;
    let Some(oldest) = oldest else {
        return Ok(0);
    };

    let mut hour = oldest.div_euclid(3_600) * 3_600;
    let mut folded = 0;

    while hour < until && usize::try_from(folded).unwrap_or(usize::MAX) < MAX_HOURS {
        // Reading the minutes, adding the hour and removing the minutes happen together or
        // not at all: half of it would lose the hour or count it twice.
        let changed = db::transaction(async |_| {
            let minutes = read::minutes_of_hour(application, hour).await?;

            if minutes.is_empty() {
                return Ok(false);
            }

            let rows: Vec<Values> = minutes
                .iter()
                .map(|(operation, kind, sums)| {
                    rollup_row(application, kind, *operation, 3_600, hour, sums)
                })
                .collect();

            for chunk in super::write::portions(&rows, 64) {
                db::table("observe_rollups")
                    .upsert(
                        chunk.to_vec(),
                        ["operation_id", "period", "bucket"],
                        rollup_updates(),
                    )
                    .await?;
            }

            db::table("observe_rollups")
                .filter(
                    col("application").eq(application)
                        & col("period").eq(60)
                        & col("bucket").ge(hour)
                        & col("bucket").lt(hour + 3_600),
                )
                .delete()
                .await?;

            // What executions ran in that hour is folded the same way, with it.
            let edges: Vec<Values> = read::edge_minutes_of_hour(application, hour)
                .await?
                .iter()
                .map(|row| {
                    edge_row(
                        application,
                        (row.parent_id, row.child_id, &row.child_kind),
                        3_600,
                        hour,
                        &row.edge,
                    )
                })
                .collect();

            for chunk in super::write::portions(&edges, 128) {
                db::table("observe_edges")
                    .upsert(
                        chunk.to_vec(),
                        ["parent_id", "child_id", "period", "bucket"],
                        edge_updates(),
                    )
                    .await?;
            }

            db::table("observe_edges")
                .filter(
                    col("application").eq(application)
                        & col("period").eq(60)
                        & col("bucket").ge(hour)
                        & col("bucket").lt(hour + 3_600),
                )
                .delete()
                .await?;

            Ok(true)
        })
        .await?;

        folded += u64::from(changed);
        hour += 3_600;

        // Hours with nothing in them cost one query each; skip ahead to the next minute row.
        if !changed {
            let next: Option<i64> = db::table("observe_rollups")
                .filter(
                    col("application").eq(application)
                        & col("period").eq(60)
                        & col("bucket").ge(hour)
                        & col("bucket").lt(until),
                )
                .min("bucket")
                .await?;

            match next {
                Some(next) => hour = next.div_euclid(3_600) * 3_600,
                None => break,
            }
        }
    }

    Ok(folded)
}

/// Delete the operations that have no figures left: statements and routes that stopped
/// happening longer ago than the figures are kept.
async fn forget_operations(application: &str, created_before: Timestamp) -> laravel::Result<u64> {
    let mut after = 0;
    let mut removed = 0;

    loop {
        let ids: Vec<i64> = db::table("observe_operations")
            .filter(
                col("application").eq(application)
                    & col("id").gt(after)
                    & col("created_at").lt(created_before),
            )
            .order_by("id")
            .limit(500)
            .pluck("id")
            .await?;
        let Some(last) = ids.last().copied() else {
            break;
        };
        after = last;

        let used: HashSet<i64> = db::table("observe_rollups")
            .filter(col("operation_id").is_in(&ids))
            .distinct()
            .pluck::<i64>("operation_id")
            .await?
            .into_iter()
            .collect();
        let unused: Vec<i64> = ids.into_iter().filter(|id| !used.contains(id)).collect();

        if !unused.is_empty() {
            removed += db::table("observe_operations")
                .filter(col("id").is_in(&unused))
                .delete()
                .await?;
        }
    }

    Ok(removed)
}

/// How long a service has to be silent before a dashboard clears its old data for it, in
/// seconds. A service that records clears its own once an hour.
const ABANDONED: i64 = 2 * 3_600;

impl Pruned {
    fn add(&mut self, more: Self) {
        self.entries += more.entries;
        self.logs += more.logs;
        self.figures += more.figures;
        self.hours_folded += more.hours_folded;
        self.errors += more.errors;
        self.operations += more.operations;
    }
}

/// The services whose old data this application clears. One that records clears its own.
/// A dashboard that records nothing clears for the services it shows that no process
/// records for any more: a service that was renamed or taken away leaves nobody else to.
pub(crate) async fn cleared(observe: &Observe) -> laravel::Result<Vec<String>> {
    if observe.config.records() {
        return Ok(vec![observe.application().to_owned()]);
    }

    let now = now_micros() / 1_000_000;
    let mut names = Vec::new();

    for name in read::services().await? {
        if !observe.config.shows(&name) {
            continue;
        }

        // Only a process that stays clears out once an hour. A service that is heard from
        // through its commands alone has nobody to do it either.
        let heard: Option<Timestamp> = db::table("observe_instances")
            .filter(
                col("application").eq(name.as_str())
                    & (col("role").ne(super::instances::PASSING) | col("role").is_null()),
            )
            .max("seen_at")
            .await?;

        if heard.is_none_or(|at| at.as_second() < now - ABANDONED) {
            names.push(name);
        }
    }

    Ok(names)
}

/// Clear out what is too old of every service this application clears for.
pub(crate) async fn prune(observe: &Observe) -> laravel::Result<Pruned> {
    let mut pruned = Pruned::default();

    for service in cleared(observe).await? {
        pruned.add(prune_service(observe, &service).await?);
    }

    Ok(pruned)
}

/// Clear out everything of a service that is older than the settings say, and fold its old
/// minutes into hours.
pub(crate) async fn prune_service(observe: &Observe, application: &str) -> laravel::Result<Pruned> {
    let now = now_micros() / 1_000_000;
    let kept = seconds(now - i64::from(observe.config.kept_days()) * 86_400);
    let history = now - i64::from(observe.config.history_kept_days()) * 86_400;

    let entries = delete_older("observe_entries", "started_at", application, kept).await?;
    delete_older("observe_entry_details", "started_at", application, kept).await?;
    let logs = delete_older("observe_logs", "logged_at", application, kept).await?;

    let figures = db::table("observe_rollups")
        .filter(col("application").eq(application) & col("bucket").lt(history))
        .delete()
        .await?;
    db::table("observe_edges")
        .filter(col("application").eq(application) & col("bucket").lt(history))
        .delete()
        .await?;
    // What each process did per minute is kept as long as single executions are, and a
    // process that has not been heard from for that long is forgotten.
    let quiet_since = now - i64::from(observe.config.kept_days()) * 86_400;
    db::table("observe_instance_rollups")
        .filter(col("application").eq(application) & col("bucket").lt(quiet_since))
        .delete()
        .await?;
    db::table("observe_instances")
        .filter(col("application").eq(application) & col("seen_at").lt(kept))
        .delete()
        .await?;
    let hours_folded = fold(application, now).await?;
    let errors = db::table("observe_errors")
        .filter(col("application").eq(application) & col("last_seen_at").lt(seconds(history)))
        .delete()
        .await?;
    // Operations that only just appeared have no figures yet when a write is under way.
    let operations = forget_operations(application, seconds(now - 86_400)).await?;

    Ok(Pruned {
        entries,
        logs,
        figures,
        hours_folded,
        errors,
        operations,
    })
}
