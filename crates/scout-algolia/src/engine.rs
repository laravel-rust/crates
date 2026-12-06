use laravel::http::Method;
use laravel::search::{Document, Engine, Hits, Index, Operator, Ranking, Search, Sort};
use serde_json::{Map, Value as Json, json};

use crate::api::{Api, Call, Reply, Route, segment};
use crate::filters::{Filters, filters};
use crate::plan::{nullable, replica_name, sortable};
use crate::records::{batches, record};
use crate::{AlgoliaConfig, Error, sync};

/// The most hits Algolia returns from one request.
const MAX_HITS: u64 = 1000;

/// How many results a search returns without `limit`, as on the other engines.
const DEFAULT_LIMIT: u64 = 1000;

/// The Algolia search engine.
///
/// [`AlgoliaServiceProvider`](crate::AlgoliaServiceProvider) registers it as the `algolia`
/// driver, so `SEARCH_ENGINE=algolia` chooses it. To use a second Algolia application, register
/// another driver with its own configuration:
///
/// ```
/// use laravel::Application;
/// use laravel_scout_algolia::{AlgoliaConfig, AlgoliaEngine};
///
/// Application::configure().with_services(|app| {
///     app.search().extend("algolia-eu", |_app, _definition| async {
///         let mut config = AlgoliaConfig::default();
///         config.app_id = Some("EU12345678".into());
///         config.admin_key = std::env::var("ALGOLIA_EU_SECRET").ok();
///
///         Ok(AlgoliaEngine::new(config)?)
///     });
/// });
/// ```
pub struct AlgoliaEngine {
    api: Api,
}

impl std::fmt::Debug for AlgoliaEngine {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AlgoliaEngine")
            .field("config", &self.api.config)
            .finish()
    }
}

impl AlgoliaEngine {
    /// An engine that talks to the Algolia application `config` describes.
    ///
    /// # Errors
    ///
    /// Returns an error when the configuration is invalid, as
    /// [`AlgoliaConfig::validate`] describes. Missing credentials fail the first request
    /// instead.
    pub fn new(config: AlgoliaConfig) -> Result<Self, Error> {
        config.validate()?;

        Ok(Self {
            api: Api::new(config),
        })
    }

    async fn batch(&self, index: &str, requests: Vec<Json>, action: String) -> Result<(), Error> {
        let call = Call::new(
            Method::POST,
            format!("/1/indexes/{}/batch", segment(index)),
            Route::Admin,
            action,
        )
        .json(json!({ "requests": requests }));
        self.api.send(call).await?;

        Ok(())
    }

    async fn find(&self, index: &Index, search: &Search) -> Result<Hits, Error> {
        if !matches!(search.ranking, Ranking::Text) {
            return Err(Error::Unsupported(format!(
                "the Algolia engine runs text searches, and the search of `{}` is semantic or hybrid; Algolia's \
                 NeuralSearch, which your Algolia plan may include, is turned on for an index in the dashboard and \
                 then serves its text searches, so search with text alone",
                index.model
            )));
        }
        if !search.terms.trim().is_empty() && !index.fields.iter().any(|field| field.text.is_some())
        {
            return Err(Error::Unsupported(format!(
                "Algolia matches the terms of a search of `{}` against its text fields, and it has none; mark a \
                 `String` field with `#[search]`, or search with blank terms",
                index.model
            )));
        }
        let conditions: Vec<(&str, Operator, &Json)> = search
            .filters
            .iter()
            .map(|filter| (filter.field.as_str(), filter.operator, &filter.value))
            .collect();
        let filters = match filters(index, &conditions)? {
            Filters::Nothing => return Ok(Hits::new(Vec::new(), 0)),
            Filters::All => None,
            Filters::Expression(expression) => Some(expression),
        };
        let target = target(index, &search.sort)?;

        let (offset, limit) = (search.offset, search.limit.unwrap_or(DEFAULT_LIMIT));
        let mut keys = Vec::new();
        let mut total = 0;
        let mut first: Option<Json> = None;
        for (window, wanted) in windows(offset, limit) {
            let mut body = Map::new();
            body.insert("query".into(), json!(search.terms));
            if let Some(filters) = &filters {
                body.insert("filters".into(), json!(filters));
            }
            body.extend(window);
            body.insert("attributesToRetrieve".into(), json!(["objectID"]));
            body.insert("attributesToHighlight".into(), json!([]));
            body.extend(search.options.clone());

            let call = Call::new(
                Method::POST,
                format!("/1/indexes/{}/query", segment(&target)),
                Route::Search,
                format!("search index `{target}`"),
            )
            .json(Json::Object(body));
            let raw = match self.api.send(call).await? {
                Reply::Found(raw) => raw,
                Reply::Missing => return self.missing(index, &target, &search.sort).await,
            };
            let hits: Vec<Json> = raw["hits"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|hit| hit["objectID"].clone())
                .collect();
            total = raw["nbHits"].as_u64().unwrap_or_default();
            let short = (hits.len() as u64) < wanted;
            keys.extend(hits);
            first.get_or_insert(raw);
            if short {
                break;
            }
        }

        Ok(Hits::new(keys, total).raw(first.unwrap_or_default()))
    }

