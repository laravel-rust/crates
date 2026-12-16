//! One cluster, and the requests that go to it.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::http::Method;
use laravel::http::client::{Client, Error as ClientError, reqwest};
use laravel::time::ToSpan;
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use serde::Serialize;
use serde_json::Value;

use crate::bulk::Bulk;
use crate::config::{ConnectionConfig, Credentials, Verification};
use crate::error::Error;
use crate::index::Index;
use crate::response::Response;
use crate::search::SearchResponse;

/// What a name or an id can't have as it stands in a path.
const SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'\\')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}')
    .add(b'+');

/// A name or an id, written so that it is one segment of a path whatever it holds.
pub(crate) fn segment(value: &str) -> String {
    utf8_percent_encode(value, SEGMENT).to_string()
}

/// A connection to one cluster: every request to it starts here.
///
/// [`Elasticsearch::connection`](crate::Elasticsearch::connection) gives you the one you
/// name, and the [`Elasticsearch`](crate::Elasticsearch) facade's own functions use the
/// default one. A connection is cheap to clone, and its clones share their HTTP
/// connections.
#[derive(Clone)]
pub struct Connection(Arc<Inner>);

struct Inner {
    name: String,
    config: ConnectionConfig,
    client: Client,
    /// The node the next request goes to first.
    next: AtomicUsize,
}

impl fmt::Debug for Connection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Connection")
            .field("name", &self.0.name)
            .field("hosts", &self.0.config.hosts)
            .finish_non_exhaustive()
    }
}

impl Connection {
    /// Make a connection from its settings.
    ///
    /// # Errors
    ///
    /// [`Error::Config`] when it has no node, or when its file of certificate authorities
    /// can't be read.
    pub fn new(name: impl Into<String>, config: ConnectionConfig) -> Result<Self, Error> {
        let name = name.into();
        let wrong = |reason: String| Error::Config {
            connection: name.clone(),
            reason,
        };

        if config.hosts.is_empty() {
            return Err(wrong("it has no hosts".to_owned()));
        }

        let seconds = i64::try_from(config.timeout.as_secs().max(1)).unwrap_or(30);
        let mut client = Client::new()
            .user_agent(concat!("laravel-elasticsearch/", env!("CARGO_PKG_VERSION")))
            .timeout(seconds.seconds());

        match &config.verification {
            Verification::System => {}
            Verification::CaFile(path) => {
                let pem = std::fs::read(path).map_err(|error| {
                    wrong(format!(
                        "its file of certificate authorities, `{}`, couldn't be read: {error}",
                        path.display()
                    ))
                })?;
                let authorities = reqwest::Certificate::from_pem_bundle(&pem)
                    .ok()
                    .filter(|authorities| !authorities.is_empty())
                    .ok_or_else(|| {
                        wrong(format!(
                            "`{}` holds no certificate in PEM form",
                            path.display()
                        ))
                    })?;

                client = client.configure_transport(move |mut transport| {
                    for authority in &authorities {
                        transport = transport.add_root_certificate(authority.clone());
                    }
                    transport
                });
            }
            Verification::None => {
                client = client
                    .configure_transport(|transport| transport.danger_accept_invalid_certs(true));
            }
        }

        Ok(Self(Arc::new(Inner {
            name,
            config,
            client,
            next: AtomicUsize::new(0),
        })))
    }

    /// The connection's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// The connection's settings.
    #[must_use]
    pub fn config(&self) -> &ConnectionConfig {
        &self.0.config
    }

    /// Start a request to any of Elasticsearch's APIs. `path` is everything after the host,
    /// such as `/_cluster/health` or `/posts/_search`.
    ///
    /// ```no_run
    /// use laravel::http::Method;
    /// use laravel_elasticsearch::Elasticsearch;
    /// use serde_json::json;
    ///
    /// # async fn example() -> Result<(), laravel_elasticsearch::Error> {
    /// let stats = Elasticsearch::connection("default")?
    ///     .request(Method::GET, "/posts/_stats")
    ///     .query("human", "true")
    ///     .send()
    ///     .await?
    ///     .value()?;
    /// # let _ = (stats, json!({}));
    /// # Ok(())
    /// # }
    /// ```
    pub fn request(&self, method: Method, path: impl Into<String>) -> Request {
        let path = path.into();

        Request {
            connection: self.clone(),
            method,
            path: if path.starts_with('/') {
                path
            } else {
                format!("/{path}")
            },
            query: Vec::new(),
            headers: Vec::new(),
            body: None,
        }
    }

