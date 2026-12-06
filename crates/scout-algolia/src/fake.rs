//! An Algolia that lives in memory, for tests.
//!
//! While an [`AlgoliaFake`] is active, the engine's requests go to it instead of Algolia, so a
//! test can index and search its models without a network or credentials. The fake answers the
//! requests the engine sends as Algolia's API describes them, and keeps what it receives for
//! assertions. It doesn't go through the HTTP client, so a test's own `http::client::fake()`
//! is unaffected.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use laravel::search::{Index, Searchable};
use serde::Serialize;
use serde_json::{Map, Value as Json, json};

use crate::api::Call;
use crate::records::object_id;

/// Start answering the engine's requests from memory, for the rest of the test.
///
/// The fake starts empty. Run `search:index` in the test, as you would on a deploy, when the
/// test filters, orders or facets, because Algolia needs the settings for them and so does the
/// fake. Keep the handle while the test runs: dropping it ends the fake.
///
/// ```no_run
/// # use laravel::model::{create, model};
/// # use laravel::search::Searchable;
/// # #[model(searchable)]
/// # pub struct Post { pub id: i64, #[search] pub title: String }
/// # impl Searchable for Post {}
/// use laravel::testing::prelude::*;
///
/// # async fn example(app: Application) -> laravel::Result<()> {
/// let algolia = laravel_scout_algolia::fake();
/// app.command("search:index").await.assert_successful();
///
/// let post = create!(Post { title: "Rust tips" }).await?;
///
/// algolia.assert_indexed::<Post>(&post.id);
/// assert_eq!(Post::search("rust").keys().await?, [post.id]);
/// # Ok(()) }
/// ```
///
/// # Panics
///
/// Panics outside an application, or when [`AlgoliaServiceProvider`](crate::AlgoliaServiceProvider)
/// isn't registered.
#[must_use = "bind the fake to a name, as in `let algolia = laravel_scout_algolia::fake();`, because dropping it ends the fake"]
pub fn fake() -> AlgoliaFake {
    let config = laravel::config();
    let fakes = config
        .get::<Fakes>()
        .expect("`laravel_scout_algolia::fake()` needs `AlgoliaServiceProvider` in the application's providers")
        .clone();
    let state = Arc::new(Mutex::new(State::default()));
    lock(&fakes.0).push(state.clone());

    AlgoliaFake { state, fakes }
}

/// The application's active fakes, newest last. The service provider keeps them in the
/// configuration, which every context of the application shares.
#[derive(Clone, Default)]
pub(crate) struct Fakes(Arc<Mutex<Vec<Arc<Mutex<State>>>>>);

impl Fakes {
    /// The newest fake of the current application.
    pub(crate) fn active() -> Option<Answerer> {
        laravel::context::Context::current()?;
        let config = laravel::config();
        let fakes = config.get::<Self>()?;
        let active = lock(&fakes.0).last().cloned();

        active.map(Answerer)
    }
}

/// An active fake, as the engine sees it.
pub(crate) struct Answerer(Arc<Mutex<State>>);

impl Answerer {
    /// Answer `call` with a status and a JSON body.
    pub(crate) fn answer(&self, call: &Call) -> (u16, Json) {
        lock(&self.0).answer(call)
    }
}

/// An active fake Algolia, which [`fake()`] returns.
///
/// Index names are the names the engine uses, with `SEARCH_PREFIX` in front. The methods that
/// take a model work out its index name themselves.
pub struct AlgoliaFake {
    state: Arc<Mutex<State>>,
    fakes: Fakes,
}

impl fmt::Debug for AlgoliaFake {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AlgoliaFake")
            .field("indexes", &self.index_names())
            .finish_non_exhaustive()
    }
}

impl Drop for AlgoliaFake {
    fn drop(&mut self) {
        lock(&self.fakes.0).retain(|state| !Arc::ptr_eq(state, &self.state));
    }
}

/// A request the fake answered.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FakeRequest {
    /// The HTTP method, such as `PUT`.
    pub method: String,
    /// The path, such as `/1/indexes/posts/settings`.
    pub path: String,
    /// The JSON body, or `null` without one.
    pub body: Json,
}

/// A search the fake answered: the index it asked and its parameters.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FakeSearch {
    /// The index or replica searched.
    pub index: String,
    /// The search parameters, as Algolia received them.
    pub params: Map<String, Json>,
}

impl FakeSearch {
    /// The search's terms.
    #[must_use]
    pub fn query(&self) -> &str {
        self.params
            .get("query")
            .and_then(Json::as_str)
            .unwrap_or_default()
    }

    /// The search's filter expression, when it has one.
    #[must_use]
    pub fn filters(&self) -> Option<&str> {
        self.params.get("filters").and_then(Json::as_str)
    }
}

impl AlgoliaFake {
    /// The records of model `M`'s index, in the order they were first saved.
    #[must_use]
    pub fn records<M: Searchable>(&self) -> Vec<Json> {
        self.records_in(&Index::of::<M>().name)
    }

    /// The record of model `M` with the key `key`.
    #[must_use]
    pub fn record<M: Searchable>(&self, key: &M::Key) -> Option<Json> {
        let object_id = object_id(&serde_json::to_value(key).unwrap_or_default());
        self.records::<M>()
            .into_iter()
            .find(|record| record["objectID"] == object_id.as_str())
    }

