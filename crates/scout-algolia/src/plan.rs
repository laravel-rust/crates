//! The settings a model's index needs: what its marks derive, what the application's code adds,
//! the replicas that sort it, and how to tell them from the settings an index has.

use std::collections::BTreeSet;

use laravel::search::{Index, Kind};
use serde_json::{Map, Value as Json, json};
use sha2::{Digest, Sha256};

use crate::{IndexSettings, Replicas};

/// The attribute of a record that lists its filterable fields that hold no value, because
/// Algolia can't filter on `null`.
pub(crate) const NULLS: &str = "_nulls";

/// Algolia's ranking criteria before an index's settings change them.
const DEFAULT_RANKING: [&str; 8] = [
    "typo",
    "geo",
    "words",
    "filters",
    "proximity",
    "attribute",
    "exact",
    "custom",
];

/// What a model's index should hold.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Plan {
    /// The settings of the index itself, without `replicas` and `userData`, which the plan keeps
    /// apart.
    pub(crate) settings: Map<String, Json>,
    /// The replicas that sort the index by each sortable field.
    pub(crate) replicas: Vec<Replica>,
    /// The replicas the application's code lists, which the engine keeps without managing them.
    pub(crate) other_replicas: Vec<String>,
    /// The `userData` the application's code gives the index.
    pub(crate) user_data: Option<Json>,
}

/// A replica that sorts an index by one field.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Replica {
    /// The replica's index name, such as `posts_published_at_desc`.
    pub(crate) name: String,
    /// The entry in the index's `replicas` setting: the name, or `virtual(name)`.
    pub(crate) entry: String,
    /// The settings the replica itself needs.
    pub(crate) settings: Map<String, Json>,
}

impl Plan {
    /// The plan of `index`, from its marks, the `code` settings registered for its model, and
    /// the kind of replicas to make.
    pub(crate) fn of(index: &Index, code: Option<&IndexSettings>, kind: Replicas) -> Self {
        let mut settings = Map::new();

        let searchable = searchable_attributes(index);
        if !searchable.is_empty() {
            settings.insert("searchableAttributes".into(), json!(searchable));
        }
        let mut facets = facets(index);

        let mut other_replicas = Vec::new();
        let mut user_data = None;
        if let Some(code) = code {
            for (name, value) in code.values() {
                match name.as_str() {
                    "attributesForFaceting" => {
                        for entry in value
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Json::as_str)
                        {
                            facets.retain(|facet| attribute(facet) != attribute(entry));
                            facets.push(entry.to_owned());
                        }
                    }
                    "replicas" => {
                        other_replicas.extend(
                            value
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Json::as_str)
                                .map(str::to_owned),
                        );
                    }
                    "userData" => user_data = Some(value.clone()),
                    _ => {
                        settings.insert(name.clone(), value.clone());
                    }
                }
            }
        }
        if !facets.is_empty() {
            settings.insert("attributesForFaceting".into(), json!(facets));
        }

        let replicas = sortable(index)
            .into_iter()
            .flat_map(|field| [(field, false), (field, true)])
            .map(|(field, descending)| Replica::new(index, field, descending, kind, &settings))
            .collect::<Vec<_>>();
        other_replicas.retain(|entry| !replicas.iter().any(|replica| replica.entry == *entry));

        Self {
            settings,
            replicas,
            other_replicas,
            user_data,
        }
    }

    /// The entries of the replicas the engine manages.
    pub(crate) fn replica_entries(&self) -> Vec<String> {
        self.replicas
            .iter()
            .map(|replica| replica.entry.clone())
            .collect()
    }

    /// A fingerprint of the plan's settings and replicas, which the index keeps in its
    /// `userData` to tell later whether someone changed them.
    pub(crate) fn hash(&self) -> String {
        hash(&self.settings, &self.replica_entries())
    }
}

