//! What stands out in the figures: statements that are slow, heavy or run once per row, with
//! the indexes that would help them, and functions that are slow or keep a thread.

use std::collections::HashMap;

use laravel::container::Inject;
use laravel::http::{Query, Request, Response};
use serde_json::{Value, json};

use super::api::{View, admit, answer, merge, window_json};
use super::search::{named, refused};
use crate::advise::index::{Role, Verdict, Why, advise};
use crate::advise::sql::{Shape, shape};
use crate::kql::schema::{FUNCTIONS, STATEMENTS};
use crate::kql::{Datum, Record};
use crate::record::model::{Edge, Kind};
use crate::record::visit::TEXT_LIMIT;
use crate::store::Observe;
use crate::store::read::{self, OperationRow, Scope, Side, Sums, Window};
use crate::store::schema::quote;

/// How many rows a list shows.
const LISTED: usize = 50;

/// How many statements one answer works out index advice for. Each one may ask the database
/// about a table.
const ADVISED: usize = 30;

/// How many of the places an operation runs in are named.
const CALLERS: usize = 5;

/// How many of the things an execution runs are named.
const CHILDREN: usize = 12;

/// A statement is heavy when it takes at least this share of all the time spent in
/// statements, however quick each run is.
const HEAVY_SHARE: f64 = 0.2;

/// A statement that ran fewer times than this in the window isn't called heavy.
const HEAVY_RUNS: u64 = 10;

/// Whether something that kept a thread `stalls` times in `count` runs is said to block the
/// runtime. Once can be the machine's doing: a thread that the operating system took away
/// for a moment looks the same from inside. Twice or more, and in at least one run in two
/// hundred, is the code's.
const fn blocks(stalls: u64, count: u64) -> bool {
    stalls >= 2 && stalls.saturating_mul(200) >= count
}

/// The kinds of work that are executions of their own, in the order the dashboard lists them.
const EXECUTIONS: [Kind; 7] = [
    Kind::Request,
    Kind::Job,
    Kind::Command,
    Kind::Schedule,
    Kind::Tick,
    Kind::Background,
    Kind::Workflow,
];

#[expect(
    clippy::cast_precision_loss,
    reason = "a share and an average need no more than a float holds"
)]
fn ratio(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64
    }
}

/// A ratio with one decimal, for JSON.
fn rounded(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// One statement in a window, and what stands out about it.
struct Statement {
    id: i64,
    sums: Sums,
    /// The second it last ran in.
    last: i64,
    /// What executions did with it.
    ran: Edge,
    slow: bool,
    heavy: bool,
}

impl Statement {
    const fn repeated(&self) -> bool {
        self.ran.repeated_executions > 0
    }

    const fn flagged(&self) -> bool {
        self.slow || self.heavy || self.repeated()
    }

    fn flags(&self) -> Vec<&'static str> {
        [
            (self.slow, "slow"),
            (self.heavy, "heavy"),
            (self.repeated(), "repeated"),
        ]
        .into_iter()
        .filter_map(|(set, flag)| set.then_some(flag))
        .collect()
    }
}

/// A statement as a search sees it.
struct StatementRecord<'a> {
    statement: &'a Statement,
    row: &'a OperationRow,
    /// The tables it reads or writes, as far as its text says.
    tables: Vec<String>,
    /// The time every statement of the window took together.
    time: u64,
}

impl Record for StatementRecord<'_> {
    fn field(&self, name: &str) -> Datum<'_> {
        match name {
            "statement" => Datum::optional(self.row.detail.as_deref()),
            "name" => Datum::text(&self.row.name),
            "why" => Datum::Texts(
                self.statement
                    .flags()
                    .into_iter()
                    .map(std::borrow::Cow::Borrowed)
                    .collect(),
            ),
            "table" => Datum::Texts(
                self.tables
                    .iter()
                    .map(|table| std::borrow::Cow::Borrowed(table.as_str()))
                    .collect(),
            ),
            "calls" => Datum::count(self.statement.sums.count),
            "median" => self
                .statement
                .sums
                .percentile(0.5)
                .map_or(Datum::Missing, Datum::count),
            "p95" => self
                .statement
                .sums
                .percentile(0.95)
                .map_or(Datum::Missing, Datum::count),
            "total" => Datum::count(self.statement.sums.duration),
            "share" => Datum::Number(ratio(self.statement.sums.duration, self.time) * 100.0),
            _ => Datum::Missing,
        }
    }
}

