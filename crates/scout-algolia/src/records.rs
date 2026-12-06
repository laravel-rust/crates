//! Algolia records from the documents Laravel sends, and the batches they travel in.

use laravel::search::{EMBEDDING_COLUMN, Index};
use serde_json::{Map, Value as Json, json};

use crate::plan::NULLS;

/// The most bytes of records one batch request carries. Algolia takes up to 10 MB.
pub(crate) const MAX_BATCH_BYTES: usize = 8 * 1024 * 1024;

/// A model's key as Algolia's `objectID`, which is text: `5` for the key 5.
pub(crate) fn object_id(key: &Json) -> String {
    match key {
        Json::String(key) => key.clone(),
        other => other.to_string(),
    }
}

/// The record of the row with `key` and the marked `fields`, as Algolia stores it.
///
/// It holds the fields, the key under its own column in its own type, so numeric keys filter and
/// sort as numbers, and the key as text in `objectID`. A filterable field that may be empty and
/// is gets listed under [`NULLS`], because Algolia can't filter on `null`. An embedding stays out:
/// Algolia doesn't search by the application's embeddings.
pub(crate) fn record(
    index: &Index,
    nullable: &[&str],
    key: &Json,
    fields: &Map<String, Json>,
) -> Json {
    let mut record = fields.clone();
    if index.dimensions.is_some() {
        record.remove(EMBEDDING_COLUMN);
    }
    record.insert(index.key.to_owned(), key.clone());

    let empty: Vec<&str> = nullable
        .iter()
        .copied()
        .filter(|name| record.get(*name).is_none_or(Json::is_null))
        .collect();
    if empty.is_empty() {
        record.remove(NULLS);
    } else {
        record.insert(NULLS.to_owned(), json!(empty));
    }
    record.insert("objectID".to_owned(), Json::String(object_id(key)));

    Json::Object(record)
}

/// `items` split into batches of at most `size` items and about [`MAX_BATCH_BYTES`] of JSON. An
/// item larger than that travels alone, for Algolia to accept or refuse.
pub(crate) fn batches(items: Vec<Json>, size: usize) -> Vec<Vec<Json>> {
    let mut batches = Vec::new();
    let mut batch = Vec::new();
    let mut bytes = 0;

    for item in items {
        let length = item.to_string().len();
        if !batch.is_empty() && (batch.len() >= size || bytes + length > MAX_BATCH_BYTES) {
            batches.push(std::mem::take(&mut batch));
            bytes = 0;
        }
        bytes += length;
        batch.push(item);
    }
    if !batch.is_empty() {
        batches.push(batch);
    }

    batches
}

#[cfg(test)]
mod tests {
    use laravel::search::{Field, Kind, Text};

    use super::*;

    static FIELDS: [Field; 3] = [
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
            name: "category",
            kind: Kind::Text,
            optional: true,
            text: None,
            weight: 1,
            filter: true,
            sort: false,
        },
        Field {
            name: "published_at",
            kind: Kind::Timestamp,
            optional: true,
            text: None,
            weight: 1,
            filter: true,
            sort: true,
        },
    ];

    fn index(dimensions: Option<u32>) -> Index {
        Index {
            name: "posts".into(),
            model: "Post",
            key: "id",
            key_kind: Kind::Integer,
            fields: &FIELDS,
            dimensions,
        }
    }

    fn fields(value: Json) -> Map<String, Json> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn a_record_has_its_key_twice_and_its_fields() {
        let record = record(
            &index(None),
            &["category", "published_at"],
            &json!(7),
            &fields(json!({ "title": "Rust", "category": "news", "published_at": 1_700_000_000 })),
        );

        assert_eq!(
            record,
            json!({
                "objectID": "7",
                "id": 7,
                "title": "Rust",
                "category": "news",
                "published_at": 1_700_000_000,
            })
        );
    }

    #[test]
    fn empty_filterable_fields_are_listed() {
        let record = record(
            &index(None),
            &["category", "published_at"],
            &json!("01J9Z"),
            &fields(json!({ "title": "Draft", "category": null, "published_at": null })),
        );

        assert_eq!(record["objectID"], "01J9Z");
        assert_eq!(record["id"], "01J9Z");
        assert_eq!(record["_nulls"], json!(["category", "published_at"]));
        assert_eq!(record["category"], Json::Null);
    }

    #[test]
    fn an_embedding_stays_out_of_the_record() {
        let record = record(
            &index(Some(3)),
            &[],
            &json!(1),
            &fields(json!({ "title": "Rust", "embedding": [0.1, 0.2, 0.3] })),
        );

        assert_eq!(record, json!({ "objectID": "1", "id": 1, "title": "Rust" }));
    }

    #[test]
    fn batches_hold_at_most_the_batch_size() {
        let items: Vec<Json> = (0..5).map(|number| json!({ "objectID": number })).collect();

        let sizes: Vec<usize> = batches(items, 2).iter().map(Vec::len).collect();

        assert_eq!(sizes, [2, 2, 1]);
        assert!(batches(Vec::new(), 2).is_empty());
    }

    #[test]
    fn batches_stay_under_the_byte_limit() {
        let big = "x".repeat(MAX_BATCH_BYTES / 2);
        let items = vec![json!({ "a": big }), json!({ "b": big }), json!({ "c": 1 })];

        let sizes: Vec<usize> = batches(items, 1000).iter().map(Vec::len).collect();

        assert_eq!(sizes, [1, 2]);
    }
}
