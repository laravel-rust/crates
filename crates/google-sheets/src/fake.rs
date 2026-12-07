//! A fake Google for your application's tests: spreadsheets kept in memory, which answer the
//! requests this crate sends, and keep them so that a test can check them.

mod engine;

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use laravel::http::Method;
use serde::Serialize;
use serde_json::{Value, json};

use crate::client::{Api, Call, Sheets, lock};
use crate::error::GoogleError;
use crate::raw::ApiResponse;
use engine::{Change, Engine, decode, error_body};

/// A request your application sent to the fake.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FakeRequest {
    /// The HTTP method.
    pub method: Method,
    /// `sheets` or `drive`.
    pub api: &'static str,
    /// The path from the API's address, decoded, such as
    /// `v4/spreadsheets/abc/values/'Sheet 1'!A4:append` or `files`.
    pub path: String,
    /// The query string's parameters.
    pub query: Vec<(String, String)>,
    /// The JSON body, or `null`.
    pub body: Value,
}

impl FakeRequest {
    /// A query string parameter's value.
    #[must_use]
    pub fn query_value(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// The range of a request to a range's values, such as `'Sheet 1'!A4`.
    #[must_use]
    pub fn range(&self) -> Option<String> {
        let rest = self.path.split_once("/values/")?.1;
        // The range may hold a `:` itself, as in `A1:B2`; the action follows the last one.
        Some(
            match rest.rsplit_once(':') {
                Some((range, "append" | "clear")) => range,
                _ => rest,
            }
            .to_owned(),
        )
    }

    /// The spreadsheet a Sheets request is about.
    #[must_use]
    pub fn spreadsheet_id(&self) -> Option<&str> {
        let rest = self.path.strip_prefix("v4/spreadsheets/")?;
        let id = rest.split(['/', ':']).next()?;
        (!id.is_empty()).then_some(id)
    }
}

struct Answer {
    method: Method,
    path: String,
    status: u16,
    body: Value,
}

#[derive(Default)]
struct State {
    engine: Engine,
    requests: Vec<FakeRequest>,
    failures: VecDeque<GoogleError>,
    always: Option<GoogleError>,
    answers: Vec<Answer>,
}

/// The fake Google behind a [`SheetsFake`].
pub(crate) struct FakeGoogle {
    state: Mutex<State>,
}

impl FakeGoogle {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Answer a request as Google would.
    pub(crate) fn respond(&self, call: &Call) -> ApiResponse {
        let mut state = self.state();
        state.engine.settle();

        let path = call
            .path
            .split('/')
            .map(decode)
            .collect::<Vec<_>>()
            .join("/");
        state.requests.push(FakeRequest {
            method: call.method.clone(),
            api: match call.api {
                Api::Sheets => "sheets",
                Api::Drive => "drive",
            },
            path: path.clone(),
            query: call.query.clone(),
            body: call.body.clone().unwrap_or(Value::Null),
        });

        if let Some(error) = state.always.clone().or_else(|| state.failures.pop_front()) {
            return ApiResponse::json_body(error.code, &error_body(&error));
        }
        if let Some(answer) = state
            .answers
            .iter()
            .find(|answer| answer.method == call.method && answer.path == path)
        {
            return ApiResponse::json_body(answer.status, &answer.body);
        }

        let body = call.body.clone().unwrap_or(Value::Null);
        let outcome = match call.api {
            Api::Sheets => match call.path.strip_prefix("v4/spreadsheets") {
                Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                    state.engine.sheets(&call.method, rest, &call.query, &body)
                }
                _ => Err(Box::new(missing(&call.method, &path))),
            },
            Api::Drive if call.path == "files" && call.method == Method::GET => {
                state.engine.list_files(&call.query)
            }
            Api::Drive => Err(Box::new(missing(&call.method, &path))),
        };

        match outcome {
            Ok(body) => ApiResponse::json_body(200, &body),
            Err(error) => ApiResponse::json_body(error.code, &error_body(&error)),
        }
    }
}

