//! Composite and batch requests: several requests in one call.

use std::collections::BTreeMap;
use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;

use laravel::http::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::Error;
use crate::client::{Call, Salesforce};
use crate::error::ApiError;
use crate::sobject::to_json;

/// How many subrequests a composite or batch request takes.
pub const SUBREQUEST_LIMIT: usize = 25;

/// One request of a composite request.
#[derive(Debug, Clone, PartialEq)]
pub struct Subrequest {
    method: Method,
    url: String,
    reference_id: String,
    body: Option<Value>,
    headers: BTreeMap<String, String>,
}

impl Subrequest {
    /// A subrequest whose response later subrequests refer to by `reference_id`, as in
    /// `@{NewAccount.id}`.
    ///
    /// The URL is a path from the API version's resources, such as `sobjects/Account`, or a
    /// whole path from the instance, such as `/services/data/v62.0/sobjects/Account`.
    #[must_use]
    pub fn new(method: Method, reference_id: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            reference_id: reference_id.into(),
            body: None,
            headers: BTreeMap::new(),
        }
    }

    /// Send this body.
    ///
    /// # Panics
    ///
    /// Panics when the value can't be written as JSON.
    #[must_use]
    pub fn body(mut self, body: impl Serialize) -> Self {
        self.body =
            Some(serde_json::to_value(body).expect("the subrequest body can't be written as JSON"));
        self
    }

    /// Send this header with the subrequest, such as `Sforce-Auto-Assign`.
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }
}

/// A subrequest's response in a composite response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SubResponse {
    /// The subrequest's reference ID.
    #[serde(rename = "referenceId")]
    pub reference_id: String,
    /// The subrequest's HTTP status.
    #[serde(rename = "httpStatusCode")]
    pub status: u16,
    /// The subrequest's response body, or `null`.
    #[serde(default)]
    pub body: Value,
    /// The subrequest's response headers.
    #[serde(rename = "httpHeaders", default)]
    pub headers: BTreeMap<String, String>,
}

impl SubResponse {
    /// Whether the subrequest succeeded.
    #[must_use]
    pub fn is_successful(&self) -> bool {
        self.status < 400
    }

    /// The errors Salesforce listed when the subrequest failed, such as `PROCESSING_HALTED` for
    /// a subrequest that didn't run because an earlier one failed.
    #[must_use]
    pub fn errors(&self) -> Vec<ApiError> {
        if self.is_successful() {
            return Vec::new();
        }
        ApiError::list(&self.body)
    }
}

/// What a composite request answered: a response for each subrequest, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CompositeResponse {
    /// The responses, in the order of the subrequests.
    #[serde(rename = "compositeResponse", default)]
    pub responses: Vec<SubResponse>,
}

impl CompositeResponse {
    /// The response of the subrequest with this reference ID.
    #[must_use]
    pub fn get(&self, reference_id: &str) -> Option<&SubResponse> {
        self.responses
            .iter()
            .find(|response| response.reference_id == reference_id)
    }

    /// Whether every subrequest succeeded.
    #[must_use]
    pub fn is_successful(&self) -> bool {
        self.responses.iter().all(SubResponse::is_successful)
    }
}

/// A composite request: up to 25 subrequests in one call, where later ones may use earlier
/// ones' results, such as `@{NewAccount.id}`. [`composite`](crate::composite) starts one.
///
/// ```no_run
/// use serde_json::json;
///
/// # async fn example() -> laravel::Result<()> {
/// let response = laravel_salesforce::composite()
///     .all_or_none(true)
///     .post("NewAccount", "sobjects/Account", json!({ "Name": "Dunder Mifflin" }))
///     .post("NewContact", "sobjects/Contact", json!({ "LastName": "Scott", "AccountId": "@{NewAccount.id}" }))
///     .get("Saved", "sobjects/Account/@{NewAccount.id}?fields=Name")
///     .await?;
///
/// let account_id = &response.get("NewAccount").unwrap().body["id"];
/// # Ok(())
/// # }
/// ```
#[must_use = "a composite request does nothing until it is awaited"]
pub struct Composite {
    client: Option<Salesforce>,
    all_or_none: bool,
    collate_subrequests: Option<bool>,
    requests: Vec<Subrequest>,
}

impl fmt::Debug for Composite {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Composite")
            .field("all_or_none", &self.all_or_none)
            .field("collate_subrequests", &self.collate_subrequests)
            .field("requests", &self.requests)
            .finish_non_exhaustive()
    }
}