/// A function or a handler as a search sees it.
struct FunctionRecord<'a> {
    row: &'a OperationRow,
    /// `function`, or the kind of execution a handler answers.
    kind: &'a str,
    sums: &'a Sums,
    flags: Vec<&'static str>,
}

impl Record for FunctionRecord<'_> {
    fn field(&self, name: &str) -> Datum<'_> {
        // Only a function of the application's own is opened at a place in its source.
        let (module, location) = if self.kind == "function" {
            source(self.row.detail.as_deref())
        } else {
            (None, None)
        };

        match name {
            "function" => named(&self.row.name, self.row.method.as_deref()),
            "module" => Datum::optional(module),
            "location" => Datum::optional(location),
            "kind" => Datum::text(self.kind),
            "why" => Datum::Texts(
                self.flags
                    .iter()
                    .map(|flag| std::borrow::Cow::Borrowed(*flag))
                    .collect(),
            ),
            "calls" => Datum::count(self.sums.count),
            "median" => self
                .sums
                .percentile(0.5)
                .map_or(Datum::Missing, Datum::count),
            "p95" => self
                .sums
                .percentile(0.95)
                .map_or(Datum::Missing, Datum::count),
            "total" => Datum::count(self.sums.duration),
            "blocked" => Datum::count(self.sums.stalls),
            _ => Datum::Missing,
        }
    }
}

/// Every statement of a window, and the time all of them took together.
async fn statements(
    observe: &Observe,
    application: &str,
    window: &Window,
) -> laravel::Result<(Vec<Statement>, u64)> {
    let scope = Scope {
        application,
        kind: Kind::Query,
        operation: None,
    };
    let all = read::by_operation(&scope, window).await?;
    let mut ran = read::repeated(application, Kind::Query, window).await?;
    let time: u64 = all.iter().map(|(_, sums, _)| sums.duration).sum();
    let slow = observe.config.slow_query_ms.saturating_mul(1_000);

    let found = all
        .into_iter()
        .map(|(id, sums, last)| Statement {
            id,
            last,
            ran: ran.remove(&id).unwrap_or_default(),
            slow: sums.percentile(0.95).is_some_and(|p95| p95 >= slow),
            heavy: sums.count >= HEAVY_RUNS && ratio(sums.duration, time) >= HEAVY_SHARE,
            sums,
        })
        .collect();

    Ok((found, time))
}

const fn role_name(role: Role) -> &'static str {
    match role {
        Role::Filter => "filter",
        Role::Join => "join",
        Role::Range => "range",
        Role::Sort => "sort",
        Role::Group => "group",
    }
}

const fn why_name(why: Why) -> &'static str {
    match why {
        Why::NoFilter => "no_filter",
        Why::OnlyUnusable => "only_unusable",
        Why::UnknownColumns => "unknown_columns",
        Why::NotUnderstood => "not_understood",
    }
}

fn verdict_json(verdict: &Verdict, quote: char) -> Value {
    match verdict {
        Verdict::Served { table, index } => {
            json!({ "verdict": "served", "table": table, "index": index })
        }
        Verdict::Suggest(suggestion) => json!({
            "verdict": "suggest",
            "table": suggestion.table,
            "columns": suggestion.columns,
            "roles": suggestion.roles.iter().map(|role| role_name(*role)).collect::<Vec<_>>(),
            "extends": suggestion.extends,
            "certain": suggestion.certain,
            "name": suggestion.name(),
            "sql": suggestion.sql(quote),
            "migration": suggestion.migration(),
        }),
        Verdict::Nothing { table, why } => {
            json!({ "verdict": "nothing", "table": table, "why": why_name(*why) })
        }
    }
}