fn missing(method: &Method, path: &str) -> GoogleError {
    GoogleError::new(
        404,
        "NOT_FOUND",
        format!("The fake has no answer for {method} {path}; give it one with `with_response`"),
    )
}

/// Google's name for an HTTP status, for the fake's errors.
fn status_name(code: u16) -> &'static str {
    match code {
        400 => "INVALID_ARGUMENT",
        401 => "UNAUTHENTICATED",
        403 => "PERMISSION_DENIED",
        404 => "NOT_FOUND",
        409 => "ABORTED",
        429 => "RESOURCE_EXHAUSTED",
        500 => "INTERNAL",
        501 => "UNIMPLEMENTED",
        503 => "UNAVAILABLE",
        504 => "DEADLINE_EXCEEDED",
        _ => "UNKNOWN",
    }
}

fn failure(code: u16, message: &str) -> GoogleError {
    let error = GoogleError::new(code, status_name(code), message);
    if code == 429 {
        error.with_reason("RATE_LIMIT_EXCEEDED")
    } else {
        error
    }
}

/// Answer your application's requests to Google from memory, for as long as you hold it, so
/// that a test can set up spreadsheets and check what the application did.
///
/// Get one with [`fake()`](crate::fake). The application needs no credentials meanwhile.
///
/// ```no_run
/// use laravel::testing::prelude::*;
/// use serde_json::json;
///
/// # fn create() -> Application { unimplemented!() }
/// #[laravel::test(app = create)]
/// async fn a_member_is_added(app: Application) {
///     let google = laravel_google_sheets_api::fake()
///         .with_sheet("members-sheet", "Members", json!([["id", "name"], ["1", "Ann"]]));
///
///     app.post("/members").json(json!({ "name": "Bob" })).await.assert_created();
///
///     google.assert_appended(|range, rows| range.contains("Members") && rows[0][1] == "Bob");
/// }
/// ```
#[must_use = "the fake stops answering when it is dropped"]
pub struct SheetsFake {
    client: Sheets,
    google: Arc<FakeGoogle>,
}

impl fmt::Debug for SheetsFake {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SheetsFake")
            .field("requests", &self.google.state().requests.len())
            .finish_non_exhaustive()
    }
}

impl SheetsFake {
    // Setting up.

    /// A spreadsheet with this ID and title. It has a sheet, `Sheet1`, unless
    /// [`with_sheet`](Self::with_sheet) gives it others.
    pub fn with_spreadsheet(self, id: &str, title: &str) -> Self {
        self.google.state().engine.ensure_book(id, Some(title));
        self
    }

    /// A sheet with this title and these rows, in the spreadsheet with this ID, which is made
    /// when it doesn't exist yet, with its ID as its title. A sheet that exists already gets the
    /// rows in place of what it held.
    ///
    /// The values are kept as they are, as the `RAW` input option keeps them: text stays text,
    /// and numbers stay numbers.
    ///
    /// # Panics
    ///
    /// Panics when the rows aren't a list of lists of cells.
    pub fn with_sheet(self, spreadsheet_id: &str, title: &str, rows: impl Serialize) -> Self {
        let rows = serde_json::to_value(rows).expect("rows that are JSON");
        let rows: Vec<Vec<Value>> = serde_json::from_value(rows)
            .expect("`with_sheet` takes a list of rows, each a list of cells");
        self.google
            .state()
            .engine
            .put_sheet(spreadsheet_id, title, rows);
        self
    }

    /// Answer the next request with this error, such as `fail_next(429, "Quota exceeded")`, as
    /// Google writes it, with the status name that goes with the code. Call it once more for
    /// each further request that should fail. The client retries as it does against Google,
    /// without waiting, so a `429` or a `5xx` is gone after a retry.
    pub fn fail_next(self, code: u16, message: &str) -> Self {
        self.google
            .state()
            .failures
            .push_back(failure(code, message));
        self
    }

    /// Answer every request with this error, until the fake is dropped.
    pub fn fail_always(self, code: u16, message: &str) -> Self {
        self.google.state().always = Some(failure(code, message));
        self
    }

