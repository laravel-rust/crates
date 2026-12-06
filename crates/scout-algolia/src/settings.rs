use serde_json::{Map, Value as Json};

/// Algolia settings for a model's index, on top of the ones its `#[search(..)]` marks derive.
///
/// Register them with [`AlgoliaConfig::index`](crate::AlgoliaConfig::index). The typed methods
/// cover the settings applications change most; [`set`](Self::set) takes any other
/// [index setting](https://www.algolia.com/doc/rest-api/search/) by its
/// Algolia name.
///
/// A setting given here replaces the one the marks derive, with two exceptions that keep the
/// marks working: the attributes in [`attributes_for_faceting`](Self::attributes_for_faceting)
/// are added to the ones the filterable fields need, and replicas given with `set("replicas", ..)`
/// are kept beside the ones the sortable fields need.
///
/// ```
/// use laravel_scout_algolia::IndexSettings;
/// use serde_json::json;
///
/// let settings = IndexSettings::new()
///     .searchable_attributes(["title", "unordered(body)"])
///     .custom_ranking(["desc(likes)"])
///     .set("typoTolerance", "min")
///     .set("distinct", json!(1));
///
/// assert_eq!(settings.get("customRanking"), Some(&json!(["desc(likes)"])));
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IndexSettings {
    values: Map<String, Json>,
}

impl IndexSettings {
    /// No settings beyond the marks'.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The attributes a search matches, most important first. Put two attributes in one entry,
    /// as in `"title,subtitle"`, to rank them the same, and wrap one in `unordered(..)` so a
    /// match's position in it doesn't count.
    ///
    /// The marks derive this from the text fields, by `weight`.
    #[must_use]
    pub fn searchable_attributes<I, S>(self, attributes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.set("searchableAttributes", list(attributes))
    }

    /// More attributes for faceting, such as `"searchable(brand)"` or `"year"`, added to the
    /// ones the filterable fields need. An attribute given here with a modifier replaces the
    /// marks' entry for it.
    #[must_use]
    pub fn attributes_for_faceting<I, S>(self, attributes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.set("attributesForFaceting", list(attributes))
    }

    /// The custom ranking, such as `["desc(likes)", "asc(price)"]`, which orders results that
    /// tie on relevance.
    #[must_use]
    pub fn custom_ranking<I, S>(self, criteria: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.set("customRanking", list(criteria))
    }

    /// The ranking criteria, in order. Algolia's default is `typo`, `geo`, `words`, `filters`,
    /// `proximity`, `attribute`, `exact` and `custom`. Each standard replica puts its sort
    /// ahead of these.
    #[must_use]
    pub fn ranking<I, S>(self, criteria: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.set("ranking", list(criteria))
    }

    /// Any other index setting, by its Algolia name, such as `set("typoTolerance", "min")`.
    /// Setting a name again replaces its value.
    #[must_use]
    pub fn set(mut self, name: impl Into<String>, value: impl Into<Json>) -> Self {
        self.values.insert(name.into(), value.into());
        self
    }

    /// The value of the setting `name`, when one is set here.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Json> {
        self.values.get(name)
    }

    /// Every setting given here, by its Algolia name.
    #[must_use]
    pub const fn values(&self) -> &Map<String, Json> {
        &self.values
    }
}

fn list<I, S>(items: I) -> Json
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    Json::Array(
        items
            .into_iter()
            .map(|item| Json::String(item.into()))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_method_sets_the_algolia_setting_of_its_name() {
        let settings = IndexSettings::new()
            .searchable_attributes(["title,subtitle", "unordered(body)"])
            .attributes_for_faceting(["searchable(brand)"])
            .custom_ranking(["desc(likes)"])
            .ranking(["typo", "words", "custom"])
            .set("typoTolerance", "min")
            .set("paginationLimitedTo", 5000);

        assert_eq!(
            Json::Object(settings.values().clone()),
            json!({
                "searchableAttributes": ["title,subtitle", "unordered(body)"],
                "attributesForFaceting": ["searchable(brand)"],
                "customRanking": ["desc(likes)"],
                "ranking": ["typo", "words", "custom"],
                "typoTolerance": "min",
                "paginationLimitedTo": 5000,
            })
        );
    }

    #[test]
    fn setting_a_name_again_replaces_its_value() {
        let settings = IndexSettings::new()
            .custom_ranking(["desc(likes)"])
            .custom_ranking(["asc(price)"]);

        assert_eq!(settings.get("customRanking"), Some(&json!(["asc(price)"])));
        assert_eq!(settings.get("ranking"), None);
    }
}