/// What the indexes of the tables a statement reads say about it: which index serves it,
/// which one would, or why none can.
async fn advice(observe: &Observe, application: &str, statement: &str) -> Vec<Verdict> {
    // The tables of another service are in a database this application can't ask.
    if !observe.owns(application) {
        return Vec::new();
    }

    let Some(mut shape) = shape(statement) else {
        return Vec::new();
    };

    // A statement longer than what is kept of it was cut, perhaps between two clauses,
    // where nothing shows it. What is read from it is less certain.
    if statement.len() + 4 > TEXT_LIMIT {
        shape.partial = true;
    }

    let mut names = Vec::new();
    table_names(&shape, &mut names);
    let tables = observe.known_tables(&names).await;

    advise(&shape, &tables)
}

/// The tables a statement reads, the ones of the statements nested in it included.
fn table_names(shape: &Shape, names: &mut Vec<String>) {
    for table in &shape.tables {
        if !names.contains(&table.name) {
            names.push(table.name.clone());
        }
    }

    for nested in &shape.subqueries {
        table_names(nested, names);
    }
}

/// An index that would help, the statements it would serve, and the time they take together.
type Wanted = (Value, Vec<Value>, u64);

/// Whether a list of column names starts with another one, whatever the case of the names.
fn starts_with(longer: &Value, shorter: &Value) -> bool {
    let names = |columns: &Value| -> Vec<String> {
        columns
            .as_array()
            .map(|columns| {
                columns
                    .iter()
                    .filter_map(|column| column.as_str().map(str::to_lowercase))
                    .collect()
            })
            .unwrap_or_default()
    };
    let (longer, shorter) = (names(longer), names(shorter));

    longer.len() > shorter.len() && longer.starts_with(&shorter)
}

/// Leave out the suggestions a longer one covers. An index serves every statement that an
/// index on the first of its columns would serve, so `(customer)` and
/// `(customer, visited_at)` are one index to add, not two.
fn fold_prefixes(indexes: &mut Vec<Wanted>) {
    // The longest first, so that each shorter one goes to the longest that covers it.
    indexes.sort_by_key(|(index, _, _)| {
        std::cmp::Reverse(index["columns"].as_array().map_or(0, Vec::len))
    });

    let mut kept: Vec<Wanted> = Vec::new();

    for (index, statements, total) in indexes.drain(..) {
        let cover = kept.iter_mut().find(|(longer, _, _)| {
            longer["table"] == index["table"] && starts_with(&longer["columns"], &index["columns"])
        });

        match cover {
            Some((_, served, time)) => {
                served.extend(statements);
                *time += total;
            }
            None => kept.push((index, statements, total)),
        }
    }

    *indexes = kept;
}

fn edge_json(operation: &OperationRow, edge: &Edge) -> Value {
    json!({
        "id": operation.id,
        "kind": operation.kind,
        "name": operation.name,
        "detail": operation.detail,
        "count": edge.count,
        "total": edge.duration_sum,
        "executions": edge.executions,
        "per_execution": rounded(ratio(edge.count, edge.executions)),
        "repeated_executions": edge.repeated_executions,
        "repeated_average": rounded(ratio(edge.repeated_count, edge.repeated_executions)),
    })
}

/// For each of some operations, the executions it runs in that spend the most time on it.
async fn callers(
    application: &str,
    window: &Window,
    operations: &[i64],
) -> laravel::Result<HashMap<i64, Vec<Value>>> {
    let edges = read::edges(application, Side::Child, operations, window).await?;
    let mut parents: Vec<i64> = edges.iter().map(|edge| edge.parent_id).collect();
    parents.sort_unstable();
    parents.dedup();
    let rows = read::operations_by_id(application, &parents).await?;
    let mut by_child: HashMap<i64, Vec<(&OperationRow, Edge)>> = HashMap::new();

    for edge in &edges {
        if let Some(row) = rows.get(&edge.parent_id) {
            by_child
                .entry(edge.child_id)
                .or_default()
                .push((row, edge.edge));
        }
    }

    Ok(by_child
        .into_iter()
        .map(|(child, mut found)| {
            found.sort_by(|a, b| {
                b.1.duration_sum
                    .cmp(&a.1.duration_sum)
                    .then(a.0.id.cmp(&b.0.id))
            });

            (
                child,
                found
                    .iter()
                    .take(CALLERS)
                    .map(|(row, edge)| edge_json(row, edge))
                    .collect(),
            )
        })
        .collect())
}