    /// Answer requests with this method and path with this status and body, such as an
    /// endpoint the fake doesn't know:
    /// `with_response(Method::GET, "v4/spreadsheets/abc/developerMetadata/7", 200, json!({..}))`.
    /// The path is decoded, as [`FakeRequest::path`] writes it.
    pub fn with_response(self, method: Method, path: &str, status: u16, body: Value) -> Self {
        self.google.state().answers.push(Answer {
            method,
            path: path.trim_start_matches('/').to_owned(),
            status,
            body,
        });
        self
    }

    // Looking.

    /// The values of a sheet, as the fake keeps them: unformatted, with formulas as written,
    /// and without the empty rows and cells at the end.
    ///
    /// # Panics
    ///
    /// Panics when the fake has no such spreadsheet or sheet.
    #[must_use]
    pub fn values(&self, spreadsheet_id: &str, title: &str) -> Vec<Vec<Value>> {
        let mut state = self.google.state();
        state.engine.settle();
        let book = state
            .engine
            .book_mut(spreadsheet_id)
            .unwrap_or_else(|| panic!("the fake has no spreadsheet `{spreadsheet_id}`"));
        book.sheets
            .iter()
            .find(|sheet| sheet.title == title)
            .unwrap_or_else(|| panic!("the spreadsheet `{spreadsheet_id}` has no sheet `{title}`"))
            .values()
    }

    /// The titles of a spreadsheet's sheets, in their order.
    ///
    /// # Panics
    ///
    /// Panics when the fake has no such spreadsheet.
    #[must_use]
    pub fn sheet_titles(&self, spreadsheet_id: &str) -> Vec<String> {
        let mut state = self.google.state();
        state.engine.settle();
        state
            .engine
            .book_mut(spreadsheet_id)
            .unwrap_or_else(|| panic!("the fake has no spreadsheet `{spreadsheet_id}`"))
            .sheets
            .iter()
            .map(|sheet| sheet.title.clone())
            .collect()
    }

    /// Each spreadsheet's ID and title, including those the application created.
    #[must_use]
    pub fn spreadsheets(&self) -> Vec<(String, String)> {
        self.google
            .state()
            .engine
            .books
            .iter()
            .map(|book| (book.id.clone(), book.title.clone()))
            .collect()
    }

    /// The requests the application sent, in order.
    #[must_use]
    pub fn requests(&self) -> Vec<FakeRequest> {
        self.google.state().requests.clone()
    }

    // Checking.

    /// Passes when a request matches.
    ///
    /// # Panics
    ///
    /// Panics, listing the requests, when none matches.
    #[track_caller]
    pub fn assert_sent(&self, predicate: impl Fn(&FakeRequest) -> bool) -> &Self {
        let requests = self.requests();
        assert!(
            requests.iter().any(predicate),
            "No request to Google matched. Sent: {}",
            summary(&requests)
        );
        self
    }

    /// Passes when no request matches.
    ///
    /// # Panics
    ///
    /// Panics when one does.
    #[track_caller]
    pub fn assert_not_sent(&self, predicate: impl Fn(&FakeRequest) -> bool) -> &Self {
        let requests = self.requests();
        assert!(
            !requests.iter().any(predicate),
            "A request to Google matched. Sent: {}",
            summary(&requests)
        );
        self
    }

    /// Passes when the application sent this many requests, retries included.
    ///
    /// # Panics
    ///
    /// Panics when it sent another number.
    #[track_caller]
    pub fn assert_sent_count(&self, count: usize) -> &Self {
        let requests = self.requests();
        assert_eq!(
            requests.len(),
            count,
            "Expected {count} requests to Google. Sent: {}",
            summary(&requests)
        );
        self
    }

    /// Passes when the application sent nothing.
    ///
    /// # Panics
    ///
    /// Panics when it sent something.
    #[track_caller]
    pub fn assert_nothing_sent(&self) -> &Self {
        self.assert_sent_count(0)
    }

