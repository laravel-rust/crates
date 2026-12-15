//! Searching the dashboard's lists: what each list offers a query to match against.

use laravel::container::Inject;
use laravel::http::{Json, Query, Request, Response};
use laravel::routing::Params;
use serde_json::{Map, Value, json};

use super::api::{View, admit, answer, is_uid, problem, refuse};
use crate::kql::{self, Datum, KqlError, Plan, Record};
use crate::record::model::SpanRecord;
use crate::store::Observe;
use crate::store::instances::{self, InstanceRow};
use crate::store::read::{self, ErrorRow, LogRow, OperationRow, Sums};

/// The answer to a query that can't be read: what is wrong with it, and where.
pub(super) fn refused(error: &KqlError) -> Response {
    Response::new(Json(error.to_json())).with_status(422)
}

/// A share as a percentage.
#[expect(clippy::cast_precision_loss, reason = "counts stay far below 2^53")]
fn percent(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 * 100.0 / whole as f64
    }
}

fn duration(microseconds: Option<u64>) -> Datum<'static> {
    microseconds.map_or(Datum::Missing, Datum::count)
}

/// A name that is kept after its method, `GET /orders`: as it is kept, and as it is shown.
pub(super) fn named<'a>(name: &'a str, method: Option<&str>) -> Datum<'a> {
    let shown = method
        .and_then(|method| name.strip_prefix(method))
        .and_then(|rest| rest.strip_prefix(' '));

    match shown {
        Some(shown) => Datum::Texts(vec![name.into(), shown.into()]),
        None => Datum::text(name),
    }
}

/// One operation of a list, with its figures for the window.
pub(super) struct OperationRecord<'a> {
    pub(super) row: &'a OperationRow,
    pub(super) sums: &'a Sums,
    /// The second it last ran in.
    pub(super) last: i64,
}

impl Record for InstanceRow {
    fn field(&self, name: &str) -> Datum<'_> {
        match name {
            "instance" => Datum::text(&self.instance),
            "pod" => Datum::optional(self.pod.as_deref()),
            "container" => Datum::optional(self.container.as_deref()),
            "namespace" => Datum::optional(self.namespace.as_deref()),
            "cluster" => Datum::optional(self.cluster.as_deref()),
            "node" => Datum::optional(self.node.as_deref()),
            "role" => Datum::optional(self.role.as_deref()),
            _ => Datum::Missing,
        }
    }
}

/// A search with what it asks about where processes run settled: a row knows its instance
/// by name, and the instances of the service know their pod, namespace and cluster.
pub(super) async fn settled(plan: Option<Plan>, service: &str) -> laravel::Result<Option<Plan>> {
    let Some(plan) = plan else {
        return Ok(None);
    };

    if !plan.placed() {
        return Ok(Some(plan));
    }

    let rows = instances::known(service).await?;
    let records: Vec<(String, &dyn Record)> = rows
        .iter()
        .map(|row| (row.instance.clone(), row as &dyn Record))
        .collect();

    Ok(Some(plan.settled(&records)))
}

impl Record for OperationRecord<'_> {
    fn field(&self, name: &str) -> Datum<'_> {
        match name {
            "name" => named(&self.row.name, self.row.method.as_deref()),
            "detail" => Datum::optional(self.row.detail.as_deref()),
            "method" => Datum::optional(self.row.method.as_deref()),
            "calls" => Datum::count(self.sums.count),
            "failed" => Datum::count(self.sums.failed),
            "failure" => Datum::Number(percent(self.sums.failed, self.sums.count)),
            "client_errors" => Datum::count(self.sums.client_errors),
            "median" => duration(self.sums.percentile(0.5)),
            "p95" => duration(self.sums.percentile(0.95)),
            "total" => Datum::count(self.sums.duration),
            "last_seen" => Datum::integer(self.last.saturating_mul(1_000)),
            _ => Datum::Missing,
        }
    }
}

/// One error group, with how often it happened in the window.
pub(super) struct ErrorRecord<'a> {
    pub(super) row: &'a ErrorRow,
    pub(super) count: u64,
}

impl Record for ErrorRecord<'_> {
    fn field(&self, name: &str) -> Datum<'_> {
        match name {
            "type" => Datum::text(&self.row.type_name),
            "message" => Datum::text(&self.row.message),
            "location" => Datum::optional(self.row.location.as_deref()),
            "state" => Datum::text(&self.row.state),
            "count" => Datum::count(self.count),
            "occurrences" => Datum::integer(self.row.occurrences),
            "first_seen" => Datum::integer(self.row.first_seen_at.as_millisecond()),
            "last_seen" => Datum::integer(self.row.last_seen_at.as_millisecond()),
            "first_release" => Datum::optional(self.row.first_release.as_deref()),
            "last_release" => Datum::optional(self.row.last_release.as_deref()),
            _ => Datum::Missing,
        }
    }
}