/// What an execution runs that takes the most time.
async fn children(
    application: &str,
    window: &Window,
    operation: i64,
) -> laravel::Result<Vec<Value>> {
    let mut edges = read::edges(application, Side::Parent, &[operation], window).await?;
    edges.sort_by(|a, b| {
        b.edge
            .duration_sum
            .cmp(&a.edge.duration_sum)
            .then(a.child_id.cmp(&b.child_id))
    });
    edges.truncate(CHILDREN);

    let ids: Vec<i64> = edges.iter().map(|edge| edge.child_id).collect();
    let rows = read::operations_by_id(application, &ids).await?;

    Ok(edges
        .iter()
        .filter_map(|edge| {
            rows.get(&edge.child_id)
                .map(|row| edge_json(row, &edge.edge))
        })
        .collect())
}

/// What an operation's page says beyond its own figures: where it runs, what it runs, and
/// for a statement the indexes that matter to it.
pub(super) async fn relations(
    observe: &Observe,
    application: &str,
    row: &OperationRow,
    kind: Kind,
    window: &Window,
) -> laravel::Result<Value> {
    let mut body = json!({});

    if kind.is_execution() {
        merge(
            &mut body,
            json!({ "children": children(application, window, row.id).await? }),
        );

        return Ok(body);
    }

    let mut found = callers(application, window, &[row.id]).await?;
    merge(
        &mut body,
        json!({ "callers": found.remove(&row.id).unwrap_or_default() }),
    );

    if kind == Kind::Query {
        let edges = read::edges(application, Side::Child, &[row.id], window).await?;
        let mut ran = Edge::default();

        for edge in &edges {
            ran.merge(&edge.edge);
        }

        let quote = quote();
        let verdicts = match &row.detail {
            Some(statement) => advice(observe, application, statement).await,
            None => Vec::new(),
        };

        merge(
            &mut body,
            json!({
                "repeated": repeated_json(&ran),
                "advice": verdicts.iter().map(|verdict| verdict_json(verdict, quote)).collect::<Vec<_>>(),
                "slow_ms": observe.config.slow_query_ms,
            }),
        );
    }

    Ok(body)
}

/// How often a statement ran over and over inside one execution, when it did.
fn repeated_json(ran: &Edge) -> Value {
    if ran.repeated_executions == 0 {
        return Value::Null;
    }

    json!({
        "executions": ran.repeated_executions,
        "of": ran.executions,
        "average": rounded(ratio(ran.repeated_count, ran.repeated_executions)),
    })
}

fn statement_json(statement: &Statement, row: &OperationRow, time: u64) -> Value {
    json!({
        "id": statement.id,
        "name": row.name,
        "statement": row.detail,
        "count": statement.sums.count,
        "failed": statement.sums.failed,
        "p50": statement.sums.percentile(0.5),
        "p95": statement.sums.percentile(0.95),
        "max": statement.sums.longest(),
        "total": statement.sums.duration,
        "share": ratio(statement.sums.duration, time),
        "last_seen": statement.last * 1_000,
        "flags": statement.flags(),
        "repeated": repeated_json(&statement.ran),
    })
}