    /// `GET` a path and return its answer.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn get(&self, path: impl Into<String>) -> Result<Response, Error> {
        self.request(Method::GET, path).send().await
    }

    /// `POST` a JSON body to a path.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn post(
        &self,
        path: impl Into<String>,
        body: impl Serialize,
    ) -> Result<Response, Error> {
        self.request(Method::POST, path).json(&body)?.send().await
    }

    /// `PUT` a JSON body to a path.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn put(
        &self,
        path: impl Into<String>,
        body: impl Serialize,
    ) -> Result<Response, Error> {
        self.request(Method::PUT, path).json(&body)?.send().await
    }

    /// `DELETE` a path.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn delete(&self, path: impl Into<String>) -> Result<Response, Error> {
        self.request(Method::DELETE, path).send().await
    }

    /// Whether `HEAD` on a path finds something: an index, a document, an alias, a template.
    ///
    /// # Errors
    ///
    /// [`Error::Unreachable`] when no node answers, and [`Error::Response`] for an answer
    /// that is neither a success nor a 404.
    pub async fn exists(&self, path: impl Into<String>) -> Result<bool, Error> {
        let answer = self.request(Method::HEAD, path).send_any().await?;

        match answer.status() {
            404 => Ok(false),
            _ if answer.successful() => Ok(true),
            _ => Err(answer.into_error()),
        }
    }

    /// What the cluster says about itself: its name, its version, the node that answered.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn info(&self) -> Result<Info, Error> {
        self.get("/").await?.json()
    }

    /// Whether the cluster answers, and takes the connection's credentials.
    pub async fn ping(&self) -> bool {
        self.request(Method::HEAD, "/")
            .send_any()
            .await
            .is_ok_and(|answer| answer.successful())
    }

    /// The cluster's health: its `status` is `green`, `yellow` or `red`.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn health(&self) -> Result<Value, Error> {
        self.get("/_cluster/health").await?.value()
    }

    /// An index, a data stream, or several of them: `posts`, `logs-*`, `posts,comments`.
    #[must_use]
    pub fn index(&self, name: impl Into<String>) -> Index {
        Index::new(self.clone(), name.into())
    }

    /// Search every index the credentials can read. The body is Elasticsearch's own: a
    /// `query`, `aggs`, `sort`, `size` and the rest.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn search(&self, body: impl Serialize) -> Result<SearchResponse, Error> {
        SearchResponse::read(
            self.request(Method::POST, "/_search")
                .json(&body)?
                .send()
                .await?,
        )
    }

    /// Start a bulk request: many writes to any indices, sent together.
    pub fn bulk(&self) -> Bulk {
        Bulk::new(self.clone(), None)
    }

    /// The indices the connection can see, with their health, document counts and sizes:
    /// what `GET /_cat/indices` answers, as JSON.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn indices(&self) -> Result<Vec<Value>, Error> {
        self.request(Method::GET, "/_cat/indices")
            .query("format", "json")
            .query("s", "index")
            .query("bytes", "b")
            .query("expand_wildcards", "open")
            .send()
            .await?
            .json()
    }

    /// Change aliases in one step, which is how an alias moves from one index to another
    /// without a moment in between. `actions` is the list Elasticsearch's `_aliases` call
    /// takes: `[{ "remove": {..} }, { "add": {..} }]`.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn update_aliases(&self, actions: impl Serialize) -> Result<Response, Error> {
        self.post("/_aliases", serde_json::json!({ "actions": actions }))
            .await
    }

    /// Close a point in time that [`Index::open_point_in_time`] opened. `false` when it was
    /// closed already, or had run out.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn close_point_in_time(&self, id: &str) -> Result<bool, Error> {
        let answer = self
            .request(Method::DELETE, "/_pit")
            .json(&serde_json::json!({ "id": id }))?
            .send_any()
            .await?;

        match answer.status() {
            404 => Ok(false),
            _ if answer.successful() => Ok(true),
            _ => Err(answer.into_error()),
        }
    }

    /// The node this request goes to, counted from the one whose turn it is.
    fn host(&self, first: usize, attempt: usize) -> &str {
        let hosts = &self.0.config.hosts;

        &hosts[(first + attempt) % hosts.len()]
    }

    async fn send(&self, request: &Request) -> Result<Response, Error> {
        let config = &self.0.config;
        let hosts = config.hosts.len();
        let attempts = 1 + config.retries.map_or(hosts.saturating_sub(1), |retries| {
            usize::try_from(retries).unwrap_or(0)
        });
        let first = self.0.next.fetch_add(1, Ordering::Relaxed);
        let method = request.method.as_str().to_owned();
        let mut last = None;

        for attempt in 0..attempts {
            let url = format!("{}{}", self.host(first, attempt), request.path);
            let mut pending = self
                .0
                .client
                .request(request.method.clone(), url.clone())
                .header("Accept", "application/json");

            if !request.query.is_empty() {
                pending = pending.query(request.query.clone());
            }
            for (name, value) in config
                .headers
                .iter()
                .chain(request.headers.iter().map(|(name, value)| (name, value)))
            {
                pending = pending.header(name, value);
            }
            pending = match &config.credentials {
                Credentials::None => pending,
                Credentials::Basic { username, password } => pending.basic_auth(username, password),
                Credentials::ApiKey(key) => {
                    pending.header("Authorization", format!("ApiKey {key}"))
                }
                Credentials::Bearer(token) => pending.token(token),
            };
            if let Some((body, kind)) = &request.body {
                pending = pending.body(body.clone(), *kind);
            }

            match pending.await {
                Ok(answer) => {
                    let status = answer.status().as_u16();
                    let response = Response {
                        method: method.clone(),
                        path: request.path.clone(),
                        status,
                        body: answer.bytes().to_vec(),
                    };

                    // A node that is starting, stopping or overloaded: another may do better.
                    if matches!(status, 502..=504) && attempt + 1 < attempts {
                        last = Some(Err(response));
                        continue;
                    }

                    return Ok(response);
                }
                Err(ClientError::Connection(error)) => {
                    last = Some(Ok(Error::Unreachable {
                        url: redact(&url),
                        reason: error.to_string(),
                    }));
                }
                Err(error) => {
                    return Err(Error::Unreachable {
                        url: redact(&url),
                        reason: error.to_string(),
                    });
                }
            }
        }

        match last {
            Some(Err(response)) => Ok(response),
            Some(Ok(error)) => Err(error),
            None => Err(Error::Config {
                connection: self.0.name.clone(),
                reason: "it has no hosts".to_owned(),
            }),
        }
    }
}

