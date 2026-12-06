//! The application's connections, and how one request reaches DynamoDB.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Instant, SystemTime};

use laravel::context::Context;
use laravel::http::client::reqwest::Url;
use laravel::http::client::{Backoff, Client, Error as ClientError, Response};
use laravel::time::ToSpan;
use serde_json::{Value, json};

use crate::config::{ConnectionConfig, DynamoDbConfig};
use crate::credentials::{self, CredentialCache};
use crate::error::{Error, is_throttling};
use crate::fake::Store;
use crate::sigv4::{Signer, amz_date};

/// The JSON protocol's content type.
const CONTENT_TYPE: &str = "application/x-amz-json-1.0";

/// The API version every operation is named under.
const TARGET_PREFIX: &str = "DynamoDB_20120810.";

/// Where an application keeps its connections, so that code anywhere in it can find them.
#[derive(Debug, Default)]
pub(crate) struct Handle(OnceLock<DynamoDb>);

impl Handle {
    pub(crate) fn set(&self, dynamodb: DynamoDb) {
        let _ = self.0.set(dynamodb);
    }
}

/// The application's DynamoDB connections.
///
/// [`DynamoDbServiceProvider`](crate::DynamoDbServiceProvider) makes one for the application.
/// Models find it themselves. To send requests of your own, take a [`Connection`] from it, or
/// use [`connection`](crate::connection()) and [`table`](crate::table()).
#[derive(Clone)]
pub struct DynamoDb(Arc<Inner>);

struct Inner {
    config: DynamoDbConfig,
    connections: Mutex<HashMap<String, Connection>>,
    fake: Mutex<Option<Arc<Store>>>,
}

impl DynamoDb {
    pub(crate) fn new(config: DynamoDbConfig) -> Self {
        Self(Arc::new(Inner {
            config,
            connections: Mutex::new(HashMap::new()),
            fake: Mutex::new(None),
        }))
    }

    /// The connections of the application this code runs in, when it registered
    /// [`DynamoDbServiceProvider`](crate::DynamoDbServiceProvider).
    #[must_use]
    pub fn current() -> Option<Self> {
        Context::current()?;

        laravel::config()
            .get::<Handle>()
            .and_then(|handle| handle.0.get().cloned())
    }

    pub(crate) fn require() -> Result<Self, Error> {
        Self::current().ok_or(Error::NotRegistered)
    }

    /// The configuration the connections are made from.
    #[must_use]
    pub fn config(&self) -> &DynamoDbConfig {
        &self.0.config
    }

    /// The connection with this name, or the default one for `None`.
    ///
    /// # Errors
    ///
    /// Fails when there is no connection with that name, or its endpoint isn't a URL.
    pub fn connection(&self, name: Option<&str>) -> Result<Connection, Error> {
        let name = name.unwrap_or(&self.0.config.default);
        let mut connections = self
            .0
            .connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(connection) = connections.get(name) {
            return Ok(connection.clone());
        }

        let config = self.0.config.connection(Some(name))?.clone();
        let connection = Connection::new(name, config, Arc::downgrade(&self.0))?;
        connections.insert(name.to_owned(), connection.clone());

        Ok(connection)
    }

    pub(crate) fn set_fake(&self, store: Option<Arc<Store>>) {
        *self.0.fake.lock().unwrap_or_else(PoisonError::into_inner) = store;
    }
}

impl fmt::Debug for DynamoDb {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DynamoDb")
            .field("config", &self.0.config)
            .finish_non_exhaustive()
    }
}

/// One DynamoDB connection: an endpoint, a region and the credentials to sign with.
///
/// [`call`](Self::call) sends any DynamoDB operation, with the request body as DynamoDB's API
/// reference describes it:
///
/// ```no_run
/// use serde_json::json;
///
/// # async fn example() -> Result<(), laravel_dynamodb::Error> {
/// let connection = laravel_dynamodb::connection(None)?;
/// let tables = connection.call("ListTables", json!({ "Limit": 10 })).await?;
///
/// println!("{}", tables["TableNames"]);
/// # Ok(()) }
/// ```
#[derive(Clone)]
pub struct Connection(Arc<ConnectionInner>);

struct ConnectionInner {
    name: String,
    config: ConnectionConfig,
    url: Url,
    credentials: CredentialCache,
    http: Client,
    manager: std::sync::Weak<Inner>,
}

impl Connection {
    fn new(
        name: &str,
        config: ConnectionConfig,
        manager: std::sync::Weak<Inner>,
    ) -> Result<Self, Error> {
        let address = config.url();
        let mut url = Url::parse(&address).map_err(|error| {
            Error::InvalidRequest(format!(
                "the endpoint `{address}` of the DynamoDB connection `{name}` isn't a URL: {error}"
            ))
        })?;
        if url.path().is_empty() {
            url.set_path("/");
        }

        Ok(Self(Arc::new(ConnectionInner {
            name: name.to_owned(),
            credentials: CredentialCache::new(config.credentials.clone()),
            config,
            url,
            http: credentials::http(),
            manager,
        })))
    }

    /// The connection's name, such as `aws`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// The connection's configuration.
    #[must_use]
    pub fn config(&self) -> &ConnectionConfig {
        &self.0.config
    }

    /// Where requests go.
    #[must_use]
    pub fn endpoint(&self) -> &str {
        self.0.url.as_str()
    }

    /// A table's full name: the connection's table prefix and the name.
    #[must_use]
    pub fn table_name(&self, table: &str) -> String {
        format!("{}{table}", self.0.config.table_prefix)
    }