impl Replica {
    fn new(
        index: &Index,
        field: &str,
        descending: bool,
        kind: Replicas,
        settings: &Map<String, Json>,
    ) -> Self {
        let name = replica_name(&index.name, field, descending);
        let sort = format!("{}({field})", if descending { "desc" } else { "asc" });
        let (entry, settings) = match kind {
            // A standard replica is a copy of the index with its own settings, so it takes the
            // index's settings, and its sort goes ahead of the ranking criteria...
            Replicas::Standard => {
                let mut own = settings.clone();
                let mut ranking = vec![json!(sort)];
                ranking.extend(match settings.get("ranking").and_then(Json::as_array) {
                    Some(criteria) => criteria.clone(),
                    None => DEFAULT_RANKING
                        .iter()
                        .map(|criterion| json!(criterion))
                        .collect(),
                });
                own.insert("ranking".into(), Json::Array(ranking));
                (name.clone(), own)
            }
            // ...and a virtual replica shares the index's records and settings, so only its
            // custom ranking, where its sort goes, is its own.
            Replicas::Virtual => {
                let mut ranking = vec![json!(sort)];
                // A criterion on the replica's own field adds nothing after its sort.
                ranking.extend(
                    settings
                        .get("customRanking")
                        .and_then(Json::as_array)
                        .into_iter()
                        .flatten()
                        .filter(|criterion| {
                            criterion
                                .as_str()
                                .is_none_or(|text| attribute(text) != field)
                        })
                        .cloned(),
                );
                let mut own = Map::new();
                own.insert("customRanking".into(), Json::Array(ranking));
                (format!("virtual({name})"), own)
            }
        };

        Self {
            name,
            entry,
            settings,
        }
    }
}

/// The name of the replica that sorts `index` by `field`, such as `posts_published_at_desc`.
pub(crate) fn replica_name(index: &str, field: &str, descending: bool) -> String {
    format!(
        "{index}_{field}_{}",
        if descending { "desc" } else { "asc" }
    )
}

/// The index name of a `replicas` entry, without a `virtual(..)` around it.
pub(crate) fn entry_name(entry: &str) -> &str {
    entry
        .strip_prefix("virtual(")
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(entry)
}

/// The fields a search may order by, in field order: the fields marked sortable, including the
/// key when it's marked.
pub(crate) fn sortable(index: &Index) -> Vec<&'static str> {
    index
        .fields
        .iter()
        .filter(|field| field.sort)
        .map(|field| field.name)
        .collect()
}

/// The filterable fields that may hold no value, which a record lists under [`NULLS`] when they
/// don't.
pub(crate) fn nullable(index: &Index) -> Vec<&'static str> {
    index
        .fields
        .iter()
        .filter(|field| field.filter && field.optional && field.name != index.key)
        .map(|field| field.name)
        .collect()
}

/// Whether a field of this kind is a number to Algolia, which filters numbers without faceting.
pub(crate) const fn is_numeric(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Integer | Kind::Float | Kind::Timestamp | Kind::Date
    )
}

/// The text fields, most important first. Fields with the same weight share an entry, which
/// ranks them the same.
fn searchable_attributes(index: &Index) -> Vec<String> {
    let mut fields: Vec<_> = index
        .fields
        .iter()
        .filter(|field| field.text.is_some() && field.name != index.key)
        .collect();
    fields.sort_by_key(|field| std::cmp::Reverse(field.weight));

    let mut entries: Vec<(u32, Vec<&str>)> = Vec::new();
    for field in fields {
        match entries.last_mut() {
            Some((weight, names)) if *weight == field.weight => names.push(field.name),
            _ => entries.push((field.weight, vec![field.name])),
        }
    }

    entries
        .into_iter()
        .map(|(_, names)| names.join(","))
        .collect()
}

/// The attributes filters need as facets: filterable text, booleans and IDs, which Algolia
/// filters as facets, the key when it isn't a number, and the list of empty fields. Numbers
/// filter without faceting.
fn facets(index: &Index) -> Vec<String> {
    let mut facets: Vec<String> = index
        .fields
        .iter()
        .filter(|field| field.filter && field.name != index.key && !is_numeric(field.kind))
        .map(|field| field.name.to_owned())
        .collect();
    if !is_numeric(index.key_kind) {
        facets.push(format!("filterOnly({})", index.key));
    }
    if !nullable(index).is_empty() {
        facets.push(format!("filterOnly({NULLS})"));
    }

    facets
}

/// The attribute of a faceting entry, without its modifiers, such as `brand` for
/// `afterDistinct(searchable(brand))`.
fn attribute(entry: &str) -> &str {
    let mut attribute = entry.trim();
    while let Some(open) = attribute.find('(') {
        if !attribute.ends_with(')') {
            break;
        }
        attribute = &attribute[open + 1..attribute.len() - 1];
    }
    attribute
}