/// `GET {path}/api/slow-queries`: the statements that stand out, where they run, and the
/// indexes that would help them.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn slow_queries(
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
    let (all, time) = statements(&observe, service.as_str(), &window).await?;
    let known = all.len();
    let count =
        |wanted: fn(&Statement) -> bool| all.iter().filter(|statement| wanted(statement)).count();
    let (slow, heavy, repeated) = (
        count(|statement| statement.slow),
        count(|statement| statement.heavy),
        count(Statement::repeated),
    );

    let plan = match view.plan(&STATEMENTS) {
        Ok(plan) => plan,
        Err(error) => return Ok(refused(&error)),
    };
    let mut flagged: Vec<Statement> = all.into_iter().filter(Statement::flagged).collect();
    // How many stand out in the window, whatever a search then finds among them.
    let stood_out = flagged.len();
    let ids: Vec<i64> = flagged.iter().map(|statement| statement.id).collect();
    let rows = read::operations_by_id(application, &ids).await?;

    if let Some(plan) = &plan {
        flagged.retain(|statement| {
            rows.get(&statement.id).is_some_and(|row| {
                let mut tables = Vec::new();

                if let Some(shape) = row.detail.as_deref().and_then(shape) {
                    table_names(&shape, &mut tables);
                }

                plan.matches(&StatementRecord {
                    statement,
                    row,
                    tables,
                    time,
                })
            })
        });
    }

    flagged.sort_by(|a, b| b.sums.duration.cmp(&a.sums.duration).then(a.id.cmp(&b.id)));
    let matched = flagged.len();
    let more = flagged.len().saturating_sub(LISTED);
    flagged.truncate(LISTED);

    let ids: Vec<i64> = flagged.iter().map(|statement| statement.id).collect();
    let mut run_in = callers(application, &window, &ids).await?;
    let quote = quote();

    // One index often helps several statements: each is listed once, with the statements it
    // would serve and the time they take together.
    let mut indexes: Vec<(Value, Vec<Value>, u64)> = Vec::new();
    let mut listed = Vec::new();

    for (position, statement) in flagged.iter().enumerate() {
        let Some(row) = rows.get(&statement.id) else {
            continue;
        };
        let verdicts = match &row.detail {
            Some(text) if position < ADVISED => advice(&observe, application, text).await,
            _ => Vec::new(),
        };

        for verdict in &verdicts {
            if let Verdict::Suggest(suggestion) = verdict {
                let name = suggestion.name();
                let helped = json!({ "id": statement.id, "name": row.name });

                match indexes
                    .iter_mut()
                    .find(|(index, _, _)| index["name"] == name.as_str())
                {
                    Some((_, statements, total)) => {
                        statements.push(helped);
                        *total += statement.sums.duration;
                    }
                    None => indexes.push((
                        verdict_json(verdict, quote),
                        vec![helped],
                        statement.sums.duration,
                    )),
                }
            }
        }

        let mut item = statement_json(statement, row, time);
        merge(
            &mut item,
            json!({
                "callers": run_in.remove(&statement.id).unwrap_or_default(),
                "advice": verdicts.iter().map(|verdict| verdict_json(verdict, quote)).collect::<Vec<_>>(),
            }),
        );
        listed.push(item);
    }

    fold_prefixes(&mut indexes);
    indexes.sort_by_key(|index| std::cmp::Reverse(index.2));

    // A statement whose own suggestion went into a longer one says which one to add.
    for item in &mut listed {
        for advice in item["advice"].as_array_mut().into_iter().flatten() {
            if advice["verdict"] != "suggest" {
                continue;
            }

            let cover = indexes.iter().map(|(index, _, _)| index).find(|index| {
                index["name"] != advice["name"]
                    && index["table"] == advice["table"]
                    && starts_with(&index["columns"], &advice["columns"])
            });

            if let Some(cover) = cover {
                advice["covered_by"] =
                    json!({ "name": cover["name"], "columns": cover["columns"] });
            }
        }
    }
    let indexes: Vec<Value> = indexes
        .into_iter()
        .map(|(mut index, statements, total)| {
            merge(
                &mut index,
                json!({ "statements": statements, "total": total }),
            );
            index
        })
        .collect();

    let mut body = window_json(&window);
    merge(
        &mut body,
        json!({
            "slow_ms": observe.config.slow_query_ms,
            "summary": {
                "statements": known,
                "time": time,
                "slow": slow,
                "heavy": heavy,
                "repeated": repeated,
                "flagged": stood_out,
                "indexes": indexes.len(),
                "more": more,
            },
            "searched": plan.is_some(),
            "matched": matched,
            "rows": listed,
            "indexes": indexes,
        }),
    );

    Ok(answer(body))
}

/// One function in a window, and what stands out about it.
struct Function {
    id: i64,
    sums: Sums,
    last: i64,
    slow: bool,
}

impl Function {
    const fn blocking(&self) -> bool {
        blocks(self.sums.stalls, self.sums.count)
    }

    const fn flagged(&self) -> bool {
        self.slow || self.blocking()
    }