    /// Passes when values were written to a range, by `update` or a batch update, such that
    /// the predicate holds for the range as sent, such as `'Sheet 1'!A4`, and the rows.
    ///
    /// # Panics
    ///
    /// Panics when no write matches.
    #[track_caller]
    pub fn assert_updated(&self, predicate: impl Fn(&str, &[Value]) -> bool) -> &Self {
        self.assert_change("update", |change| match change {
            Change::Updated { range, values } => predicate(range, values),
            _ => false,
        })
    }

    /// Passes when rows were appended such that the predicate holds for the range as sent and
    /// the rows, as they were written: keyed values are in the header row's order.
    ///
    /// # Panics
    ///
    /// Panics when no append matches.
    #[track_caller]
    pub fn assert_appended(&self, predicate: impl Fn(&str, &[Value]) -> bool) -> &Self {
        self.assert_change("append", |change| match change {
            Change::Appended { range, values } => predicate(range, values),
            _ => false,
        })
    }

    /// Passes when a range was cleared such that the predicate holds for it, as sent.
    ///
    /// # Panics
    ///
    /// Panics when no clear matches.
    #[track_caller]
    pub fn assert_cleared(&self, predicate: impl Fn(&str) -> bool) -> &Self {
        self.assert_change("clear", |change| match change {
            Change::Cleared { range } => predicate(range),
            _ => false,
        })
    }

    /// Passes when a sheet with this title was added.
    ///
    /// # Panics
    ///
    /// Panics when none was.
    #[track_caller]
    pub fn assert_sheet_added(&self, title: &str) -> &Self {
        self.assert_change(
            "sheet added",
            |change| matches!(change, Change::SheetAdded { title: added } if added == title),
        )
    }

    /// Passes when the sheet with this title was deleted.
    ///
    /// # Panics
    ///
    /// Panics when it wasn't.
    #[track_caller]
    pub fn assert_sheet_deleted(&self, title: &str) -> &Self {
        self.assert_change(
            "sheet deleted",
            |change| matches!(change, Change::SheetDeleted { title: deleted } if deleted == title),
        )
    }

    /// Passes when a sheet was renamed from `from` to `to`.
    ///
    /// # Panics
    ///
    /// Panics when it wasn't.
    #[track_caller]
    pub fn assert_sheet_renamed(&self, from: &str, to: &str) -> &Self {
        self.assert_change("sheet renamed", |change| {
            matches!(change, Change::SheetRenamed { from: old, to: new } if old == from && new == to)
        })
    }

    /// Passes when a spreadsheet with this title was created.
    ///
    /// # Panics
    ///
    /// Panics when none was.
    #[track_caller]
    pub fn assert_spreadsheet_created(&self, title: &str) -> &Self {
        self.assert_change("spreadsheet created", |change| {
            matches!(change, Change::SpreadsheetCreated { title: created } if created == title)
        })
    }

    #[track_caller]
    fn assert_change(&self, kind: &str, predicate: impl Fn(&Change) -> bool) -> &Self {
        let changes = self.google.state().engine.changes.clone();
        assert!(
            changes.iter().any(predicate),
            "No {kind} matched. Changes: {}",
            if changes.is_empty() {
                "none".to_owned()
            } else {
                changes.iter().map(describe).collect::<Vec<_>>().join("; ")
            }
        );
        self
    }
}

impl Drop for SheetsFake {
    fn drop(&mut self) {
        if let Some(inner) = &self.client.inner {
            let mut fake = lock(&inner.fake);
            if fake
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &self.google))
            {
                *fake = None;
            }
        }
    }
}

fn describe(change: &Change) -> String {
    match change {
        Change::Updated { range, values } => format!("updated {range} with {}", json!(values)),
        Change::Appended { range, values } => format!("appended {} to {range}", json!(values)),
        Change::Cleared { range } => format!("cleared {range}"),
        Change::SheetAdded { title } => format!("added sheet {title}"),
        Change::SheetDeleted { title } => format!("deleted sheet {title}"),
        Change::SheetRenamed { from, to } => format!("renamed sheet {from} to {to}"),
        Change::SpreadsheetCreated { title } => format!("created spreadsheet {title}"),
    }
}

