//! What DynamoDB does with requests written by hand: the fake must answer as DynamoDB does.
//!
//! Each case sends raw requests and checks the answer, or the name of the error. The cases
//! run against the fake, and against a real server when `DYNAMODB_TEST_ENDPOINT` is set (see
//! `tests/package.rs`), so the expectations are checked against both.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::foundation::ApplicationBuilder;
use laravel::prelude::*;
use laravel_dynamodb::{
    DynamoDb, DynamoDbConfig, DynamoDbFake, DynamoDbServiceProvider, Error, Index, KeySchema,
    KeyType, Model, Schema, TableDefinition,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A table with a number sort key, a sparse global index that holds only keys, and a local
/// index.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Thing {
    pk: String,
    sk: u64,
}

impl Model for Thing {
    const TABLE: &'static str = "things";
    const KEY: KeySchema = KeySchema::hash("pk", KeyType::String).range("sk", KeyType::Number);
    const INDEXES: &'static [Index] = &[
        Index::global(
            "by_kind",
            KeySchema::hash("kind", KeyType::String).range("rank", KeyType::Number),
        )
        .keys_only(),
        Index::local(
            "by_label",
            KeySchema::hash("pk", KeyType::String).range("label", KeyType::String),
        ),
    ];
}

static TESTS: AtomicUsize = AtomicUsize::new(0);

fn endpoint() -> Option<String> {
    std::env::var("DYNAMODB_TEST_ENDPOINT")
        .ok()
        .filter(|endpoint| !endpoint.is_empty())
}

fn configure() -> ApplicationBuilder {
    let builder = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(DynamoDbServiceProvider);
        })
        .with_config(|config, _| {
            config.section_mut::<DynamoDbConfig>().table::<Thing>();
        });

    match endpoint() {
        Some(endpoint) => {
            let test = TESTS.fetch_add(1, Ordering::SeqCst);
            let builder = match std::env::var("DYNAMODB_TEST_REGION") {
                Ok(region) => builder
                    .with_env("DYNAMODB_CONNECTION", "aws")
                    .with_env("DYNAMODB_ENDPOINT", endpoint)
                    .with_env("DYNAMODB_REGION", region)
                    .with_env("DYNAMODB_KEY", "AKIDLOCALTEST")
                    .with_env("DYNAMODB_SECRET", "local-test-secret"),
                Err(_) => builder
                    .with_env("DYNAMODB_CONNECTION", "test")
                    .with_env("DYNAMODB_LOCAL_ENDPOINT", endpoint),
            };
            builder.with_env(
                "DYNAMODB_TABLE_PREFIX",
                format!("b{}_{test}_", std::process::id()),
            )
        }
        None => builder,
    }
}

fn create() -> Application {
    configure().create()
}

fn registered() -> Vec<TableDefinition> {
    DynamoDb::current()
        .expect("the provider is registered")
        .config()
        .tables()
        .to_vec()
}

struct Tables {
    fake: Option<DynamoDbFake>,
}

async fn tables() -> Tables {
    if endpoint().is_some() {
        for table in registered() {
            Schema::create_table_if_missing(&table).await.unwrap();
        }
        Tables { fake: None }
    } else {
        Tables {
            fake: Some(laravel_dynamodb::fake()),
        }
    }
}

impl Tables {
    async fn finish(self) {
        if self.fake.is_none() {
            for table in registered() {
                Schema::drop_table(&table).await.unwrap();
            }
        }
    }
}

/// Send an operation on the `things` table.
async fn call(operation: &str, mut body: Value) -> Result<Value, Error> {
    let connection = laravel_dynamodb::connection(None)?;
    body["TableName"] = json!(connection.table_name("things"));
    connection.call(operation, body).await
}

/// The name of the error an operation fails with.
async fn refused(operation: &str, body: Value) -> String {
    match call(operation, body.clone()).await {
        Ok(answer) => panic!("{operation} {body} was accepted: {answer}"),
        Err(error) => error.code().unwrap_or("not a DynamoDB error").to_owned(),
    }
}