    fn store(&self) -> Option<Arc<Store>> {
        let manager = self.0.manager.upgrade()?;
        manager
            .fake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Send an operation, such as `PutItem`, with its request body, and return DynamoDB's
    /// answer.
    ///
    /// Requests that DynamoDB turns away for too much traffic, that fail on its side, or that
    /// don't reach it are tried again, up to the connection's `tries`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::ConditionFailed`] when a condition wasn't met, with
    /// [`Error::Service`] for any other error DynamoDB answers with, and with
    /// [`Error::Unreachable`] or [`Error::Credentials`] when the request couldn't be sent.
    pub async fn call(&self, operation: &str, body: Value) -> Result<Value, Error> {
        let table = body
            .get("TableName")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let started = Instant::now();

        let result = match self.store() {
            Some(store) => store
                .handle(&self.0.name, operation, &body)
                .map_err(|failure| {
                    failed(
                        operation,
                        table.as_deref(),
                        failure.status,
                        failure.code,
                        failure.message,
                    )
                }),
            None => self.send(operation, &body, table.as_deref()).await,
        };

        let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let table = table.as_deref().unwrap_or("-");
        let outcome = match &result {
            Ok(_) => "ok".to_owned(),
            Err(error) => error.code().unwrap_or("failed").to_owned(),
        };
        if self.0.config.debug {
            tracing::info!(target: "laravel_dynamodb", connection = %self.0.name, operation, table, elapsed_ms = elapsed, outcome, "DynamoDB request");
        } else {
            tracing::debug!(target: "laravel_dynamodb", connection = %self.0.name, operation, table, elapsed_ms = elapsed, outcome, "DynamoDB request");
        }

        result
    }

    async fn send(
        &self,
        operation: &str,
        body: &Value,
        table: Option<&str>,
    ) -> Result<Value, Error> {
        let inner = &self.0;
        let bytes = serde_json::to_vec(body).map_err(crate::error::marshal)?;
        let credentials = inner
            .credentials
            .get(&inner.config.region, &inner.http)
            .await
            .map_err(|reason| Error::Credentials {
                connection: inner.name.clone(),
                reason,
            })?;

        let target = format!("{TARGET_PREFIX}{operation}");
        let signed = Signer {
            access_key_id: credentials.access_key_id(),
            secret_access_key: credentials.secret_access_key(),
            session_token: credentials.session_token(),
            region: &inner.config.region,
            service: "dynamodb",
        }
        .sign(
            "POST",
            &inner.url,
            &[("content-type", CONTENT_TYPE), ("x-amz-target", &target)],
            &bytes,
            &amz_date(SystemTime::now()),
        );

        let timeout = i64::try_from(inner.config.timeout.as_millis()).unwrap_or(i64::MAX);
        let mut request = inner
            .http
            .post(inner.url.as_str())
            .body(bytes, CONTENT_TYPE)
            .header("x-amz-target", &target)
            .timeout(timeout.milliseconds());
        for (name, value) in signed {
            request = request.header(name, value);
        }
        request = if inner.config.tries > 1 {
            request
                .retry(inner.config.tries, Backoff::exponential(50.milliseconds()))
                .retry_when(|error, _attempt| may_pass(error))
        } else {
            request.ensure_successful()
        };

        match request.await {
            Ok(response) => answer(operation, &response),
            Err(ClientError::Status(response)) => {
                let (code, message) = error_details(&response);
                Err(failed(
                    operation,
                    table,
                    response.status().as_u16(),
                    code,
                    message,
                ))
            }
            Err(error) => Err(Error::Unreachable {
                endpoint: inner.url.to_string(),
                reason: error.to_string(),
            }),
        }
    }
}

impl fmt::Debug for Connection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Connection")
            .field("name", &self.0.name)
            .field("endpoint", &self.0.url.as_str())
            .field("region", &self.0.config.region)
            .finish_non_exhaustive()
    }
}

/// The JSON of a successful answer.
fn answer(operation: &str, response: &Response) -> Result<Value, Error> {
    let text = response.text();
    if text.trim().is_empty() {
        return Ok(json!({}));
    }

    serde_json::from_str(&text).map_err(|error| Error::InvalidResponse {
        operation: operation.to_owned(),
        reason: error.to_string(),
    })
}

/// Whether trying again might work: DynamoDB was too busy, failed, or didn't answer.
fn may_pass(error: &ClientError) -> bool {
    match error {
        ClientError::Connection(_) => true,
        ClientError::Status(response) => {
            response.status().as_u16() >= 500 || is_throttling(&error_details(response).0)
        }
        _ => false,
    }
}

/// The error's name and message, from DynamoDB's JSON: `__type` ends with the name.
fn error_details(response: &Response) -> (String, String) {
    let text = response.text();
    let status = response.status().as_u16();

    match serde_json::from_str::<Value>(&text) {
        Ok(body) => {
            let code = body
                .get("__type")
                .and_then(Value::as_str)
                .map(|kind| kind.rsplit('#').next().unwrap_or(kind).to_owned())
                .unwrap_or_else(|| format!("HTTP {status}"));
            let message = ["message", "Message"]
                .iter()
                .find_map(|key| body.get(*key).and_then(Value::as_str))
                .unwrap_or_default()
                .to_owned();
            (code, message)
        }
        Err(_) => (format!("HTTP {status}"), text.chars().take(200).collect()),
    }
}

/// The error for a failed answer.
pub(crate) fn failed(
    operation: &str,
    table: Option<&str>,
    status: u16,
    code: String,
    message: String,
) -> Error {
    if code == "ConditionalCheckFailedException" {
        return Error::ConditionFailed {
            operation: operation.to_owned(),
            table: table.unwrap_or_default().to_owned(),
        };
    }

    Error::Service {
        operation: operation.to_owned(),
        status,
        code,
        message,
    }
}