    fn flags(&self) -> Vec<&'static str> {
        [(self.slow, "slow"), (self.blocking(), "blocking")]
            .into_iter()
            .filter_map(|(set, flag)| set.then_some(flag))
            .collect()
    }
}

/// Every function of a window: the spans the application's own code opened.
async fn functions_of(
    observe: &Observe,
    application: &str,
    window: &Window,
) -> laravel::Result<Vec<Function>> {
    let scope = Scope {
        application,
        kind: Kind::Span,
        operation: None,
    };
    let slow = observe.config.slow_function_ms.saturating_mul(1_000);

    Ok(read::by_operation(&scope, window)
        .await?
        .into_iter()
        .map(|(id, sums, last)| Function {
            id,
            last,
            slow: sums.percentile(0.95).is_some_and(|p95| p95 >= slow),
            sums,
        })
        .collect())
}

/// One kind of execution in a window, seen as a function: the handler of a route, a job, a
/// command.
struct Handler {
    id: i64,
    kind: Kind,
    sums: Sums,
    /// The time that was its own code's: not spent in a statement, a call or a span.
    own: u64,
    slow: bool,
}

impl Handler {
    const fn blocking(&self) -> bool {
        blocks(self.sums.stalls, self.sums.count)
    }

    fn flags(&self) -> Vec<&'static str> {
        [(self.slow, "slow"), (self.blocking(), "blocking")]
            .into_iter()
            .filter_map(|(set, flag)| set.then_some(flag))
            .collect()
    }
}

/// The handlers whose own code is slow on average, or keeps a thread.
async fn handlers_of(
    observe: &Observe,
    application: &str,
    window: &Window,
) -> laravel::Result<Vec<Handler>> {
    let slow = observe.config.slow_function_ms.saturating_mul(1_000);
    let mut found = Vec::new();

    for kind in EXECUTIONS {
        let scope = Scope {
            application,
            kind,
            operation: None,
        };

        for (id, sums, _) in read::by_operation(&scope, window).await? {
            let own = sums.duration.saturating_sub(sums.breakdown.total());
            let handler = Handler {
                id,
                kind,
                own,
                slow: sums.count > 0 && own / sums.count >= slow,
                sums,
            };

            if handler.slow || handler.blocking() {
                found.push(handler);
            }
        }
    }

    Ok(found)
}

/// A function's module and the place in the source it was opened, from its operation's
/// detail: the module on the first line, the place on the second.
fn source(detail: Option<&str>) -> (Option<&str>, Option<&str>) {
    let Some(detail) = detail else {
        return (None, None);
    };
    let (module, location) = detail.split_once('\n').unwrap_or((detail, ""));

    (
        Some(module).filter(|module| !module.is_empty()),
        Some(location).filter(|location| !location.is_empty()),
    )
}