impl Composite {
    pub(crate) fn new(client: Option<Salesforce>) -> Self {
        Self {
            client,
            all_or_none: false,
            collate_subrequests: None,
            requests: Vec::new(),
        }
    }

    /// Roll back every subrequest when one fails.
    pub fn all_or_none(mut self, all_or_none: bool) -> Self {
        self.all_or_none = all_or_none;
        self
    }

    /// Let Salesforce run independent subrequests together, with `collateSubrequests`.
    pub fn collate_subrequests(mut self, collate: bool) -> Self {
        self.collate_subrequests = Some(collate);
        self
    }

    /// Add a subrequest.
    pub fn request(mut self, request: Subrequest) -> Self {
        self.requests.push(request);
        self
    }

    /// Add a `GET` subrequest.
    pub fn get(self, reference_id: impl Into<String>, url: impl Into<String>) -> Self {
        self.request(Subrequest::new(Method::GET, reference_id, url))
    }

    /// Add a `POST` subrequest.
    pub fn post(
        self,
        reference_id: impl Into<String>,
        url: impl Into<String>,
        body: impl Serialize,
    ) -> Self {
        self.request(Subrequest::new(Method::POST, reference_id, url).body(body))
    }

    /// Add a `PATCH` subrequest.
    pub fn patch(
        self,
        reference_id: impl Into<String>,
        url: impl Into<String>,
        body: impl Serialize,
    ) -> Self {
        self.request(Subrequest::new(Method::PATCH, reference_id, url).body(body))
    }

    /// Add a `PUT` subrequest.
    pub fn put(
        self,
        reference_id: impl Into<String>,
        url: impl Into<String>,
        body: impl Serialize,
    ) -> Self {
        self.request(Subrequest::new(Method::PUT, reference_id, url).body(body))
    }

    /// Add a `DELETE` subrequest.
    pub fn delete(self, reference_id: impl Into<String>, url: impl Into<String>) -> Self {
        self.request(Subrequest::new(Method::DELETE, reference_id, url))
    }

    /// Send the request.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::TooManySubrequests`] for more than 25 subrequests, and with
    /// [`Error::Api`] when Salesforce refuses the whole request. A subrequest that fails is a
    /// [`SubResponse`] with an error status.
    pub async fn send(self) -> Result<CompositeResponse, Error> {
        let client = self.client.ok_or(Error::ProviderNotRegistered)?;
        check(SUBREQUEST_LIMIT, self.requests.len(), "composite")?;

        // Each subrequest's URL starts with the API version, which the token knows.
        let version_path = format!("/services/data/v{}", client.version_for_requests().await?);
        let requests: Vec<Value> = self
            .requests
            .into_iter()
            .map(|request| {
                let mut subrequest = Map::new();
                subrequest.insert("method".to_owned(), json!(request.method.as_str()));
                subrequest.insert(
                    "url".to_owned(),
                    json!(full_path(&version_path, &request.url)),
                );
                subrequest.insert("referenceId".to_owned(), json!(request.reference_id));
                if let Some(body) = request.body {
                    subrequest.insert("body".to_owned(), body);
                }
                if !request.headers.is_empty() {
                    subrequest.insert("httpHeaders".to_owned(), json!(request.headers));
                }
                Value::Object(subrequest)
            })
            .collect();

        let mut body = Map::new();
        body.insert("allOrNone".to_owned(), json!(self.all_or_none));
        if let Some(collate) = self.collate_subrequests {
            body.insert("collateSubrequests".to_owned(), json!(collate));
        }
        body.insert("compositeRequest".to_owned(), Value::Array(requests));

        client
            .send(Call::new(Method::POST, "composite").json(Value::Object(body)))
            .await?
            .json()
    }
}

impl IntoFuture for Composite {
    type Output = Result<CompositeResponse, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.send())
    }
}

/// One result of a batch request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BatchResult {
    /// The subrequest's HTTP status.
    #[serde(rename = "statusCode")]
    pub status: u16,
    /// The subrequest's response body, or `null`.
    #[serde(default)]
    pub result: Value,
}

impl BatchResult {
    /// Whether the subrequest succeeded.
    #[must_use]
    pub fn is_successful(&self) -> bool {
        self.status < 400
    }