    /// The records of the index named `index`, in the order they were first saved. A replica
    /// has its index's records.
    #[must_use]
    pub fn records_in(&self, index: &str) -> Vec<Json> {
        let state = lock(&self.state);
        state
            .records_of(index)
            .map(<[Json]>::to_vec)
            .unwrap_or_default()
    }

    /// The settings of model `M`'s index, or `None` when it doesn't exist.
    #[must_use]
    pub fn settings<M: Searchable>(&self) -> Option<Map<String, Json>> {
        self.settings_of(&Index::of::<M>().name)
    }

    /// The settings of the index named `index`, or `None` when it doesn't exist.
    #[must_use]
    pub fn settings_of(&self, index: &str) -> Option<Map<String, Json>> {
        lock(&self.state)
            .indexes
            .get(index)
            .map(|index| index.settings.clone())
    }

    /// The names of the indexes that exist, replicas included, in alphabetical order.
    #[must_use]
    pub fn index_names(&self) -> Vec<String> {
        lock(&self.state).indexes.keys().cloned().collect()
    }

    /// The searches the fake answered, in order.
    #[must_use]
    pub fn searches(&self) -> Vec<FakeSearch> {
        lock(&self.state).searches.clone()
    }

    /// Every request the fake answered, in order.
    #[must_use]
    pub fn requests(&self) -> Vec<FakeRequest> {
        lock(&self.state).requests.clone()
    }

    /// Change the settings of model `M`'s index as someone would in Algolia's dashboard. A
    /// `null` value removes a setting.
    pub fn edit_settings<M: Searchable>(&self, changes: Json) {
        let name = Index::of::<M>().name;
        let mut state = lock(&self.state);
        let index = state.indexes.entry(name).or_default();
        for (key, value) in changes.as_object().into_iter().flatten() {
            if value.is_null() {
                index.settings.remove(key);
            } else {
                index.settings.insert(key.clone(), value.clone());
            }
        }
    }

    /// Answer every request with `status` from now on, as an Algolia that's down would, until
    /// [`recover`](Self::recover).
    pub fn fail_with(&self, status: u16) {
        lock(&self.state).failure = Some(status);
    }

    /// Answer requests again after [`fail_with`](Self::fail_with).
    pub fn recover(&self) {
        lock(&self.state).failure = None;
    }

    /// Passes when model `M`'s index holds a record with the key `key`.
    ///
    /// # Panics
    ///
    /// Panics when it doesn't, listing the keys the index holds.
    #[track_caller]
    pub fn assert_indexed<M: Searchable>(&self, key: &M::Key) {
        if self.record::<M>(key).is_none() {
            panic!(
                "expected index `{}` to hold the record of `{}` {}, but it holds {}",
                Index::of::<M>().name,
                M::META.name,
                serde_json::to_value(key).unwrap_or_default(),
                self.object_ids::<M>()
            );
        }
    }

    /// Passes when model `M`'s index holds no record with the key `key`.
    ///
    /// # Panics
    ///
    /// Panics when it does.
    #[track_caller]
    pub fn assert_not_indexed<M: Searchable>(&self, key: &M::Key) {
        if let Some(record) = self.record::<M>(key) {
            panic!(
                "expected index `{}` not to hold the record of `{}` {}, but it holds {record}",
                Index::of::<M>().name,
                M::META.name,
                serde_json::to_value(key).unwrap_or_default(),
            );
        }
    }

    /// Passes when a search the fake answered matches `predicate`.
    ///
    /// # Panics
    ///
    /// Panics when none does, listing the searches.
    #[track_caller]
    pub fn assert_searched(&self, predicate: impl Fn(&FakeSearch) -> bool) {
        let searches = self.searches();
        if !searches.iter().any(predicate) {
            panic!(
                "expected a matching Algolia search, but the searches were {}",
                serde_json::to_string_pretty(&searches).unwrap_or_default()
            );
        }
    }

