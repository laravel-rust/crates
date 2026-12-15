//! Many writes in one request.

use laravel::http::Method;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::connection::Connection;
use crate::error::Error;
use crate::index::Via;

/// The most actions one request carries. More are sent as several requests.
const ACTIONS: usize = 1_000;
/// The size one request's body stays under, when its actions allow. Elasticsearch takes
/// 100 MB by default, and bodies of some megabytes are the quickest.
const BYTES: usize = 5 * 1024 * 1024;

/// Many writes, sent together: far quicker than one request for each.
///
/// Start one with [`Elasticsearch::bulk`](crate::Elasticsearch::bulk), or with
/// [`Index::bulk`](crate::Index::bulk) for writes to one index.
///
/// ```no_run
/// use laravel_elasticsearch::Elasticsearch;
/// use serde_json::json;
///
/// # async fn example() -> Result<(), laravel_elasticsearch::Error> {
/// let written = Elasticsearch::index("posts")
///     .bulk()
///     .index("1", &json!({ "title": "Hello" }))?
///     .index("2", &json!({ "title": "World" }))?
///     .delete("3")
///     .send()
///     .await?;
///
/// for failed in written.failures() {
///     tracing::warn!(id = %failed.id, reason = %failed.reason, "not written");
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug)]
#[must_use = "a bulk request does nothing until it is sent"]
pub struct Bulk {
    via: Via,
    index: Option<String>,
    refresh: Option<&'static str>,
    routing: Option<String>,
    pipeline: Option<String>,
    /// Each action as the lines it is in the request.
    actions: Vec<Vec<u8>>,
}

impl Bulk {
    pub(crate) fn new(connection: Connection, index: Option<String>) -> Self {
        Self::via(Via::Connection(connection), index)
    }

    pub(crate) fn via(via: Via, index: Option<String>) -> Self {
        Self {
            via,
            index,
            refresh: None,
            routing: None,
            pipeline: None,
            actions: Vec::new(),
        }
    }

    pub(crate) fn with(
        mut self,
        refresh: Option<&'static str>,
        routing: Option<String>,
        pipeline: Option<String>,
    ) -> Self {
        self.refresh = refresh;
        self.routing = routing;
        self.pipeline = pipeline;
        self
    }

    /// Wait until a search can find what the request wrote (`refresh=wait_for`).
    pub fn wait_for_refresh(mut self) -> Self {
        self.refresh = Some("wait_for");
        self
    }

    /// Write the actions that follow to this index, until another is named.
    pub fn to(mut self, index: impl Into<String>) -> Self {
        self.index = Some(index.into());
        self
    }

