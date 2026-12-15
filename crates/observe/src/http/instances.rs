//! The JSON about the processes that record, and about the services a dashboard shows.

use std::collections::BTreeMap;

use laravel::container::Inject;
use laravel::http::{Query, Request, Response};
use serde_json::{Value, json};

use super::api::{View, admit, answer, refuse, window_json};
use crate::record::ids::now_micros;
use crate::record::model::Kind;
use crate::store::instances::{self, Growth, InstanceRow, Total};
use crate::store::read::{self, Scope, Window};
use crate::store::write::PROCESS;
use crate::store::{Observe, SILENT_AFTER_SECONDS};

/// The kinds of work an instance's figures are listed for, and what each is called in the
/// answer.
const KINDS: [(Kind, &str); 4] = [
    (Kind::Request, "requests"),
    (Kind::Job, "jobs"),
    (Kind::Command, "commands"),
    (Kind::Schedule, "scheduled"),
];

fn ran(total: Option<&Total>) -> Value {
    let total = total.copied().unwrap_or_default();

    json!({
        "count": total.count,
        "failed": total.failed,
        "client": total.client_errors,
        "avg": total.duration_sum.checked_div(total.count),
    })
}

fn growth_json(growth: &Growth) -> Value {
    json!({
        "per_hour": growth.per_hour.round(),
        "from": growth.from.round(),
        "to": growth.to.round(),
        "over": growth.over,
        "hours_left": growth.hours_left.map(|hours| (hours * 10.0).round() / 10.0),
        "gain": (growth.to - growth.from) / growth.from.max(1.0),
    })
}

/// One instance as the dashboard lists it.
#[expect(clippy::cast_precision_loss)]
fn instance_json(
    row: &InstanceRow,
    window: &Window,
    now: i64,
    total: impl Fn(&str) -> Option<Total>,
    readings: &[(i64, u64)],
) -> Value {
    let seen = row.seen_at.as_millisecond();
    let used = total(PROCESS);
    // The processors the process kept busy, on average, over the minutes it was read in.
    let cores = used
        .filter(|used| used.minutes > 0)
        .map(|used| used.cpu as f64 / (used.minutes as f64 * 60_000_000.0));
    let limit = row.memory_limit.and_then(|limit| u64::try_from(limit).ok());
    let growth = instances::growth(readings, limit);
    let mut series: Vec<Option<u64>> = vec![None; window.slots().len()];

    for (second, bytes) in readings {
        if let Some(slot) = series.get_mut(window.slot_of(*second)) {
            *slot = Some(*bytes);
        }
    }

    let mut body = json!({
        "id": row.id,
        "instance": row.instance,
        "role": row.role,
        "cluster": row.cluster,
        "namespace": row.namespace,
        "pod": row.pod,
        "container": row.container,
        "node": row.node,
        "host": row.host,
        "pid": row.pid,
        "release": row.release,
        "environment": row.environment,
        "version": row.version,
        "started_at": row.started_at.as_millisecond(),
        "seen_at": seen,
        "up": now - seen <= SILENT_AFTER_SECONDS * 1_000,
        "cpus": row.cpus,
        "cpu_limit": row.cpu_limit,
        "memory_limit": row.memory_limit,
        "cpu": cores.map(|cores| (cores * 1_000.0).round() / 1_000.0),
        "memory": readings.last().map(|(_, bytes)| *bytes),
        "memory_max": used.map(|used| used.memory).filter(|bytes| *bytes > 0),
        "resident_max": used.map(|used| used.resident).filter(|bytes| *bytes > 0),
        "memory_series": series,
        "growth": growth.as_ref().map(growth_json),
    });

    for (kind, key) in KINDS {
        body[key] = ran(total(kind.as_str()).as_ref());
    }

    body
}

/// `GET {path}/api/instances`: the processes of a service that were alive in the window,
/// with where each runs, what it did and what it used.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn instances(
    observe: Inject<Observe>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let window = view.window();
    let now = now_micros() / 1_000;
    let rows = instances::alive(&service, &window).await?;
    let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
    let totals = instances::totals(&ids, &window).await?;
    let memory = instances::memory(&ids, &window).await?;
    let listed: Vec<Value> = rows
        .iter()
        .map(|row| {
            instance_json(
                row,
                &window,
                now,
                |kind| totals.get(&(row.id, kind.to_owned())).copied(),
                memory.get(&row.id).map_or(&[][..], Vec::as_slice),
            )
        })
        .collect();
    let count = |test: fn(&Value) -> bool| listed.iter().filter(|row| test(row)).count();

    let mut body = window_json(&window);
    super::api::merge(
        &mut body,
        json!({
            "service": service,
            "t": window.slots(),
            "summary": {
                "instances": listed.len(),
                "up": count(|row| row["up"] == true),
                "growing": count(|row| !row["growth"].is_null()),
            },
            "rows": listed,
        }),
    );

    Ok(answer(body))
}