    fn object_ids<M: Searchable>(&self) -> String {
        let ids: Vec<String> = self
            .records::<M>()
            .iter()
            .map(|record| record["objectID"].to_string())
            .collect();
        if ids.is_empty() {
            "no records".to_owned()
        } else {
            ids.join(", ")
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a fake holds.
#[derive(Default)]
pub(crate) struct State {
    indexes: BTreeMap<String, FakeIndex>,
    searches: Vec<FakeSearch>,
    requests: Vec<FakeRequest>,
    tasks: u64,
    failure: Option<u16>,
}

#[derive(Debug, Clone, Default)]
struct FakeIndex {
    records: Vec<Json>,
    settings: Map<String, Json>,
}

impl FakeIndex {
    fn primary(&self) -> Option<&str> {
        self.settings.get("primary").and_then(Json::as_str)
    }
}

/// An error answer, as Algolia words them.
fn error(status: u16, message: impl Into<String>) -> (u16, Json) {
    (
        status,
        json!({ "message": message.into(), "status": status }),
    )
}

impl State {
    fn answer(&mut self, call: &Call) -> (u16, Json) {
        self.requests.push(FakeRequest {
            method: call.method.as_str().to_owned(),
            path: call.path.clone(),
            body: call.body.clone().unwrap_or_default(),
        });
        if let Some(status) = self.failure {
            return error(status, "The Algolia fake was told to fail");
        }
        let path: Vec<String> = call
            .path
            .trim_start_matches('/')
            .split('/')
            .map(|part| {
                percent_encoding::percent_decode_str(part)
                    .decode_utf8_lossy()
                    .into_owned()
            })
            .collect();
        let parts: Vec<&str> = path.iter().map(String::as_str).collect();
        let body = call.body.clone().unwrap_or_default();
        let method = call.method.as_str();

        match (method, parts.as_slice()) {
            ("POST", ["1", "indexes", name, "batch"]) => self.batch(name, &body),
            ("POST", ["1", "indexes", name, "query"]) => self.search(name, &body),
            ("POST", ["1", "indexes", name, "clear"]) => self.clear(name),
            ("GET", ["1", "indexes", name, "settings"]) => self.get_settings(name),
            ("PUT", ["1", "indexes", name, "settings"]) => {
                let forward = call
                    .query
                    .iter()
                    .any(|(name, value)| name == "forwardToReplicas" && value == "true");
                self.set_settings(name, &body, forward)
            }
            ("DELETE", ["1", "indexes", name]) => self.delete_index(name),
            ("GET", ["1", "indexes", _, "task", _]) => (200, json!({ "status": "published" })),
            _ => error(
                400,
                format!("The Algolia fake doesn't answer {method} {}", call.path),
            ),
        }
    }

    fn task(&mut self) -> u64 {
        self.tasks += 1;
        self.tasks
    }

    /// The records of `name`: its own, or its primary's for a replica.
    fn records_of(&self, name: &str) -> Option<&[Json]> {
        let index = self.indexes.get(name)?;
        match index.primary() {
            Some(primary) => self
                .indexes
                .get(primary)
                .map(|primary| primary.records.as_slice()),
            None => Some(&index.records),
        }
    }

    fn batch(&mut self, name: &str, body: &Json) -> (u16, Json) {
        let Some(requests) = body["requests"].as_array() else {
            return error(400, "`requests` must be an array");
        };
        if self
            .indexes
            .get(name)
            .is_some_and(|index| index.primary().is_some())
        {
            return error(
                400,
                format!("Index {name} is a replica: write to its primary index"),
            );
        }
        let mut object_ids = Vec::new();
        for request in requests {
            let record = request["body"].clone();
            let id = record["objectID"].as_str().map(str::to_owned);
            match request["action"].as_str() {
                Some("delete") => {
                    self.indexes.remove(name);
                    continue;
                }
                Some("clear") => {
                    self.indexes
                        .entry(name.to_owned())
                        .or_default()
                        .records
                        .clear();
                    continue;
                }
                _ => {}
            }
            let index = self.indexes.entry(name.to_owned()).or_default();
            let position = id.as_ref().and_then(|id| {
                index
                    .records
                    .iter()
                    .position(|record| record["objectID"] == id.as_str())
            });
            match (request["action"].as_str(), id) {
                (Some("addObject"), id) => {
                    let id = id.unwrap_or_else(|| format!("fake-{}", index.records.len() + 1));
                    let mut record = record;
                    record["objectID"] = json!(id);
                    match position {
                        Some(position) => index.records[position] = record,
                        None => index.records.push(record),
                    }
                    object_ids.push(id);
                }
                (Some("updateObject"), Some(id)) => {
                    match position {
                        Some(position) => index.records[position] = record,
                        None => index.records.push(record),
                    }
                    object_ids.push(id);
                }
                (
                    Some(action @ ("partialUpdateObject" | "partialUpdateObjectNoCreate")),
                    Some(id),
                ) => {
                    match position {
                        Some(position) => {
                            if let (Some(existing), Some(changes)) =
                                (index.records[position].as_object_mut(), record.as_object())
                            {
                                existing.extend(changes.clone());
                            }
                        }
                        None if action == "partialUpdateObject" => index.records.push(record),
                        None => {}
                    }
                    object_ids.push(id);
                }
                (Some("deleteObject"), Some(id)) => {
                    if let Some(position) = position {
                        index.records.remove(position);
                    }
                    object_ids.push(id);
                }
                (
                    Some(
                        "updateObject"
                        | "partialUpdateObject"
                        | "partialUpdateObjectNoCreate"
                        | "deleteObject",
                    ),
                    None,
                ) => {
                    return error(400, "objectID is required for this action");
                }
                (action, _) => return error(400, format!("Unknown batch action {action:?}")),
            }
        }

        (
            200,
            json!({ "taskID": self.task(), "objectIDs": object_ids }),
        )
    }

    fn clear(&mut self, name: &str) -> (u16, Json) {
        match self.indexes.get_mut(name) {
            Some(index) if index.primary().is_none() => {
                index.records.clear();
                (
                    200,
                    json!({ "taskID": self.task(), "updatedAt": "2026-01-01T00:00:00.000Z" }),
                )
            }
            Some(_) => error(
                400,
                format!("Index {name} is a replica: clear its primary index"),
            ),
            None => error(404, "Index does not exist"),
        }
    }

    fn get_settings(&self, name: &str) -> (u16, Json) {
        match self.indexes.get(name) {
            Some(index) => (200, Json::Object(index.settings.clone())),
            None => error(404, "Index does not exist"),
        }
    }

    fn set_settings(&mut self, name: &str, body: &Json, forward: bool) -> (u16, Json) {
        let Some(changes) = body.as_object() else {
            return error(400, "The settings must be a JSON object");
        };
        let before = self
            .indexes
            .entry(name.to_owned())
            .or_default()
            .settings
            .clone();
        let old_replicas = replica_names(before.get("replicas"));
        for (key, value) in changes {
            let index = self.indexes.get_mut(name).expect("created above");
            if value.is_null() {
                index.settings.remove(key);
            } else {
                index.settings.insert(key.clone(), value.clone());
            }
        }

        if changes.contains_key("replicas") {
            let new_replicas = replica_names(changes.get("replicas"));
            for replica in old_replicas
                .iter()
                .filter(|replica| !new_replicas.contains(replica))
            {
                // An unlinked replica becomes an index of its own, with a copy of the records.
                let records = self
                    .records_of(replica)
                    .map(<[Json]>::to_vec)
                    .unwrap_or_default();
                if let Some(index) = self.indexes.get_mut(replica) {
                    index.settings.remove("primary");
                    index.records = records;
                }
            }
            let shared = self.indexes[name].settings.clone();
            for replica in new_replicas
                .iter()
                .filter(|replica| !old_replicas.contains(replica))
            {
                let index = self.indexes.entry(replica.clone()).or_default();
                index.records.clear();
                for (key, value) in &shared {
                    if !matches!(key.as_str(), "replicas" | "userData") {
                        index.settings.insert(key.clone(), value.clone());
                    }
                }
                index.settings.insert("primary".into(), json!(name));
            }
        }
        if forward {
            for replica in replica_names(self.indexes[name].settings.get("replicas")) {
                if let Some(index) = self.indexes.get_mut(&replica) {
                    for (key, value) in changes {
                        if matches!(key.as_str(), "replicas" | "userData") {
                            continue;
                        }
                        if value.is_null() {
                            index.settings.remove(key);
                        } else {
                            index.settings.insert(key.clone(), value.clone());
                        }
                    }
                }
            }
        }

        (
            200,
            json!({ "taskID": self.task(), "updatedAt": "2026-01-01T00:00:00.000Z" }),
        )
    }

    fn delete_index(&mut self, name: &str) -> (u16, Json) {
        if let Some(index) = self.indexes.get(name) {
            if index
                .primary()
                .is_some_and(|primary| self.indexes.contains_key(primary))
            {
                return error(
                    400,
                    format!(
                        "Index {name} is a replica: unlink it from its primary index before deleting it"
                    ),
                );
            }
            // The replicas of a deleted index become indexes of their own.
            let records = index.records.clone();
            for replica in replica_names(index.settings.get("replicas")) {
                if let Some(replica) = self.indexes.get_mut(&replica) {
                    replica.settings.remove("primary");
                    replica.records = records.clone();
                }
            }
            self.indexes.remove(name);
        }

        (
            200,
            json!({ "taskID": self.task(), "deletedAt": "2026-01-01T00:00:00.000Z" }),
        )
    }

    fn search(&mut self, name: &str, params: &Json) -> (u16, Json) {
        let params = params.as_object().cloned().unwrap_or_default();
        self.searches.push(FakeSearch {
            index: name.to_owned(),
            params: params.clone(),
        });
        let Some(index) = self.indexes.get(name) else {
            return error(404, "Index does not exist");
        };
        let records = self.records_of(name).unwrap_or_default();
        // A virtual replica searches with its index's settings, apart from its own ranking.
        let mut settings = index.settings.clone();
        if let Some(primary) = index
            .primary()
            .and_then(|primary| self.indexes.get(primary))
        {
            for (key, value) in &primary.settings {
                if !matches!(key.as_str(), "replicas" | "userData") {
                    settings.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
        }

        let query = params
            .get("query")
            .and_then(Json::as_str)
            .unwrap_or_default();
        let filter = match params
            .get("filters")
            .and_then(Json::as_str)
            .filter(|text| !text.trim().is_empty())
        {
            Some(text) => match filter::parse(text) {
                Ok(expression) => Some(expression),
                Err(message) => return error(400, format!("filters: {message}")),
            },
            None => None,
        };
        let faceted = faceted(&settings);
        let searchable = searchable(&settings);

        let mut matched: Vec<(usize, usize, &Json)> = records
            .iter()
            .enumerate()
            .filter(|(_, record)| {
                filter
                    .as_ref()
                    .is_none_or(|filter| filter.matches(record, &faceted))
            })
            .filter_map(|(position, record)| {
                relevance(record, query, searchable.as_deref()).map(|rank| (rank, position, record))
            })
            .collect();
        let sorts = sorts(settings.get("ranking"));
        let custom = sorts_all(settings.get("customRanking"));
        matched.sort_by(|left, right| {
            compare(&sorts, left.2, right.2)
                .then(left.0.cmp(&right.0))
                .then(compare(&custom, left.2, right.2))
                .then(left.1.cmp(&right.1))
        });

        let total = matched.len();
        let limit = settings
            .get("paginationLimitedTo")
            .and_then(Json::as_u64)
            .unwrap_or(1000);
        let reachable = total.min(usize::try_from(limit).unwrap_or(usize::MAX));
        let number = |name: &str| params.get(name).and_then(Json::as_u64);
        let hits_per_page = number("hitsPerPage").unwrap_or(20).max(1);
        let (start, end, page) = match (number("offset"), number("length")) {
            (Some(offset), length) => {
                let length = length.unwrap_or(hits_per_page);
                (offset, offset + length, None)
            }
            _ => {
                let page = number("page").unwrap_or(0);
                (page * hits_per_page, (page + 1) * hits_per_page, Some(page))
            }
        };
        let window = |bound: u64| usize::try_from(bound).unwrap_or(usize::MAX).min(reachable);
        let retrieve = params
            .get("attributesToRetrieve")
            .and_then(Json::as_array)
            .cloned();
        let hits: Vec<Json> = matched[window(start).min(window(end))..window(end)]
            .iter()
            .map(|(_, _, record)| retrieved(record, retrieve.as_deref()))
            .collect();

        let mut answer = json!({
            "hits": hits,
            "nbHits": total,
            "hitsPerPage": hits_per_page,
            "nbPages": reachable.div_ceil(usize::try_from(hits_per_page).unwrap_or(1)),
            "exhaustiveNbHits": true,
            "query": query,
            "params": "",
            "processingTimeMS": 1,
        });
        if let Some(page) = page {
            answer["page"] = json!(page);
        }
        if let Some(facets) = params.get("facets").and_then(Json::as_array) {
            answer["facets"] = facet_counts(
                facets,
                &faceted,
                matched.iter().map(|(_, _, record)| *record),
            );
        }

        (200, answer)
    }
}

/// The index names in a `replicas` setting, without `virtual(..)`.
fn replica_names(replicas: Option<&Json>) -> Vec<String> {
    replicas
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(|entry| crate::plan::entry_name(entry).to_owned())
        .collect()
}

/// The attributes in `attributesForFaceting`, without their modifiers. `_tags` is always one.
fn faceted(settings: &Map<String, Json>) -> Vec<String> {
    let mut attributes: Vec<String> = settings
        .get("attributesForFaceting")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(|entry| strip(entry).to_owned())
        .collect();
    attributes.push("_tags".into());
    attributes
}

/// The searchable attributes, most important first, or `None` when every attribute is.
fn searchable(settings: &Map<String, Json>) -> Option<Vec<Vec<String>>> {
    let entries = settings.get("searchableAttributes")?.as_array()?;
    if entries.is_empty() {
        return None;
    }

    Some(
        entries
            .iter()
            .filter_map(Json::as_str)
            .map(|entry| {
                entry
                    .split(',')
                    .map(|name| strip(name.trim()).to_owned())
                    .collect()
            })
            .collect(),
    )
}

/// An attribute without its modifiers, such as `body` for `unordered(body)`.
fn strip(entry: &str) -> &str {
    let mut attribute = entry.trim();
    while let (Some(open), true) = (attribute.find('('), attribute.ends_with(')')) {
        attribute = &attribute[open + 1..attribute.len() - 1];
    }
    attribute
}

/// The words of `text`, in lowercase.
fn words(text: &str) -> Vec<String> {
    text.split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// How well `record` matches `query`: the position of the most important searchable attribute
/// that matches, or `None` when it doesn't match. Every word must match a word of the record,
/// and the last one may match its start, as Algolia's default `prefixLast` has it. There's no
/// typo tolerance.
fn relevance(record: &Json, query: &str, searchable: Option<&[Vec<String>]>) -> Option<usize> {
    let terms = words(query);
    if terms.is_empty() {
        return Some(0);
    }
    let prefix_last = !query.ends_with(char::is_whitespace);
    let levels: Vec<Vec<String>> = match searchable {
        Some(levels) => levels.to_vec(),
        None => vec![
            record
                .as_object()
                .map(|object| {
                    object
                        .keys()
                        .filter(|key| *key != "objectID")
                        .cloned()
                        .collect()
                })
                .unwrap_or_default(),
        ],
    };
    let level_words: Vec<Vec<String>> = levels
        .iter()
        .map(|attributes| {
            attributes
                .iter()
                .flat_map(|attribute| texts(&record[attribute.as_str()]))
                .flat_map(|text| words(&text))
                .collect()
        })
        .collect();

    let mut best = None;
    for (position, term) in terms.iter().enumerate() {
        let last = position + 1 == terms.len();
        let found = level_words.iter().position(|words| {
            words.iter().any(|word| {
                word == term || (last && prefix_last && word.starts_with(term.as_str()))
            })
        })?;
        best = Some(best.map_or(found, |best: usize| best.min(found)));
    }
    best
}

/// The text values of an attribute: a string, or the strings of an array.
fn texts(value: &Json) -> Vec<String> {
    match value {
        Json::String(text) => vec![text.clone()],
        Json::Array(items) => items.iter().flat_map(texts).collect(),
        _ => Vec::new(),
    }
}

/// The `asc(..)` and `desc(..)` criteria at the start of a `ranking`, which sort ahead of
/// relevance, as on a standard replica.
fn sorts(ranking: Option<&Json>) -> Vec<(String, bool)> {
    ranking
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map_while(sort)
        .collect()
}

/// Every `asc(..)` and `desc(..)` criterion of a `customRanking`.
fn sorts_all(ranking: Option<&Json>) -> Vec<(String, bool)> {
    ranking
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .filter_map(sort)
        .collect()
}

fn sort(criterion: &str) -> Option<(String, bool)> {
    let (descending, rest) = if let Some(rest) = criterion.strip_prefix("desc(") {
        (true, rest)
    } else {
        (false, criterion.strip_prefix("asc(")?)
    };
    Some((rest.strip_suffix(')')?.to_owned(), descending))
}

/// The order of two records by `sorts`. A record without the attribute comes last.
fn compare(sorts: &[(String, bool)], left: &Json, right: &Json) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    for (attribute, descending) in sorts {
        let (left, right) = (&left[attribute.as_str()], &right[attribute.as_str()]);
        let order = match (left.is_null(), right.is_null()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                let order = match (left.as_f64(), right.as_f64()) {
                    (Some(left), Some(right)) => left.total_cmp(&right),
                    _ => left.to_string().cmp(&right.to_string()),
                };
                if *descending { order.reverse() } else { order }
            }
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    Ordering::Equal
}

/// `record` with only the attributes to retrieve, and always its `objectID`.
fn retrieved(record: &Json, attributes: Option<&[Json]>) -> Json {
    let Some(attributes) = attributes else {
        return record.clone();
    };
    if attributes.iter().any(|attribute| attribute == "*") {
        return record.clone();
    }
    let mut hit = Map::new();
    hit.insert("objectID".into(), record["objectID"].clone());
    for attribute in attributes.iter().filter_map(Json::as_str) {
        if let Some(value) = record.get(attribute) {
            hit.insert(attribute.to_owned(), value.clone());
        }
    }
    Json::Object(hit)
}

/// The counts of each value of the asked facets among `records`.
fn facet_counts<'a>(
    asked: &[Json],
    faceted: &[String],
    records: impl Iterator<Item = &'a Json> + Clone,
) -> Json {
    let mut facets = Map::new();
    for facet in asked.iter().filter_map(Json::as_str) {
        let names: Vec<&String> = if facet == "*" {
            faceted.iter().filter(|name| *name != "_tags").collect()
        } else {
            faceted.iter().filter(|name| *name == facet).collect()
        };
        for name in names {
            let mut counts: BTreeMap<String, u64> = BTreeMap::new();
            for record in records.clone() {
                for value in filter::facet_values(&record[name.as_str()]) {
                    *counts.entry(value).or_default() += 1;
                }
            }
            facets.insert(name.clone(), json!(counts));
        }
    }
    Json::Object(facets)
}

/// Algolia's `filters` syntax, as far as the fake understands it: facet, boolean, numeric and
/// range filters, with `AND`, `OR`, `NOT` and parentheses.
mod filter {
    use serde_json::Value as Json;

    #[derive(Debug, Clone, PartialEq)]
    pub(super) enum Expression {
        And(Vec<Self>),
        Or(Vec<Self>),
        Not(Box<Self>),
        Facet(String, String),
        Numeric(String, String, f64),
        Range(String, f64, f64),
    }

    impl Expression {
        pub(super) fn matches(&self, record: &Json, faceted: &[String]) -> bool {
            match self {
                Self::And(all) => all
                    .iter()
                    .all(|expression| expression.matches(record, faceted)),
                Self::Or(any) => any
                    .iter()
                    .any(|expression| expression.matches(record, faceted)),
                Self::Not(expression) => !expression.matches(record, faceted),
                // Algolia filters only the attributes declared for faceting this way.
                Self::Facet(attribute, value) => {
                    faceted.contains(attribute)
                        && facet_values(&record[attribute.as_str()]).contains(value)
                }
                Self::Numeric(attribute, operator, number) => {
                    let numbers = numbers(&record[attribute.as_str()]);
                    match operator.as_str() {
                        "!=" => !numbers.iter().any(|value| (value - number).abs() < 1e-9),
                        _ => numbers.iter().any(|value| match operator.as_str() {
                            "=" => (value - number).abs() < 1e-9,
                            "<" => value < number,
                            "<=" => value <= number,
                            ">" => value > number,
                            ">=" => value >= number,
                            _ => false,
                        }),
                    }
                }
                Self::Range(attribute, low, high) => numbers(&record[attribute.as_str()])
                    .iter()
                    .any(|value| value >= low && value <= high),
            }
        }
    }

    /// An attribute's values as facet values: text, `true` or `false`, or a number's digits.
    pub(super) fn facet_values(value: &Json) -> Vec<String> {
        match value {
            Json::String(text) => vec![text.clone()],
            Json::Bool(value) => vec![value.to_string()],
            Json::Number(number) => vec![number.to_string()],
            Json::Array(items) => items.iter().flat_map(facet_values).collect(),
            _ => Vec::new(),
        }
    }

    fn numbers(value: &Json) -> Vec<f64> {
        match value {
            Json::Number(number) => number.as_f64().into_iter().collect(),
            Json::Array(items) => items.iter().flat_map(numbers).collect(),
            _ => Vec::new(),
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Token {
        Open,
        Close,
        Colon,
        Operator(String),
        Word(String),
        Quoted(String),
    }

    fn tokens(text: &str) -> Result<Vec<Token>, String> {
        let mut tokens = Vec::new();
        let mut characters = text.chars().peekable();
        while let Some(&character) = characters.peek() {
            match character {
                _ if character.is_whitespace() => {
                    characters.next();
                }
                '(' => {
                    characters.next();
                    tokens.push(Token::Open);
                }
                ')' => {
                    characters.next();
                    tokens.push(Token::Close);
                }
                ':' => {
                    characters.next();
                    tokens.push(Token::Colon);
                }
                '<' | '>' | '=' | '!' => {
                    characters.next();
                    let mut operator = character.to_string();
                    if characters.peek() == Some(&'=') {
                        characters.next();
                        operator.push('=');
                    }
                    if operator == "!" {
                        return Err("`!` must be followed by `=`".into());
                    }
                    tokens.push(Token::Operator(operator));
                }
                '\'' | '"' => {
                    characters.next();
                    let mut value = String::new();
                    loop {
                        match characters.next() {
                            Some('\\') => {
                                value.push(characters.next().ok_or("an escape ends the filter")?)
                            }
                            Some(end) if end == character => break,
                            Some(other) => value.push(other),
                            None => return Err("a quote isn't closed".into()),
                        }
                    }
                    tokens.push(Token::Quoted(value));
                }
                _ => {
                    let mut word = String::new();
                    while let Some(&next) = characters.peek() {
                        if next.is_whitespace() || "():<>=!'\"".contains(next) {
                            break;
                        }
                        word.push(next);
                        characters.next();
                    }
                    tokens.push(Token::Word(word));
                }
            }
        }
        Ok(tokens)
    }

    pub(super) fn parse(text: &str) -> Result<Expression, String> {
        let tokens = tokens(text)?;
        let mut position = 0;
        let expression = conjunction(&tokens, &mut position)?;
        if position != tokens.len() {
            return Err(format!("unexpected {:?}", tokens[position]));
        }
        Ok(expression)
    }

    fn keyword(tokens: &[Token], position: usize, word: &str) -> bool {
        matches!(tokens.get(position), Some(Token::Word(found)) if found == word)
    }

    fn conjunction(tokens: &[Token], position: &mut usize) -> Result<Expression, String> {
        let mut all = vec![disjunction(tokens, position)?];
        while keyword(tokens, *position, "AND") {
            *position += 1;
            all.push(disjunction(tokens, position)?);
        }
        Ok(if all.len() == 1 {
            all.remove(0)
        } else {
            Expression::And(all)
        })
    }

    fn disjunction(tokens: &[Token], position: &mut usize) -> Result<Expression, String> {
        let mut any = vec![negation(tokens, position)?];
        while keyword(tokens, *position, "OR") {
            *position += 1;
            any.push(negation(tokens, position)?);
        }
        Ok(if any.len() == 1 {
            any.remove(0)
        } else {
            Expression::Or(any)
        })
    }

    fn negation(tokens: &[Token], position: &mut usize) -> Result<Expression, String> {
        if keyword(tokens, *position, "NOT") {
            *position += 1;
            return Ok(Expression::Not(Box::new(negation(tokens, position)?)));
        }
        if tokens.get(*position) == Some(&Token::Open) {
            *position += 1;
            let inner = conjunction(tokens, position)?;
            if tokens.get(*position) != Some(&Token::Close) {
                return Err("a parenthesis isn't closed".into());
            }
            *position += 1;
            return Ok(inner);
        }
        filter(tokens, position)
    }

    fn value(tokens: &[Token], position: &mut usize) -> Result<String, String> {
        let value = match tokens.get(*position) {
            Some(Token::Word(word)) => word.clone(),
            Some(Token::Quoted(text)) => text.clone(),
            other => return Err(format!("expected a value, found {other:?}")),
        };
        *position += 1;
        Ok(value)
    }

    fn number(text: &str) -> Result<f64, String> {
        text.parse().map_err(|_| format!("`{text}` isn't a number"))
    }

    fn filter(tokens: &[Token], position: &mut usize) -> Result<Expression, String> {
        let attribute = value(tokens, position)?;
        match tokens.get(*position) {
            Some(Token::Colon) => {
                *position += 1;
                let low = value(tokens, position)?;
                if keyword(tokens, *position, "TO") {
                    *position += 1;
                    let high = value(tokens, position)?;
                    return Ok(Expression::Range(attribute, number(&low)?, number(&high)?));
                }
                Ok(Expression::Facet(attribute, low))
            }
            Some(Token::Operator(operator)) => {
                let operator = operator.clone();
                *position += 1;
                let number = number(&value(tokens, position)?)?;
                Ok(Expression::Numeric(attribute, operator, number))
            }
            // A bare value filters `_tags`.
            _ => Ok(Expression::Facet("_tags".into(), attribute)),
        }
    }
}

#[cfg(test)]
mod tests {
    use laravel::http::Method;

    use super::filter::{Expression, parse};
    use super::*;
    use crate::api::Route;

    fn call(method: Method, path: &str, body: Json) -> Call {
        Call::new(method, path.into(), Route::Admin, "test").json(body)
    }

    fn records() -> Vec<Json> {
        vec![
            json!({ "objectID": "1", "id": 1, "title": "Rust tips", "category": "rust", "views": 10, "published": true }),
            json!({ "objectID": "2", "id": 2, "title": "Go tips", "category": "go", "views": 30, "published": true }),
            json!({ "objectID": "3", "id": 3, "title": "Rusty nails", "category": "tools", "views": 20, "published": false }),
        ]
    }

    fn filled() -> State {
        let mut state = State::default();
        let requests: Vec<Json> = records()
            .into_iter()
            .map(|record| json!({ "action": "updateObject", "body": record }))
            .collect();
        assert_eq!(
            state
                .answer(&call(
                    Method::POST,
                    "/1/indexes/posts/batch",
                    json!({ "requests": requests })
                ))
                .0,
            200
        );
        state.answer(&call(
            Method::PUT,
            "/1/indexes/posts/settings",
            json!({
                "searchableAttributes": ["title"],
                "attributesForFaceting": ["category", "published"],
                "replicas": ["posts_views_desc"],
            }),
        ));
        state.answer(&call(
            Method::PUT,
            "/1/indexes/posts_views_desc/settings",
            json!({ "ranking": ["desc(views)", "typo", "words"] }),
        ));
        state
    }

    fn ids(state: &mut State, index: &str, params: Json) -> Vec<String> {
        let (status, answer) = state.answer(&call(
            Method::POST,
            &format!("/1/indexes/{index}/query"),
            params,
        ));
        assert_eq!(status, 200, "{answer}");
        answer["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| hit["objectID"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn words_match_and_the_last_one_as_a_prefix() {
        let mut state = filled();

        assert_eq!(
            ids(&mut state, "posts", json!({ "query": "rust" })),
            ["1", "3"]
        );
        assert_eq!(ids(&mut state, "posts", json!({ "query": "rust " })), ["1"]);
        assert_eq!(
            ids(&mut state, "posts", json!({ "query": "tips go" })),
            ["2"]
        );
        assert_eq!(
            ids(&mut state, "posts", json!({ "query": "" })),
            ["1", "2", "3"]
        );
        // `category` isn't searchable.
        assert!(ids(&mut state, "posts", json!({ "query": "tools" })).is_empty());
    }

    #[test]
    fn filters_need_facets_but_numbers_dont() {
        let mut state = filled();

        assert_eq!(
            ids(
                &mut state,
                "posts",
                json!({ "filters": "published:true AND views >= 20" })
            ),
            ["2"]
        );
        assert_eq!(
            ids(
                &mut state,
                "posts",
                json!({ "filters": "(category:'go' OR category:'tools')" })
            ),
            ["2", "3"]
        );
        assert_eq!(
            ids(
                &mut state,
                "posts",
                json!({ "filters": "NOT category:'go' AND views:10 TO 15" })
            ),
            ["1"]
        );
        // `title` isn't a facet, so it filters nothing in.
        assert!(ids(&mut state, "posts", json!({ "filters": "title:'Go tips'" })).is_empty());
    }

    #[test]
    fn a_replica_sorts_its_indexs_records() {
        let mut state = filled();

        assert_eq!(
            ids(&mut state, "posts_views_desc", json!({})),
            ["2", "3", "1"]
        );
        assert_eq!(
            ids(&mut state, "posts_views_desc", json!({ "query": "rust" })),
            ["3", "1"]
        );
    }

    #[test]
    fn pages_offsets_and_totals() {
        let mut state = filled();
        let (_, answer) = state.answer(&call(
            Method::POST,
            "/1/indexes/posts/query",
            json!({ "page": 1, "hitsPerPage": 2, "attributesToRetrieve": ["objectID"] }),
        ));

        assert_eq!(answer["hits"], json!([{ "objectID": "3" }]));
        assert_eq!(answer["nbHits"], 3);
        assert_eq!(answer["nbPages"], 2);
        assert_eq!(answer["page"], 1);

        assert_eq!(
            ids(&mut state, "posts", json!({ "offset": 1, "length": 1 })),
            ["2"]
        );
    }

    #[test]
    fn facets_are_counted() {
        let mut state = filled();
        let (_, answer) = state.answer(&call(
            Method::POST,
            "/1/indexes/posts/query",
            json!({ "query": "tips", "facets": ["category"] }),
        ));

        assert_eq!(
            answer["facets"],
            json!({ "category": { "go": 1, "rust": 1 } })
        );
    }

    #[test]
    fn a_missing_index_is_a_404_and_writes_to_replicas_are_refused() {
        let mut state = filled();

        assert_eq!(
            state
                .answer(&call(Method::POST, "/1/indexes/nope/query", json!({})))
                .0,
            404
        );
        assert_eq!(
            state
                .answer(&call(
                    Method::POST,
                    "/1/indexes/posts_views_desc/batch",
                    json!({ "requests": [] })
                ))
                .0,
            400
        );
        assert_eq!(
            state
                .answer(&call(
                    Method::DELETE,
                    "/1/indexes/posts_views_desc",
                    Json::Null
                ))
                .0,
            400
        );
    }

    #[test]
    fn unlinking_a_replica_makes_it_an_index_of_its_own() {
        let mut state = filled();
        state.answer(&call(
            Method::PUT,
            "/1/indexes/posts/settings",
            json!({ "replicas": [] }),
        ));

        assert_eq!(state.indexes["posts_views_desc"].primary(), None);
        assert_eq!(state.indexes["posts_views_desc"].records.len(), 3);
        assert_eq!(
            state
                .answer(&call(
                    Method::DELETE,
                    "/1/indexes/posts_views_desc",
                    Json::Null
                ))
                .0,
            200
        );
        assert!(!state.indexes.contains_key("posts_views_desc"));
    }

    #[test]
    fn the_parser_reads_algolias_syntax() {
        assert_eq!(
            parse(r#"a:'it\'s' AND (b = 2 OR b > 3.5) AND NOT c:"x y" AND d:1 TO 5"#).unwrap(),
            Expression::And(vec![
                Expression::Facet("a".into(), "it's".into()),
                Expression::Or(vec![
                    Expression::Numeric("b".into(), "=".into(), 2.0),
                    Expression::Numeric("b".into(), ">".into(), 3.5),
                ]),
                Expression::Not(Box::new(Expression::Facet("c".into(), "x y".into()))),
                Expression::Range("d".into(), 1.0, 5.0),
            ])
        );
        assert!(parse("a:'open").is_err());
        assert!(parse("(a:1").is_err());
        assert!(parse("a > b").is_err());
    }
}