/// One log line, with its own fields read.
pub(super) struct LogRecord<'a> {
    row: &'a LogRow,
    own: Option<Map<String, Value>>,
}

impl<'a> LogRecord<'a> {
    pub(super) fn new(row: &'a LogRow) -> Self {
        Self {
            row,
            own: row
                .fields
                .as_deref()
                .and_then(|fields| serde_json::from_str::<Value>(fields).ok())
                .and_then(|fields| match fields {
                    Value::Object(fields) => Some(fields),
                    _ => None,
                }),
        }
    }
}

impl Record for LogRecord<'_> {
    fn field(&self, name: &str) -> Datum<'_> {
        match name {
            "message" => Datum::text(&self.row.message),
            "level" => Datum::integer(self.row.level),
            "target" => Datum::text(&self.row.target),
            "fields" => Datum::optional(self.row.fields.as_deref()),
            "time" => Datum::integer(self.row.logged_at.as_millisecond()),
            "execution" => Datum::optional(self.row.entry_uid.as_deref()),
            "instance" => Datum::optional(self.row.instance.as_deref()),
            _ => Datum::Missing,
        }
    }

    fn own(&self) -> Option<&Map<String, Value>> {
        self.own.as_ref()
    }
}

/// One span of an execution.
struct SpanView<'a> {
    span: &'a SpanRecord,
    /// Its time outside the spans it opened, in microseconds.
    own: u64,
    /// A stretch on a thread this long, in microseconds, held up the runtime.
    blocking: u64,
}

impl SpanView<'_> {
    fn attr(&self, name: &str) -> Datum<'_> {
        self.span
            .attrs
            .get(name)
            .map_or(Datum::Missing, Datum::json)
    }
}

impl Record for SpanView<'_> {
    fn field(&self, name: &str) -> Datum<'_> {
        match name {
            "kind" => Datum::text(self.span.kind.as_str()),
            "name" => Datum::text(&self.span.name),
            "statement" => self.attr("db.query.text"),
            "url" => self.attr("url.full"),
            "status" => self.attr("http.response.status_code"),
            "duration" => Datum::count(self.span.duration),
            "start" => Datum::count(self.span.start),
            "own" => Datum::count(self.own),
            "failed" => Datum::Bool(self.span.failed),
            "blocked" => Datum::Bool(self.blocking > 0 && self.span.stall >= self.blocking),
            "thread" => Datum::count(self.span.busy),
            "stall" => Datum::count(self.span.stall),
            _ => Datum::Missing,
        }
    }

    fn own(&self) -> Option<&Map<String, Value>> {
        Some(&self.span.attrs)
    }
}

/// The spans of an execution that a plan matches, by their identifiers.
pub(super) fn matching_spans(plan: &kql::Plan, spans: &[SpanRecord], blocking_ms: u64) -> Vec<u32> {
    let blocking = blocking_ms.saturating_mul(1_000);

    spans
        .iter()
        .filter(|span| {
            let inside: u64 = spans
                .iter()
                .filter(|other| other.parent == Some(span.id) && other.id != span.id)
                .map(|other| other.duration)
                .sum();

            plan.matches(&SpanView {
                span,
                own: span.duration.saturating_sub(inside),
                blocking,
            })
        })
        .map(|span| span.id)
        .collect()
}

/// `GET {path}/api/fields`: the fields each list can be searched by, for the search bar's
/// suggestions and its help.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn fields(observe: Inject<Observe>, request: Request) -> laravel::Result<Response> {
    if let Some(stopped) = refuse(&observe, request).await? {
        return Ok(stopped);
    }

    let lists: Map<String, Value> = kql::schema::SCHEMAS
        .iter()
        .map(|schema| (schema.name.to_owned(), schema.to_json()))
        .collect();

    Ok(answer(json!({ "lists": lists })))
}

/// `GET {path}/api/entries/{entry}/spans`: the spans of one execution that match a query.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn spans(
    observe: Inject<Observe>,
    Params(uid): Params<String>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let plan = match view.plan(&kql::schema::SPANS) {
        Ok(plan) => plan,
        Err(error) => return Ok(refused(&error)),
    };
    let found = if is_uid(&uid) {
        read::entry(service.as_str(), &uid).await?
    } else {
        None
    };
    let Some((row, detail)) = found else {
        return Ok(problem(
            404,
            "This execution was not found. Single executions are kept for a limited time.",
        ));
    };

    let spans = super::api::spans_of(&row, detail.spans, detail.stall_span.is_none());
    let matched = plan
        .as_ref()
        .map(|plan| matching_spans(plan, &spans, observe.config.blocking_ms));

    Ok(answer(json!({
        "of": spans.len(),
        "matched": matched,
    })))
}
