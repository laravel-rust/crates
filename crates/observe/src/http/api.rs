//! The JSON the dashboard reads.

use std::cmp::Ordering;

use laravel::container::Inject;
use laravel::http::{Json, Query, Request, Response};
use laravel::routing::Params;
use serde_json::{Map, Value, json};

use super::gate;
use super::search::{ErrorRecord, LogRecord, OperationRecord, refused};
use crate::kql::schema::{ERRORS, EXECUTIONS, LOGS, OPERATIONS};
use crate::kql::{self, Dialect, KqlError, Plan, Schema};
use crate::record::histogram::{BOUNDS, RANGES, range_of};
use crate::record::ids::now_micros;
use crate::record::model::{Breakdown, Kind, SpanRecord};
use crate::store::Observe;
use crate::store::instances;
use crate::store::read::{
    self, EntryFilter, EntryRow, ErrorRow, LogFilter, OperationRow, Order, Scope, Series, Sums,
    Window,
};

/// How many operations a page of the list shows unless it is asked for more, and how many
/// it shows at most.
const PER_PAGE: usize = 50;
const PER_PAGE_MOST: usize = 500;

/// How many executions a list shows unless it is asked for more, how many it shows at
/// most, and how far down a list goes.
const ENTRIES_SHOWN: u64 = 50;
const ENTRIES_MOST: u64 = 500;
const ENTRIES_REACH: u64 = 5_000;

/// How many executions of one trace are listed with an execution.
const TRACE_MOST: u64 = 200;

/// How many log lines a list shows at a time.
const LINES_SHOWN: usize = 200;

/// How many lines a search of the logs looks through for a chart: the lines the database
/// found for it, and the lines that have to be matched one by one.
const LINES_CHARTED: u64 = 20_000;
const LINES_MATCHED: u64 = 4_000;
const LINES_PAGE: u64 = 500;

/// How many error groups a search looks through.
const ERRORS_SEARCHED: u64 = 1_000;
const ERRORS_SHOWN: usize = 200;

/// How many characters of a filter are used. Nothing that is looked for is longer, and a
/// search term is matched against every row of the window.
const SEARCH_LIMIT: usize = 200;

/// What a view of the dashboard asks for. Every part is optional.
#[laravel::query]
pub struct View {
    /// The service the view is about, when the dashboard shows more than its own
    /// application.
    pub(super) service: Option<String>,
    range: Option<String>,
    from: Option<i64>,
    to: Option<i64>,
    /// A search, in Kibana Query Language.
    q: Option<String>,
    /// The reader's time zone, in minutes east of UTC, for dates a search writes without one.
    tz: Option<i32>,
    /// How many rows of a list to pass over, for the rows after the first ones.
    offset: Option<u64>,
    /// How many rows of a list to show, when more than the usual number are wanted.
    limit: Option<u64>,
    /// Whether to count every row a list could show.
    total: Option<bool>,
    kind: Option<String>,
    sort: Option<String>,
    dir: Option<String>,
    search: Option<String>,
    page: Option<usize>,
    operation: Option<i64>,
    order: Option<String>,
    state: Option<String>,
    level: Option<String>,
    before: Option<i64>,
    entry: Option<String>,
    error: Option<i64>,
    trace: Option<String>,
    user: Option<String>,
    failed: Option<bool>,
    min: Option<i64>,
}

fn now() -> i64 {
    now_micros() / 1_000
}

impl View {
    pub(super) fn window(&self) -> Window {
        Window::resolve(self.range.as_deref(), self.from, self.to, now())
    }

    fn search(&self) -> Option<String> {
        plain(self.search.as_deref())
    }

    /// What the view searches a list for: its query, checked against the list's fields.
    /// A link from before the lists took queries carries plain text instead, which is
    /// looked for as it is.
    pub(super) fn plan(&self, schema: &'static Schema) -> Result<Option<Plan>, KqlError> {
        // No zone is further from UTC than fourteen hours.
        let context = kql::Context {
            now: now(),
            offset_minutes: self.tz.unwrap_or(0).clamp(-14 * 60, 14 * 60),
        };

        match kql::compile(self.q.as_deref(), schema, context)? {
            Some(plan) => Ok(Some(plan)),
            None => Ok(self.search().map(|text| Plan::phrase(&text, schema))),
        }
    }
}

/// A filter as it may go to the database: without the NUL characters PostgreSQL refuses,
/// without the space around it, and no longer than anything it could match. `None` when
/// nothing is left of it.
fn plain(text: Option<&str>) -> Option<String> {
    let text: String = text?
        .chars()
        .filter(|character| *character != '\0')
        .collect();
    let text: String = text.trim().chars().take(SEARCH_LIMIT).collect();

    (!text.is_empty()).then_some(text)
}

/// What a filter on text found. Text that the tables cannot hold is in none of their rows:
/// MySQL and MariaDB answer a comparison with it by an error, when a table is in an older
/// character set than the text (1267), and that error means nothing was found.
fn found<T: Default>(result: laravel::Result<T>, filtered: bool) -> laravel::Result<T> {
    match result {
        Err(error) if filtered && error.to_string().contains("Illegal mix of collations") => {
            Ok(T::default())
        }
        other => other,
    }
}