    /// What a search of `target`, which doesn't exist, finds: nothing when the model's index
    /// doesn't exist either, as before the first import. A missing replica of an index that
    /// exists means `search:index` hasn't made it.
    async fn missing(&self, index: &Index, target: &str, sort: &[Sort]) -> Result<Hits, Error> {
        let none = Hits::new(Vec::new(), 0);
        let [sort] = sort else {
            return Ok(none);
        };
        if sync::settings(&self.api, &index.name).await?.is_none() {
            return Ok(none);
        }

        Err(Error::MissingReplica {
            index: index.name.clone(),
            replica: target.to_owned(),
            field: sort.field.clone(),
        })
    }
}

impl Engine for AlgoliaEngine {
    async fn upsert(&self, index: &Index, documents: &[Document]) -> laravel::Result<()> {
        if documents.is_empty() {
            return Ok(());
        }
        let nullable = nullable(index);
        let records = documents
            .iter()
            .map(|document| record(index, &nullable, &document.key, &document.fields))
            .collect();
        for batch in batches(records, self.api.config.batch_size) {
            let count = batch.len();
            let requests = batch
                .into_iter()
                .map(|body| json!({ "action": "updateObject", "body": body }))
                .collect();
            let action = format!(
                "save {count} record{} into index `{}`",
                plural(count),
                index.name
            );
            self.batch(&index.name, requests, action).await?;
        }

        Ok(())
    }

    async fn delete(&self, index: &Index, keys: &[Json]) -> laravel::Result<()> {
        let requests: Vec<Json> = keys
            .iter()
            .map(|key| json!({ "action": "deleteObject", "body": { "objectID": crate::records::object_id(key) } }))
            .collect();
        for batch in batches(requests, self.api.config.batch_size) {
            let count = batch.len();
            let action = format!(
                "delete {count} record{} from index `{}`",
                plural(count),
                index.name
            );
            self.batch(&index.name, batch, action).await?;
        }

        Ok(())
    }

    async fn search(&self, index: &Index, search: &Search) -> laravel::Result<Hits> {
        Ok(self.find(index, search).await?)
    }

    async fn flush(&self, index: &Index) -> laravel::Result<()> {
        // Clearing an index clears its replicas too.
        let call = Call::new(
            Method::POST,
            format!("/1/indexes/{}/clear", segment(&index.name)),
            Route::Admin,
            format!("clear index `{}`", index.name),
        );
        self.api.send(call).await?;

        Ok(())
    }

    async fn sync_index(&self, index: &Index) -> laravel::Result<()> {
        sync::sync_index(&self.api, index).await?;

        Ok(())
    }

    async fn delete_index(&self, name: &str) -> laravel::Result<bool> {
        Ok(sync::delete_index(&self.api, name).await?)
    }
}

/// The index that answers a search ordered by `sort`: the model's own index without an order,
/// and the replica sorted by the field with one.
fn target(index: &Index, sort: &[Sort]) -> Result<String, Error> {
    match sort {
        [] => Ok(index.name.clone()),
        [sort] if sortable(index).contains(&sort.field.as_str()) => {
            Ok(replica_name(&index.name, &sort.field, sort.descending))
        }
        [sort] => Err(Error::Unsupported(format!(
            "Algolia orders a search through a replica index, which `search:index` creates for each field marked \
             `#[search(sortable)]`, and `{field}` isn't marked; add `#[search(sortable)]` to `{model}`'s `{field}` \
             field and run `search:index`",
            field = sort.field,
            model = index.model,
        ))),
        _ => Err(Error::Unsupported(format!(
            "Algolia orders a search through a replica index sorted by one field, and the search of `{}` orders by \
             {} fields; order it by one",
            index.model,
            sort.len()
        ))),
    }
}