/// `GET {path}/api/services`: every service this dashboard shows, with how it did in the
/// window and how many of its processes are alive.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn services(
    observe: Inject<Observe>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    if let Some(stopped) = refuse(&observe, request).await? {
        return Ok(stopped);
    }

    let window = view.window();
    let now = now_micros() / 1_000;
    let mut names: Vec<String> = read::services()
        .await?
        .into_iter()
        .filter(|name| observe.config.shows(name))
        .collect();

    // An application that records is a service of its own dashboard before it has recorded
    // anything.
    if observe.config.records() && !names.iter().any(|name| name == observe.application()) {
        names.push(observe.application().to_owned());
        names.sort_by_key(|name| name.to_lowercase());
    }

    let mut rows = Vec::with_capacity(names.len());

    for name in &names {
        let scope = |kind| Scope {
            application: name,
            kind,
            operation: None,
        };
        let requests = read::totals(&scope(Kind::Request), &window).await?;
        let jobs = read::totals(&scope(Kind::Job), &window).await?;
        let alive = instances::alive(name, &window).await?;
        let up = alive
            .iter()
            .filter(|row| now - row.seen_at.as_millisecond() <= SILENT_AFTER_SECONDS * 1_000)
            .count();
        let (open, _) = read::open_errors(name, &window).await?;

        rows.push(json!({
            "name": name,
            "own": observe.owns(name),
            "instances": alive.len(),
            "up": up,
            "seen_at": alive.iter().map(|row| row.seen_at.as_millisecond()).max(),
            "requests": {
                "count": requests.count,
                "failed": requests.failed,
                "client": requests.client_errors,
                "avg": requests.average(),
                "p95": requests.percentile(0.95),
            },
            "jobs": { "count": jobs.count, "failed": jobs.failed },
            "errors": open,
        }));
    }

    let (calls, sampled) = calls(&names, &window).await?;

    let mut body = window_json(&window);
    super::api::merge(
        &mut body,
        json!({ "rows": rows, "calls": calls, "calls_sampled": sampled }),
    );

    Ok(answer(body))
}

/// How many handed-over requests and jobs the map of services is drawn from at most.
const CALLS_READ: u64 = 5_000;

/// Which service hands work to which: the requests one makes to another, and the jobs one
/// dispatches for another to run. They are found among the executions that were kept, by
/// the execution each says it came from, so a pair shows once both ends of a call were kept.
/// The answer says whether there were more than were read.
async fn calls(names: &[String], window: &Window) -> laravel::Result<(Vec<Value>, bool)> {
    #[derive(Default)]
    struct Pair {
        count: u64,
        failed: u64,
        duration: u64,
    }

    let handed = read::handed(names, window, CALLS_READ + 1).await?;
    let sampled = handed.len() > usize::try_from(CALLS_READ).unwrap_or(usize::MAX);
    let mut parents: Vec<String> = handed
        .iter()
        .filter_map(|row| row.parent_uid.clone())
        .collect();
    parents.sort_unstable();
    parents.dedup();

    let owners = read::owners(&parents).await?;
    let mut pairs: BTreeMap<(String, String, String), Pair> = BTreeMap::new();

    for row in handed
        .iter()
        .take(usize::try_from(CALLS_READ).unwrap_or(usize::MAX))
    {
        let Some(from) = row.parent_uid.as_ref().and_then(|uid| owners.get(uid)) else {
            continue;
        };

        // What a service hands to itself is its own business, and is on its own pages.
        if *from == row.application || !names.contains(from) {
            continue;
        }

        let pair = pairs
            .entry((from.clone(), row.application.clone(), row.kind.clone()))
            .or_default();
        pair.count += 1;
        pair.failed += u64::from(row.failed);
        pair.duration += u64::try_from(row.duration).unwrap_or(0);
    }

    let calls = pairs
        .into_iter()
        .map(|((from, to, kind), pair)| {
            json!({
                "from": from,
                "to": to,
                "kind": kind,
                "count": pair.count,
                "failed": pair.failed,
                "avg": pair.duration.checked_div(pair.count),
            })
        })
        .collect();

    Ok((calls, sampled))
}