/// An address without what a URL may carry of a user and a password.
fn redact(url: &str) -> String {
    match (url.find("://"), url.find('@')) {
        (Some(scheme), Some(at)) if at > scheme && !url[scheme + 3..at].contains('/') => {
            format!("{}{}", &url[..scheme + 3], &url[at + 1..])
        }
        _ => url.to_owned(),
    }
}

/// What a cluster says about itself.
#[derive(Clone, Debug, serde::Deserialize)]
#[non_exhaustive]
pub struct Info {
    /// The name of the node that answered.
    #[serde(default)]
    pub name: String,
    /// The cluster's name.
    #[serde(default)]
    pub cluster_name: String,
    /// The cluster's id.
    #[serde(default)]
    pub cluster_uuid: String,
    /// The version of the node that answered.
    #[serde(default)]
    pub version: Version,
    /// "You Know, for Search".
    #[serde(default)]
    pub tagline: String,
}

/// The version of a node.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[non_exhaustive]
pub struct Version {
    /// The version, such as `9.6.0`.
    #[serde(default)]
    pub number: String,
    /// `default` for Elasticsearch itself, `serverless` for Elastic Cloud Serverless.
    #[serde(default)]
    pub build_flavor: String,
    /// The version of Lucene underneath.
    #[serde(default)]
    pub lucene_version: String,
    /// `opensearch` when the cluster is OpenSearch.
    #[serde(default)]
    pub distribution: String,
}