    /// The errors Salesforce listed when the subrequest failed.
    #[must_use]
    pub fn errors(&self) -> Vec<ApiError> {
        if self.is_successful() {
            return Vec::new();
        }
        ApiError::list(&self.result)
    }
}

/// What a batch request answered: a result for each subrequest, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BatchResponse {
    /// Whether any subrequest failed.
    #[serde(rename = "hasErrors", default)]
    pub has_errors: bool,
    /// The results, in the order of the subrequests.
    #[serde(default)]
    pub results: Vec<BatchResult>,
}

/// A batch request: up to 25 independent subrequests in one call, run in order. Each counts
/// against the API limits. [`batch`](crate::batch) starts one.
///
/// ```no_run
/// use serde_json::json;
///
/// # async fn example() -> laravel::Result<()> {
/// let response = laravel_salesforce::batch()
///     .patch("sobjects/Account/001D000000K0fXOIAZ", json!({ "Name": "NewName" }))
///     .get("sobjects/Account/001D000000K0fXOIAZ?fields=Name,BillingPostalCode")
///     .await?;
///
/// assert!(!response.has_errors);
/// # Ok(())
/// # }
/// ```
#[must_use = "a batch request does nothing until it is awaited"]
pub struct Batch {
    client: Option<Salesforce>,
    halt_on_error: bool,
    requests: Vec<(Method, String, Option<Value>)>,
}

impl fmt::Debug for Batch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Batch")
            .field("halt_on_error", &self.halt_on_error)
            .field("requests", &self.requests)
            .finish_non_exhaustive()
    }
}

impl Batch {
    pub(crate) fn new(client: Option<Salesforce>) -> Self {
        Self {
            client,
            halt_on_error: false,
            requests: Vec::new(),
        }
    }

    /// Stop at the first subrequest that fails. The ones after it answer
    /// `BATCH_PROCESSING_HALTED`.
    pub fn halt_on_error(mut self, halt: bool) -> Self {
        self.halt_on_error = halt;
        self
    }

    fn add(mut self, method: Method, url: impl Into<String>, body: Option<Value>) -> Self {
        self.requests.push((method, url.into(), body));
        self
    }

    /// Add a `GET` subrequest. The URL is a path from the API version's resources, such as
    /// `sobjects/Account/001D000000K0fXOIAZ`.
    pub fn get(self, url: impl Into<String>) -> Self {
        self.add(Method::GET, url, None)
    }

    /// Add a `POST` subrequest.
    ///
    /// # Panics
    ///
    /// Panics when the body can't be written as JSON.
    pub fn post(self, url: impl Into<String>, body: impl Serialize) -> Self {
        let body = to_json(body).expect("the subrequest body can't be written as JSON");
        self.add(Method::POST, url, Some(body))
    }

    /// Add a `PATCH` subrequest.
    ///
    /// # Panics
    ///
    /// Panics when the body can't be written as JSON.
    pub fn patch(self, url: impl Into<String>, body: impl Serialize) -> Self {
        let body = to_json(body).expect("the subrequest body can't be written as JSON");
        self.add(Method::PATCH, url, Some(body))
    }

    /// Add a `PUT` subrequest.
    ///
    /// # Panics
    ///
    /// Panics when the body can't be written as JSON.
    pub fn put(self, url: impl Into<String>, body: impl Serialize) -> Self {
        let body = to_json(body).expect("the subrequest body can't be written as JSON");
        self.add(Method::PUT, url, Some(body))
    }

    /// Add a `DELETE` subrequest.
    pub fn delete(self, url: impl Into<String>) -> Self {
        self.add(Method::DELETE, url, None)
    }

    /// Send the request.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::TooManySubrequests`] for more than 25 subrequests, and with
    /// [`Error::Api`] when Salesforce refuses the whole request. A subrequest that fails is a
    /// [`BatchResult`] with an error status.
    pub async fn send(self) -> Result<BatchResponse, Error> {
        let client = self.client.ok_or(Error::ProviderNotRegistered)?;
        check(SUBREQUEST_LIMIT, self.requests.len(), "batch")?;

        // A batch subrequest's URL starts with the version, as in `v62.0/sobjects/Account`.
        let version = format!("v{}", client.version_for_requests().await?);
        let requests: Vec<Value> = self
            .requests
            .into_iter()
            .map(|(method, url, body)| {
                let mut subrequest = Map::new();
                subrequest.insert("method".to_owned(), json!(method.as_str()));
                subrequest.insert("url".to_owned(), json!(batch_path(&version, &url)));
                if let Some(body) = body {
                    subrequest.insert("richInput".to_owned(), body);
                }
                Value::Object(subrequest)
            })
            .collect();

        let body = json!({ "haltOnError": self.halt_on_error, "batchRequests": requests });

        client
            .send(Call::new(Method::POST, "composite/batch").json(body))
            .await?
            .json()
    }
}