    /// How many actions the request has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.actions.len()
    }

    /// Whether the request has no actions yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    /// Write a document under an id, in place of the one that has it now.
    ///
    /// # Errors
    ///
    /// [`Error::Encode`] when the document can't be written as JSON.
    pub fn index(self, id: &str, document: &(impl Serialize + ?Sized)) -> Result<Self, Error> {
        self.action(
            "index",
            Some(id),
            Some(serde_json::to_vec(document).map_err(Error::Encode)?),
        )
    }

    /// Write a new document and let Elasticsearch give it an id.
    ///
    /// # Errors
    ///
    /// [`Error::Encode`] when the document can't be written as JSON.
    // The name is the index handle's, and nothing here is a sum.
    #[allow(clippy::should_implement_trait)]
    pub fn add(self, document: &(impl Serialize + ?Sized)) -> Result<Self, Error> {
        self.action(
            "index",
            None,
            Some(serde_json::to_vec(document).map_err(Error::Encode)?),
        )
    }

    /// Write a document unless one has its id already, which fails that one action. With
    /// no id Elasticsearch gives it one: this is the action a data stream takes.
    ///
    /// # Errors
    ///
    /// [`Error::Encode`] when the document can't be written as JSON.
    pub fn create(
        self,
        id: Option<&str>,
        document: &(impl Serialize + ?Sized),
    ) -> Result<Self, Error> {
        self.action(
            "create",
            id,
            Some(serde_json::to_vec(document).map_err(Error::Encode)?),
        )
    }

    /// Change some fields of a document and leave the others as they are.
    ///
    /// # Errors
    ///
    /// [`Error::Encode`] when the fields can't be written as JSON.
    pub fn update(self, id: &str, fields: &(impl Serialize + ?Sized)) -> Result<Self, Error> {
        let body = serde_json::to_vec(&json!({ "doc": fields })).map_err(Error::Encode)?;

        self.action("update", Some(id), Some(body))
    }

    /// Change some fields of a document, or write them as a new one when there is none.
    ///
    /// # Errors
    ///
    /// [`Error::Encode`] when the fields can't be written as JSON.
    pub fn upsert(self, id: &str, fields: &(impl Serialize + ?Sized)) -> Result<Self, Error> {
        let body = serde_json::to_vec(&json!({ "doc": fields, "doc_as_upsert": true }))
            .map_err(Error::Encode)?;

        self.action("update", Some(id), Some(body))
    }

    /// Delete the document with this id.
    pub fn delete(self, id: &str) -> Self {
        // Nothing here can fail to be written as JSON.
        self.action("delete", Some(id), None)
            .unwrap_or_else(|_| unreachable!())
    }

    fn action(
        mut self,
        kind: &str,
        id: Option<&str>,
        body: Option<Vec<u8>>,
    ) -> Result<Self, Error> {
        let mut about = Map::new();
        if let Some(index) = &self.index {
            about.insert("_index".to_owned(), Value::from(index.as_str()));
        }
        if let Some(id) = id {
            about.insert("_id".to_owned(), Value::from(id));
        }
        if let Some(routing) = &self.routing {
            about.insert("routing".to_owned(), Value::from(routing.as_str()));
        }

        let mut lines = serde_json::to_vec(&json!({ kind: about })).map_err(Error::Encode)?;
        lines.push(b'\n');
        if let Some(body) = body {
            lines.extend_from_slice(&body);
            lines.push(b'\n');
        }

        self.actions.push(lines);
        Ok(self)
    }

    /// Send the actions, in as many requests as their number and size ask for, and return
    /// what became of each.
    ///
    /// An action that fails doesn't stop the others, and isn't an error of the call: look
    /// at [`BulkResponse::failures`], or call
    /// [`BulkResponse::ensure_successful`] to make it one. Sending nothing answers with
    /// nothing, and asks Elasticsearch nothing.
    ///
    /// # Errors
    ///
    /// [`Error::Unreachable`] and [`Error::Response`] when a request as a whole fails: the
    /// actions of the requests before it have been carried out.
    pub async fn send(self) -> Result<BulkResponse, Error> {
        let mut answer = BulkResponse {
            took: 0,
            items: Vec::new(),
        };
        if self.actions.is_empty() {
            return Ok(answer);
        }

        let connection = self.via.connection()?;
        let mut from = 0;

        while from < self.actions.len() {
            let mut body = Vec::new();
            let mut to = from;
            while to < self.actions.len()
                && to - from < ACTIONS
                && (to == from || body.len() + self.actions[to].len() <= BYTES)
            {
                body.extend_from_slice(&self.actions[to]);
                to += 1;
            }

            let response = connection
                .request(Method::POST, "/_bulk")
                .query_if("refresh", self.refresh)
                .query_if("pipeline", self.pipeline.as_deref())
                .ndjson(body)
                .send()
                .await?;
            let value = response.value()?;

            answer.took += value.get("took").and_then(Value::as_u64).unwrap_or(0);
            let items = value
                .get("items")
                .and_then(Value::as_array)
                .ok_or_else(|| Error::Decode {
                    method: "POST".to_owned(),
                    path: "/_bulk".to_owned(),
                    reason: "it has no `items`".to_owned(),
                })?;
            answer.items.extend(items.iter().map(item));
            from = to;
        }

        Ok(answer)
    }
}

/// What became of the actions of a bulk request, in the order they were added.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct BulkResponse {
    /// How many milliseconds Elasticsearch took, over all the requests.
    pub took: u64,
    /// One entry for each action.
    pub items: Vec<BulkItem>,
}

/// What became of one action of a bulk request.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct BulkItem {
    /// The action: `index`, `create`, `update` or `delete`.
    pub action: String,
    /// The index it went to.
    pub index: String,
    /// The document's id: the one Elasticsearch gave it, when the action had none.
    pub id: String,
    /// The status of this action alone: 200 and 201 for a write, 404 for a document that
    /// wasn't there to update or delete, 409 for one that was there to create.
    pub status: u16,
    /// `created`, `updated`, `deleted`, `noop` or `not_found`.
    pub result: String,
    /// Elasticsearch's name for what went wrong. Empty when nothing did.
    pub kind: String,
    /// What Elasticsearch says went wrong. Empty when nothing did.
    pub reason: String,
}

impl BulkItem {
    /// Whether the action failed. A delete of a document that wasn't there didn't.
    #[must_use]
    pub fn failed(&self) -> bool {
        !self.kind.is_empty() || !self.reason.is_empty()
    }
}

impl BulkResponse {
    /// Whether any action failed.
    #[must_use]
    pub fn has_failures(&self) -> bool {
        self.items.iter().any(BulkItem::failed)
    }

