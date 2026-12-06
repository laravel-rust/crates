//! Secured API keys, which let a browser search a model's index directly, as Scout Extended's
//! `Algolia::searchKey` does.

use std::collections::BTreeMap;
use std::time::Duration;

use base64::Engine as _;
use hmac::{Hmac, KeyInit, Mac};
use laravel::search::{Index, Searchable};
use laravel::time::ExactDuration;
use percent_encoding::utf8_percent_encode;
use serde::Serialize;
use serde_json::Value as Json;
use sha2::Sha256;

use crate::plan::{replica_name, sortable};
use crate::{AlgoliaConfig, Error};

/// How long a search key is valid without [`SearchKeyBuilder::valid_for`]: 25 hours, as in Scout
/// Extended.
pub const DEFAULT_LIFETIME: Duration = Duration::from_secs(25 * 60 * 60);

/// What a browser needs to search a model's index with Algolia's JavaScript libraries, such as
/// InstantSearch. It serializes with Algolia's names: `appId`, `apiKey`, `indexName` and
/// `validUntil`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchKey {
    /// The application ID.
    pub app_id: String,
    /// The secured API key.
    pub api_key: String,
    /// The model's index, with the search prefix. The key also searches its replicas.
    pub index_name: String,
    /// When the key stops working, in seconds since the Unix epoch.
    pub valid_until: i64,
}

/// A secured key for model `M`'s index and its replicas, valid for 25 hours.
///
/// The key is made from `ALGOLIA_SEARCH_KEY` without asking Algolia, so it's cheap to make for
/// each page. Hand it to the browser, which searches Algolia with it directly:
///
/// ```no_run
/// # use laravel::model::model;
/// # use laravel::search::Searchable;
/// # #[model(searchable)]
/// # pub struct Post { pub id: i64, #[search] pub title: String }
/// # impl Searchable for Post {}
/// use laravel::http::Json;
/// use laravel_scout_algolia::SearchKey;
///
/// pub async fn search_key() -> laravel::Result<Json<SearchKey>> {
///     Ok(Json(laravel_scout_algolia::search_key::<Post>()?))
/// }
/// ```
///
/// # Errors
///
/// Returns an error when `ALGOLIA_APP_ID` or `ALGOLIA_SEARCH_KEY` isn't set, or the service
/// provider isn't registered.
pub fn search_key<M: Searchable>() -> Result<SearchKey, Error> {
    SearchKey::builder::<M>().generate()
}

impl SearchKey {
    /// Start a secured key for model `M`'s index with restrictions of your own, such as the
    /// records one user may see:
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # use laravel::search::Searchable;
    /// # #[model(searchable)]
    /// # pub struct Post { pub id: i64, #[search] pub title: String, #[search(filterable)] pub team_id: i64 }
    /// # impl Searchable for Post {}
    /// use laravel::time::ToSpan;
    /// use laravel_scout_algolia::SearchKey;
    ///
    /// # fn example(team_id: i64, user_id: i64) -> Result<(), laravel_scout_algolia::Error> {
    /// let key = SearchKey::builder::<Post>()
    ///     .filters(format!("team_id = {team_id}"))
    ///     .user_token(user_id.to_string())
    ///     .valid_for(1.hour())
    ///     .generate()?;
    /// # Ok(()) }
    /// ```
    pub fn builder<M: Searchable>() -> SearchKeyBuilder {
        SearchKeyBuilder {
            index: Index::of::<M>,
            lifetime: DEFAULT_LIFETIME,
            restrictions: BTreeMap::new(),
        }
    }
}

/// The restrictions of a secured key, which [`SearchKey::builder`] starts.
#[derive(Debug, Clone)]
#[must_use]
pub struct SearchKeyBuilder {
    index: fn() -> Index,
    lifetime: Duration,
    restrictions: BTreeMap<String, Json>,
}

impl SearchKeyBuilder {
    /// Filters every search with the key must pass, in Algolia's syntax, such as
    /// `team_id = 4`. They're joined with a search's own filters by `AND`.
    pub fn filters(self, filters: impl Into<String>) -> Self {
        self.restrict("filters", filters.into())
    }

    /// How long the key works, such as `1.hour()`. 25 hours without it.
    pub fn valid_for(mut self, lifetime: impl Into<ExactDuration>) -> Self {
        self.lifetime = *lifetime.into();
        self
    }

    /// The user the key belongs to, which Algolia counts rate limits and analytics by.
    pub fn user_token(self, token: impl Into<String>) -> Self {
        self.restrict("userToken", token.into())
    }

    /// The IP network the key works from, such as `192.168.1.0/24`.
    pub fn restrict_sources(self, network: impl Into<String>) -> Self {
        self.restrict("restrictSources", network.into())
    }

    /// A search parameter every search with the key has, such as `hitsPerPage`.
    pub fn param(self, name: impl Into<String>, value: impl Into<Json>) -> Self {
        let name = name.into();
        let value = value.into();
        self.restrict(&name, value)
    }

    fn restrict(mut self, name: &str, value: impl Into<Json>) -> Self {
        self.restrictions.insert(name.to_owned(), value.into());
        self
    }

