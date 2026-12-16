//! An index, and the documents in it.

use laravel::http::Method;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::bulk::Bulk;
use crate::connection::{Connection, Request, segment};
use crate::error::Error;
use crate::response::Response;
use crate::search::SearchResponse;

/// An index, a data stream, or several of them at once: `posts`, `logs-*`,
/// `posts,comments`.
///
/// Get one from [`Elasticsearch::index`](crate::Elasticsearch::index) or
/// [`Connection::index`]. It is a name and a connection, so making one sends nothing.
///
/// ```no_run
/// use laravel_elasticsearch::Elasticsearch;
/// use serde_json::json;
///
/// # async fn example() -> Result<(), laravel_elasticsearch::Error> {
/// let posts = Elasticsearch::index("posts");
///
/// posts.put("1", &json!({ "title": "Hello", "views": 10 })).await?;
/// let found = posts.search(json!({ "query": { "match": { "title": "hello" } } })).await?;
/// # let _ = found;
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct Index {
    via: Via,
    name: String,
    refresh: Option<&'static str>,
    routing: Option<String>,
    pipeline: Option<String>,
}

impl Index {
    pub(crate) fn new(connection: Connection, name: String) -> Self {
        Self {
            via: Via::Connection(connection),
            name,
            refresh: None,
            routing: None,
            pipeline: None,
        }
    }

    /// An index of the application's default connection, which is looked up when the index
    /// is used: making the handle can't fail.
    pub(crate) fn of_default(name: String) -> Self {
        Self {
            via: Via::Default,
            name,
            refresh: None,
            routing: None,
            pipeline: None,
        }
    }

    /// The name: one index, a pattern, or a list.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Make the writes of this handle wait until a search can find what they wrote
    /// (`refresh=wait_for`). Without it a document is found about a second after it is
    /// written, which is what Elasticsearch does when it is left alone and is much the
    /// faster.
    #[must_use]
    pub fn wait_for_refresh(mut self) -> Self {
        self.refresh = Some("wait_for");
        self
    }

    /// Make the writes of this handle refresh the index at once (`refresh=true`). For
    /// tests: on a busy index it costs more than it gives.
    #[must_use]
    pub fn refresh_now(mut self) -> Self {
        self.refresh = Some("true");
        self
    }

    /// Send this routing value with the reads and writes of this handle, for an index
    /// whose documents are kept together by, say, their tenant.
    #[must_use]
    pub fn routing(mut self, routing: impl Into<String>) -> Self {
        self.routing = Some(routing.into());
        self
    }

    /// Run the writes of this handle through an ingest pipeline.
    #[must_use]
    pub fn pipeline(mut self, pipeline: impl Into<String>) -> Self {
        self.pipeline = Some(pipeline.into());
        self
    }

    fn connection(&self) -> Result<Connection, Error> {
        self.via.connection()
    }

    fn request(&self, method: Method, rest: &str) -> Result<Request, Error> {
        Ok(self
            .connection()?
            .request(method, format!("/{}{rest}", segment(&self.name))))
    }

    /// A request that writes a document: with what this handle says about refreshing,
    /// routing and the pipeline.
    fn write(&self, method: Method, rest: &str) -> Result<Request, Error> {
        Ok(self
            .request(method, rest)?
            .query_if("refresh", self.refresh)
            .query_if("routing", self.routing.as_deref())
            .query_if("pipeline", self.pipeline.as_deref()))
    }

    // The index itself.

    /// Whether the index exists.
    ///
    /// # Errors
    ///
    /// See [`Connection::exists`].
    pub async fn exists(&self) -> Result<bool, Error> {
        self.connection()?
            .exists(format!("/{}", segment(&self.name)))
            .await
    }

    /// Create the index with Elasticsearch's defaults, and mappings that follow the
    /// documents as they come.
    ///
    /// # Errors
    ///
    /// [`Error::Response`] when the index exists already
    /// (`resource_already_exists_exception`), and as [`Request::send`] says.
    pub async fn create(&self) -> Result<Response, Error> {
        self.request(Method::PUT, "")?.send().await
    }

    /// Create the index with `settings`, `mappings` and `aliases` of your own: the body of
    /// Elasticsearch's create index call.
    ///
    /// ```no_run
    /// use laravel_elasticsearch::Elasticsearch;
    /// use serde_json::json;
    ///
    /// # async fn example() -> Result<(), laravel_elasticsearch::Error> {
    /// Elasticsearch::index("posts")
    ///     .create_with(json!({
    ///         "settings": { "number_of_shards": 1, "number_of_replicas": 1 },
    ///         "mappings": { "properties": {
    ///             "title": { "type": "text" },
    ///             "author": { "type": "keyword" },
    ///             "published_at": { "type": "date" },
    ///         } },
    ///     }))
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// As [`create`](Self::create).
    pub async fn create_with(&self, body: impl Serialize) -> Result<Response, Error> {
        self.request(Method::PUT, "")?.json(&body)?.send().await
    }