fn s(text: &str) -> Value {
    json!({ "S": text })
}

fn n(number: &str) -> Value {
    json!({ "N": number })
}

async fn put(item: Value) {
    call("PutItem", json!({ "Item": item })).await.unwrap();
}

async fn seed() {
    for (sk, kind, rank, label) in [
        ("1", Some("a"), Some("30"), "delta"),
        ("2", Some("b"), Some("10"), "alpha"),
        ("3", None, None, "charlie"),
        ("4", Some("a"), Some("20"), "bravo"),
    ] {
        let mut item = json!({ "pk": s("p"), "sk": n(sk), "label": s(label), "note": s("x") });
        if let (Some(kind), Some(rank)) = (kind, rank) {
            item["kind"] = s(kind);
            item["rank"] = n(rank);
        }
        put(item).await;
    }
}

fn sks(answer: &Value) -> Vec<String> {
    answer["Items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["sk"]["N"].as_str().unwrap().to_owned())
        .collect()
}

#[laravel::test(app = create)]
async fn malformed_expressions_are_refused(app: Application) {
    let tables = tables().await;
    seed().await;
    let query = |extra: Value| {
        let mut body = json!({
            "KeyConditionExpression": "pk = :p",
            "ExpressionAttributeValues": { ":p": s("p") },
        });
        if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
            for (key, value) in extra {
                body.insert(key.clone(), value.clone());
            }
        }
        body
    };

    // A reserved word must be written through a placeholder.
    assert_eq!(
        refused("Scan", json!({ "FilterExpression": "status = :v", "ExpressionAttributeValues": { ":v": s("x") } })).await,
        "ValidationException"
    );
    // Every placeholder must be used.
    assert_eq!(
        refused("Scan", json!({ "FilterExpression": "note = :v", "ExpressionAttributeValues": { ":v": s("x"), ":w": s("y") } })).await,
        "ValidationException"
    );
    assert_eq!(
        refused("Scan", json!({ "FilterExpression": "note = :missing" })).await,
        "ValidationException"
    );
    // A query's filter may not read its key attributes.
    assert_eq!(
        refused("Query", query(json!({ "FilterExpression": "sk > :one", "ExpressionAttributeValues": { ":p": s("p"), ":one": n("1") } }))).await,
        "ValidationException"
    );
    // A key condition names the key, joined with AND.
    assert_eq!(
        refused("Query", json!({ "KeyConditionExpression": "note = :p", "ExpressionAttributeValues": { ":p": s("p") } })).await,
        "ValidationException"
    );
    assert_eq!(
        refused("Query", json!({ "KeyConditionExpression": "pk = :p OR sk = :one", "ExpressionAttributeValues": { ":p": s("p"), ":one": n("1") } })).await,
        "ValidationException"
    );
    // Global indexes have no strongly consistent reads, and indexes must exist.
    assert_eq!(
        refused("Query", json!({ "IndexName": "by_kind", "ConsistentRead": true, "KeyConditionExpression": "kind = :k", "ExpressionAttributeValues": { ":k": s("a") } })).await,
        "ValidationException"
    );
    assert_eq!(
        refused("Query", query(json!({ "IndexName": "missing" }))).await,
        "ValidationException"
    );

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn writes_that_break_the_schema_are_refused(app: Application) {
    let tables = tables().await;

    assert_eq!(
        refused(
            "PutItem",
            json!({ "Item": { "pk": s("p"), "sk": s("not a number") } })
        )
        .await,
        "ValidationException"
    );
    assert_eq!(
        refused("PutItem", json!({ "Item": { "pk": s("p") } })).await,
        "ValidationException"
    );
    // An index's key must have the index's type.
    assert_eq!(
        refused(
            "PutItem",
            json!({ "Item": { "pk": s("p"), "sk": n("1"), "kind": n("5"), "rank": n("1") } })
        )
        .await,
        "ValidationException"
    );
    assert_eq!(
        refused(
            "PutItem",
            json!({ "Item": { "pk": s("p"), "sk": n("1"), "tags": { "SS": [] } } })
        )
        .await,
        "ValidationException"
    );
    let big = "x".repeat(410 * 1024);
    assert_eq!(
        refused(
            "PutItem",
            json!({ "Item": { "pk": s("p"), "sk": n("1"), "payload": s(&big) } })
        )
        .await,
        "ValidationException"
    );
    assert_eq!(
        refused("GetItem", json!({ "Key": { "pk": s("p") } })).await,
        "ValidationException"
    );

    put(json!({ "pk": s("p"), "sk": n("1"), "parts": { "L": [s("a")] } })).await;
    // Key attributes can't be updated, and two actions can't touch the same path.
    assert_eq!(
        refused("UpdateItem", json!({ "Key": { "pk": s("p"), "sk": n("1") }, "UpdateExpression": "SET pk = :v", "ExpressionAttributeValues": { ":v": s("q") } })).await,
        "ValidationException"
    );
    assert_eq!(
        refused("UpdateItem", json!({ "Key": { "pk": s("p"), "sk": n("1") }, "UpdateExpression": "SET parts = :v REMOVE parts[0]", "ExpressionAttributeValues": { ":v": json!({ "L": [] }) } })).await,
        "ValidationException"
    );
    assert_eq!(
        refused("UpdateItem", json!({ "Key": { "pk": s("p"), "sk": n("1") }, "UpdateExpression": "SET visits = visits + :one", "ExpressionAttributeValues": { ":one": n("1") } })).await,
        "ValidationException"
    );
    assert_eq!(
        refused("BatchWriteItem", json!({ "RequestItems": {} })).await,
        "ValidationException"
    );

    let connection = laravel_dynamodb::connection(None).unwrap();
    let table = connection.table_name("things");
    let duplicate = json!({ "PutRequest": { "Item": { "pk": s("p"), "sk": n("9") } } });
    let error = connection
        .call(
            "BatchWriteItem",
            json!({ "RequestItems": { table: [duplicate.clone(), duplicate] } }),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some("ValidationException"));

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn queries_page_with_limit_and_the_last_key_in_either_direction(app: Application) {
    let tables = tables().await;
    seed().await;
    let query = |forward: bool, start: Option<Value>| {
        let mut body = json!({
            "KeyConditionExpression": "pk = :p",
            "ExpressionAttributeValues": { ":p": s("p") },
            "Limit": 2,
            "ScanIndexForward": forward,
        });
        if let Some(start) = start {
            body["ExclusiveStartKey"] = start;
        }
        body
    };

    let first = call("Query", query(true, None)).await.unwrap();
    assert_eq!(sks(&first), ["1", "2"]);
    assert_eq!(
        first["LastEvaluatedKey"],
        json!({ "pk": s("p"), "sk": n("2") })
    );
    let second = call(
        "Query",
        query(true, Some(first["LastEvaluatedKey"].clone())),
    )
    .await
    .unwrap();
    assert_eq!(sks(&second), ["3", "4"]);
    let third = call(
        "Query",
        query(true, Some(second["LastEvaluatedKey"].clone())),
    )
    .await
    .unwrap();
    assert_eq!(sks(&third), Vec::<String>::new());
    assert!(third.get("LastEvaluatedKey").is_none());

    let back = call("Query", query(false, None)).await.unwrap();
    assert_eq!(sks(&back), ["4", "3"]);
    let back = call(
        "Query",
        query(false, Some(back["LastEvaluatedKey"].clone())),
    )
    .await
    .unwrap();
    assert_eq!(sks(&back), ["2", "1"]);

    // The limit counts items read, before the filter.
    let filtered = call(
        "Query",
        json!({
            "KeyConditionExpression": "pk = :p",
            "FilterExpression": "label > :c",
            "ExpressionAttributeValues": { ":p": s("p"), ":c": s("c") },
            "Limit": 2,
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        (filtered["Count"].clone(), filtered["ScannedCount"].clone()),
        (json!(1), json!(2))
    );

    let counted = call(
        "Query",
        json!({ "KeyConditionExpression": "pk = :p AND sk BETWEEN :a AND :b", "ExpressionAttributeValues": { ":p": s("p"), ":a": n("2"), ":b": n("3") }, "Select": "COUNT" }),
    )
    .await
    .unwrap();
    assert_eq!(counted["Count"], 2);
    assert!(counted.get("Items").is_none());

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn indexes_hold_only_what_they_project(app: Application) {
    let tables = tables().await;
    seed().await;

    // The sparse global index: items without a kind aren't in it, and it holds keys only.
    let by_kind = call(
        "Query",
        json!({ "IndexName": "by_kind", "KeyConditionExpression": "kind = :k", "ExpressionAttributeValues": { ":k": s("a") } }),
    )
    .await
    .unwrap();
    assert_eq!(sks(&by_kind), ["4", "1"]);
    let first = by_kind["Items"][0].as_object().unwrap();
    let mut names: Vec<&String> = first.keys().collect();
    names.sort();
    assert_eq!(names, ["kind", "pk", "rank", "sk"]);

    let scanned = call("Scan", json!({ "IndexName": "by_kind" }))
        .await
        .unwrap();
    assert_eq!(scanned["Count"], 3);

    let page = call("Scan", json!({ "IndexName": "by_kind", "Limit": 1 }))
        .await
        .unwrap();
    let mut last: Vec<String> = page["LastEvaluatedKey"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    last.sort();
    assert_eq!(last, ["kind", "pk", "rank", "sk"]);

    // The local index orders the partition by its own sort key.
    let by_label = call(
        "Query",
        json!({ "IndexName": "by_label", "KeyConditionExpression": "pk = :p AND begins_with(label, :b)", "ExpressionAttributeValues": { ":p": s("p"), ":b": s("b") } }),
    )
    .await
    .unwrap();
    assert_eq!(sks(&by_label), ["4"]);
    let all_labels = call(
        "Query",
        json!({ "IndexName": "by_label", "KeyConditionExpression": "pk = :p", "ExpressionAttributeValues": { ":p": s("p") } }),
    )
    .await
    .unwrap();
    assert_eq!(sks(&all_labels), ["2", "4", "3", "1"]);

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn updates_change_sets_lists_and_numbers(app: Application) {
    let tables = tables().await;
    put(json!({
        "pk": s("p"), "sk": n("1"),
        "tags": { "SS": ["a", "b"] },
        "parts": { "L": [s("x"), s("y")] },
        "info": { "M": { "nest": { "M": { "deep": n("1") } } } },
        "price": n("1.50"),
    }))
    .await;
    let key = json!({ "pk": s("p"), "sk": n("1") });
    let update = |expression: &str, values: Value, returns: &str| {
        let mut body =
            json!({ "Key": key, "UpdateExpression": expression, "ReturnValues": returns });
        if values.as_object().is_some_and(|values| !values.is_empty()) {
            body["ExpressionAttributeValues"] = values;
        }
        body
    };

    let answer = call(
        "UpdateItem",
        update(
            "ADD tags :more, price :half",
            json!({ ":more": { "SS": ["c"] }, ":half": n("0.25") }),
            "UPDATED_NEW",
        ),
    )
    .await
    .unwrap();
    let mut tags: Vec<&str> = answer["Attributes"]["tags"]["SS"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tag| tag.as_str().unwrap())
        .collect();
    tags.sort_unstable();
    assert_eq!(tags, ["a", "b", "c"]);
    assert_eq!(answer["Attributes"]["price"], n("1.75"));
    assert!(answer["Attributes"].get("parts").is_none());

    let answer = call(
        "UpdateItem",
        update(
            "DELETE tags :all",
            json!({ ":all": { "SS": ["a", "b", "c"] } }),
            "ALL_NEW",
        ),
    )
    .await
    .unwrap();
    assert!(answer["Attributes"].get("tags").is_none());

    let answer = call(
        "UpdateItem",
        update(
            "SET parts = list_append(parts, :more), info.nest.deep = info.nest.deep + :one",
            json!({ ":more": { "L": [s("z")] }, ":one": n("1") }),
            "UPDATED_OLD",
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        answer["Attributes"]["parts"],
        json!({ "L": [s("x"), s("y")] })
    );
    assert_eq!(
        answer["Attributes"]["info"]["M"]["nest"]["M"]["deep"],
        n("1")
    );
    call("UpdateItem", update("REMOVE parts[0]", json!({}), "NONE"))
        .await
        .unwrap();

    let item = call("GetItem", json!({ "Key": key })).await.unwrap();
    assert_eq!(item["Item"]["parts"], json!({ "L": [s("y"), s("z")] }));
    assert_eq!(item["Item"]["info"]["M"]["nest"]["M"]["deep"], n("2"));

    // A list element past the end is added at the end.
    call(
        "UpdateItem",
        update("SET parts[9] = :v", json!({ ":v": s("end") }), "NONE"),
    )
    .await
    .unwrap();
    let item = call(
        "GetItem",
        json!({ "Key": key, "ProjectionExpression": "parts[2], info.nest" }),
    )
    .await
    .unwrap();
    assert_eq!(item["Item"]["parts"], json!({ "L": [s("end")] }));
    assert_eq!(
        item["Item"]["info"],
        json!({ "M": { "nest": { "M": { "deep": n("2") } } } })
    );

    // A nested path whose parent doesn't exist can't be set.
    assert_eq!(
        refused(
            "UpdateItem",
            update("SET nowhere.deep = :v", json!({ ":v": n("1") }), "NONE")
        )
        .await,
        "ValidationException"
    );

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn functions_and_comparisons_read_items_as_dynamodb_does(app: Application) {
    let tables = tables().await;
    put(json!({
        "pk": s("p"), "sk": n("1"), "name": s("Grace Hopper"), "tags": { "SS": ["navy", "cobol"] },
        "parts": { "L": [n("7"), s("seven")] }, "bin": { "B": "AAEC" }, "flag": { "BOOL": true },
    }))
    .await;
    let matches = |filter: &str, values: Value| {
        let mut body = json!({ "FilterExpression": filter });
        if values.as_object().is_some_and(|values| !values.is_empty()) {
            body["ExpressionAttributeValues"] = values;
        }
        async move { call("Scan", body).await.unwrap()["Count"].as_u64().unwrap() }
    };

    for (filter, values, expected) in [
        ("contains(#n, :v)", json!({ ":v": s("Hop") }), 1),
        ("contains(tags, :v)", json!({ ":v": s("navy") }), 1),
        ("contains(tags, :v)", json!({ ":v": s("nav") }), 0),
        ("contains(parts, :v)", json!({ ":v": n("7") }), 1),
        ("begins_with(#n, :v)", json!({ ":v": s("Grace") }), 1),
        ("size(#n) = :v", json!({ ":v": n("12") }), 1),
        ("size(tags) = :v", json!({ ":v": n("2") }), 1),
        ("size(parts) > :v", json!({ ":v": n("2") }), 0),
        ("attribute_type(flag, :t)", json!({ ":t": s("BOOL") }), 1),
        ("attribute_type(bin, :t)", json!({ ":t": s("S") }), 0),
        (
            "#n BETWEEN :a AND :b",
            json!({ ":a": s("G"), ":b": s("H") }),
            1,
        ),
        ("absent <> :v", json!({ ":v": s("x") }), 1),
        ("absent = :v", json!({ ":v": s("x") }), 0),
        ("absent < :v", json!({ ":v": s("x") }), 0),
        ("flag = :v", json!({ ":v": n("1") }), 0),
        ("sk IN (:a, :b)", json!({ ":a": n("1.0"), ":b": n("2") }), 1),
        (
            "NOT attribute_exists(absent) AND (flag = :t OR sk > :z)",
            json!({ ":t": { "BOOL": false }, ":z": n("0") }),
            1,
        ),
    ] {
        let filter = filter.replace("#n", "#name");
        let mut values = values;
        let mut body_values = serde_json::Map::new();
        if let Some(object) = values.as_object_mut() {
            body_values = object.clone();
        }
        let count = if filter.contains("#name") {
            let mut body = json!({ "FilterExpression": filter, "ExpressionAttributeNames": { "#name": "name" } });
            if !body_values.is_empty() {
                body["ExpressionAttributeValues"] = Value::Object(body_values);
            }
            call("Scan", body).await.unwrap()["Count"].as_u64().unwrap()
        } else {
            matches(&filter, Value::Object(body_values)).await
        };
        assert_eq!(count, expected, "{filter}");
    }

    // A condition on an item that doesn't exist reads it as empty.
    call(
        "PutItem",
        json!({ "Item": { "pk": s("q"), "sk": n("1") }, "ConditionExpression": "absent <> :v", "ExpressionAttributeValues": { ":v": s("x") } }),
    )
    .await
    .unwrap();
    let old = call(
        "PutItem",
        json!({ "Item": { "pk": s("q"), "sk": n("1"), "v": n("2") }, "ReturnValues": "ALL_OLD" }),
    )
    .await
    .unwrap();
    assert_eq!(old["Attributes"], json!({ "pk": s("q"), "sk": n("1") }));
    let deleted = call(
        "DeleteItem",
        json!({ "Key": { "pk": s("q"), "sk": n("1") }, "ReturnValues": "ALL_OLD" }),
    )
    .await
    .unwrap();
    assert_eq!(deleted["Attributes"]["v"], n("2"));
    let error = call(
        "DeleteItem",
        json!({ "Key": { "pk": s("p"), "sk": n("1") }, "ConditionExpression": "attribute_not_exists(pk)" }),
    )
    .await
    .unwrap_err();
    assert!(error.is_condition_failed());

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn scans_split_into_segments_and_batches_read_many_keys(app: Application) {
    let tables = tables().await;
    for pk in 0..30 {
        put(json!({ "pk": s(&format!("p{pk}")), "sk": n("1") })).await;
    }

    let mut seen = 0;
    for segment in 0..3 {
        let answer = call("Scan", json!({ "Segment": segment, "TotalSegments": 3 }))
            .await
            .unwrap();
        seen += answer["Count"].as_u64().unwrap();
    }
    assert_eq!(seen, 30);

    let connection = laravel_dynamodb::connection(None).unwrap();
    let table = connection.table_name("things");
    let keys: Vec<Value> = (0..5)
        .map(|pk| json!({ "pk": s(&format!("p{pk}")), "sk": n("1") }))
        .collect();
    let answer = connection
        .call(
            "BatchGetItem",
            json!({ "RequestItems": { table.clone(): { "Keys": keys, "ProjectionExpression": "pk" } } }),
        )
        .await
        .unwrap();
    let found = answer["Responses"][&table].as_array().unwrap();
    assert_eq!(found.len(), 5);
    assert!(found.iter().all(|item| item.get("sk").is_none()));
    let duplicate = json!({ "pk": s("p1"), "sk": n("1") });
    let error = connection
        .call(
            "BatchGetItem",
            json!({ "RequestItems": { table: { "Keys": [duplicate.clone(), duplicate] } } }),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some("ValidationException"));

    let _ = app;
    tables.finish().await;
}