impl IntoFuture for Batch {
    type Output = Result<BatchResponse, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.send())
    }
}

fn check(limit: usize, count: usize, kind: &'static str) -> Result<(), Error> {
    if count > limit {
        return Err(Error::TooManySubrequests { kind, limit, count });
    }
    Ok(())
}

/// A composite subrequest's URL: a path from the instance.
fn full_path(version_path: &str, url: &str) -> String {
    if url.starts_with('/') {
        url.to_owned()
    } else {
        format!("{version_path}/{url}")
    }
}

/// A batch subrequest's URL: a path that starts with the version.
fn batch_path(version: &str, url: &str) -> String {
    if let Some(rest) = url.strip_prefix("/services/data/") {
        return rest.to_owned();
    }
    if url.starts_with('v')
        && url
            .split('/')
            .next()
            .is_some_and(|first| first[1..].contains('.'))
    {
        return url.to_owned();
    }
    format!("{version}/{}", url.trim_start_matches('/'))
}

impl Salesforce {
    /// A composite request.
    pub fn composite(&self) -> Composite {
        Composite::new(Some(self.clone()))
    }

    /// A batch request.
    pub fn batch(&self) -> Batch {
        Batch::new(Some(self.clone()))
    }

    /// The API version requests are made with, signing in first when needed.
    pub(crate) async fn version_for_requests(&self) -> Result<String, Error> {
        if let Some(version) = self.config().version() {
            return Ok(version);
        }
        if let Some(org) = self.fake_org() {
            return Ok(org.version(self));
        }

        let token = self.token().await?;
        Ok(self.version(&token))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subrequest_urls_start_where_salesforce_wants_them_to() {
        assert_eq!(
            full_path("/services/data/v62.0", "sobjects/Account"),
            "/services/data/v62.0/sobjects/Account"
        );
        assert_eq!(
            full_path(
                "/services/data/v62.0",
                "/services/data/v61.0/sobjects/Account"
            ),
            "/services/data/v61.0/sobjects/Account"
        );

        assert_eq!(
            batch_path("v62.0", "sobjects/Account/001"),
            "v62.0/sobjects/Account/001"
        );
        assert_eq!(
            batch_path("v62.0", "/sobjects/Account/001"),
            "v62.0/sobjects/Account/001"
        );
        assert_eq!(
            batch_path("v62.0", "/services/data/v61.0/sobjects/Account/001"),
            "v61.0/sobjects/Account/001"
        );
        assert_eq!(batch_path("v62.0", "v58.0/limits"), "v58.0/limits");
    }

    #[test]
    fn responses_read_as_salesforce_writes_them() {
        let composite: CompositeResponse = serde_json::from_value(json!({
            "compositeResponse": [
                { "body": { "id": "001R00000033I6AIAU", "success": true, "errors": [] }, "httpHeaders": { "Location": "/services/data/v62.0/sobjects/Account/001R00000033I6AIAU" }, "httpStatusCode": 201, "referenceId": "NewAccount" },
                { "body": [{ "errorCode": "PROCESSING_HALTED", "message": "The transaction was rolled back since another operation in the same transaction failed." }], "httpHeaders": {}, "httpStatusCode": 400, "referenceId": "NewContact" }
            ]
        }))
        .unwrap();

        assert!(!composite.is_successful());
        assert_eq!(composite.get("NewAccount").unwrap().status, 201);
        assert_eq!(
            composite.get("NewContact").unwrap().errors()[0].error_code,
            "PROCESSING_HALTED"
        );

        let batch: BatchResponse = serde_json::from_value(json!({
            "hasErrors": false,
            "results": [{ "statusCode": 204, "result": null }, { "statusCode": 200, "result": { "Name": "NewName" } }]
        }))
        .unwrap();
        assert!(!batch.has_errors);
        assert_eq!(batch.results[1].result["Name"], "NewName");
    }
}