/// Whether text has the shape of an execution's identifier. One that hasn't names nothing,
/// and need not be looked for.
pub(super) fn is_uid(text: &str) -> bool {
    text.len() == 26 && text.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

pub(super) fn answer(value: Value) -> Response {
    Response::new(Json(value))
}

pub(super) fn problem(status: u16, message: &str) -> Response {
    Response::new(Json(json!({ "message": message }))).with_status(status)
}

/// A problem the dashboard knows by name, to say more about it than its message does.
fn named_problem(status: u16, message: &str, code: &str) -> Response {
    Response::new(Json(json!({ "message": message, "code": code }))).with_status(status)
}

/// Stop a request that may not see the dashboard, or that comes before the tables exist.
pub(super) async fn refuse(
    observe: &Observe,
    request: Request,
) -> laravel::Result<Option<Response>> {
    if !gate::admits(observe, request).await? {
        return Ok(Some(gate::refused()));
    }

    if !observe.has_tables().await {
        if let Some(reason) = observe.unconnected() {
            return Ok(Some(problem(
                503,
                &format!("The dashboard has no database to read from: {reason}."),
            )));
        }

        return Ok(Some(problem(
            503,
            if observe.config.store().is_some() {
                "The dashboard's tables are missing, or older than this version of laravel-observe. Run the `observe:migrate` command, then reload this page."
            } else {
                "The dashboard's tables are missing, or older than this version of laravel-observe. Run your application's `migrate` command, then reload this page."
            },
        )));
    }

    Ok(None)
}

/// Stop a request as [`refuse`] does, and say which service the others are about: the one
/// they name, when this dashboard shows it, or the application's own.
pub(super) async fn admit(
    observe: &Observe,
    request: Request,
    asked: Option<&str>,
) -> laravel::Result<Result<String, Response>> {
    if let Some(stopped) = refuse(observe, request).await? {
        return Ok(Err(stopped));
    }

    Ok(service_of(observe, asked).await)
}

/// The service a request is about. One that is named has to be among those the dashboard
/// shows. With none named it is the application itself, or for a dashboard that records
/// nothing the first service there is.
pub(super) async fn service_of(observe: &Observe, asked: Option<&str>) -> Result<String, Response> {
    match plain(asked) {
        Some(name) if observe.config.shows(&name) => Ok(name),
        Some(_) => Err(named_problem(
            404,
            "This dashboard doesn't show a service of that name.",
            "unknown-service",
        )),
        None if observe.config.records() => Ok(observe.application().to_owned()),
        None => match read::services().await {
            Ok(services) => services
                .into_iter()
                .find(|name| observe.config.shows(name))
                .ok_or_else(|| {
                    named_problem(404, "No service has recorded anything yet.", "no-service")
                }),
            Err(_) => Err(problem(503, "The list of services could not be read.")),
        },
    }
}

pub(super) fn merge(into: &mut Value, more: Value) {
    if let (Value::Object(into), Value::Object(more)) = (into, more) {
        into.extend(more);
    }
}

pub(super) fn window_json(window: &Window) -> Value {
    json!({ "from": window.from, "to": window.to, "slot": window.slot })
}

fn totals_json(sums: &Sums, longest: Option<u64>) -> Value {
    // The slowest execution that was kept is a real duration, where a percentile is read
    // from ranges. When it lies in the slowest range that has anything in it, no estimate
    // read from that range goes past it: a median is never shown above the slowest.
    let ceiling = longest.filter(|max| sums.top_range() == Some(range_of(*max)));
    let estimate = |share| {
        sums.percentile(share)
            .map(|value| ceiling.map_or(value, |max| value.min(max)))
    };

    json!({
        "count": sums.count,
        "failed": sums.failed,
        "client": sums.client_errors,
        "sum": sums.duration,
        "avg": sums.average(),
        "p50": estimate(0.5),
        "p95": estimate(0.95),
        "max": longest.or_else(|| sums.longest()),
        "own": sums.own,
        "busy": sums.busy,
        "stalls": sums.stalls,
    })
}

fn series_json(window: &Window, series: &Series) -> Value {
    let each =
        |value: fn(&Sums) -> Value| -> Vec<Value> { series.slots.iter().map(value).collect() };

    json!({
        "t": window.slots(),
        "ok": each(|slot| json!(slot.count.saturating_sub(slot.failed).saturating_sub(slot.client_errors))),
        "client": each(|slot| json!(slot.client_errors)),
        "failed": each(|slot| json!(slot.failed)),
        "p50": each(|slot| json!(slot.percentile(0.5))),
        "p95": each(|slot| json!(slot.percentile(0.95))),
    })
}

/// Where the time of some executions went. What no span accounts for is the handler's
/// and the framework's own.
fn time_json(sums: &Sums) -> Value {
    let Breakdown {
        query,
        outgoing,
        cache,
        mail,
        spans,
    } = sums.breakdown;
    let accounted = query + outgoing + cache + mail + spans;

    json!([
        { "kind": "other", "total": sums.duration.saturating_sub(accounted) },
        { "kind": "span", "total": spans },
        { "kind": "query", "total": query },
        { "kind": "outgoing", "total": outgoing },
        { "kind": "cache", "total": cache },
        { "kind": "mail", "total": mail },
    ])
}

fn operation_json(operation: &OperationRow) -> Value {
    json!({ "id": operation.id, "kind": operation.kind, "name": operation.name, "method": operation.method, "detail": operation.detail })
}

fn entry_json(row: &EntryRow) -> Value {
    json!({
        "id": row.uid,
        "service": row.application,
        "trace_id": row.trace_id,
        "parent": row.parent_uid,
        "kind": row.kind,
        "operation_id": row.operation_id,
        "name": row.name,
        "method": row.method,
        "path": row.path,
        "status": row.status,
        "failed": row.failed,
        "duration": row.duration,
        "started_at": row.started_at.as_millisecond(),
        "user": row.user_key,
        "error": row.error,
        "spans": row.span_count,
        "logs": row.log_count,
    })
}

fn level_name(level: i64) -> &'static str {
    match level {
        1 => "ERROR",
        2 => "WARN",
        3 => "INFO",
        4 => "DEBUG",
        _ => "TRACE",
    }
}