/// `GET {path}/api/functions`: the application's own functions, with the ones that are slow
/// or keep a thread first, and the handlers whose own code does.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn functions(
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
    let mut all = functions_of(&observe, service.as_str(), &window).await?;
    let known = all.len();
    let slow = all.iter().filter(|function| function.slow).count();
    let blocking = all.iter().filter(|function| function.blocking()).count();

    let plan = match view.plan(&FUNCTIONS) {
        Ok(plan) => plan,
        Err(error) => return Ok(refused(&error)),
    };
    let ids: Vec<i64> = all.iter().map(|function| function.id).collect();
    let rows = read::operations_by_id(application, &ids).await?;

    if let Some(plan) = &plan {
        all.retain(|function| {
            rows.get(&function.id).is_some_and(|row| {
                plan.matches(&FunctionRecord {
                    row,
                    kind: "function",
                    sums: &function.sums,
                    flags: function.flags(),
                })
            })
        });
    }

    all.sort_by(|a, b| {
        b.flagged()
            .cmp(&a.flagged())
            .then(b.sums.duration.cmp(&a.sums.duration))
            .then(a.id.cmp(&b.id))
    });
    let matched = all.len();
    let more = all.len().saturating_sub(LISTED);
    all.truncate(LISTED);

    let ids: Vec<i64> = all.iter().map(|function| function.id).collect();
    let mut called_in = callers(application, &window, &ids).await?;
    let listed: Vec<Value> = all
        .iter()
        .filter_map(|function| {
            let row = rows.get(&function.id)?;
            let (module, location) = source(row.detail.as_deref());

            Some(json!({
                "id": function.id,
                "name": row.name,
                "module": module,
                "location": location,
                "count": function.sums.count,
                "failed": function.sums.failed,
                "p50": function.sums.percentile(0.5),
                "p95": function.sums.percentile(0.95),
                "max": function.sums.longest(),
                "total": function.sums.duration,
                "own": function.sums.own,
                "busy": function.sums.busy,
                "stalls": function.sums.stalls,
                "last_seen": function.last * 1_000,
                "flags": function.flags(),
                "callers": called_in.remove(&function.id).unwrap_or_default(),
            }))
        })
        .collect();

    let mut handlers = handlers_of(&observe, service.as_str(), &window).await?;
    // How many stand out in the window, whatever a search then finds among them.
    let handlers_found = handlers.len();
    let ids: Vec<i64> = handlers.iter().map(|handler| handler.id).collect();
    let rows = read::operations_by_id(application, &ids).await?;

    if let Some(plan) = &plan {
        handlers.retain(|handler| {
            rows.get(&handler.id).is_some_and(|row| {
                plan.matches(&FunctionRecord {
                    row,
                    kind: handler.kind.as_str(),
                    sums: &handler.sums,
                    flags: handler.flags(),
                })
            })
        });
    }

    handlers.sort_by(|a, b| b.own.cmp(&a.own).then(a.id.cmp(&b.id)));
    handlers.truncate(LISTED);
    let handlers: Vec<Value> = handlers
        .iter()
        .filter_map(|handler| {
            let row = rows.get(&handler.id)?;

            Some(json!({
                "id": handler.id,
                "kind": handler.kind.as_str(),
                "name": row.name,
                "count": handler.sums.count,
                "p50": handler.sums.percentile(0.5),
                "p95": handler.sums.percentile(0.95),
                "total": handler.sums.duration,
                "own": handler.own,
                "own_average": handler.own.checked_div(handler.sums.count).unwrap_or(0),
                "busy": handler.sums.busy,
                "stalls": handler.sums.stalls,
                "flags": handler.flags(),
            }))
        })
        .collect();

    let mut body = window_json(&window);
    merge(
        &mut body,
        json!({
            "slow_ms": observe.config.slow_function_ms,
            "blocking_ms": observe.config.blocking_ms,
            "summary": {
                "functions": known,
                "slow": slow,
                "blocking": blocking,
                "handlers": handlers_found,
                "more": more,
            },
            "searched": plan.is_some(),
            "matched": matched,
            "functions": listed,
            "handlers": handlers,
        }),
    );

    Ok(answer(body))
}

/// `GET {path}/api/findings`: how many statements and functions stand out, for the overview
/// and the navigation.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn findings(
    observe: Inject<Observe>,
    Query(view): Query<View>,
    request: Request,
) -> laravel::Result<Response> {
    let service = match admit(&observe, request, view.service.as_deref()).await? {
        Ok(service) => service,
        Err(stopped) => return Ok(stopped),
    };

    let window = view.window();
    let (statements, _) = statements(&observe, service.as_str(), &window).await?;
    let functions = functions_of(&observe, service.as_str(), &window).await?;
    let handlers = handlers_of(&observe, service.as_str(), &window).await?;
    let count = |wanted: fn(&Statement) -> bool| {
        statements
            .iter()
            .filter(|statement| wanted(statement))
            .count()
    };

    let growing = crate::store::instances::growing(service.as_str(), &window).await?;

    let mut body = window_json(&window);
    merge(
        &mut body,
        json!({
            "memory": { "flagged": growing },
            "queries": {
                "flagged": count(Statement::flagged),
                "slow": count(|statement| statement.slow),
                "heavy": count(|statement| statement.heavy),
                "repeated": count(Statement::repeated),
            },
            "functions": {
                "flagged": functions.iter().filter(|function| function.flagged()).count()
                    + handlers.len(),
                "slow": functions.iter().filter(|function| function.slow).count()
                    + handlers.iter().filter(|handler| handler.slow).count(),
                "blocking": functions.iter().filter(|function| function.blocking()).count()
                    + handlers.iter().filter(|handler| handler.blocking()).count(),
            },
        }),
    );

    Ok(answer(body))
}