/// The requests that fetch `limit` results after `offset`, each with its pagination parameters
/// and the number of hits it asks for. A window that starts at a multiple of its size is a page,
/// and any other an offset and a length. Algolia returns at most 1,000 hits a request, so a
/// longer window takes several.
fn windows(offset: u64, limit: u64) -> Vec<(Map<String, Json>, u64)> {
    let page = |start: u64, size: u64| {
        let mut window = Map::new();
        if size > 0 && start.is_multiple_of(size) {
            window.insert("page".into(), json!(start / size));
            window.insert("hitsPerPage".into(), json!(size));
        } else {
            window.insert("offset".into(), json!(start));
            window.insert("length".into(), json!(size));
        }
        (window, size)
    };
    if limit == 0 {
        return vec![page(offset, 0)];
    }

    let end = offset.saturating_add(limit);
    let mut windows = Vec::new();
    let mut start = offset;
    while start < end {
        let size = (end - start).min(MAX_HITS);
        windows.push(page(start, size));
        start += size;
    }
    windows
}

const fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

#[cfg(test)]
mod tests {
    use laravel::search::{Field, Kind, Text};

    use super::*;

    static FIELDS: [Field; 2] = [
        Field {
            name: "title",
            kind: Kind::Text,
            optional: false,
            text: Some(Text::Contains),
            weight: 1,
            filter: false,
            sort: false,
        },
        Field {
            name: "views",
            kind: Kind::Integer,
            optional: false,
            text: None,
            weight: 1,
            filter: true,
            sort: true,
        },
    ];

    fn posts() -> Index {
        Index {
            name: "posts".into(),
            model: "Post",
            key: "id",
            key_kind: Kind::Integer,
            fields: &FIELDS,
            dimensions: None,
        }
    }

    fn sort(field: &str, descending: bool) -> Sort {
        Sort {
            field: field.into(),
            descending,
        }
    }

    #[test]
    fn an_order_is_a_replica() {
        assert_eq!(target(&posts(), &[]).unwrap(), "posts");
        assert_eq!(
            target(&posts(), &[sort("views", true)]).unwrap(),
            "posts_views_desc"
        );
        assert_eq!(
            target(&posts(), &[sort("views", false)]).unwrap(),
            "posts_views_asc"
        );
    }

    #[test]
    fn an_unmarked_key_or_two_orders_have_no_replica() {
        let unmarked = target(&posts(), &[sort("id", true)]).unwrap_err();
        assert!(
            unmarked
                .to_string()
                .contains("add `#[search(sortable)]` to `Post`'s `id`"),
            "{unmarked}"
        );

        let two = target(&posts(), &[sort("views", true), sort("id", true)]).unwrap_err();
        assert!(two.to_string().contains("orders by 2 fields"), "{two}");
    }

    fn summary(windows: Vec<(Map<String, Json>, u64)>) -> Vec<String> {
        windows
            .into_iter()
            .map(|(window, size)| format!("{} {size}", Json::Object(window)))
            .collect()
    }

    #[test]
    fn a_window_is_a_page_when_it_can_be() {
        assert_eq!(
            summary(windows(0, 15)),
            [r#"{"page":0,"hitsPerPage":15} 15"#]
        );
        assert_eq!(
            summary(windows(30, 15)),
            [r#"{"page":2,"hitsPerPage":15} 15"#]
        );
        assert_eq!(
            summary(windows(0, 1000)),
            [r#"{"page":0,"hitsPerPage":1000} 1000"#]
        );
    }

    #[test]
    fn other_windows_use_an_offset_and_a_length() {
        assert_eq!(summary(windows(5, 10)), [r#"{"offset":5,"length":10} 10"#]);
        assert_eq!(summary(windows(7, 0)), [r#"{"offset":7,"length":0} 0"#]);
    }

    #[test]
    fn long_windows_take_several_requests() {
        assert_eq!(
            summary(windows(0, 2500)),
            [
                r#"{"page":0,"hitsPerPage":1000} 1000"#,
                r#"{"page":1,"hitsPerPage":1000} 1000"#,
                r#"{"page":4,"hitsPerPage":500} 500"#,
            ]
        );
        assert_eq!(
            summary(windows(10, 1500)),
            [
                r#"{"offset":10,"length":1000} 1000"#,
                r#"{"offset":1010,"length":500} 500"#,
            ]
        );
    }
}