fn level_number(name: &str) -> Option<i64> {
    match name.to_ascii_lowercase().as_str() {
        "error" => Some(1),
        "warn" | "warning" => Some(2),
        "info" => Some(3),
        "debug" => Some(4),
        "trace" => Some(5),
        _ => None,
    }
}

/// `GET {path}/api/meta`: what has been recorded so far.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn meta(
    observe: Inject<Observe>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    if let Some(stopped) = refuse(&observe, request).await? {
        return Ok(stopped);
    }

    // What the dashboard may show besides the application's own data, when it shows more.
    let services: Vec<String> = if observe.config.shows_others() {
        read::services()
            .await?
            .into_iter()
            .filter(|name| observe.config.shows(name))
            .collect()
    } else {
        Vec::new()
    };
    // A dashboard that nothing has recorded for yet has no service to speak of. It says so
    // itself: the answer is still the answer.
    let service = service_of(&observe, view.service.as_deref()).await.ok();
    let (kinds, first) = match &service {
        Some(service) => read::recorded(service).await?,
        None => (Vec::new(), None),
    };

    Ok(answer(json!({
        "app": service,
        "services": services,
        "now": now(),
        "kinds": kinds,
        "since": first.map(|second| second * 1_000),
        "keep_days": observe.config.kept_days(),
        "history_days": observe.config.history_kept_days(),
    })))
}

/// `GET {path}/api/tape`: recent activity around the window, for the strip above every page.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn tape(
    observe: Inject<Observe>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let window = view.window();
    let around = window.tape(now());
    let scope = |kind| Scope {
        application: service.as_str(),
        kind,
        operation: None,
    };
    let mut noun = "request";
    let mut series = read::series(&scope(Kind::Request), &around).await?;

    // An application that only runs jobs still has a pulse.
    if series.totals.count == 0 {
        let jobs = read::series(&scope(Kind::Job), &around).await?;

        if jobs.totals.count > 0 {
            noun = "job run";
            series = jobs;
        }
    }

    let mut body = window_json(&around);
    merge(
        &mut body,
        json!({
            "t": around.slots(),
            "count": series.slots.iter().map(|slot| slot.count).collect::<Vec<_>>(),
            "failed": series.slots.iter().map(|slot| slot.failed).collect::<Vec<_>>(),
            "window": { "from": window.from, "to": window.to },
            "noun": noun,
        }),
    );

    Ok(answer(body))
}

fn row_json(operation: &OperationRow, sums: &Sums, last_second: i64) -> Value {
    json!({
        "id": operation.id,
        "kind": operation.kind,
        "name": operation.name,
        "method": operation.method,
        "detail": operation.detail,
        "count": sums.count,
        "failed": sums.failed,
        "client": sums.client_errors,
        "avg": sums.average(),
        "p50": sums.percentile(0.5),
        "p95": sums.percentile(0.95),
        "max": sums.longest(),
        "total": sums.duration,
        "last_seen": last_second * 1_000 + 59_999,
    })
}

/// `GET {path}/api/overview`: how the application is doing in the window.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn overview(
    observe: Inject<Observe>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let application = service.as_str();
    let window = view.window();
    let requests = Scope {
        application,
        kind: Kind::Request,
        operation: None,
    };
    let series = read::series(&requests, &window).await?;
    let previous = read::totals(&requests, &window.before()).await?;
    let jobs = read::totals(
        &Scope {
            application,
            kind: Kind::Job,
            operation: None,
        },
        &window,
    )
    .await?;
    let longest = read::longest_entry(application, &window, Kind::Request, None).await?;
    let (open, fresh) = read::open_errors(application, &window).await?;

    // The routes that stand out: the slowest and the busiest.
    let routes = read::by_operation(&requests, &window).await?;
    let mut slowest: Vec<&(i64, Sums, i64)> = routes.iter().collect();
    slowest.sort_by_key(|(_, sums, _)| std::cmp::Reverse(sums.percentile(0.95)));
    slowest.truncate(5);
    let mut busiest: Vec<&(i64, Sums, i64)> = routes.iter().collect();
    busiest.sort_by_key(|(_, sums, _)| std::cmp::Reverse(sums.count));
    busiest.truncate(5);

    let ids: Vec<i64> = slowest
        .iter()
        .chain(&busiest)
        .map(|(id, _, _)| *id)
        .collect();
    let names = read::operations(application, &ids).await?;
    let rows = |list: &[&(i64, Sums, i64)]| -> Vec<Value> {
        list.iter()
            .filter_map(|(id, sums, last)| {
                names
                    .get(id)
                    .map(|operation| row_json(operation, sums, *last))
            })
            .collect()
    };

    let latest: Vec<Value> = read::errors(application, Some("open"), 5)
        .await?
        .iter()
        .map(|error| {
            json!({
                "id": error.id,
                "type": error.type_name,
                "message": error.message,
                "count": error.occurrences,
                "last_seen": error.last_seen_at.as_millisecond(),
                "state": error.state,
            })
        })
        .collect();

    let mut body = window_json(&window);
    merge(
        &mut body,
        json!({
            "requests": {
                "totals": totals_json(&series.totals, longest),
                "previous": totals_json(&previous, None),
                "series": series_json(&window, &series),
            },
            "jobs": { "totals": totals_json(&jobs, None) },
            "errors": { "open": open, "fresh": fresh },
            "slowest": rows(&slowest),
            "busiest": rows(&busiest),
            "time": time_json(&series.totals),
            "latest_errors": latest,
        }),
    );

    Ok(answer(body))
}