    /// Make the key, restricted to the model's index and its replicas, valid from now.
    ///
    /// # Errors
    ///
    /// Returns an error when `ALGOLIA_APP_ID` or `ALGOLIA_SEARCH_KEY` isn't set, or the
    /// service provider isn't registered.
    pub fn generate(self) -> Result<SearchKey, Error> {
        let config = AlgoliaConfig::current()?;
        let app_id = config.app_id.ok_or(Error::MissingAppId)?;
        let parent = config.search_key.ok_or(Error::MissingSearchKey)?;

        let index = (self.index)();
        let mut indices = vec![index.name.clone()];
        for field in sortable(&index) {
            for descending in [false, true] {
                indices.push(replica_name(&index.name, field, descending));
            }
        }
        let lifetime = i64::try_from(self.lifetime.as_secs()).unwrap_or(i64::MAX);
        let valid_until = laravel::now()
            .timestamp()
            .as_second()
            .saturating_add(lifetime);

        let mut restrictions = self.restrictions;
        restrictions.insert("restrictIndices".into(), Json::from(indices));
        restrictions.insert("validUntil".into(), Json::from(valid_until));

        Ok(SearchKey {
            app_id,
            api_key: secured(&parent, &restrictions),
            index_name: index.name,
            valid_until,
        })
    }
}

/// A secured API key of `parent` with `restrictions`, as Algolia's clients make one: the
/// restrictions as a query string sorted by name, after the hex HMAC-SHA256 of that string with
/// the parent key, in base64.
pub(crate) fn secured(parent: &str, restrictions: &BTreeMap<String, Json>) -> String {
    let query = restrictions
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name), encode(&text(value))))
        .collect::<Vec<_>>()
        .join("&");
    let mut mac =
        Hmac::<Sha256>::new_from_slice(parent.as_bytes()).expect("HMAC takes a key of any length");
    mac.update(query.as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());

    base64::engine::general_purpose::STANDARD.encode(format!("{signature}{query}"))
}

/// A restriction's value as the query string holds it: lists joined with commas, as Algolia's
/// clients send them.
fn text(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        Json::Array(items) => items.iter().map(text).collect::<Vec<_>>().join(","),
        other => other.to_string(),
    }
}

/// Percent-encoding as RFC 3986 has it, which is what PHP's `rawurlencode` and Algolia's PHP
/// client write.
fn encode(text: &str) -> String {
    utf8_percent_encode(text, crate::api::UNRESERVED).to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_key_matches_the_one_algolias_php_client_makes() {
        // Made by `generateSecuredApiKey` of Algolia's PHP client, with the same restrictions.
        let mut restrictions = BTreeMap::new();
        restrictions.insert(
            "restrictIndices".to_owned(),
            json!(["posts", "posts_views_desc"]),
        );
        restrictions.insert("validUntil".to_owned(), json!(1_765_000_000));
        restrictions.insert(
            "filters".to_owned(),
            json!("team_id = 4 AND NOT category:'a b'"),
        );
        restrictions.insert("userToken".to_owned(), json!("user~42"));

        assert_eq!(secured("search-only-key", &restrictions), PHP_KEY);
    }

    const PHP_KEY: &str = "YzRkMTNiZWU2MzdlYzBmNThkZWIyZmZkM2Y4OWZjMjEzMGVmNmRlYWNkMDc4MDhhYmFmYTBjZDVjNTBkYmQ4OGZpbHRlcnM9dGVhbV9pZCUyMCUzRCUyMDQlMjBBTkQlMjBOT1QlMjBjYXRlZ29yeSUzQSUyN2ElMjBiJTI3JnJlc3RyaWN0SW5kaWNlcz1wb3N0cyUyQ3Bvc3RzX3ZpZXdzX2Rlc2MmdXNlclRva2VuPXVzZXJ+NDImdmFsaWRVbnRpbD0xNzY1MDAwMDAw";

    #[test]
    fn the_query_string_says_what_the_key_may_do() {
        let mut restrictions = BTreeMap::new();
        restrictions.insert("validUntil".to_owned(), json!(100));
        restrictions.insert(
            "restrictIndices".to_owned(),
            json!(["posts", "posts_views_asc"]),
        );
        restrictions.insert("analytics".to_owned(), json!(false));

        let decoded = base64::engine::general_purpose::STANDARD
            .decode(secured("parent", &restrictions))
            .unwrap();
        let decoded = String::from_utf8(decoded).unwrap();

        assert_eq!(decoded.len(), 64 + decoded[64..].len());
        assert!(decoded[..64].chars().all(|digit| digit.is_ascii_hexdigit()));
        assert_eq!(
            &decoded[64..],
            "analytics=false&restrictIndices=posts%2Cposts_views_asc&validUntil=100"
        );
    }

    #[test]
    fn a_search_key_serializes_with_algolias_names() {
        let key = SearchKey {
            app_id: "APP".into(),
            api_key: "secured".into(),
            index_name: "posts".into(),
            valid_until: 100,
        };

        assert_eq!(
            serde_json::to_value(key).unwrap(),
            json!({ "appId": "APP", "apiKey": "secured", "indexName": "posts", "validUntil": 100 })
        );
    }
}
