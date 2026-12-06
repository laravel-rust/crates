//! Requests to any resource, for what this crate has no method of its own.

use std::borrow::Cow;
use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;

use laravel::http::Method;
use laravel::http::client::Response;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::Error;
use crate::client::{Body, Call, Salesforce};

/// Salesforce's answer to a request.
#[derive(Clone)]
pub struct ApiResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl ApiResponse {
    pub(crate) fn new(status: u16, body: String) -> Self {
        Self {
            status,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: body.into_bytes(),
        }
    }

    pub(crate) fn json_body(status: u16, body: &Value) -> Self {
        if body.is_null() {
            return Self {
                status,
                headers: Vec::new(),
                body: Vec::new(),
            };
        }

        Self::new(status, body.to_string())
    }

    pub(crate) fn from_client(response: &Response) -> Self {
        Self {
            status: response.status().as_u16(),
            headers: response
                .headers()
                .iter()
                .filter_map(|(name, value)| {
                    Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
                })
                .collect(),
            body: response.bytes().to_vec(),
        }
    }

    /// The HTTP status, such as `200` or `204`.
    #[must_use]
    pub fn status(&self) -> u16 {
        self.status
    }

    /// A header's value, by its name in any letter case.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The body as bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.body
    }

    /// The body as text.
    #[must_use]
    pub fn text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.body)
    }

    /// The body read from JSON. An empty body, such as a `204`'s, reads as JSON's `null`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::UnreadableAnswer`] when the body isn't JSON of that shape.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, Error> {
        let body: &[u8] = if self.body.iter().all(u8::is_ascii_whitespace) {
            b"null"
        } else {
            &self.body
        };

        serde_json::from_slice(body).map_err(|error| {
            Error::UnreadableAnswer(format!(
                "the answer isn't the JSON that was expected ({error})"
            ))
        })
    }

    /// How many API requests the org made in the last 24 hours, and how many it may make,
    /// from the `Sforce-Limit-Info` header, as `(used, allowed)`.
    #[must_use]
    pub fn api_usage(&self) -> Option<(u64, u64)> {
        let info = self.header("sforce-limit-info")?;
        let usage = info
            .split(',')
            .map(str::trim)
            .find_map(|part| part.strip_prefix("api-usage="))?;
        let (used, allowed) = usage.split_once('/')?;

        Some((used.trim().parse().ok()?, allowed.trim().parse().ok()?))
    }
}

impl fmt::Debug for ApiResponse {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ApiResponse")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .field("body", &crate::error::excerpt(&self.text()))
            .finish()
    }
}

/// A request to any Salesforce resource, which [`get`](crate::get), [`post`](crate::post) and
/// the other request functions start. Awaiting it sends it.
///
/// A path that starts with `/` is taken from the instance, as in
/// `/services/apexrest/orders`. Any other path is taken from the API version's resources, as in
/// `sobjects/Account/listviews`. The token goes with it, and an expired session is renewed and
/// the request sent again, once.
///
/// An answer with an error status is an [`Error::Api`] with Salesforce's error codes.
#[must_use = "a request does nothing until it is awaited"]
pub struct PendingRequest {
    client: Option<Salesforce>,
    call: Call,
}

impl fmt::Debug for PendingRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingRequest")
            .field("method", &self.call.method)
            .field("path", &self.call.path)
            .finish_non_exhaustive()
    }
}

impl PendingRequest {
    pub(crate) fn new(client: Option<Salesforce>, method: Method, path: impl Into<String>) -> Self {
        Self {
            client,
            call: Call::new(method, path),
        }
    }

    /// Use another HTTP method.
    pub fn method(mut self, method: Method) -> Self {
        self.call.method = method;
        self
    }

    /// Add query string parameters.
    pub fn query<K, V>(mut self, parameters: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: ToString,
    {
        self.call.query.extend(
            parameters
                .into_iter()
                .map(|(name, value)| (name.into(), value.to_string())),
        );
        self
    }

    /// Add a header, such as `Sforce-Auto-Assign: false`.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.call.headers.push((name.into(), value.into()));
        self
    }