#[expect(clippy::cast_precision_loss)]
fn compare(
    sort: &str,
    left: &(i64, Sums, i64),
    right: &(i64, Sums, i64),
    names: &std::collections::HashMap<i64, OperationRow>,
) -> Ordering {
    let share = |sums: &Sums| {
        if sums.count == 0 {
            0.0
        } else {
            sums.failed as f64 / sums.count as f64
        }
    };

    match sort {
        "name" => names
            .get(&left.0)
            .map(|row| &row.name)
            .cmp(&names.get(&right.0).map(|row| &row.name)),
        "count" => left.1.count.cmp(&right.1.count),
        "failure" => share(&left.1).total_cmp(&share(&right.1)),
        "p50" => left.1.percentile(0.5).cmp(&right.1.percentile(0.5)),
        "p95" => left.1.percentile(0.95).cmp(&right.1.percentile(0.95)),
        "last_seen" => left.2.cmp(&right.2),
        _ => left.1.duration.cmp(&right.1.duration),
    }
}

/// `GET {path}/api/operations`: one kind of work, listed by operation.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn operations(
    observe: Inject<Observe>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let Some(kind) = view.kind.as_deref().and_then(Kind::parse) else {
        return Ok(problem(422, "Name the kind of work to list."));
    };

    let application = service.as_str();
    let window = view.window();
    let scope = Scope {
        application,
        kind,
        operation: None,
    };
    let plan = match view.plan(&OPERATIONS) {
        Ok(plan) => plan,
        Err(error) => return Ok(refused(&error)),
    };
    let mut summary = read::series(&scope, &window).await?;
    let mut rows = read::by_operation(&scope, &window).await?;
    let mut names = std::collections::HashMap::new();

    // A search reads every operation's name, and the figures above the list become those
    // of the operations it finds.
    if let Some(plan) = &plan {
        let all: Vec<i64> = rows.iter().map(|(id, _, _)| *id).collect();
        names = found(read::operations_by_id(application, &all).await, true)?;
        rows.retain(|(id, sums, last)| {
            names.get(id).is_some_and(|row| {
                plan.matches(&OperationRecord {
                    row,
                    sums,
                    last: *last,
                })
            })
        });

        let matching: Vec<i64> = rows.iter().map(|(id, _, _)| *id).collect();
        summary = read::series_of(&scope, &window, &matching).await?;
    }

    // Sorting by name needs every name; the other orders only need the page's.
    let sort = view.sort.as_deref().unwrap_or("total");

    if sort == "name" && plan.is_none() {
        let all: Vec<i64> = rows.iter().map(|(id, _, _)| *id).collect();
        names = read::operations_by_id(application, &all).await?;
    }

    rows.sort_by(|left, right| {
        let ordering = compare(sort, left, right, &names).then(left.0.cmp(&right.0));

        if view.dir.as_deref() == Some("asc") {
            ordering
        } else {
            ordering.reverse()
        }
    });

    let total = rows.len();
    let page = view.page.unwrap_or(1).max(1);
    let per = view.limit.map_or(PER_PAGE, |limit| {
        usize::try_from(limit)
            .unwrap_or(PER_PAGE_MOST)
            .clamp(1, PER_PAGE_MOST)
    });
    let shown: Vec<(i64, Sums, i64)> = rows
        .into_iter()
        .skip((page - 1).saturating_mul(per))
        .take(per)
        .collect();
    let ids: Vec<i64> = shown.iter().map(|(id, _, _)| *id).collect();

    if sort != "name" && plan.is_none() {
        names = read::operations(application, &ids).await?;
    }

    let mut sparks = read::counts(&scope, &window, &ids).await?;
    let listed: Vec<Value> = shown
        .iter()
        .filter_map(|(id, sums, last)| {
            let mut row = row_json(names.get(id)?, sums, *last);
            merge(
                &mut row,
                json!({ "spark": sparks.remove(id).unwrap_or_default() }),
            );
            Some(row)
        })
        .collect();

    let mut body = window_json(&window);
    merge(
        &mut body,
        json!({
            "kind": kind.as_str(),
            "summary": { "totals": totals_json(&summary.totals, None), "series": series_json(&window, &summary) },
            "total": total,
            "page": page,
            "per": per,
            "searched": plan.is_some(),
            "rows": listed,
        }),
    );

    Ok(answer(body))
}

/// `GET {path}/api/operations/{operation}`: one operation.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn operation(
    observe: Inject<Observe>,
    Params(id): Params<i64>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let application = service.as_str();
    let Some(row) = read::operation(application, id).await? else {
        return Ok(problem(
            404,
            "This operation was not found. It may be older than the figures that are kept.",
        ));
    };
    let Some(kind) = Kind::parse(&row.kind) else {
        return Ok(problem(404, "This operation was not found."));
    };

    let window = view.window();
    let scope = Scope {
        application,
        kind,
        operation: Some(id),
    };
    let series = read::series(&scope, &window).await?;
    let previous = read::totals(&scope, &window.before()).await?;
    let longest = if kind.is_execution() {
        read::longest_entry(application, &window, kind, Some(id)).await?
    } else {
        None
    };

    // The open-ended range gets a bound to be drawn with: twice the one before it.
    let distribution: Vec<Value> = (0..RANGES)
        .map(|range| {
            json!([
                if range == RANGES - 1 {
                    BOUNDS[range - 1] * 2
                } else {
                    BOUNDS[range]
                },
                series.totals.ranges[range]
            ])
        })
        .collect();

    let mut body = window_json(&window);
    merge(
        &mut body,
        json!({
            "operation": operation_json(&row),
            "totals": totals_json(&series.totals, longest),
            "previous": totals_json(&previous, None),
            "series": series_json(&window, &series),
            "distribution": distribution,
            "time": if kind.is_execution() { time_json(&series.totals) } else { json!([]) },
            "blocking_ms": observe.config.blocking_ms,
        }),
    );
    merge(
        &mut body,
        super::findings::relations(&observe, service.as_str(), &row, kind, &window).await?,
    );

    Ok(answer(body))
}