/// A request to one of Elasticsearch's APIs, made with
/// [`Connection::request`] and sent with [`send`](Self::send).
#[derive(Clone, Debug)]
#[must_use = "a request does nothing until it is sent"]
pub struct Request {
    connection: Connection,
    method: Method,
    path: String,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    body: Option<(Vec<u8>, &'static str)>,
}

impl Request {
    /// Send a header with this request, in place of the connection's header of that name.
    /// The crate asks for JSON, which the `_cat` APIs answer with as well: ask them for
    /// their tables with `.header("Accept", "text/plain")`.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Add a parameter to the query string, such as `refresh=wait_for` or `routing=7`.
    pub fn query(mut self, name: impl Into<String>, value: impl ToString) -> Self {
        self.query.push((name.into(), value.to_string()));
        self
    }

    /// Add a parameter to the query string when there is a value for it.
    pub fn query_if(self, name: &str, value: Option<impl ToString>) -> Self {
        match value {
            Some(value) => self.query(name, value),
            None => self,
        }
    }

    /// Send this as the JSON body.
    ///
    /// # Errors
    ///
    /// [`Error::Encode`] when the value can't be written as JSON.
    pub fn json(mut self, body: &(impl Serialize + ?Sized)) -> Result<Self, Error> {
        self.body = Some((
            serde_json::to_vec(body).map_err(Error::Encode)?,
            "application/json",
        ));
        Ok(self)
    }

    /// Send these lines as the body, each a JSON value on a line of its own: what `_bulk`
    /// and `_msearch` take.
    pub fn ndjson(mut self, lines: impl Into<Vec<u8>>) -> Self {
        let mut lines = lines.into();
        if lines.last().is_some_and(|last| *last != b'\n') {
            lines.push(b'\n');
        }

        self.body = Some((lines, "application/x-ndjson"));
        self
    }

    /// Send the request, and return the answer when Elasticsearch carried it out.
    ///
    /// # Errors
    ///
    /// [`Error::Unreachable`] when no node of the connection answers, and
    /// [`Error::Response`] when Elasticsearch answers with an error: the index doesn't
    /// exist, the query can't be read, the credentials don't allow it.
    pub async fn send(self) -> Result<Response, Error> {
        let answer = self.send_any().await?;

        if answer.successful() {
            Ok(answer)
        } else {
            Err(answer.into_error())
        }
    }

    /// Send the request, and return the answer whatever its status, for a call where a
    /// 404 or a 409 is an answer like any other.
    ///
    /// # Errors
    ///
    /// [`Error::Unreachable`] when no node of the connection answers.
    pub async fn send_any(self) -> Result<Response, Error> {
        self.connection.send(&self).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_ids_are_one_segment_of_a_path_whatever_they_hold() {
        assert_eq!(segment("posts"), "posts");
        assert_eq!(
            segment("logs-*,metrics-2026.12.16"),
            "logs-*,metrics-2026.12.16"
        );
        assert_eq!(segment("a/b"), "a%2Fb");
        assert_eq!(segment("50% off?"), "50%25%20off%3F");
        assert_eq!(segment("c++"), "c%2B%2B");
        assert_eq!(segment("naïve"), "na%C3%AFve");
    }

    #[test]
    fn an_address_is_shown_without_its_password() {
        assert_eq!(
            redact("https://elastic:secret@es:9200/posts"),
            "https://es:9200/posts"
        );
        assert_eq!(
            redact("https://es:9200/users/a@b.c"),
            "https://es:9200/users/a@b.c"
        );
        assert_eq!(redact("http://localhost:9200/"), "http://localhost:9200/");
    }
}