    /// The actions that failed.
    pub fn failures(&self) -> impl Iterator<Item = &BulkItem> {
        self.items.iter().filter(|item| item.failed())
    }

    /// Make it an error when any action failed.
    ///
    /// # Errors
    ///
    /// [`Error::Bulk`], with how many failed and the first one's reason.
    pub fn ensure_successful(self) -> Result<Self, Error> {
        let failed = self.failures().count();
        let first = self.failures().next().map(|first| {
            format!(
                "{} `{}` in `{}`: {}",
                first.action, first.id, first.index, first.reason
            )
        });

        match first {
            None => Ok(self),
            Some(first) => Err(Error::Bulk {
                failed,
                total: self.items.len(),
                first,
            }),
        }
    }
}

/// One entry of the answer: `{ "index": { "_index": .., "_id": .., "status": .., "error": {..} } }`.
fn item(entry: &Value) -> BulkItem {
    let (action, about) = entry
        .as_object()
        .and_then(|entry| entry.iter().next())
        .map_or(("", &Value::Null), |(action, about)| {
            (action.as_str(), about)
        });
    let text = |name: &str| {
        about
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let error = about.get("error");

    BulkItem {
        action: action.to_owned(),
        index: text("_index"),
        id: text("_id"),
        status: about
            .get("status")
            .and_then(Value::as_u64)
            .and_then(|status| u16::try_from(status).ok())
            .unwrap_or(0),
        result: text("result"),
        kind: error
            .and_then(|error| error.get("type"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        reason: match error {
            Some(Value::String(error)) => error.clone(),
            Some(error) => error
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("no reason was given")
                .to_owned(),
            None => String::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_is_the_lines_elasticsearch_reads() {
        let bulk = Bulk::via(Via::Default, Some("posts".to_owned()))
            .index("1", &json!({ "title": "Hello" }))
            .unwrap()
            .add(&json!({ "title": "No id" }))
            .unwrap()
            .to("comments")
            .create(Some("c/1"), &json!({ "body": "First" }))
            .unwrap()
            .update("c/1", &json!({ "body": "Edited" }))
            .unwrap()
            .upsert("9", &json!({ "body": "New" }))
            .unwrap()
            .delete("3");
        // Each action as the JSON values of its lines.
        let lines: Vec<Vec<Value>> = bulk
            .actions
            .iter()
            .map(|lines| {
                let text = String::from_utf8(lines.clone()).unwrap();
                assert!(
                    text.ends_with('\n'),
                    "every line ends with a line feed: {text:?}"
                );
                text.lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect()
            })
            .collect();

        assert_eq!(bulk.len(), 6);
        assert_eq!(
            lines[0],
            [
                json!({ "index": { "_index": "posts", "_id": "1" } }),
                json!({ "title": "Hello" })
            ]
        );
        assert_eq!(
            lines[1],
            [
                json!({ "index": { "_index": "posts" } }),
                json!({ "title": "No id" })
            ]
        );
        assert_eq!(
            lines[2],
            [
                json!({ "create": { "_index": "comments", "_id": "c/1" } }),
                json!({ "body": "First" })
            ]
        );
        assert_eq!(
            lines[3],
            [
                json!({ "update": { "_index": "comments", "_id": "c/1" } }),
                json!({ "doc": { "body": "Edited" } })
            ]
        );
        assert_eq!(
            lines[4],
            [
                json!({ "update": { "_index": "comments", "_id": "9" } }),
                json!({ "doc": { "body": "New" }, "doc_as_upsert": true })
            ]
        );
        assert_eq!(
            lines[5],
            [json!({ "delete": { "_index": "comments", "_id": "3" } })]
        );
    }

    #[test]
    fn the_answer_says_what_became_of_each_action() {
        let items: Vec<BulkItem> = [
            json!({ "index": { "_index": "posts", "_id": "1", "status": 201, "result": "created" } }),
            json!({ "create": { "_index": "posts", "_id": "1", "status": 409, "error": { "type": "version_conflict_engine_exception", "reason": "[1]: version conflict, document already exists" } } }),
            json!({ "delete": { "_index": "posts", "_id": "3", "status": 404, "result": "not_found" } }),
        ]
        .iter()
        .map(item)
        .collect();
        let answer = BulkResponse { took: 4, items };

        assert!(answer.has_failures());
        assert_eq!(
            answer
                .failures()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["1"]
        );
        assert!(
            !answer.items[2].failed(),
            "a delete of nothing is no failure"
        );
        assert_eq!(answer.items[0].result, "created");

        let error = answer.ensure_successful().unwrap_err();
        assert_eq!(
            error.to_string(),
            "1 of 3 bulk actions failed, the first with: create `1` in `posts`: [1]: version conflict, document already exists"
        );
    }
}
