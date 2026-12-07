//! Any other request to the Sheets or Drive API, with the same credentials, retries and errors.

use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;

use laravel::http::Method;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::Error;
use crate::client::{Api, Call, Sheets};

/// Google's answer to a request: its status, its headers and its body.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl ApiResponse {
    /// An answer, as a fake gives it.
    #[must_use]
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: vec![(
                "content-type".to_owned(),
                "application/json; charset=UTF-8".to_owned(),
            )],
            body: body.into(),
        }
    }

    pub(crate) fn json_body(status: u16, body: &Value) -> Self {
        Self::new(status, body.to_string())
    }

    pub(crate) fn from_client(response: &laravel::http::client::Response) -> Self {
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

    /// The HTTP status.
    #[must_use]
    pub fn status(&self) -> u16 {
        self.status
    }

    /// A header's value, by its name in any letter case.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The body's bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.body
    }

    /// The body as text.
    #[must_use]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The body read as JSON, into `serde_json::Value` or a type of your own.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::UnreadableAnswer`] when the body isn't such JSON.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, Error> {
        serde_json::from_slice(&self.body)
            .map_err(|error| Error::UnreadableAnswer(error.to_string()))
    }
}

impl fmt::Debug for ApiResponse {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ApiResponse")
            .field("status", &self.status)
            .field("bytes", &self.body.len())
            .finish_non_exhaustive()
    }
}

/// A request to any endpoint of the Sheets or the Drive API, such as one this crate has no
/// method for. Await it to send it.
///
/// The path is taken from the API's address, `https://sheets.googleapis.com` or
/// `https://www.googleapis.com/drive/v3`, unless it is a whole URL. Google's errors fail the
/// request, as they do elsewhere in this crate.
#[must_use = "a request does nothing until it is awaited"]
pub struct PendingRequest {
    client: Sheets,
    call: Call,
}

impl PendingRequest {
    pub(crate) fn new(client: Sheets, api: Api, method: Method, path: impl Into<String>) -> Self {
        Self {
            client,
            call: Call::new(api, method, path),
        }
    }

    /// Add query string parameters, such as `[("fields", "sheets.properties.title")]`. A name
    /// given more than once is sent more than once, as Google's repeated parameters are.
    pub fn query<K: Into<String>, V: Into<String>>(
        mut self,
        parameters: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        for (name, value) in parameters {
            self.call.query.push((name.into(), value.into()));
        }
        self
    }

    /// Send this body, as JSON.
    ///
    /// # Panics
    ///
    /// Panics when the body can't be written as JSON, such as a map with keys that aren't
    /// strings.
    pub fn json(mut self, body: impl Serialize) -> Self {
        self.call.body = Some(serde_json::to_value(body).expect("a body that is JSON"));
        self
    }

    /// Send the request, and read the answer as JSON into `serde_json::Value` or a type of your
    /// own.
    ///
    /// # Errors
    ///
    /// Fails as awaiting the request does, and with [`Error::UnreadableAnswer`] when the answer
    /// isn't such JSON.
    pub async fn json_response<T: DeserializeOwned>(self) -> Result<T, Error> {
        self.await?.json()
    }
}

impl Sheets {
    /// A request to any endpoint of the Sheets API, such as
    /// `request(Method::GET, format!("v4/spreadsheets/{id}/developerMetadata/{meta}"))`.
    pub fn request(&self, method: Method, path: impl Into<String>) -> PendingRequest {
        PendingRequest::new(self.clone(), Api::Sheets, method, path)
    }

    /// A request to any endpoint of the Drive API, such as
    /// `drive_request(Method::GET, format!("files/{id}"))`.
    pub fn drive_request(&self, method: Method, path: impl Into<String>) -> PendingRequest {
        PendingRequest::new(self.clone(), Api::Drive, method, path)
    }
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

impl IntoFuture for PendingRequest {
    type Output = Result<ApiResponse, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move { self.client.send(&self.call).await })
    }
}
