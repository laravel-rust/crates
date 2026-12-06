//! A fake org for your application's tests: requests are answered in memory, and kept so that a
//! test can check them.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use laravel::http::Method;
use percent_encoding::percent_decode_str;
use serde_json::{Map, Value, json};

use crate::Error;
use crate::client::{Body, Call, Salesforce, checked};
use crate::raw::ApiResponse;
use crate::storage::PendingLogin;
use crate::token::{ApiVersion, Token};

/// The API version of a fake org, unless `SF_API_VERSION` says otherwise.
pub(crate) const DEFAULT_VERSION: &str = "62.0";

const INSTANCE: &str = "https://fake.my.salesforce.com";
const LOGIN: &str = "https://login.salesforce.fake";
const ORGANIZATION_ID: &str = "00DFAKE00000000AAA";
const USER_ID: &str = "005FAKE00000000AAA";
const HALTED: &str =
    "The transaction was rolled back since another operation in the same transaction failed.";

/// A request your application sent to a fake org.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FakeRequest {
    /// The HTTP method.
    pub method: Method,
    /// The path: from the API version's resources, such as `sobjects/Account`, or from the
    /// instance, such as `/services/apexrest/orders`.
    pub path: String,
    /// The query string's parameters.
    pub query: Vec<(String, String)>,
    /// The headers the application added, such as `Sforce-Auto-Assign`.
    pub headers: Vec<(String, String)>,
    /// The body, or `null`.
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
}

/// A change the application made to a fake org's records.
#[derive(Debug, Clone)]
enum Change {
    Created { object: String, record: Value },
    Updated { object: String, record: Value },
    Upserted { object: String, record: Value },
    Deleted { object: String, id: String },
}

struct Answer {
    method: Method,
    pattern: String,
    status: u16,
    body: Value,
}

#[derive(Default)]
struct State {
    connected: bool,
    records: BTreeMap<String, Vec<Map<String, Value>>>,
    queries: Vec<(String, Vec<Value>)>,
    searches: Vec<(String, Vec<Value>)>,
    answers: Vec<Answer>,
    requests: Vec<FakeRequest>,
    changes: Vec<Change>,
    queried: Vec<String>,
    redirects: usize,
    next_id: u64,
}

/// The fake org behind a [`SalesforceFake`].
pub(crate) struct FakeOrg {
    state: Mutex<State>,
}

impl FakeOrg {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn version(&self, client: &Salesforce) -> String {
        client
            .config()
            .version()
            .unwrap_or_else(|| DEFAULT_VERSION.to_owned())
    }

    fn fake_token(&self, client: &Salesforce) -> Token {
        Token {
            access_token: "00DFAKE!fake-access-token".to_owned(),
            refresh_token: Some("fake-refresh-token".to_owned()),
            instance_url: INSTANCE.to_owned(),
            id: Some(format!("{LOGIN}/id/{ORGANIZATION_ID}/{USER_ID}")),
            token_type: "Bearer".to_owned(),
            issued_at: Some(laravel::now().timestamp().as_millisecond().to_string()),
            signature: None,
            scope: Some("api refresh_token".to_owned()),
            login_url: LOGIN.to_owned(),
            version: Some(ApiVersion::new(&self.version(client))),
            resources: None,
        }
    }

    pub(crate) fn token(&self, client: &Salesforce) -> Result<Token, Error> {
        if !self.is_connected() {
            return Err(Error::NotConnected);
        }
        Ok(self.fake_token(client))
    }

    pub(crate) fn connect(&self, client: &Salesforce) -> Token {
        self.state().connected = true;
        self.fake_token(client)
    }

    pub(crate) fn disconnect(&self) {
        self.state().connected = false;
    }

    pub(crate) fn is_connected(&self) -> bool {
        self.state().connected
    }

    pub(crate) fn authorization_url(&self, login: &PendingLogin) -> String {
        self.state().redirects += 1;
        format!("{LOGIN}/services/oauth2/authorize?state={}", login.state)
    }

    /// Answer a request as Salesforce would.
    pub(crate) fn answer(&self, client: &Salesforce, call: &Call) -> Result<ApiResponse, Error> {
        let version = self.version(client);
        let mut state = self.state();
        if !state.connected {
            return Err(Error::NotConnected);
        }

        let (path, mut query) = normalize(&call.path, &version);
        query.extend(call.query.iter().cloned());
        let body = match &call.body {
            Some(Body::Json(body)) => body.clone(),
            Some(Body::Bytes(bytes, _)) => {
                Value::String(String::from_utf8_lossy(bytes).into_owned())
            }
            None => Value::Null,
        };

        state.requests.push(FakeRequest {
            method: call.method.clone(),
            path: path.clone(),
            query: query.clone(),
            headers: call.headers.clone(),
            body: body.clone(),
        });

        let response = state.route(&call.method, &path, &query, &body, &version);
        checked(response)
    }
}