    /// Send a value as JSON.
    ///
    /// # Panics
    ///
    /// Panics when the value can't be written as JSON, such as a map with keys that aren't
    /// strings.
    pub fn json(mut self, body: impl Serialize) -> Self {
        let body = serde_json::to_value(body).expect("the request body can't be written as JSON");
        self.call.body = Some(Body::Json(body));
        self
    }

    /// Send bytes with a content type, such as CSV for Bulk API 2.0.
    pub fn body(mut self, body: impl Into<Vec<u8>>, content_type: impl Into<String>) -> Self {
        self.call.body = Some(Body::Bytes(body.into(), content_type.into()));
        self
    }

    /// Send the request.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Api`] when Salesforce answers with an error status, and as
    /// [`Salesforce::token`] does when there is no token to send.
    pub async fn send(self) -> Result<ApiResponse, Error> {
        let client = self.client.ok_or(Error::ProviderNotRegistered)?;
        client.send(self.call).await
    }

    /// Send the request and read the answer from JSON.
    ///
    /// # Errors
    ///
    /// Fails as [`send`](Self::send) does, and when the answer isn't JSON of that shape.
    pub async fn json_response<T: DeserializeOwned>(self) -> Result<T, Error> {
        self.send().await?.json()
    }
}

impl IntoFuture for PendingRequest {
    type Output = Result<ApiResponse, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.send())
    }
}

impl Salesforce {
    /// A request with any method to any resource.
    pub fn request(&self, method: Method, path: impl Into<String>) -> PendingRequest {
        PendingRequest::new(Some(self.clone()), method, path)
    }

    /// A `GET` request to any resource.
    pub fn get(&self, path: impl Into<String>) -> PendingRequest {
        self.request(Method::GET, path)
    }

    /// A `POST` request to any resource.
    pub fn post(&self, path: impl Into<String>) -> PendingRequest {
        self.request(Method::POST, path)
    }

    /// A `PUT` request to any resource.
    pub fn put(&self, path: impl Into<String>) -> PendingRequest {
        self.request(Method::PUT, path)
    }

    /// A `PATCH` request to any resource.
    pub fn patch(&self, path: impl Into<String>) -> PendingRequest {
        self.request(Method::PATCH, path)
    }

    /// A `DELETE` request to any resource.
    pub fn delete(&self, path: impl Into<String>) -> PendingRequest {
        self.request(Method::DELETE, path)
    }

    /// A `HEAD` request to any resource.
    pub fn head(&self, path: impl Into<String>) -> PendingRequest {
        self.request(Method::HEAD, path)
    }

    /// A `GET` request to one of your org's Apex REST endpoints, under
    /// `/services/apexrest`. Change the method with [`PendingRequest::method`].
    pub fn custom(&self, path: &str) -> PendingRequest {
        self.get(format!(
            "/services/apexrest/{}",
            path.trim_start_matches('/')
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_api_usage_is_read_from_its_header() {
        let mut response = ApiResponse::new(200, "{}".to_owned());
        assert_eq!(response.api_usage(), None);

        response.headers.push((
            "Sforce-Limit-Info".to_owned(),
            "api-usage=18/15000".to_owned(),
        ));
        assert_eq!(response.api_usage(), Some((18, 15000)));
        assert_eq!(
            response.header("SFORCE-LIMIT-INFO"),
            Some("api-usage=18/15000")
        );
    }

    #[test]
    fn an_empty_body_reads_as_null() {
        let response = ApiResponse::json_body(204, &Value::Null);
        assert_eq!(response.json::<Value>().unwrap(), Value::Null);
        assert!(response.text().is_empty());

        let broken = ApiResponse::new(200, "<html>".to_owned());
        assert!(matches!(
            broken.json::<Value>(),
            Err(Error::UnreadableAnswer(_))
        ));
    }
}