    /// Delete the index and every document in it. `false` when there was no such index.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn delete(&self) -> Result<bool, Error> {
        gone(self.request(Method::DELETE, "")?.send_any().await?)
    }

    /// Make what was written so far findable now, without waiting for the next refresh.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn refresh(&self) -> Result<Response, Error> {
        self.request(Method::POST, "/_refresh")?.send().await
    }

    /// The index's mappings: its fields and their types.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn mapping(&self) -> Result<Value, Error> {
        self.request(Method::GET, "/_mapping")?
            .send()
            .await?
            .value()
    }

    /// Add fields to the index's mappings, or change what can be changed of them: the body
    /// of Elasticsearch's update mapping call, `{ "properties": {..} }`.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn put_mapping(&self, body: impl Serialize) -> Result<Response, Error> {
        self.request(Method::PUT, "/_mapping")?
            .json(&body)?
            .send()
            .await
    }

    /// The index's settings.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn settings(&self) -> Result<Value, Error> {
        self.request(Method::GET, "/_settings")?
            .send()
            .await?
            .value()
    }

    /// Change the index's settings that can be changed while it is open.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn put_settings(&self, body: impl Serialize) -> Result<Response, Error> {
        self.request(Method::PUT, "/_settings")?
            .json(&body)?
            .send()
            .await
    }

    /// Give the index another name to be read and written by.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn put_alias(&self, alias: &str) -> Result<Response, Error> {
        self.request(Method::PUT, &format!("/_alias/{}", segment(alias)))?
            .send()
            .await
    }

    /// Take an alias away from the index. `false` when the index didn't have it.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn delete_alias(&self, alias: &str) -> Result<bool, Error> {
        gone(
            self.request(Method::DELETE, &format!("/_alias/{}", segment(alias)))?
                .send_any()
                .await?,
        )
    }

    /// Whether the index has this alias.
    ///
    /// # Errors
    ///
    /// See [`Connection::exists`].
    pub async fn has_alias(&self, alias: &str) -> Result<bool, Error> {
        self.connection()?
            .exists(format!(
                "/{}/_alias/{}",
                segment(&self.name),
                segment(alias)
            ))
            .await
    }

    // Its documents.

    /// Write a document under an id, in place of the one that has it now.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn put(
        &self,
        id: &str,
        document: &(impl Serialize + ?Sized),
    ) -> Result<Response, Error> {
        self.write(Method::PUT, &format!("/_doc/{}", segment(id)))?
            .json(document)?
            .send()
            .await
    }

    /// Write a new document and let Elasticsearch give it an id, which is returned.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn add(&self, document: &(impl Serialize + ?Sized)) -> Result<String, Error> {
        let answer = self
            .write(Method::POST, "/_doc")?
            .json(document)?
            .send()
            .await?;
        let id = answer
            .value()?
            .get("_id")
            .and_then(Value::as_str)
            .map(str::to_owned);

        id.ok_or_else(|| Error::Decode {
            method: answer.method,
            path: answer.path,
            reason: "it has no `_id`".to_owned(),
        })
    }

    /// Write a document under an id unless one has it already. `false` when one does, and
    /// nothing was written.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn insert(
        &self,
        id: &str,
        document: &(impl Serialize + ?Sized),
    ) -> Result<bool, Error> {
        let answer = self
            .write(Method::PUT, &format!("/_create/{}", segment(id)))?
            .json(document)?
            .send_any()
            .await?;

        match answer.status() {
            409 => Ok(false),
            _ if answer.successful() => Ok(true),
            _ => Err(answer.into_error()),
        }
    }

    /// The document with this id, read as a type of yours, or `None` when there is none.
    ///
    /// # Errors
    ///
    /// [`Error::Decode`] when the document doesn't have that shape, and as
    /// [`Request::send`] says.
    pub async fn get<T: DeserializeOwned>(&self, id: &str) -> Result<Option<T>, Error> {
        let answer = self
            .request(Method::GET, &format!("/_source/{}", segment(id)))?
            .query_if("routing", self.routing.as_deref())
            .send_any()
            .await?;

        match answer.status() {
            404 => {
                // No document, or no index to have it. The second is an error.
                let body = answer.value().unwrap_or(Value::Null);
                if body.get("error").is_some_and(|error| {
                    error.get("type").and_then(Value::as_str) == Some("index_not_found_exception")
                }) {
                    return Err(answer.into_error());
                }

                Ok(None)
            }
            _ if answer.successful() => answer.json().map(Some),
            _ => Err(answer.into_error()),
        }
    }

    /// Whether a document has this id.
    ///
    /// # Errors
    ///
    /// See [`Connection::exists`].
    pub async fn has(&self, id: &str) -> Result<bool, Error> {
        self.connection()?
            .exists(format!("/{}/_doc/{}", segment(&self.name), segment(id)))
            .await
    }

    /// Change some fields of a document and leave the others as they are. `false` when
    /// there is no document with this id.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn update(
        &self,
        id: &str,
        fields: &(impl Serialize + ?Sized),
    ) -> Result<bool, Error> {
        gone(
            self.write(Method::POST, &format!("/_update/{}", segment(id)))?
                .json(&json!({ "doc": fields }))?
                .send_any()
                .await?,
        )
    }

    /// Change some fields of a document, or write them as a new document when there is
    /// none with this id.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn upsert(
        &self,
        id: &str,
        fields: &(impl Serialize + ?Sized),
    ) -> Result<Response, Error> {
        self.write(Method::POST, &format!("/_update/{}", segment(id)))?
            .json(&json!({ "doc": fields, "doc_as_upsert": true }))?
            .send()
            .await
    }

    /// Delete the document with this id. `false` when there was none.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn remove(&self, id: &str) -> Result<bool, Error> {
        let request = self
            .request(Method::DELETE, &format!("/_doc/{}", segment(id)))?
            .query_if("refresh", self.refresh)
            .query_if("routing", self.routing.as_deref());

        gone(request.send_any().await?)
    }

    // Reading many.

    /// Search the index. The body is Elasticsearch's own: a `query`, `aggs`, `sort`,
    /// `size`, `from`, `search_after`, `highlight` and the rest.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn search(&self, body: impl Serialize) -> Result<SearchResponse, Error> {
        SearchResponse::read(
            self.request(Method::POST, "/_search")?
                .query_if("routing", self.routing.as_deref())
                .json(&body)?
                .send()
                .await?,
        )
    }

    /// How many documents the index has.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn count(&self) -> Result<u64, Error> {
        counted(self.request(Method::GET, "/_count")?.send().await?)
    }

    /// How many documents match a query: `json!({ "term": { "author": "ada" } })`.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn count_where(&self, query: impl Serialize) -> Result<u64, Error> {
        counted(
            self.request(Method::POST, "/_count")?
                .query_if("routing", self.routing.as_deref())
                .json(&json!({ "query": query }))?
                .send()
                .await?,
        )
    }

    /// Delete every document that matches a query, and say how many that were.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn delete_where(&self, query: impl Serialize) -> Result<u64, Error> {
        let answer = self
            .request(Method::POST, "/_delete_by_query")?
            .query_if(
                "refresh",
                self.refresh.map(|refresh| {
                    if refresh == "wait_for" {
                        "true"
                    } else {
                        refresh
                    }
                }),
            )
            .query_if("routing", self.routing.as_deref())
            .json(&json!({ "query": query }))?
            .send()
            .await?;

        Ok(answer
            .value()?
            .get("deleted")
            .and_then(Value::as_u64)
            .unwrap_or(0))
    }

    /// Open a point in time: the index as it is at this moment, for a search that goes
    /// through many pages while documents come and go. `keep_alive` is how long
    /// Elasticsearch keeps it after each search that uses it, such as `"1m"`.
    ///
    /// A search in a point in time names it in its body, `"pit": { "id": id, "keep_alive":
    /// "1m" }`, and no index: use [`Elasticsearch::search`](crate::Elasticsearch::search).
    /// Elasticsearch then adds a tiebreaker to the search's `sort`, so that `search_after`
    /// neither skips nor repeats a hit. Close the point in time with
    /// [`Elasticsearch::close_point_in_time`](crate::Elasticsearch::close_point_in_time)
    /// when the last page has been read.
    ///
    /// # Errors
    ///
    /// See [`Request::send`].
    pub async fn open_point_in_time(&self, keep_alive: &str) -> Result<String, Error> {
        let answer = self
            .request(Method::POST, "/_pit")?
            .query("keep_alive", keep_alive)
            .query_if("routing", self.routing.as_deref())
            .send()
            .await?;

        answer
            .value()?
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Error::Decode {
                method: answer.method,
                path: answer.path,
                reason: "it has no `id`".to_owned(),
            })
    }

    /// Start a bulk request whose actions go to this index unless they name another.
    pub fn bulk(&self) -> Bulk {
        Bulk::via(self.via.clone(), Some(self.name.clone())).with(
            self.refresh,
            self.routing.clone(),
            self.pipeline.clone(),
        )
    }
}

/// Where a handle's requests go: a connection it was made from, or the application's
/// default one, found when the handle is used.
#[derive(Clone, Debug)]
pub(crate) enum Via {
    Connection(Connection),
    Default,
}

impl Via {
    pub(crate) fn connection(&self) -> Result<Connection, Error> {
        match self {
            Self::Connection(connection) => Ok(connection.clone()),
            Self::Default => crate::manager::Manager::current()?.default_connection(),
        }
    }
}

/// `true` when Elasticsearch did it, `false` when there was nothing to do it to.
fn gone(answer: Response) -> Result<bool, Error> {
    match answer.status() {
        404 => Ok(false),
        _ if answer.successful() => Ok(true),
        _ => Err(answer.into_error()),
    }
}

fn counted(answer: Response) -> Result<u64, Error> {
    answer
        .value()?
        .get("count")
        .and_then(Value::as_u64)
        .ok_or_else(|| Error::Decode {
            method: answer.method,
            path: answer.path,
            reason: "it has no `count`".to_owned(),
        })
}