/// The attributes that `settings` search, facet, rank or deduplicate by and that the records of
/// `index` don't have, such as a field without a `#[search(..)]` mark. Algolia takes such
/// settings and does nothing with them. A nested attribute counts by its first part.
pub(crate) fn unknown_attributes(index: &Index, settings: &Map<String, Json>) -> Vec<String> {
    let known = |name: &str| {
        name == "objectID"
            || name == index.key
            || name == NULLS
            || index.fields.iter().any(|field| field.name == name)
    };
    let strings = |value: &Json| -> Vec<String> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .map(str::to_owned)
            .collect()
    };

    let mut unknown: Vec<String> = Vec::new();
    for (setting, value) in settings {
        let entries = match setting.as_str() {
            "searchableAttributes" | "attributesForFaceting" | "customRanking" => strings(value),
            // The ranking's own criteria, such as `typo`, aren't attributes.
            "ranking" => strings(value)
                .into_iter()
                .filter(|entry| entry.contains('('))
                .collect(),
            "attributeForDistinct" => value.as_str().map(str::to_owned).into_iter().collect(),
            _ => continue,
        };
        // A searchable entry may list attributes of the same importance, as `title,unordered(body)`
        // or `unordered(title,body)`.
        for name in entries
            .iter()
            .flat_map(|entry| attribute(entry).split(','))
            .map(attribute)
        {
            let root = name.split('.').next().unwrap_or(name).trim();
            if !root.is_empty() && !known(root) && !unknown.iter().any(|seen| seen == root) {
                unknown.push(root.to_owned());
            }
        }
    }

    unknown
}

/// Whether an index whose setting `name` is `current` already has the value `wanted`. A setting
/// that's missing, `null`, or an empty list is Algolia's default. Faceting attributes and
/// replicas compare as sets, because their order means nothing.
pub(crate) fn same(name: &str, wanted: &Json, current: Option<&Json>) -> bool {
    let unset = |value: Option<&Json>| match value {
        None | Some(Json::Null) => true,
        Some(Json::Array(items)) => items.is_empty(),
        Some(_) => false,
    };
    if unset(Some(wanted)) || unset(current) {
        return unset(Some(wanted)) && unset(current);
    }
    let current = current.unwrap_or(&Json::Null);

    match (name, wanted, current) {
        ("attributesForFaceting" | "replicas", Json::Array(wanted), Json::Array(current)) => {
            let set =
                |items: &Vec<Json>| items.iter().map(Json::to_string).collect::<BTreeSet<_>>();
            set(wanted) == set(current)
        }
        _ => wanted == current,
    }
}

/// The names of the settings in `wanted` that `current` holds otherwise, in `wanted`'s order.
pub(crate) fn differences(wanted: &Map<String, Json>, current: &Map<String, Json>) -> Vec<String> {
    wanted
        .iter()
        .filter(|(name, value)| !same(name, value, current.get(name.as_str())))
        .map(|(name, _)| name.clone())
        .collect()
}

/// A fingerprint of `settings` and the replica `entries`, the same whatever the order of the
/// settings' keys. A setting left at its default counts as missing, as Algolia leaves it out.
pub(crate) fn hash(settings: &Map<String, Json>, entries: &[String]) -> String {
    let settings: Map<String, Json> = settings
        .iter()
        .filter(|(name, value)| !same(name, &Json::Null, Some(value)))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let mut sorted: Vec<&String> = entries.iter().collect();
    sorted.sort();
    let canonical = canonical(&json!({ "settings": settings, "replicas": sorted }));

    hex::encode(Sha256::digest(canonical.as_bytes()))
}