/// `GET {path}/api/entries`: single executions.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn entries(
    observe: Inject<Observe>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let plan = match view.plan(&EXECUTIONS) {
        Ok(plan) => super::search::settled(plan, service.as_str()).await?,
        Err(error) => return Ok(refused(&error)),
    };
    let order = view.order.as_deref().unwrap_or("latest");
    let filter = EntryFilter {
        kind: view.kind.as_deref().and_then(Kind::parse),
        operation: view.operation,
        error: view.error,
        trace: plain(view.trace.as_deref()),
        user: plain(view.user.as_deref()),
        failed: order == "failed" || view.failed == Some(true),
        longer_than: view.min.filter(|minimum| *minimum > 0),
        // Every field of an execution is a column, so the database answers the search whole.
        matching: plan
            .as_ref()
            .map(|plan| plan.to_sql(Dialect::current()).condition),
    };
    // A trace or an execution that is asked for by its whole name is looked up whenever
    // it ran, not only inside the window: who pastes one from a log line or a bug report
    // rarely knows which hour it was.
    let anytime = filter.trace.is_some()
        || plan
            .as_ref()
            .is_some_and(|plan| plan.pins("trace") || plan.pins("id"));
    let window = (!anytime).then(|| view.window());
    let order = if order == "slowest" {
        Order::Slowest
    } else {
        Order::Latest
    };
    let filtered = plan.is_some() || filter.user.is_some() || filter.trace.is_some();
    let application = service.as_str();
    let offset = view.offset.unwrap_or(0).min(ENTRIES_REACH);
    let limit = view
        .limit
        .map_or(ENTRIES_SHOWN, |limit| limit.clamp(1, ENTRIES_MOST));
    // One row more than is shown says whether there are more.
    let mut rows = found(
        read::entries(
            application,
            window.as_ref(),
            &filter,
            order,
            limit + 1,
            offset,
        )
        .await,
        filtered,
    )?;
    let shown = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = rows.len() > shown && offset < ENTRIES_REACH;
    rows.truncate(shown);

    let total = if view.total == Some(true) {
        Some(found(
            read::count_entries(application, window.as_ref(), &filter).await,
            filtered,
        )?)
    } else {
        None
    };

    Ok(answer(json!({
        "rows": rows.iter().map(entry_json).collect::<Vec<_>>(),
        "more": more,
        "total": total,
        "searched": plan.is_some(),
        "anytime": anytime,
    })))
}

/// An execution's spans with the execution itself at their head, so that they are one tree.
/// `own_stall` says whether the execution's longest stretch on a thread was its own: it is
/// only known to be when no span under it had a longer one.
pub(super) fn spans_of(row: &EntryRow, spans: Vec<SpanRecord>, own_stall: bool) -> Vec<SpanRecord> {
    let mut all = vec![SpanRecord {
        id: 0,
        parent: None,
        kind: Kind::parse(&row.kind).unwrap_or(Kind::Span),
        name: row.name.clone(),
        start: 0,
        duration: u64::try_from(row.duration).unwrap_or(0),
        failed: row.failed,
        busy: u64::try_from(row.busy).unwrap_or(0),
        stall: if own_stall {
            u64::try_from(row.stall).unwrap_or(0)
        } else {
            0
        },
        attrs: Map::new(),
    }];
    all.extend(spans);

    all
}

/// `GET {path}/api/entries/{entry}`: one execution with what it did.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn entry(
    observe: Inject<Observe>,
    Params(uid): Params<String>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let application = service.as_str();
    let found = if is_uid(&uid) {
        read::entry(application, &uid).await?
    } else {
        None
    };
    let Some((row, detail)) = found else {
        return Ok(problem(
            404,
            "This execution was not found. Single executions are kept for a limited time.",
        ));
    };

    // What is usual for this operation, to judge this one execution against.
    let day = Window::resolve(Some("24h"), None, None, now());
    let usual = match Kind::parse(&row.kind) {
        Some(kind) => {
            read::totals(
                &Scope {
                    application,
                    kind,
                    operation: Some(row.operation_id),
                },
                &day,
            )
            .await?
        }
        None => Sums::default(),
    };

    let error = match (row.error_id, detail.errors.last()) {
        (Some(id), Some(error)) => {
            json!({ "id": id, "type": error.type_name, "message": error.message, "location": error.location, "causes": error.causes })
        }
        _ => Value::Null,
    };

    let spans = spans_of(&row, detail.spans, detail.stall_span.is_none());

    let logs: Vec<Value> = detail
        .logs
        .iter()
        .map(|line| {
            json!({
                "offset": line.offset,
                "level": level_name(i64::from(line.level)),
                "target": line.target,
                "message": line.message,
                "fields": line.fields,
                "span": line.span.unwrap_or(0),
            })
        })
        .collect();

    // Everything else on the same trace: what started this, and what this started, in this
    // service and in every other one this dashboard shows. A trace is the same trace in
    // every service it passed through.
    let on_trace = read::trace(&row.trace_id, TRACE_MOST + 1).await?;
    let cut = on_trace.len() > usize::try_from(TRACE_MOST).unwrap_or(usize::MAX);
    let related: Vec<Value> = on_trace
        .iter()
        .take(usize::try_from(TRACE_MOST).unwrap_or(usize::MAX))
        .filter(|other| {
            other.uid != row.uid
                && (other.application == row.application
                    || observe.config.shows(&other.application))
        })
        .map(entry_json)
        .collect();

    // Where the process that ran it runs, when the process said.
    let place = match &row.instance {
        Some(instance) => instances::named(application, instance).await?.map(|at| {
            json!({
                "role": at.role,
                "cluster": at.cluster,
                "namespace": at.namespace,
                "pod": at.pod,
                "container": at.container,
                "node": at.node,
            })
        }),
        None => None,
    };

    let mut body = entry_json(&row);
    merge(
        &mut body,
        json!({
            "instance": row.instance,
            "place": place,
            "release": row.release,
            "typical": { "p50": usual.percentile(0.5), "p95": usual.percentile(0.95), "count": usual.count },
            "error": error,
            "attrs": detail.attrs,
            "spans": spans,
            "busy": row.busy,
            "stall": row.stall,
            "stall_span": detail.stall_span,
            "blocking_ms": observe.config.blocking_ms,
            "dropped_spans": detail.dropped_spans,
            "logs": logs,
            "related": related,
            "related_cut": cut,
        }),
    );

    Ok(answer(body))
}

