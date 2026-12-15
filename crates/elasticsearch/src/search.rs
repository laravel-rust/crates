//! What a search found.

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::Error;
use crate::response::Response;

/// The answer to a search.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SearchResponse {
    /// How many milliseconds Elasticsearch took.
    pub took: u64,
    /// Whether the search ran out of time, and what it found is only a part.
    pub timed_out: bool,
    /// How many documents match. When [`total_is_exact`](Self::total_is_exact) is `false`
    /// there are at least this many: Elasticsearch stops counting at 10,000 unless the
    /// search asks for `"track_total_hits": true`.
    pub total: u64,
    /// Whether [`total`](Self::total) is the number of matches, and not a floor.
    pub total_is_exact: bool,
    /// The best score among the matches.
    pub max_score: Option<f64>,
    /// The documents on this page of the result.
    pub hits: Vec<Hit>,
    /// The search's aggregations, by name, as Elasticsearch answers them.
    pub aggregations: Value,
    /// The id to go on with, when the search opened a scroll.
    pub scroll_id: Option<String>,
    /// The id of the point in time the search read, when it read one.
    pub pit_id: Option<String>,
    /// The whole answer.
    pub raw: Value,
}

/// One document a search found.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Hit {
    /// The index the document is in.
    pub index: String,
    /// The document's id.
    pub id: String,
    /// How well it matches. `None` when the search sorts by something else.
    pub score: Option<f64>,
    /// The document.
    pub source: Value,
    /// The values the search sorted this document by, which is what `search_after` takes
    /// to ask for the page after it.
    pub sort: Vec<Value>,
    /// The highlighted fragments, by field.
    pub highlight: Value,
    /// The `fields` the search asked for.
    pub fields: Value,
}

impl Hit {
    /// The document, read as a type of yours.
    ///
    /// # Errors
    ///
    /// [`Error::Decode`] when the document doesn't have that shape.
    pub fn document<T: DeserializeOwned>(&self) -> Result<T, Error> {
        serde_json::from_value(self.source.clone()).map_err(|error| Error::Decode {
            method: "POST".to_owned(),
            path: format!("/{}/_search", self.index),
            reason: format!(
                "the document `{}` isn't what was expected: {error}",
                self.id
            ),
        })
    }
}

impl SearchResponse {
    /// The documents on this page, each read as a type of yours.
    ///
    /// # Errors
    ///
    /// [`Error::Decode`] for the first document that doesn't have that shape.
    pub fn documents<T: DeserializeOwned>(&self) -> Result<Vec<T>, Error> {
        self.hits.iter().map(Hit::document).collect()
    }

    /// One aggregation of the search, by its name.
    #[must_use]
    pub fn aggregation(&self, name: &str) -> Option<&Value> {
        self.aggregations.get(name)
    }

    /// Whether the search found nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }

    pub(crate) fn read(response: Response) -> Result<Self, Error> {
        let mut raw = response.value()?;
        let wrong = |reason: &str| Error::Decode {
            method: response.method.clone(),
            path: response.path.clone(),
            reason: reason.to_owned(),
        };
        let found = raw.get("hits").ok_or_else(|| wrong("it has no `hits`"))?;

        // A number before 7.0 and with `rest_total_hits_as_int`, an object since, and
        // nothing at all when the search switched counting off.
        let (total, total_is_exact) = match found.get("total") {
            Some(Value::Number(total)) => (total.as_u64().unwrap_or(0), true),
            Some(total) => (
                total.get("value").and_then(Value::as_u64).unwrap_or(0),
                total.get("relation").and_then(Value::as_str) != Some("gte"),
            ),
            None => (0, false),
        };
        let max_score = found.get("max_score").and_then(Value::as_f64);
        let hits = found
            .get("hits")
            .and_then(Value::as_array)
            .map(|hits| hits.iter().map(hit).collect())
            .unwrap_or_default();
        let text = |name: &str| raw.get(name).and_then(Value::as_str).map(str::to_owned);

        Ok(Self {
            took: raw.get("took").and_then(Value::as_u64).unwrap_or(0),
            timed_out: raw
                .get("timed_out")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            total,
            total_is_exact,
            max_score,
            hits,
            scroll_id: text("_scroll_id"),
            pit_id: text("pit_id"),
            aggregations: raw
                .get_mut("aggregations")
                .map(Value::take)
                .unwrap_or(Value::Null),
            raw,
        })
    }
}