/// `value` as JSON text with every object's keys sorted.
pub(crate) fn canonical(value: &Json) -> String {
    match value {
        Json::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort();
            let fields: Vec<String> = keys
                .into_iter()
                .map(|key| format!("{}:{}", Json::String(key.clone()), canonical(&object[key])))
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        Json::Array(items) => {
            let items: Vec<String> = items.iter().map(canonical).collect();
            format!("[{}]", items.join(","))
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use laravel::search::{Field, Text};

    use super::*;

    const fn field(name: &'static str, kind: Kind) -> Field {
        Field {
            name,
            kind,
            optional: false,
            text: None,
            weight: 1,
            filter: false,
            sort: false,
        }
    }

    static POST: [Field; 7] = [
        Field {
            text: Some(Text::Contains),
            weight: 3,
            ..field("title", Kind::Text)
        },
        Field {
            text: Some(Text::FullText),
            ..field("body", Kind::Text)
        },
        Field {
            text: Some(Text::Prefix),
            ..field("summary", Kind::Text)
        },
        Field {
            text: Some(Text::Contains),
            filter: true,
            ..field("category", Kind::Text)
        },
        Field {
            filter: true,
            ..field("published", Kind::Bool)
        },
        Field {
            filter: true,
            sort: true,
            ..field("views", Kind::Integer)
        },
        Field {
            filter: true,
            sort: true,
            optional: true,
            ..field("published_at", Kind::Timestamp)
        },
    ];

    fn posts() -> Index {
        Index {
            name: "posts".into(),
            model: "Post",
            key: "id",
            key_kind: Kind::Integer,
            fields: &POST,
            dimensions: None,
        }
    }

    #[test]
    fn the_marks_derive_the_settings() {
        let plan = Plan::of(&posts(), None, Replicas::Standard);

        assert_eq!(
            Json::Object(plan.settings.clone()),
            json!({
                "searchableAttributes": ["title", "body,summary,category"],
                "attributesForFaceting": ["category", "published", "filterOnly(_nulls)"],
            })
        );
        assert_eq!(
            plan.replica_entries(),
            [
                "posts_views_asc",
                "posts_views_desc",
                "posts_published_at_asc",
                "posts_published_at_desc",
            ]
        );
        assert!(plan.other_replicas.is_empty());
        assert_eq!(plan.user_data, None);
    }

    #[test]
    fn a_standard_replica_copies_the_settings_and_sorts_first() {
        let plan = Plan::of(
            &posts(),
            Some(&IndexSettings::new().custom_ranking(["desc(likes)"])),
            Replicas::Standard,
        );
        let replica = &plan.replicas[3];

        assert_eq!(replica.name, "posts_published_at_desc");
        assert_eq!(replica.entry, "posts_published_at_desc");
        assert_eq!(
            Json::Object(replica.settings.clone()),
            json!({
                "searchableAttributes": ["title", "body,summary,category"],
                "attributesForFaceting": ["category", "published", "filterOnly(_nulls)"],
                "customRanking": ["desc(likes)"],
                "ranking": [
                    "desc(published_at)", "typo", "geo", "words", "filters", "proximity",
                    "attribute", "exact", "custom",
                ],
            })
        );
    }

    #[test]
    fn a_standard_replica_sorts_ahead_of_the_codes_ranking() {
        let plan = Plan::of(
            &posts(),
            Some(&IndexSettings::new().ranking(["words", "typo", "custom"])),
            Replicas::Standard,
        );

        assert_eq!(
            plan.replicas[0].settings["ranking"],
            json!(["asc(views)", "words", "typo", "custom"])
        );
        assert_eq!(plan.settings["ranking"], json!(["words", "typo", "custom"]));
    }

    #[test]
    fn a_virtual_replica_only_has_its_custom_ranking() {
        let plan = Plan::of(
            &posts(),
            Some(&IndexSettings::new().custom_ranking(["desc(likes)"])),
            Replicas::Virtual,
        );
        let replica = &plan.replicas[1];

        assert_eq!(replica.name, "posts_views_desc");
        assert_eq!(replica.entry, "virtual(posts_views_desc)");
        assert_eq!(
            Json::Object(replica.settings.clone()),
            json!({ "customRanking": ["desc(views)", "desc(likes)"] })
        );
        assert_eq!(entry_name(&replica.entry), "posts_views_desc");

        let plan = Plan::of(
            &posts(),
            Some(&IndexSettings::new().custom_ranking(["desc(views)", "desc(likes)"])),
            Replicas::Virtual,
        );
        assert_eq!(
            plan.replicas[0].settings["customRanking"],
            json!(["asc(views)", "desc(likes)"])
        );
    }

    #[test]
    fn the_codes_settings_replace_the_marks_but_facets_and_replicas_add_up() {
        let code = IndexSettings::new()
            .searchable_attributes(["unordered(title)", "body"])
            .attributes_for_faceting(["searchable(category)", "year"])
            .set(
                "replicas",
                json!(["posts_editors_pick", "posts_views_desc"]),
            )
            .set("userData", json!({ "team": "search" }))
            .set("typoTolerance", "min");

        let plan = Plan::of(&posts(), Some(&code), Replicas::Standard);

        assert_eq!(
            Json::Object(plan.settings.clone()),
            json!({
                "searchableAttributes": ["unordered(title)", "body"],
                "typoTolerance": "min",
                "attributesForFaceting": [
                    "published", "filterOnly(_nulls)", "searchable(category)", "year",
                ],
            })
        );
        // The code lists a replica the marks make too, which the engine keeps managing.
        assert_eq!(plan.other_replicas, ["posts_editors_pick"]);
        assert_eq!(plan.user_data, Some(json!({ "team": "search" })));
    }

    #[test]
    fn a_key_that_isnt_a_number_is_a_facet_and_a_marked_key_sorts() {
        static FIELDS: [Field; 2] = [
            Field {
                sort: true,
                ..field("id", Kind::Id)
            },
            Field {
                text: Some(Text::Contains),
                ..field("name", Kind::Text)
            },
        ];
        let index = Index {
            name: "staging_teams".into(),
            model: "Team",
            key: "id",
            key_kind: Kind::Id,
            fields: &FIELDS,
            dimensions: None,
        };

        let plan = Plan::of(&index, None, Replicas::Standard);

        assert_eq!(
            Json::Object(plan.settings.clone()),
            json!({
                "searchableAttributes": ["name"],
                "attributesForFaceting": ["filterOnly(id)"],
            })
        );
        assert_eq!(
            plan.replica_entries(),
            ["staging_teams_id_asc", "staging_teams_id_desc"]
        );
    }

    #[test]
    fn defaults_and_order_insensitive_lists_compare_as_the_same() {
        assert!(same("customRanking", &json!([]), None));
        assert!(same("customRanking", &Json::Null, Some(&json!([]))));
        assert!(!same("customRanking", &json!(["desc(likes)"]), None));
        assert!(same(
            "attributesForFaceting",
            &json!(["a", "filterOnly(b)"]),
            Some(&json!(["filterOnly(b)", "a"]))
        ));
        assert!(!same(
            "searchableAttributes",
            &json!(["a", "b"]),
            Some(&json!(["b", "a"]))
        ));
        assert!(same("typoTolerance", &json!("min"), Some(&json!("min"))));

        let wanted = json!({ "customRanking": ["desc(likes)"], "replicas": ["a", "b"] });
        let current = json!({ "customRanking": ["asc(likes)"], "replicas": ["b", "a"] });
        assert_eq!(
            differences(wanted.as_object().unwrap(), current.as_object().unwrap()),
            ["customRanking"]
        );
    }

    #[test]
    fn the_hash_ignores_the_order_of_keys_and_replicas() {
        let one = json!({ "a": [1, 2], "b": { "c": 1, "d": 2 } });
        let two = json!({ "b": { "d": 2, "c": 1 }, "a": [1, 2] });
        let replicas = ["x".to_owned(), "y".to_owned()];
        let reversed = ["y".to_owned(), "x".to_owned()];

        assert_eq!(
            hash(one.as_object().unwrap(), &replicas),
            hash(two.as_object().unwrap(), &reversed)
        );
        assert_ne!(
            hash(one.as_object().unwrap(), &replicas),
            hash(one.as_object().unwrap(), &replicas[..1])
        );
        assert_eq!(canonical(&two), r#"{"a":[1,2],"b":{"c":1,"d":2}}"#);
    }

    #[test]
    fn modifiers_come_off_faceting_entries() {
        assert_eq!(attribute("brand"), "brand");
        assert_eq!(attribute("filterOnly(brand)"), "brand");
        assert_eq!(attribute("afterDistinct(searchable(brand))"), "brand");
    }

    #[test]
    fn settings_that_name_attributes_the_records_lack_are_found() {
        let code = IndexSettings::new()
            .searchable_attributes([
                "title",
                "unordered(body),summary",
                "unordered(author.name,tags)",
            ])
            .attributes_for_faceting(["searchable(category)", "filterOnly(brand)"])
            .custom_ranking(["desc(likes)", "desc(views)", "asc(likes)"])
            .set(
                "ranking",
                json!(["typo", "desc(published_at)", "asc(score)"]),
            )
            .set("attributeForDistinct", "id")
            .set("attributesToSnippet", json!(["teaser:20"]));
        let plan = Plan::of(&posts(), Some(&code), Replicas::Standard);

        let mut unknown = unknown_attributes(&posts(), &plan.settings);
        unknown.sort();
        assert_eq!(unknown, ["author", "brand", "likes", "score", "tags"]);
        // What the marks derive always names attributes the records have.
        let derived = Plan::of(&posts(), None, Replicas::Standard);
        assert!(unknown_attributes(&posts(), &derived.settings).is_empty());
    }
}