fn summary(requests: &[FakeRequest]) -> String {
    if requests.is_empty() {
        return "nothing".to_owned();
    }
    requests
        .iter()
        .map(|request| format!("{} {}", request.method, request.path))
        .collect::<Vec<_>>()
        .join(", ")
}

impl Sheets {
    /// Answer this client's requests from memory until the fake is dropped.
    ///
    /// # Panics
    ///
    /// Panics when the provider isn't registered, so that the client has no configuration.
    pub fn fake(&self) -> SheetsFake {
        let google = Arc::new(FakeGoogle {
            state: Mutex::new(State::default()),
        });
        let inner = self
            .inner
            .as_ref()
            .expect("`fake()` needs `SheetsServiceProvider` in the application's `with_providers`");
        *lock(&inner.fake) = Some(Arc::clone(&google));

        SheetsFake {
            client: self.clone(),
            google,
        }
    }
}

/// Answer the application's requests to Google from memory, so that a test can set up
/// spreadsheets and check them. See [`SheetsFake`].
///
/// # Panics
///
/// Panics when [`SheetsServiceProvider`](crate::SheetsServiceProvider) isn't registered in the
/// application the test runs in.
#[track_caller]
pub fn fake() -> SheetsFake {
    Sheets::current()
        .expect("`laravel_google_sheets_api::fake()` needs `SheetsServiceProvider` in the application's `with_providers`")
        .fake()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SheetsConfig;

    fn faked() -> (Sheets, SheetsFake) {
        let client = Sheets::new(SheetsConfig::default());
        let fake =
            client
                .fake()
                .with_sheet("book", "Members", json!([["id", "name"], ["1", "Ann"]]));
        (client, fake)
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime")
            .block_on(future)
    }

    #[test]
    fn the_fake_answers_the_clients_requests_without_credentials() {
        let (client, google) = faked();
        let sheet = client.spreadsheet("book").sheet("Members");

        let rows = block_on(sheet.all()).unwrap();
        assert_eq!(
            rows,
            [
                vec![json!("id"), json!("name")],
                vec![json!("1"), json!("Ann")]
            ]
        );

        block_on(sheet.append(json!([{ "name": "Bob", "id": "2" }]))).unwrap();
        assert_eq!(
            google.values("book", "Members")[2],
            [json!("2"), json!("Bob")]
        );
        google
            .assert_appended(|range, rows| range == "'Members'" && rows[0] == json!(["2", "Bob"]));
        google.assert_sent(|request| request.range().as_deref() == Some("'Members'"));
    }

    #[test]
    fn failures_are_answered_as_google_writes_them() {
        let (client, google) = faked();
        let google = google.fail_next(404, "Requested entity was not found.");

        let error = block_on(client.spreadsheet("book").sheet("Members").all()).unwrap_err();
        assert!(error.is_not_found());
        assert_eq!(error.google().unwrap().status.as_deref(), Some("NOT_FOUND"));

        // A 429 is retried without waiting, and the retry gets through.
        let google = google.fail_next(429, "Quota exceeded");
        assert!(block_on(client.spreadsheet("book").sheet("Members").all()).is_ok());
        google.assert_sent_count(3);
    }

    #[test]
    fn dropping_the_fake_stops_it() {
        let (client, google) = faked();
        drop(google);
        assert!(client.inner().unwrap().fake().is_none());
    }

    #[test]
    fn a_request_knows_its_range_and_spreadsheet() {
        let request = FakeRequest {
            method: Method::POST,
            api: "sheets",
            path: "v4/spreadsheets/abc/values/'Sheet 1'!A1:B2:append".to_owned(),
            query: Vec::new(),
            body: Value::Null,
        };
        assert_eq!(request.range().as_deref(), Some("'Sheet 1'!A1:B2"));
        assert_eq!(request.spreadsheet_id(), Some("abc"));
    }
}