fn hit(found: &Value) -> Hit {
    let text = |name: &str| {
        found
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let part = |name: &str| found.get(name).cloned().unwrap_or(Value::Null);

    Hit {
        index: text("_index"),
        id: text("_id"),
        score: found.get("_score").and_then(Value::as_f64),
        source: part("_source"),
        sort: found
            .get("sort")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        highlight: part("highlight"),
        fields: part("fields"),
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde_json::json;

    use super::*;

    fn answer(body: Value) -> Response {
        Response {
            method: "POST".to_owned(),
            path: "/posts/_search".to_owned(),
            status: 200,
            body: body.to_string().into_bytes(),
        }
    }

    #[derive(Debug, Deserialize, PartialEq)]
    struct Post {
        title: String,
        views: u32,
    }

    #[test]
    fn a_search_s_answer_is_read() {
        let found = SearchResponse::read(answer(json!({
            "took": 3, "timed_out": false,
            "hits": {
                "total": { "value": 2, "relation": "eq" }, "max_score": 1.5,
                "hits": [
                    { "_index": "posts", "_id": "1", "_score": 1.5, "_source": { "title": "Hello", "views": 10 }, "highlight": { "title": ["<em>Hello</em>"] } },
                    { "_index": "posts", "_id": "2", "_score": null, "_source": { "title": "World", "views": 4 }, "sort": [4, "2"] },
                ],
            },
            "aggregations": { "views": { "value": 14.0 } },
        })))
        .unwrap();

        assert_eq!(
            (
                found.took,
                found.total,
                found.total_is_exact,
                found.max_score
            ),
            (3, 2, true, Some(1.5))
        );
        assert_eq!(found.hits[0].id, "1");
        assert_eq!(found.hits[0].highlight["title"][0], "<em>Hello</em>");
        assert_eq!(found.hits[1].score, None);
        assert_eq!(found.hits[1].sort, vec![json!(4), json!("2")]);
        assert_eq!(
            found.documents::<Post>().unwrap(),
            vec![
                Post {
                    title: "Hello".into(),
                    views: 10
                },
                Post {
                    title: "World".into(),
                    views: 4
                }
            ]
        );
        assert_eq!(found.aggregation("views").unwrap()["value"], 14.0);
        assert_eq!(found.raw["hits"]["total"]["value"], 2);
        assert!(!found.is_empty());
    }

    #[test]
    fn a_total_is_a_floor_when_elasticsearch_stopped_counting() {
        let found = SearchResponse::read(answer(json!({ "took": 1, "hits": { "total": { "value": 10000, "relation": "gte" }, "hits": [] } }))).unwrap();
        assert_eq!((found.total, found.total_is_exact), (10_000, false));

        let old =
            SearchResponse::read(answer(json!({ "hits": { "total": 7, "hits": [] } }))).unwrap();
        assert_eq!((old.total, old.total_is_exact), (7, true));

        let uncounted = SearchResponse::read(answer(json!({ "hits": { "hits": [] } }))).unwrap();
        assert_eq!((uncounted.total, uncounted.total_is_exact), (0, false));
        assert!(uncounted.is_empty());
    }

    #[test]
    fn a_document_of_another_shape_is_an_error_that_names_it() {
        let found = SearchResponse::read(answer(json!({ "hits": { "total": { "value": 1 }, "hits": [{ "_index": "posts", "_id": "7", "_source": { "title": 3 } }] } }))).unwrap();
        let error = found.documents::<Post>().unwrap_err();

        assert!(error.to_string().contains("the document `7`"), "{error}");
    }

    #[test]
    fn an_answer_without_hits_is_no_search_answer() {
        assert!(matches!(
            SearchResponse::read(answer(json!({ "acknowledged": true }))),
            Err(Error::Decode { .. })
        ));
    }
}