impl State {
    fn route(
        &mut self,
        method: &Method,
        path: &str,
        query: &[(String, String)],
        body: &Value,
        version: &str,
    ) -> ApiResponse {
        if let Some(answer) = self
            .answers
            .iter()
            .find(|answer| answer.method == method && wildcard(&answer.pattern, path))
        {
            return ApiResponse::json_body(answer.status, &answer.body);
        }

        if path == "/services/data" && method == Method::GET {
            return ok(&json!([{
                "label": "Fake",
                "url": format!("/services/data/v{version}"),
                "version": version,
            }]));
        }
        if path.starts_with(&format!("{LOGIN}/id/")) && method == Method::GET {
            return ok(&identity());
        }
        if path.starts_with('/') || path.starts_with("http") {
            return not_found();
        }

        let segments: Vec<String> = path
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(|segment| percent_decode_str(segment).decode_utf8_lossy().into_owned())
            .collect();
        let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
        let parameter = |name: &str| {
            query
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };

        match (method.as_str(), segments.as_slice()) {
            ("GET", []) => ok(&resources(version)),
            ("GET", ["limits"]) => ok(&json!({
                "DailyApiRequests": { "Max": 15000, "Remaining": 15000_usize.saturating_sub(self.requests.len()) },
                "DataStorageMB": { "Max": 5, "Remaining": 5 },
            })),
            ("GET", ["sobjects"]) => ok(&json!({
                "encoding": "UTF-8",
                "maxBatchSize": 200,
                "sobjects": self.records.keys().map(|name| json!({ "name": name, "label": name, "custom": name.ends_with("__c") })).collect::<Vec<_>>(),
            })),
            ("GET", ["query" | "queryAll"]) => {
                if let Some(soql) = parameter("explain") {
                    self.queried.push(soql.to_owned());
                    return ok(&json!({ "plans": [] }));
                }
                self.query(parameter("q").unwrap_or_default())
            }
            ("GET", ["query" | "queryAll", _]) => {
                error(400, "INVALID_QUERY_LOCATOR", "invalid query locator")
            }
            ("GET", ["search"]) => self.search(parameter("q").unwrap_or_default()),
            ("POST", ["sobjects", object]) => self.create(object, body, version),
            ("GET", ["sobjects", object]) => ok(&json!({
                "objectDescribe": { "name": object, "label": object, "custom": object.ends_with("__c") },
                "recentItems": [],
            })),
            ("GET", ["sobjects", object, "describe"]) => ok(&self.describe(object)),
            ("GET", ["sobjects", object, id]) => {
                self.read(object, "Id", id, parameter("fields"), version)
            }
            ("PATCH", ["sobjects", object, id]) => self.update(object, id, body),
            ("DELETE", ["sobjects", object, id]) => self.delete(object, id),
            ("GET", ["sobjects", object, field, value]) => {
                self.read(object, field, value, parameter("fields"), version)
            }
            ("PATCH", ["sobjects", object, field, value]) => {
                self.upsert(object, field, value, body, version)
            }
            ("POST", ["composite"]) => self.composite(body, version),
            ("POST", ["composite", "batch"]) => self.batch(body, version),
            ("POST", ["composite", "sobjects"]) => {
                self.collection(body, version, |state, object, record, version| {
                    state.create(object, &record, version)
                })
            }
            ("PATCH", ["composite", "sobjects"]) => {
                self.collection(body, version, |state, object, record, _| {
                    let id = record["id"]
                        .as_str()
                        .or_else(|| record["Id"].as_str())
                        .unwrap_or_default()
                        .to_owned();
                    let response = state.update(object, &id, &record);
                    if response.status() < 400 {
                        ApiResponse::json_body(
                            200,
                            &json!({ "id": id, "success": true, "errors": [] }),
                        )
                    } else {
                        response
                    }
                })
            }
            ("PATCH", ["composite", "sobjects", object, field]) => {
                let (object, field) = ((*object).to_owned(), (*field).to_owned());
                self.collection(body, version, move |state, _, record, version| {
                    let value = record[field.as_str()]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| record[field.as_str()].to_string());
                    state.upsert(&object, &field, &value, &record, version)
                })
            }
            ("DELETE", ["composite", "sobjects"]) => {
                let ids: Vec<String> = parameter("ids")
                    .unwrap_or_default()
                    .split(',')
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
                    .collect();
                let results: Vec<Value> = ids
                    .iter()
                    .map(|id| {
                        let object = self.object_of(id);
                        match object.map(|object| self.delete(&object, id)) {
                            Some(response) if response.status() < 400 => json!({ "id": id, "success": true, "errors": [] }),
                            _ => json!({ "id": id, "success": false, "errors": [{ "statusCode": "ENTITY_IS_DELETED", "message": "entity is deleted", "fields": [] }] }),
                        }
                    })
                    .collect();
                ok(&Value::Array(results))
            }
            _ => not_found(),
        }
    }

    fn new_id(&mut self, object: &str) -> String {
        self.next_id += 1;
        let prefix = match object {
            "Account" => "001",
            "Contact" => "003",
            "Opportunity" => "006",
            "Lead" => "00Q",
            "Case" => "500",
            "User" => "005",
            _ => "a00",
        };
        format!("{prefix}FAKE{:0>8}AAA", self.next_id)
    }

    fn object_of(&self, id: &str) -> Option<String> {
        self.records.iter().find_map(|(object, records)| {
            records
                .iter()
                .any(|record| record["Id"] == *id)
                .then(|| object.clone())
        })
    }

    fn store(&mut self, object: &str, mut record: Map<String, Value>, version: &str) -> String {
        let id = match record.get("Id").and_then(Value::as_str) {
            Some(id) if !id.is_empty() => id.to_owned(),
            _ => self.new_id(object),
        };
        record.insert("Id".to_owned(), json!(id));
        record.insert(
            "attributes".to_owned(),
            json!({ "type": object, "url": format!("/services/data/v{version}/sobjects/{object}/{id}") }),
        );
        self.records
            .entry(object.to_owned())
            .or_default()
            .push(record);
        id
    }

    fn create(&mut self, object: &str, body: &Value, version: &str) -> ApiResponse {
        let Some(fields) = body.as_object() else {
            return error(
                400,
                "JSON_PARSER_ERROR",
                "The request body must be a JSON object.",
            );
        };
        let mut fields = fields.clone();
        fields.remove("attributes");
        fields.remove("Id");

        let id = self.store(object, fields.clone(), version);
        fields.insert("Id".to_owned(), json!(id));
        self.changes.push(Change::Created {
            object: object.to_owned(),
            record: Value::Object(fields),
        });

        ApiResponse::json_body(201, &json!({ "id": id, "success": true, "errors": [] }))
    }

    fn position(&self, object: &str, field: &str, value: &str) -> Vec<usize> {
        self.records
            .get(object)
            .map(|records| {
                records
                    .iter()
                    .enumerate()
                    .filter(|(_, record)| matches_value(record.get(field), value))
                    .map(|(index, _)| index)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn read(
        &self,
        object: &str,
        field: &str,
        value: &str,
        fields: Option<&str>,
        version: &str,
    ) -> ApiResponse {
        let found = self.position(object, field, value);
        let Some(&index) = found.first() else {
            return not_found();
        };
        if found.len() > 1 {
            return ApiResponse::json_body(
                300,
                &json!(
                    found
                        .iter()
                        .map(|&index| format!(
                            "/services/data/v{version}/sobjects/{object}/{}",
                            self.records[object][index]["Id"]
                                .as_str()
                                .unwrap_or_default()
                        ))
                        .collect::<Vec<_>>()
                ),
            );
        }

        let record = &self.records[object][index];
        let selected: Option<Vec<&str>> =
            fields.map(|fields| fields.split(',').map(str::trim).collect());
        ok(&project(record, selected.as_deref()))
    }

    fn update(&mut self, object: &str, id: &str, body: &Value) -> ApiResponse {
        let Some(fields) = body.as_object() else {
            return error(
                400,
                "JSON_PARSER_ERROR",
                "The request body must be a JSON object.",
            );
        };
        let Some(&index) = self.position(object, "Id", id).first() else {
            return not_found();
        };

        let record = &mut self.records.get_mut(object).expect("found above")[index];
        let mut changed = Map::new();
        for (key, value) in fields {
            if key != "attributes" && !key.eq_ignore_ascii_case("id") {
                record.insert(key.clone(), value.clone());
                changed.insert(key.clone(), value.clone());
            }
        }
        changed.insert("Id".to_owned(), json!(id));
        self.changes.push(Change::Updated {
            object: object.to_owned(),
            record: Value::Object(changed),
        });

        ApiResponse::json_body(204, &Value::Null)
    }

    fn delete(&mut self, object: &str, id: &str) -> ApiResponse {
        let Some(&index) = self.position(object, "Id", id).first() else {
            return not_found();
        };

        self.records
            .get_mut(object)
            .expect("found above")
            .remove(index);
        self.changes.push(Change::Deleted {
            object: object.to_owned(),
            id: id.to_owned(),
        });

        ApiResponse::json_body(204, &Value::Null)
    }

    fn upsert(
        &mut self,
        object: &str,
        field: &str,
        value: &str,
        body: &Value,
        version: &str,
    ) -> ApiResponse {
        let Some(fields) = body.as_object() else {
            return error(
                400,
                "JSON_PARSER_ERROR",
                "The request body must be a JSON object.",
            );
        };
        let mut fields = fields.clone();
        fields.remove("attributes");
        let found = self.position(object, field, value);

        match found.as_slice() {
            [] => {
                fields.insert(field.to_owned(), json!(value));
                let id = self.store(object, fields.clone(), version);
                fields.insert("Id".to_owned(), json!(id));
                self.changes.push(Change::Upserted {
                    object: object.to_owned(),
                    record: Value::Object(fields),
                });
                ApiResponse::json_body(
                    201,
                    &json!({ "id": id, "success": true, "errors": [], "created": true }),
                )
            }
            [index] => {
                let record = &mut self.records.get_mut(object).expect("found above")[*index];
                for (key, value) in &fields {
                    record.insert(key.clone(), value.clone());
                }
                let id = record["Id"].as_str().unwrap_or_default().to_owned();
                fields.insert("Id".to_owned(), json!(id));
                self.changes.push(Change::Upserted {
                    object: object.to_owned(),
                    record: Value::Object(fields),
                });
                ApiResponse::json_body(
                    200,
                    &json!({ "id": id, "success": true, "errors": [], "created": false }),
                )
            }
            several => ApiResponse::json_body(
                300,
                &json!(
                    several
                        .iter()
                        .map(|&index| format!(
                            "/services/data/v{version}/sobjects/{object}/{}",
                            self.records[object][index]["Id"]
                                .as_str()
                                .unwrap_or_default()
                        ))
                        .collect::<Vec<_>>()
                ),
            ),
        }
    }

    fn describe(&self, object: &str) -> Value {
        let mut names: Vec<String> = vec!["Id".to_owned()];
        for record in self.records.get(object).into_iter().flatten() {
            for key in record.keys() {
                if key != "attributes" && !names.contains(key) {
                    names.push(key.clone());
                }
            }
        }

        json!({
            "name": object,
            "label": object,
            "custom": object.ends_with("__c"),
            "fields": names.iter().map(|name| json!({ "name": name, "label": name, "type": if name == "Id" { "id" } else { "string" } })).collect::<Vec<_>>(),
        })
    }

    fn query(&mut self, soql: &str) -> ApiResponse {
        self.queried.push(soql.to_owned());

        if let Some((_, records)) = self
            .queries
            .iter()
            .rev()
            .find(|(pattern, _)| wildcard(&squash(pattern), &squash(soql)))
        {
            return ok(&json!({ "totalSize": records.len(), "done": true, "records": records }));
        }

        match soql::run(soql, &self.records) {
            Ok((total, records)) => {
                ok(&json!({ "totalSize": total, "done": true, "records": records }))
            }
            Err(message) => error(
                400,
                "MALFORMED_QUERY",
                &format!(
                    "{message}. The fake runs simple queries only: give it this query's records with `with_query`."
                ),
            ),
        }
    }

    fn search(&mut self, sosl: &str) -> ApiResponse {
        self.queried.push(sosl.to_owned());

        let records = self
            .searches
            .iter()
            .rev()
            .find(|(pattern, _)| wildcard(&squash(pattern), &squash(sosl)))
            .map(|(_, records)| records.clone())
            .unwrap_or_default();

        ok(&json!({ "searchRecords": records }))
    }

    fn composite(&mut self, body: &Value, version: &str) -> ApiResponse {
        let all_or_none = body["allOrNone"].as_bool().unwrap_or(false);
        let Some(requests) = body["compositeRequest"].as_array() else {
            return error(400, "JSON_PARSER_ERROR", "compositeRequest is required");
        };
        let before = (self.records.clone(), self.changes.clone());
        let mut results: BTreeMap<String, Value> = BTreeMap::new();
        let mut responses = Vec::new();
        let mut failed = false;

        for request in requests {
            let reference = request["referenceId"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let method = request["method"]
                .as_str()
                .and_then(|method| Method::from_bytes(method.as_bytes()).ok())
                .unwrap_or(Method::GET);
            let resolved = resolve_references(
                &json!({ "url": request["url"], "body": request["body"] }),
                &results,
            );

            let response = match resolved {
                Ok(resolved) => {
                    let (path, query) =
                        normalize(resolved["url"].as_str().unwrap_or_default(), version);
                    self.route(&method, &path, &query, &resolved["body"], version)
                }
                Err(missing) => error(
                    400,
                    "PROCESSING_HALTED",
                    &format!(
                        "Invalid reference specified. No value for {missing} found in {reference}."
                    ),
                ),
            };

            let status = response.status();
            let answer: Value = response.json().unwrap_or(Value::Null);
            if status < 400 {
                results.insert(reference.clone(), answer.clone());
            } else {
                failed = true;
            }
            responses.push(json!({ "body": answer, "httpHeaders": {}, "httpStatusCode": status, "referenceId": reference }));
        }

        if all_or_none && failed {
            (self.records, self.changes) = before;
            for response in &mut responses {
                if response["httpStatusCode"].as_u64().unwrap_or(0) < 400 {
                    response["httpStatusCode"] = json!(400);
                    response["body"] =
                        json!([{ "errorCode": "PROCESSING_HALTED", "message": HALTED }]);
                }
            }
        }

        ok(&json!({ "compositeResponse": responses }))
    }

    fn batch(&mut self, body: &Value, version: &str) -> ApiResponse {
        let halt = body["haltOnError"].as_bool().unwrap_or(false);
        let Some(requests) = body["batchRequests"].as_array() else {
            return error(400, "JSON_PARSER_ERROR", "batchRequests is required");
        };
        let mut results = Vec::new();
        let mut halted = false;
        let mut has_errors = false;

        for request in requests {
            if halted {
                results.push(json!({ "statusCode": 412, "result": [{ "errorCode": "BATCH_PROCESSING_HALTED", "message": "Batch processing halted per request" }] }));
                continue;
            }
            let method = request["method"]
                .as_str()
                .and_then(|method| Method::from_bytes(method.as_bytes()).ok())
                .unwrap_or(Method::GET);
            let url = request["url"].as_str().unwrap_or_default();
            let url = url.split_once('/').map_or(url, |(_, rest)| rest);
            let (path, query) = normalize(url, version);
            let response = self.route(&method, &path, &query, &request["richInput"], version);

            let status = response.status();
            if status >= 400 {
                has_errors = true;
                halted = halt;
            }
            results.push(json!({ "statusCode": status, "result": response.json::<Value>().unwrap_or(Value::Null) }));
        }

        ok(&json!({ "hasErrors": has_errors, "results": results }))
    }

    fn collection(
        &mut self,
        body: &Value,
        version: &str,
        each: impl Fn(&mut Self, &str, Value, &str) -> ApiResponse,
    ) -> ApiResponse {
        let all_or_none = body["allOrNone"].as_bool().unwrap_or(false);
        let records = body["records"].as_array().cloned().unwrap_or_default();
        let before = (self.records.clone(), self.changes.clone());

        let mut results: Vec<Value> = records
            .into_iter()
            .map(|record| {
                let object = record["attributes"]["type"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let response = each(self, &object, record, version);
                let answer: Value = response.json().unwrap_or(Value::Null);
                if response.status() < 400 {
                    answer
                } else {
                    json!({ "success": false, "errors": collection_errors(&answer) })
                }
            })
            .collect();

        if all_or_none && results.iter().any(|result| result["success"] != true) {
            (self.records, self.changes) = before;
            for result in &mut results {
                if result["success"] == true {
                    *result = json!({ "success": false, "errors": [{ "statusCode": "ALL_OR_NONE_OPERATION_ROLLED_BACK", "message": "Record rolled back because not all records were valid and the request was using AllOrNone header", "fields": [] }] });
                }
            }
        }

        ok(&Value::Array(results))
    }
}

/// Errors as sObject Collections write them, with the code as `statusCode`.
fn collection_errors(answer: &Value) -> Value {
    crate::error::ApiError::list(answer)
        .into_iter()
        .map(|error| {
            json!({ "statusCode": error.error_code, "message": error.message, "fields": error.fields })
        })
        .collect()
}

/// A path relative to the API version's resources when it is under them, and the query string
/// it carried.
fn normalize(path: &str, version: &str) -> (String, Vec<(String, String)>) {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let query: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();

    let path = path.strip_prefix(INSTANCE).unwrap_or(path);
    let path = match path.strip_prefix("/services/data/v") {
        Some(rest) => match rest.split_once('/') {
            Some((_, rest)) => rest.to_owned(),
            None => String::new(),
        },
        None if path == format!("/services/data/v{version}") => String::new(),
        None => path.to_owned(),
    };

    (path, query)
}

fn ok(body: &Value) -> ApiResponse {
    ApiResponse::json_body(200, body)
}

fn error(status: u16, code: &str, message: &str) -> ApiResponse {
    ApiResponse::json_body(status, &json!([{ "errorCode": code, "message": message }]))
}

fn not_found() -> ApiResponse {
    error(404, "NOT_FOUND", "The requested resource does not exist")
}

fn identity() -> Value {
    json!({
        "id": format!("{LOGIN}/id/{ORGANIZATION_ID}/{USER_ID}"),
        "user_id": USER_ID,
        "organization_id": ORGANIZATION_ID,
        "username": "fake@example.com",
        "display_name": "Fake User",
        "email": "fake@example.com",
        "active": true,
    })
}

fn resources(version: &str) -> Value {
    let mut resources = Map::new();
    for name in [
        "sobjects",
        "query",
        "queryAll",
        "search",
        "limits",
        "composite",
        "recent",
        "tabs",
        "theme",
        "appMenu",
        "quickActions",
        "jobs",
    ] {
        resources.insert(
            name.to_owned(),
            json!(format!("/services/data/v{version}/{name}")),
        );
    }
    Value::Object(resources)
}

/// Whether a record's field holds the value, compared as text.
fn matches_value(field: Option<&Value>, value: &str) -> bool {
    match field {
        Some(Value::String(text)) => text == value,
        Some(Value::Number(number)) => value.parse::<f64>().ok() == number.as_f64(),
        Some(Value::Bool(flag)) => value == if *flag { "true" } else { "false" },
        _ => false,
    }
}

/// A record with only these fields, and its attributes.
fn project(record: &Map<String, Value>, fields: Option<&[&str]>) -> Value {
    let Some(fields) = fields else {
        return Value::Object(record.clone());
    };

    let mut projected = Map::new();
    if let Some(attributes) = record.get("attributes") {
        projected.insert("attributes".to_owned(), attributes.clone());
    }
    for field in fields {
        let value = record
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(field))
            .map_or(Value::Null, |(_, value)| value.clone());
        projected.insert((*field).to_owned(), value);
    }
    Value::Object(projected)
}

/// Whitespace collapsed, for comparing queries.
fn squash(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether `text` matches `pattern`, where `*` matches anything.
fn wildcard(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }

    let mut rest = text;
    for (index, part) in parts.iter().enumerate() {
        if index == 0 {
            let Some(after) = rest.strip_prefix(part) else {
                return false;
            };
            rest = after;
        } else if index == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            let Some(found) = rest.find(part) else {
                return false;
            };
            rest = &rest[found + part.len()..];
        }
    }
    true
}

/// A composite subrequest's URL and body with `@{Reference.field}` replaced by what the
/// referenced subrequest answered. Fails with the reference that has no value.
fn resolve_references(value: &Value, results: &BTreeMap<String, Value>) -> Result<Value, String> {
    match value {
        Value::String(text) => {
            let mut resolved = String::new();
            let mut rest = text.as_str();
            while let Some(start) = rest.find("@{") {
                resolved.push_str(&rest[..start]);
                let Some(end) = rest[start..].find('}') else {
                    break;
                };
                let reference = &rest[start + 2..start + end];
                let found = lookup(results, reference).ok_or_else(|| reference.to_owned())?;
                match found {
                    Value::String(found) => resolved.push_str(&found),
                    other => resolved.push_str(&other.to_string()),
                }
                rest = &rest[start + end + 1..];
            }
            resolved.push_str(rest);
            Ok(Value::String(resolved))
        }
        Value::Array(items) => items
            .iter()
            .map(|item| resolve_references(item, results))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Value::Object(object) => object
            .iter()
            .map(|(key, value)| Ok((key.clone(), resolve_references(value, results)?)))
            .collect::<Result<Map<_, _>, String>>()
            .map(Value::Object),
        other => Ok(other.clone()),
    }
}

/// `NewAccount.id` or `Query.records[0].Id` in the results.
fn lookup(results: &BTreeMap<String, Value>, reference: &str) -> Option<Value> {
    let mut parts = reference.split('.');
    let mut value = results.get(parts.next()?)?.clone();

    for part in parts {
        let (name, index) = match part.split_once('[') {
            Some((name, index)) => (name, index.trim_end_matches(']').parse::<usize>().ok()),
            None => (part, None),
        };
        value = value.get(name)?.clone();
        if let Some(index) = index {
            value = value.get(index)?.clone();
        }
    }

    (!value.is_null()).then_some(value)
}

/// A tiny SOQL runner, for the fake: `SELECT` fields, `COUNT()` or `FIELDS(ALL)` `FROM` an
/// object, with `WHERE` conditions joined by `AND`, `ORDER BY` and `LIMIT`.
mod soql {
    use super::{BTreeMap, Map, Ordering, Value, project};

    #[derive(Debug, Clone, PartialEq)]
    enum Token {
        Word(String),
        Text(String),
        Symbol(String),
    }

    fn tokens(soql: &str) -> Result<Vec<Token>, String> {
        let mut tokens = Vec::new();
        let mut chars = soql.chars().peekable();

        while let Some(&character) = chars.peek() {
            if character.is_whitespace() {
                chars.next();
            } else if character == '\'' {
                chars.next();
                let mut text = String::new();
                loop {
                    match chars.next() {
                        Some('\\') => match chars.next() {
                            Some('n') => text.push('\n'),
                            Some('t') => text.push('\t'),
                            Some('r') => text.push('\r'),
                            Some(other) => text.push(other),
                            None => return Err("unterminated string".to_owned()),
                        },
                        Some('\'') => break,
                        Some(other) => text.push(other),
                        None => return Err("unterminated string".to_owned()),
                    }
                }
                tokens.push(Token::Text(text));
            } else if "=!<>".contains(character) {
                let mut symbol = String::new();
                while let Some(&next) = chars.peek() {
                    if "=!<>".contains(next) {
                        symbol.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                tokens.push(Token::Symbol(symbol));
            } else if ",()".contains(character) {
                chars.next();
                tokens.push(Token::Symbol(character.to_string()));
            } else {
                let mut word = String::new();
                while let Some(&next) = chars.peek() {
                    if next.is_whitespace() || "=!<>,()'".contains(next) {
                        break;
                    }
                    word.push(next);
                    chars.next();
                }
                tokens.push(Token::Word(word));
            }
        }

        Ok(tokens)
    }

    fn keyword(token: Option<&Token>, word: &str) -> bool {
        matches!(token, Some(Token::Word(found)) if found.eq_ignore_ascii_case(word))
    }

    enum Literal {
        Value(Value),
        List(Vec<Value>),
    }

    struct Condition {
        field: String,
        operator: String,
        literal: Literal,
    }

    fn literal(token: Option<&Token>) -> Result<Value, String> {
        match token {
            Some(Token::Text(text)) => Ok(Value::String(text.clone())),
            Some(Token::Word(word)) => {
                let lower = word.to_lowercase();
                match lower.as_str() {
                    "null" => Ok(Value::Null),
                    "true" => Ok(Value::Bool(true)),
                    "false" => Ok(Value::Bool(false)),
                    _ => serde_json::from_str::<Value>(word)
                        .ok()
                        .filter(Value::is_number)
                        .ok_or_else(|| format!("unexpected value `{word}`")),
                }
            }
            _ => Err("a value was expected".to_owned()),
        }
    }

    /// The number of matching records and the selected ones, or why the query can't run.
    pub(super) fn run(
        soql: &str,
        records: &BTreeMap<String, Vec<Map<String, Value>>>,
    ) -> Result<(usize, Vec<Value>), String> {
        let tokens = tokens(soql)?;
        let mut position = 0;
        let next = |position: &mut usize| {
            let token = tokens.get(*position);
            *position += 1;
            token
        };

        if !keyword(next(&mut position), "select") {
            return Err("a query starts with SELECT".to_owned());
        }

        // The selected fields, `None` for every field, or an empty list for `COUNT()`.
        let mut fields: Option<Vec<String>> = Some(Vec::new());
        let mut count = false;
        loop {
            match next(&mut position) {
                Some(Token::Word(word)) if word.eq_ignore_ascii_case("count") => {
                    if next(&mut position) != Some(&Token::Symbol("(".to_owned()))
                        || next(&mut position) != Some(&Token::Symbol(")".to_owned()))
                    {
                        return Err("only COUNT() is understood".to_owned());
                    }
                    count = true;
                }
                Some(Token::Word(word)) if word.eq_ignore_ascii_case("fields") => {
                    let _ = next(&mut position);
                    let _ = next(&mut position);
                    let _ = next(&mut position);
                    fields = None;
                }
                Some(Token::Word(word)) => {
                    if let Some(fields) = fields.as_mut() {
                        fields.push(word.clone());
                    }
                }
                _ => return Err("a field was expected".to_owned()),
            }
            if tokens.get(position) == Some(&Token::Symbol(",".to_owned())) {
                position += 1;
                continue;
            }
            break;
        }

        if !keyword(next(&mut position), "from") {
            return Err("FROM was expected after the fields".to_owned());
        }
        let Some(Token::Word(object)) = next(&mut position) else {
            return Err("an object was expected after FROM".to_owned());
        };

        let mut conditions = Vec::new();
        let mut order: Option<(String, bool)> = None;
        let mut limit: Option<usize> = None;

        if keyword(tokens.get(position), "where") {
            position += 1;
            loop {
                let Some(Token::Word(field)) = next(&mut position) else {
                    return Err("a field was expected in WHERE".to_owned());
                };
                let operator = match next(&mut position) {
                    Some(Token::Symbol(symbol)) => symbol.clone(),
                    Some(Token::Word(word)) if word.eq_ignore_ascii_case("like") => {
                        "like".to_owned()
                    }
                    Some(Token::Word(word)) if word.eq_ignore_ascii_case("in") => "in".to_owned(),
                    _ => return Err(format!("an operator was expected after {field}")),
                };
                let literal = if operator == "in" {
                    if next(&mut position) != Some(&Token::Symbol("(".to_owned())) {
                        return Err("IN needs a list".to_owned());
                    }
                    let mut values = Vec::new();
                    loop {
                        values.push(literal(next(&mut position))?);
                        match next(&mut position) {
                            Some(Token::Symbol(symbol)) if symbol == "," => {}
                            Some(Token::Symbol(symbol)) if symbol == ")" => break,
                            _ => return Err("IN's list isn't closed".to_owned()),
                        }
                    }
                    Literal::List(values)
                } else {
                    Literal::Value(literal(next(&mut position))?)
                };
                conditions.push(Condition {
                    field: field.clone(),
                    operator,
                    literal,
                });

                if keyword(tokens.get(position), "and") {
                    position += 1;
                    continue;
                }
                break;
            }
        }

        if keyword(tokens.get(position), "order") {
            position += 1;
            if !keyword(next(&mut position), "by") {
                return Err("BY was expected after ORDER".to_owned());
            }
            let Some(Token::Word(field)) = next(&mut position) else {
                return Err("a field was expected after ORDER BY".to_owned());
            };
            let mut ascending = true;
            if keyword(tokens.get(position), "desc") {
                ascending = false;
                position += 1;
            } else if keyword(tokens.get(position), "asc") {
                position += 1;
            }
            order = Some((field.clone(), ascending));
        }

        if keyword(tokens.get(position), "limit") {
            position += 1;
            limit = match next(&mut position) {
                Some(Token::Word(number)) => Some(
                    number
                        .parse()
                        .map_err(|_| "LIMIT needs a number".to_owned())?,
                ),
                _ => return Err("LIMIT needs a number".to_owned()),
            };
        }

        if position < tokens.len() {
            return Err(format!("unexpected {:?}", tokens[position]));
        }

        let field_of = |record: &Map<String, Value>, field: &str| -> Value {
            record
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(field))
                .map_or(Value::Null, |(_, value)| value.clone())
        };

        let empty = Vec::new();
        let stored = records
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(object))
            .map_or(&empty, |(_, records)| records);

        let mut matching: Vec<&Map<String, Value>> = stored
            .iter()
            .filter(|record| {
                conditions.iter().all(|condition| {
                    let value = field_of(record, &condition.field);
                    match (&condition.literal, condition.operator.as_str()) {
                        (Literal::List(values), "in") => values.contains(&value),
                        (Literal::Value(literal), "=") => value == *literal,
                        (Literal::Value(literal), "!=") => value != *literal,
                        (Literal::Value(Value::String(pattern)), "like") => {
                            like(value.as_str().unwrap_or_default(), pattern)
                        }
                        (Literal::Value(literal), operator) => {
                            let ordering = compare(&value, literal);
                            match operator {
                                "<" => ordering == Some(Ordering::Less),
                                ">" => ordering == Some(Ordering::Greater),
                                "<=" => matches!(ordering, Some(Ordering::Less | Ordering::Equal)),
                                ">=" => {
                                    matches!(ordering, Some(Ordering::Greater | Ordering::Equal))
                                }
                                _ => false,
                            }
                        }
                        _ => false,
                    }
                })
            })
            .collect();

        if let Some((field, ascending)) = &order {
            matching.sort_by(|left, right| {
                let ordering = compare(&field_of(left, field), &field_of(right, field))
                    .unwrap_or(Ordering::Equal);
                if *ascending {
                    ordering
                } else {
                    ordering.reverse()
                }
            });
        }

        let total = matching.len();
        if count {
            return Ok((total, Vec::new()));
        }

        let selected: Vec<Value> = matching
            .into_iter()
            .take(limit.unwrap_or(usize::MAX))
            .map(|record| {
                let names: Option<Vec<&str>> = fields
                    .as_ref()
                    .map(|fields| fields.iter().map(String::as_str).collect());
                project(record, names.as_deref())
            })
            .collect();

        Ok((limit.map_or(total, |limit| total.min(limit)), selected))
    }

    fn compare(left: &Value, right: &Value) -> Option<Ordering> {
        match (left, right) {
            (Value::Number(left), Value::Number(right)) => {
                left.as_f64()?.partial_cmp(&right.as_f64()?)
            }
            (Value::String(left), Value::String(right)) => Some(left.cmp(right)),
            (Value::Null, Value::Null) => Some(Ordering::Equal),
            (Value::Null, _) => Some(Ordering::Less),
            (_, Value::Null) => Some(Ordering::Greater),
            _ => None,
        }
    }

    /// SOQL's `LIKE`, without regard to letter case: `%` matches any text and `_` one
    /// character.
    fn like(text: &str, pattern: &str) -> bool {
        fn matches(text: &[char], pattern: &[char]) -> bool {
            match pattern.split_first() {
                None => text.is_empty(),
                Some(('%', rest)) => (0..=text.len()).any(|skip| matches(&text[skip..], rest)),
                Some(('_', rest)) => !text.is_empty() && matches(&text[1..], rest),
                Some((expected, rest)) => text
                    .split_first()
                    .is_some_and(|(found, text)| found == expected && matches(text, rest)),
            }
        }

        let text: Vec<char> = text.to_lowercase().chars().collect();
        let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
        matches(&text, &pattern)
    }
}

/// Answers your application's requests to Salesforce from memory, so that a test can check
/// them. [`fake`] makes one.
///
/// While it lives, nothing is sent to Salesforce, the application counts as signed in, and the
/// fake org answers as Salesforce would: records are created, read, updated, upserted and
/// deleted, simple queries run against them, and composite, batch and collection requests run
/// their subrequests. Dropping it puts things back.
#[must_use = "the fake stops as soon as it is dropped"]
pub struct SalesforceFake {
    client: Salesforce,
    org: Arc<FakeOrg>,
}

impl fmt::Debug for SalesforceFake {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SalesforceFake")
            .field("requests", &self.org.state().requests.len())
            .finish_non_exhaustive()
    }
}

impl SalesforceFake {
    /// Add a record, as if it were in the org. An `Id` is made for it when it has none.
    pub fn with_record(self, object: &str, record: Value) -> Self {
        let version = self.org.version(&self.client);
        {
            let mut state = self.org.state();
            let fields = record.as_object().cloned().unwrap_or_default();
            state.store(object, fields, &version);
        }
        self
    }

    /// Add several records of one sObject.
    pub fn with_records(mut self, object: &str, records: impl IntoIterator<Item = Value>) -> Self {
        for record in records {
            self = self.with_record(object, record);
        }
        self
    }

    /// Answer a SOQL query with these records. Letter case and spaces don't matter, and `*`
    /// matches anything, as in `SELECT Id FROM Account WHERE Name = *`. A query that isn't
    /// given an answer runs against the fake's records.
    pub fn with_query(self, soql: &str, records: impl IntoIterator<Item = Value>) -> Self {
        self.org
            .state()
            .queries
            .push((soql.to_owned(), records.into_iter().collect()));
        self
    }

    /// Answer a SOSL search with these records. A search without an answer finds nothing.
    pub fn with_search(self, sosl: &str, records: impl IntoIterator<Item = Value>) -> Self {
        self.org
            .state()
            .searches
            .push((sosl.to_owned(), records.into_iter().collect()));
        self
    }

    /// Answer requests with this method to this path with a status and a body, such as an
    /// Apex REST endpoint, or an error. The path is written as [`FakeRequest::path`] is, and
    /// `*` matches anything.
    ///
    /// ```no_run
    /// use laravel::http::Method;
    /// use serde_json::json;
    ///
    /// # fn example() {
    /// let salesforce = laravel_salesforce::fake()
    ///     .with_response(Method::POST, "/services/apexrest/orders", 201, json!({ "number": "A-1" }))
    ///     .with_response(Method::POST, "sobjects/Lead", 400, json!([{ "errorCode": "DUPLICATES_DETECTED", "message": "Use one of these records?" }]));
    /// # }
    /// ```
    pub fn with_response(self, method: Method, path: &str, status: u16, body: Value) -> Self {
        self.org.state().answers.push(Answer {
            method,
            pattern: path.to_owned(),
            status,
            body,
        });
        self
    }

    /// Start with nobody signed in, so that the application has to send people to Salesforce
    /// first. The callback signs them in.
    pub fn not_connected(self) -> Self {
        self.org.disconnect();
        self
    }

    /// Whether the application counts as signed in.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.org.is_connected()
    }

    /// The records of an sObject, as the fake org holds them now.
    #[must_use]
    pub fn records(&self, object: &str) -> Vec<Value> {
        self.org
            .state()
            .records
            .get(object)
            .map(|records| records.iter().cloned().map(Value::Object).collect())
            .unwrap_or_default()
    }

    /// Every request the application sent, oldest first. Subrequests of composite and batch
    /// requests are part of their request.
    #[must_use]
    pub fn requests(&self) -> Vec<FakeRequest> {
        self.org.state().requests.clone()
    }

    fn changes(&self) -> Vec<Change> {
        self.org.state().changes.clone()
    }

    /// Assert that a request was sent for which `matches` returns `true`.
    ///
    /// # Panics
    ///
    /// Panics when no such request was sent.
    #[track_caller]
    pub fn assert_sent(&self, matches: impl Fn(&FakeRequest) -> bool) -> &Self {
        let requests = self.requests();
        assert!(
            requests.iter().any(matches),
            "no request that matches was sent to Salesforce. Sent: {}",
            summary(&requests)
        );
        self
    }

    /// Assert that no request was sent for which `matches` returns `true`.
    ///
    /// # Panics
    ///
    /// Panics when such a request was sent.
    #[track_caller]
    pub fn assert_not_sent(&self, matches: impl Fn(&FakeRequest) -> bool) -> &Self {
        let requests = self.requests();
        assert!(
            !requests.iter().any(matches),
            "a request that matches was sent to Salesforce. Sent: {}",
            summary(&requests)
        );
        self
    }

    /// Assert how many requests were sent.
    ///
    /// # Panics
    ///
    /// Panics when a different number was sent.
    #[track_caller]
    pub fn assert_sent_count(&self, count: usize) -> &Self {
        let requests = self.requests();
        assert!(
            requests.len() == count,
            "expected {count} requests to Salesforce, and {} were sent: {}",
            requests.len(),
            summary(&requests)
        );
        self
    }

    /// Assert that nothing was sent.
    ///
    /// # Panics
    ///
    /// Panics when a request was sent.
    #[track_caller]
    pub fn assert_nothing_sent(&self) -> &Self {
        self.assert_sent_count(0)
    }

    /// Assert that a record of this sObject was created whose fields `matches` accepts. The
    /// fields include the new `Id`.
    ///
    /// # Panics
    ///
    /// Panics when no such record was created.
    #[track_caller]
    pub fn assert_created(&self, object: &str, matches: impl Fn(&Value) -> bool) -> &Self {
        let found = self.changes().iter().any(|change| {
            matches!(change, Change::Created { object: created, record } if created == object && matches(record))
        });
        assert!(
            found,
            "no {object} that matches was created in Salesforce. Changes: {}",
            self.change_summary()
        );
        self
    }

    /// Assert that a record of this sObject was updated with fields `matches` accepts. The
    /// fields are the ones sent, and the record's `Id`.
    ///
    /// # Panics
    ///
    /// Panics when no such update was made.
    #[track_caller]
    pub fn assert_updated(&self, object: &str, matches: impl Fn(&Value) -> bool) -> &Self {
        let found = self.changes().iter().any(|change| {
            matches!(change, Change::Updated { object: updated, record } if updated == object && matches(record))
        });
        assert!(
            found,
            "no {object} that matches was updated in Salesforce. Changes: {}",
            self.change_summary()
        );
        self
    }

    /// Assert that a record of this sObject was upserted with fields `matches` accepts. The
    /// fields include the external ID and the record's `Id`.
    ///
    /// # Panics
    ///
    /// Panics when no such upsert was made.
    #[track_caller]
    pub fn assert_upserted(&self, object: &str, matches: impl Fn(&Value) -> bool) -> &Self {
        let found = self.changes().iter().any(|change| {
            matches!(change, Change::Upserted { object: upserted, record } if upserted == object && matches(record))
        });
        assert!(
            found,
            "no {object} that matches was upserted in Salesforce. Changes: {}",
            self.change_summary()
        );
        self
    }

    /// Assert that the record of this sObject with this ID was deleted.
    ///
    /// # Panics
    ///
    /// Panics when it wasn't.
    #[track_caller]
    pub fn assert_deleted(&self, object: &str, id: &str) -> &Self {
        let found = self.changes().iter().any(|change| {
            matches!(change, Change::Deleted { object: deleted, id: deleted_id } if deleted == object && deleted_id == id)
        });
        assert!(
            found,
            "the {object} {id} wasn't deleted in Salesforce. Changes: {}",
            self.change_summary()
        );
        self
    }

    /// Assert that a SOQL query or SOSL search was run that `matches` accepts.
    ///
    /// # Panics
    ///
    /// Panics when no such query was run.
    #[track_caller]
    pub fn assert_queried(&self, matches: impl Fn(&str) -> bool) -> &Self {
        let queried = self.org.state().queried.clone();
        assert!(
            queried.iter().any(|query| matches(query)),
            "no query that matches was run in Salesforce. Queries: {queried:?}"
        );
        self
    }

    /// Assert that someone was sent to Salesforce to sign in.
    ///
    /// # Panics
    ///
    /// Panics when nobody was.
    #[track_caller]
    pub fn assert_redirected(&self) -> &Self {
        assert!(
            self.org.state().redirects > 0,
            "nobody was sent to Salesforce to sign in"
        );
        self
    }

    fn change_summary(&self) -> String {
        let changes = self.changes();
        if changes.is_empty() {
            return "none".to_owned();
        }
        changes
            .iter()
            .map(|change| match change {
                Change::Created { object, record } => format!("created {object} {record}"),
                Change::Updated { object, record } => format!("updated {object} {record}"),
                Change::Upserted { object, record } => format!("upserted {object} {record}"),
                Change::Deleted { object, id } => format!("deleted {object} {id}"),
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}

impl Drop for SalesforceFake {
    fn drop(&mut self) {
        let mut fake = self
            .client
            .0
            .fake
            .lock()
            .unwrap_or_else(PoisonError::into_inner);

        if fake
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &self.org))
        {
            *fake = None;
        }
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

impl Salesforce {
    /// Answer this client's requests from memory until the fake is dropped.
    pub fn fake(&self) -> SalesforceFake {
        let org = Arc::new(FakeOrg {
            state: Mutex::new(State {
                connected: true,
                ..State::default()
            }),
        });
        *self.0.fake.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&org));

        SalesforceFake {
            client: self.clone(),
            org,
        }
    }
}

/// Answer the application's requests to Salesforce from memory, so that a test can check
/// them.
///
/// ```no_run
/// use laravel::testing::prelude::*;
/// use serde_json::json;
///
/// # fn create() -> Application { unimplemented!() }
/// #[laravel::test(app = create)]
/// async fn a_lead_is_created(app: Application) {
///     let salesforce = laravel_salesforce::fake();
///
///     app.post("/leads").json(json!({ "company": "Dunder Mifflin", "name": "Scott" })).await.assert_created();
///
///     salesforce.assert_created("Lead", |lead| lead["Company"] == "Dunder Mifflin");
/// }
/// ```
///
/// # Panics
///
/// Panics when [`SalesforceServiceProvider`](crate::SalesforceServiceProvider) isn't
/// registered in the application the test runs in.
#[track_caller]
pub fn fake() -> SalesforceFake {
    Salesforce::current()
        .expect("`laravel_salesforce::fake()` needs `SalesforceServiceProvider` in the application's `with_providers`")
        .fake()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn org() -> (Salesforce, SalesforceFake) {
        let client = Salesforce::new(crate::SalesforceConfig::default());
        let fake = client.fake();
        (client, fake)
    }

    fn records(values: &[(&str, Value)]) -> BTreeMap<String, Vec<Map<String, Value>>> {
        let mut records: BTreeMap<String, Vec<Map<String, Value>>> = BTreeMap::new();
        for (object, value) in values {
            records
                .entry((*object).to_owned())
                .or_default()
                .push(value.as_object().unwrap().clone());
        }
        records
    }

    #[test]
    fn simple_queries_run_against_the_records() {
        let stored = records(&[
            (
                "Account",
                json!({ "Id": "1", "Name": "Acme", "Employees": 50 }),
            ),
            (
                "Account",
                json!({ "Id": "2", "Name": "Dunder Mifflin", "Employees": 200 }),
            ),
            (
                "Account",
                json!({ "Id": "3", "Name": "Initech", "Employees": 120 }),
            ),
            ("Contact", json!({ "Id": "4", "LastName": "Scott" })),
        ]);

        let (total, found) = soql::run(
            "SELECT Id, Name FROM Account WHERE Employees > 100 ORDER BY Name DESC",
            &stored,
        )
        .unwrap();
        assert_eq!(total, 2);
        assert_eq!(found[0]["Name"], "Initech");
        assert_eq!(found[1]["Name"], "Dunder Mifflin");
        assert!(found[0].get("Employees").is_none());

        let (total, found) = soql::run("select count() from account", &stored).unwrap();
        assert_eq!((total, found.len()), (3, 0));

        let (_, found) = soql::run(
            "SELECT Name FROM Account WHERE Name LIKE 'd%' AND Id IN ('1', '2') LIMIT 5",
            &stored,
        )
        .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["Name"], "Dunder Mifflin");

        let (_, found) = soql::run(
            r"SELECT FIELDS(ALL) FROM Contact WHERE LastName = 'Scott'",
            &stored,
        )
        .unwrap();
        assert_eq!(found[0]["Id"], "4");

        assert!(
            soql::run(
                "SELECT Id FROM Account WHERE Name = 'x' OR Name = 'y'",
                &stored
            )
            .is_err()
        );
        assert!(soql::run("DELETE FROM Account", &stored).is_err());
    }

    #[test]
    fn wildcards_match_anything() {
        assert!(wildcard(
            "select id from account where name = *",
            "select id from account where name = 'acme'"
        ));
        assert!(wildcard("*apexrest*", "/services/apexrest/orders"));
        assert!(!wildcard("sobjects/Lead", "sobjects/Leads"));
    }

    #[test]
    fn composite_references_are_resolved() {
        let mut results = BTreeMap::new();
        results.insert("NewAccount".to_owned(), json!({ "id": "001X" }));
        results.insert("Query".to_owned(), json!({ "records": [{ "Id": "003Y" }] }));

        let resolved = resolve_references(
            &json!({ "url": "/services/data/v62.0/sobjects/Account/@{NewAccount.id}", "body": { "ContactId": "@{Query.records[0].Id}" } }),
            &results,
        )
        .unwrap();
        assert_eq!(
            resolved["url"],
            "/services/data/v62.0/sobjects/Account/001X"
        );
        assert_eq!(resolved["body"]["ContactId"], "003Y");

        assert_eq!(
            resolve_references(&json!("@{Missing.id}"), &results),
            Err("Missing.id".to_owned())
        );
    }

    #[test]
    fn a_fake_only_answers_while_it_lives() {
        let (client, fake) = org();
        assert!(client.fake_org().is_some());
        drop(fake);
        assert!(client.fake_org().is_none());
    }
}