fn error_json(error: &ErrorRow) -> Value {
    json!({
        "id": error.id,
        "type": error.type_name,
        "message": error.message,
        "location": error.location,
        "state": error.state,
        "total": error.occurrences,
        "first_seen": error.first_seen_at.as_millisecond(),
        "last_seen": error.last_seen_at.as_millisecond(),
        "first_release": error.first_release,
        "last_release": error.last_release,
        "last_entry": error.last_entry_uid,
    })
}

/// `GET {path}/api/errors`: errors, grouped.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn errors(
    observe: Inject<Observe>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let application = service.as_str();
    let window = view.window();
    let scope = Scope {
        application,
        kind: Kind::Error,
        operation: None,
    };
    let plan = match view.plan(&ERRORS) {
        Ok(plan) => plan,
        Err(error) => return Ok(refused(&error)),
    };
    // A search that names a state looks in every state, whichever one is selected.
    let state = match view.state.as_deref() {
        _ if plan.as_ref().is_some_and(|plan| plan.mentions("state")) => None,
        Some("resolved") => Some("resolved"),
        Some("ignored") => Some("ignored"),
        Some("all") => None,
        _ => Some("open"),
    };

    let mut groups = read::errors(
        application,
        state,
        if plan.is_some() {
            ERRORS_SEARCHED
        } else {
            ERRORS_SHOWN as u64
        },
    )
    .await?;
    let mut summary = read::series(&scope, &window).await?;
    let seen: std::collections::HashMap<i64, Sums> = read::by_operation(&scope, &window)
        .await?
        .into_iter()
        .map(|(id, sums, _)| (id, sums))
        .collect();
    let count_of = |group: &ErrorRow| seen.get(&group.operation_id).map_or(0, |sums| sums.count);

    // The chart above the list counts what the search finds.
    if let Some(plan) = &plan {
        groups.retain(|group| {
            plan.matches(&ErrorRecord {
                row: group,
                count: count_of(group),
            })
        });

        let matching: Vec<i64> = groups.iter().map(|group| group.operation_id).collect();
        summary = read::series_of(&scope, &window, &matching).await?;
    }

    // Errors that happened in the window come first, the most frequent on top.
    groups.sort_by_key(|group| std::cmp::Reverse(count_of(group)));
    let matched = groups.len();
    groups.truncate(ERRORS_SHOWN);

    let operations: Vec<i64> = groups.iter().map(|group| group.operation_id).collect();
    let mut sparks = read::counts(&scope, &window, &operations).await?;
    let rows: Vec<Value> = groups
        .iter()
        .map(|group| {
            let mut row = error_json(group);
            merge(
                &mut row,
                json!({
                    "count": count_of(group),
                    "spark": sparks.remove(&group.operation_id).unwrap_or_default(),
                }),
            );
            row
        })
        .collect();

    let mut body = window_json(&window);
    merge(
        &mut body,
        json!({
            "state": state.unwrap_or("all"),
            "series": { "t": window.slots(), "count": summary.slots.iter().map(|slot| slot.count).collect::<Vec<_>>() },
            "total": summary.totals.count,
            "searched": plan.is_some(),
            "matched": matched,
            "rows": rows,
        }),
    );

    Ok(answer(body))
}

/// `GET {path}/api/errors/{error}`: one error group.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn error(
    observe: Inject<Observe>,
    Params(id): Params<i64>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let application = service.as_str();
    let Some(group) = read::error(application, id).await? else {
        return Ok(problem(404, "This error was not found."));
    };

    let window = view.window();
    let scope = Scope {
        application,
        kind: Kind::Error,
        operation: Some(group.operation_id),
    };
    let series = read::series(&scope, &window).await?;
    let users = read::users_affected(application, id, &window).await?;
    let occurrences = read::entries(
        application,
        Some(&window),
        &EntryFilter {
            error: Some(id),
            ..EntryFilter::default()
        },
        Order::Latest,
        50,
        0,
    )
    .await?;

    // The latest occurrence that was kept says more than the group's summary: its causes.
    let latest = match &group.last_entry_uid {
        Some(uid) => read::entry(application, uid).await?,
        None => None,
    };
    let causes = latest
        .as_ref()
        .and_then(|(_, detail)| detail.errors.last())
        .map(|error| error.causes.clone())
        .unwrap_or_default();

    let mut body = window_json(&window);
    merge(
        &mut body,
        json!({
            "error": error_json(&group),
            "causes": causes,
            "count": series.totals.count,
            "users": users,
            "series": { "t": window.slots(), "count": series.slots.iter().map(|slot| slot.count).collect::<Vec<_>>() },
            "entries": occurrences.iter().map(entry_json).collect::<Vec<_>>(),
        }),
    );

    Ok(answer(body))
}