#[cfg(test)]
mod folding {
    use serde_json::json;

    use super::fold_prefixes;

    #[test]
    fn an_index_that_a_longer_suggestion_covers_is_not_suggested_beside_it() {
        let wanted = |table: &str, columns: &[&str], statement: i64, time: u64| {
            (
                json!({ "table": table, "columns": columns }),
                vec![json!({ "id": statement })],
                time,
            )
        };
        let mut indexes = vec![
            wanted("visits", &["customer"], 1, 30),
            wanted("visits", &["customer", "visited_at"], 2, 40),
            wanted("visits", &["visited_at"], 3, 5),
            wanted("orders", &["customer"], 4, 7),
            wanted("visits", &["Customer", "visited_at", "page"], 5, 1),
        ];

        fold_prefixes(&mut indexes);

        let mut summary: Vec<(String, usize, usize, u64)> = indexes
            .iter()
            .map(|(index, statements, time)| {
                (
                    index["table"].as_str().unwrap_or_default().to_owned(),
                    index["columns"].as_array().map_or(0, Vec::len),
                    statements.len(),
                    *time,
                )
            })
            .collect();
        summary.sort();

        assert_eq!(
            summary,
            vec![
                // Not covered: another table, and a column that is not at the start.
                ("orders".to_owned(), 1, 1, 7),
                ("visits".to_owned(), 1, 1, 5),
                // The longest one serves the statements of the two it starts with.
                ("visits".to_owned(), 3, 3, 71),
            ]
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statement(duration: u64, count: u64, ran: Edge) -> Statement {
        Statement {
            id: 1,
            sums: Sums {
                count,
                duration,
                ..Sums::default()
            },
            last: 0,
            ran,
            slow: false,
            heavy: false,
        }
    }

    #[test]
    fn a_statement_is_flagged_for_each_thing_that_stands_out() {
        let quiet = statement(1_000, 5, Edge::default());
        assert!(!quiet.flagged());
        assert!(quiet.flags().is_empty());

        let repeated = statement(
            1_000,
            40,
            Edge {
                count: 40,
                executions: 4,
                repeated_executions: 3,
                repeated_count: 36,
                ..Edge::default()
            },
        );
        assert!(repeated.flagged());
        assert_eq!(repeated.flags(), ["repeated"]);
        assert_eq!(
            repeated_json(&repeated.ran),
            json!({ "executions": 3, "of": 4, "average": 12.0 })
        );
        assert_eq!(repeated_json(&Edge::default()), Value::Null);

        let all = Statement {
            slow: true,
            heavy: true,
            ..repeated
        };
        assert_eq!(all.flags(), ["slow", "heavy", "repeated"]);
    }

    #[test]
    fn keeping_a_thread_once_is_not_called_blocking() {
        assert!(!blocks(0, 10));
        assert!(!blocks(1, 1));
        assert!(!blocks(1, 22));
        assert!(blocks(2, 2));
        assert!(blocks(4, 4));
        assert!(blocks(5, 1_000));
        // Twice in a hundred thousand calls is the machine, not the function.
        assert!(!blocks(2, 100_000));
    }

    #[test]
    fn ratios_are_safe_and_rounded() {
        assert!((ratio(1, 4) - 0.25).abs() < f64::EPSILON);
        assert!(ratio(5, 0).abs() < f64::EPSILON);
        assert!((rounded(ratio(37, 3)) - 12.3).abs() < f64::EPSILON);
    }

    #[test]
    fn a_function_says_where_it_is() {
        assert_eq!(
            source(Some("app::orders\nsrc/orders.rs:12")),
            (Some("app::orders"), Some("src/orders.rs:12"))
        );
        assert_eq!(source(Some("app::orders")), (Some("app::orders"), None));
        // Measured work has no module, only the place it was measured at.
        assert_eq!(
            source(Some("\nsrc/handlers.rs:40")),
            (None, Some("src/handlers.rs:40"))
        );
        assert_eq!(source(None), (None, None));
    }
}