#[laravel::input]
struct StateChange {
    state: String,
}

/// `POST {path}/api/errors/{error}`: mark an error as resolved, ignored or open again.
///
/// # Errors
///
/// Fails when the request can't be read or the database can't be written.
pub async fn update_error(
    observe: Inject<Observe>,
    Params(id): Params<i64>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    // Read before the request is handed to the gate, answered after it: who may not come
    // in learns nothing about what a change looks like.
    let change = request.parse::<StateChange>();

    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let change = match change {
        Ok(change) => change,
        // Laravel answers invalid input with a redirect back to a form. This is an API:
        // the answer is JSON, whatever the caller says it accepts.
        Err(error) if error.status().as_u16() == 422 => {
            return Ok(problem(422, "Send `state`: open, resolved or ignored."));
        }
        Err(error) => return Err(error),
    };

    if !matches!(change.state.as_str(), "open" | "resolved" | "ignored") {
        return Ok(problem(422, "An error can be open, resolved or ignored."));
    }

    if !read::set_error_state(service.as_str(), id, &change.state).await? {
        return Ok(problem(404, "This error was not found."));
    }

    Ok(answer(json!({ "id": id, "state": change.state })))
}

/// `GET {path}/api/logs`: log lines, newest first.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn logs(
    observe: Inject<Observe>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let application = service.as_str();
    let window = view.window();
    let plan = match view.plan(&LOGS) {
        Ok(plan) => super::search::settled(plan, application).await?,
        Err(error) => return Ok(refused(&error)),
    };
    let sql = plan.as_ref().map(|plan| plan.to_sql(Dialect::current()));
    // A search of a line's own fields is only narrowed down by the database: each line it
    // finds is matched here.
    let recheck = plan
        .as_ref()
        .filter(|_| sql.as_ref().is_some_and(|sql| !sql.exact));
    let filter = LogFilter {
        level: view.level.as_deref().and_then(level_number),
        entry: plain(view.entry.as_deref()),
        before: view.before,
        matching: sql.map(|sql| sql.condition),
    };
    let filtered = plan.is_some() || filter.entry.is_some();
    // The lines of one execution are shown whenever it ran.
    let within = filter.entry.is_none().then_some(&window);
    let mut rows: Vec<read::LogRow> = Vec::new();
    let mut more = false;
    // The line to carry on after, for the lines older than these.
    let next = match recheck {
        None => {
            // One line more than is shown says whether there are older ones.
            rows = found(
                read::logs(application, within, &filter, LINES_SHOWN as u64 + 1).await,
                filtered,
            )?;
            more = rows.len() > LINES_SHOWN;
            rows.truncate(LINES_SHOWN);

            rows.last().map(|row| row.id)
        }
        Some(plan) => {
            let mut after = filter.before;

            'pages: for _ in 0..LINES_MATCHED / LINES_PAGE {
                let page = found(
                    read::logs(
                        application,
                        within,
                        &LogFilter {
                            before: after,
                            ..filter.clone()
                        },
                        LINES_PAGE,
                    )
                    .await,
                    true,
                )?;
                more = page.len() as u64 == LINES_PAGE;

                for row in page {
                    after = Some(row.id);

                    if plan.matches(&LogRecord::new(&row)) {
                        rows.push(row);

                        if rows.len() == LINES_SHOWN {
                            more = true;
                            break 'pages;
                        }
                    }
                }

                if !more {
                    break;
                }
            }

            after
        }
    };

    // How many lines of each level, slot by slot.
    let mut series = Map::new();
    let mut totals = Map::new();
    // Whether the chart counts only the latest of the lines that match.
    let mut partial = false;
    let mut matched = None;

    if plan.is_some() && filter.entry.is_none() {
        let charted = LogFilter {
            before: None,
            ..filter.clone()
        };
        let marks: Vec<(i64, laravel::time::Timestamp)> = match recheck {
            None => {
                let marks = found(
                    read::log_marks(application, &window, &charted, LINES_CHARTED).await,
                    true,
                )?;
                partial = marks.len() as u64 == LINES_CHARTED;

                marks
            }
            Some(plan) => {
                let scanned = found(
                    read::logs(application, Some(&window), &charted, LINES_MATCHED).await,
                    true,
                )?;
                partial = scanned.len() as u64 == LINES_MATCHED;

                scanned
                    .iter()
                    .filter(|row| plan.matches(&LogRecord::new(row)))
                    .map(|row| (row.level, row.logged_at))
                    .collect()
            }
        };
        let slots = window.slots().len();
        let mut by_level: [Vec<u64>; 5] = std::array::from_fn(|_| vec![0; slots]);
        let mut counted = [0_u64; 5];

        for (level, at) in &marks {
            let index = usize::try_from((*level).clamp(1, 5) - 1).unwrap_or(4);
            counted[index] += 1;

            if let Some(slot) =
                by_level[index].get_mut(window.slot_of(at.as_millisecond().div_euclid(1_000)))
            {
                *slot += 1;
            }
        }

        for (index, name) in ["error", "warning", "info", "debug", "trace"]
            .into_iter()
            .enumerate()
        {
            series.insert(name.to_owned(), json!(by_level[index]));
            totals.insert(name.to_owned(), json!(counted[index]));
        }

        // When the chart is cut short, the database still knows how many lines there are,
        // as long as it can answer the search by itself.
        matched = Some(if partial && recheck.is_none() {
            found(read::count_logs(application, &window, &charted).await, true)?
        } else {
            marks.len() as u64
        });
    } else {
        let scope = Scope {
            application,
            kind: Kind::Log,
            operation: None,
        };
        let levels = read::by_operation(&scope, &window).await?;
        let ids: Vec<i64> = levels.iter().map(|(id, _, _)| *id).collect();
        let names = read::operations(application, &ids).await?;
        let mut counts = read::counts(&scope, &window, &ids).await?;

        for (id, sums, _) in &levels {
            if let Some(level) = names.get(id) {
                series.insert(
                    level.name.clone(),
                    json!(counts.remove(id).unwrap_or_default()),
                );
                totals.insert(level.name.clone(), json!(sums.count));
            }
        }
    }

    let lines: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "id": row.id,
                "time": row.logged_at.as_millisecond(),
                "level": level_name(row.level),
                "target": row.target,
                "message": row.message,
                "fields": row.fields.as_deref().and_then(|fields| serde_json::from_str::<Value>(fields).ok()).unwrap_or_else(|| json!({})),
                "entry": row.entry_uid,
                "instance": row.instance,
            })
        })
        .collect();

    let mut body = window_json(&window);
    merge(
        &mut body,
        json!({
            "t": window.slots(),
            "series": series,
            "totals": totals,
            "rows": lines,
            "more": more,
            "next": next,
            "searched": plan.is_some(),
            "matched": matched,
            "partial": partial,
        }),
    );

    Ok(answer(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_percentile_is_never_shown_above_the_slowest_execution_kept() {
        let mut sums = Sums::default();
        // One execution of 307.7 ms: alone in its range, it is placed in the range's middle.
        sums.ranges[range_of(307_662)] = 1;
        sums.count = 1;

        assert_eq!(sums.percentile(0.5), Some(400_000));
        assert_eq!(totals_json(&sums, Some(307_662))["p50"], 307_662);
        assert_eq!(totals_json(&sums, Some(307_662))["p95"], 307_662);
        assert_eq!(totals_json(&sums, Some(307_662))["max"], 307_662);

        // Without the execution, or with one from another range (an older one that is still
        // kept, say), the estimate stands.
        assert_eq!(totals_json(&sums, None)["p50"], 400_000);
        assert_eq!(totals_json(&sums, Some(90_000))["p50"], 400_000);
    }

    #[test]
    fn filters_are_cleaned_before_they_go_to_the_database() {
        assert_eq!(plain(Some("  taylor ")), Some("taylor".to_owned()));
        assert_eq!(plain(Some("tay\0lor")), Some("taylor".to_owned()));
        assert_eq!(plain(Some("\0")), None);
        assert_eq!(plain(Some("   ")), None);
        assert_eq!(plain(None), None);
        assert_eq!(
            plain(Some(&"é".repeat(500))).map(|text| text.chars().count()),
            Some(SEARCH_LIMIT)
        );
    }

    #[test]
    fn a_filter_on_text_the_tables_cannot_hold_finds_nothing() {
        let refused = || -> laravel::Result<Vec<i64>> {
            Err(laravel::Error::msg(
                "Illegal mix of collations (latin1_swedish_ci,IMPLICIT) and (utf8mb4_general_ci,COERCIBLE) for operation 'like'",
            ))
        };

        assert_eq!(found(refused(), true).ok(), Some(Vec::new()));
        // Without a filter the same error is a failure like any other.
        assert!(found(refused(), false).is_err());
        assert!(found::<Vec<i64>>(Err(laravel::Error::msg("database is locked")), true).is_err());
        assert_eq!(found(Ok(vec![1]), true).ok(), Some(vec![1]));
    }

    #[test]
    fn only_what_looks_like_an_execution_is_looked_up() {
        assert!(is_uid("01M94W5B86RVVH31467FXJM0N8"));
        assert!(!is_uid("01M94W5B86RVVH31467FXJM0N"));
        assert!(!is_uid("01M94W5B86RVVH31467FXJM0N8A"));
        assert!(!is_uid("01M94W5B86RVVH3146\u{0}7FXJM0N8"));
        assert!(!is_uid("../../../../../../../meta"));
        assert!(!is_uid(""));
    }

    #[test]
    fn levels_have_names_and_numbers() {
        assert_eq!(level_name(1), "ERROR");
        assert_eq!(level_name(3), "INFO");
        assert_eq!(level_number("warning"), Some(2));
        assert_eq!(level_number("WARN"), Some(2));
        assert_eq!(level_number("loud"), None);
    }

    #[test]
    fn time_no_span_accounts_for_is_the_rest() {
        let mut sums = Sums {
            duration: 1_000,
            breakdown: Breakdown {
                query: 300,
                spans: 100,
                ..Breakdown::default()
            },
            ..Sums::default()
        };

        let time = time_json(&sums);
        assert_eq!(time[0], json!({ "kind": "other", "total": 600 }));
        assert_eq!(time[2], json!({ "kind": "query", "total": 300 }));

        // Work that ran side by side can add up to more than the whole.
        sums.breakdown.outgoing = 5_000;
        assert_eq!(time_json(&sums)[0]["total"], 0);
    }
}
