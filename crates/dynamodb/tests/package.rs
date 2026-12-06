//! The crate inside a booted application, against a DynamoDB.
//!
//! The tests run against the in-memory fake. With `DYNAMODB_TEST_ENDPOINT` set, such as
//! `http://127.0.0.1:8000` for DynamoDB Local, they run against that server instead, each test
//! with tables of its own under a prefix of its own, which it drops at the end. They use the
//! `test` connection then, or the `aws` connection signed for `DYNAMODB_TEST_REGION` when that is
//! set too.

use std::collections::BTreeMap;
use std::future::IntoFuture as _;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::foundation::ApplicationBuilder;
use laravel::prelude::*;
use laravel::stream::{StreamExt as _, TryStreamExt};
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_dynamodb::serde_dynamo::string_set::StringSet;
use laravel_dynamodb::{
    AttributeType, AttributeValue, Condition, DynamoDb, DynamoDbConfig, DynamoDbFake,
    DynamoDbServiceProvider, Error, Index, Item, KeySchema, KeyType, Model, Operation, Query,
    Schema, TableDefinition, attr, marshal_item, marshal_value, unmarshal_item,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct User {
    id: String,
    name: String,
    email: String,
    #[serde(default)]
    visits: i64,
    nickname: Option<String>,
    created_at: Option<Timestamp>,
    updated_at: Option<Timestamp>,
}

impl Model for User {
    const TABLE: &'static str = "users";
    const KEY: KeySchema = KeySchema::hash("id", KeyType::String);
    const INDEXES: &'static [Index] = &[Index::global(
        "email_index",
        KeySchema::hash("email", KeyType::String),
    )];
    const TIMESTAMPS: bool = true;
}

fn user(id: &str, name: &str) -> User {
    User {
        id: id.to_owned(),
        name: name.to_owned(),
        email: format!("{}@example.com", name.to_lowercase()),
        visits: 0,
        nickname: None,
        created_at: None,
        updated_at: None,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Order {
    customer_id: String,
    order_id: String,
    status: String,
    total: u32,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    details: BTreeMap<String, String>,
    #[serde(default)]
    version: u32,
}

impl Model for Order {
    const TABLE: &'static str = "orders";
    const KEY: KeySchema =
        KeySchema::hash("customer_id", KeyType::String).range("order_id", KeyType::String);
    const INDEXES: &'static [Index] = &[
        Index::global(
            "status_index",
            KeySchema::hash("status", KeyType::String).range("total", KeyType::Number),
        ),
        Index::local(
            "customer_total_index",
            KeySchema::hash("customer_id", KeyType::String).range("total", KeyType::Number),
        ),
    ];
}

fn order(customer: &str, id: &str, status: &str, total: u32) -> Order {
    Order {
        customer_id: customer.to_owned(),
        order_id: id.to_owned(),
        status: status.to_owned(),
        total,
        note: None,
        tags: Vec::new(),
        details: BTreeMap::new(),
        version: 1,
    }
}

/// A table with a number as its sort key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Reading {
    sensor: String,
    at: u64,
    value: f64,
}

impl Model for Reading {
    const TABLE: &'static str = "readings";
    const KEY: KeySchema = KeySchema::hash("sensor", KeyType::String).range("at", KeyType::Number);
}

/// A counter with a set, and a global scope that hides archived pages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PageView {
    path: String,
    #[serde(default)]
    views: i64,
    #[serde(default, with = "laravel_dynamodb::serde_dynamo::string_set")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    referrers: Vec<String>,
    #[serde(default)]
    archived: bool,
}

impl Model for PageView {
    const TABLE: &'static str = "page_views";
    const KEY: KeySchema = KeySchema::hash("path", KeyType::String);

    fn global_scope(query: Query<Self>) -> Query<Self> {
        query.where_eq("archived", false)
    }
}

fn page(path: &str, views: i64) -> PageView {
    PageView {
        path: path.to_owned(),
        views,
        referrers: Vec::new(),
        archived: false,
    }
}

static TESTS: AtomicUsize = AtomicUsize::new(0);

fn endpoint() -> Option<String> {
    std::env::var("DYNAMODB_TEST_ENDPOINT")
        .ok()
        .filter(|endpoint| !endpoint.is_empty())
}

fn configure() -> ApplicationBuilder {
    let mut builder = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(DynamoDbServiceProvider);
        })
        .with_config(|config, _| {
            config
                .section_mut::<DynamoDbConfig>()
                .table::<User>()
                .table::<Order>()
                .table::<Reading>()
                .table::<PageView>();
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.get("/orders/{customer}/{order}", show_order);
                route.post("/orders", store_order);
                route.post("/orders/{customer}/{order}/pay", pay_order);
                route.get("/customers/{customer}/orders", customer_orders);
            });
        });

    if let Some(endpoint) = endpoint() {
        let test = TESTS.fetch_add(1, Ordering::SeqCst);
        builder = match std::env::var("DYNAMODB_TEST_REGION") {
            // The `aws` connection, sent to the endpoint and signed for a real region.
            Ok(region) => builder
                .with_env("DYNAMODB_CONNECTION", "aws")
                .with_env("DYNAMODB_ENDPOINT", endpoint)
                .with_env("DYNAMODB_REGION", region)
                .with_env("DYNAMODB_KEY", "AKIDLOCALTEST")
                .with_env("DYNAMODB_SECRET", "local-test-secret"),
            // The PHP package's `test` connection, as DynamoDB Local is used.
            Err(_) => builder
                .with_env("DYNAMODB_CONNECTION", "test")
                .with_env("DYNAMODB_LOCAL_ENDPOINT", endpoint),
        }
        .with_env(
            "DYNAMODB_TABLE_PREFIX",
            format!("t{}_{test}_", std::process::id()),
        );
    }
    builder
}

fn create() -> Application {
    configure().create()
}

/// The tables the test application registers.
fn registered() -> Vec<TableDefinition> {
    DynamoDb::current()
        .expect("the provider is registered")
        .config()
        .tables()
        .to_vec()
}

/// The tables of one test: in memory, or on the server under the test's own prefix.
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

async fn show_order(
    Params((customer, id)): Params<(String, String)>,
) -> laravel::Result<Json<Order>> {
    Ok(Json(Order::find_or_fail((customer, id)).await?))
}

#[laravel::input]
struct NewOrder {
    customer_id: String,
    order_id: String,
    status: String,
    total: u32,
}

async fn store_order(request: Request) -> laravel::Result<(StatusCode, Json<Order>)> {
    let input: NewOrder = request.json()?;
    let order = order(
        &input.customer_id,
        &input.order_id,
        &input.status,
        input.total,
    );
    Ok((StatusCode::CREATED, Json(Order::create(order).await?)))
}

async fn pay_order(
    Params((customer, id)): Params<(String, String)>,
) -> laravel::Result<Json<Order>> {
    let order = Order::update_by_key((customer, id))
        .when(attr("status").eq("open"))
        .set("status", "paid")
        .await?;
    Ok(Json(order))
}

#[laravel::query]
struct Listing {
    cursor: Option<String>,
}

async fn customer_orders(
    Params(customer): Params<String>,
    laravel::http::Query(listing): laravel::http::Query<Listing>,
) -> laravel::Result<Json<laravel_dynamodb::Page<Order>>> {
    let page = Order::query()
        .where_eq("customer_id", customer)
        .after_cursor(listing.cursor.as_deref())
        .page(2)
        .await?;
    Ok(Json(page))
}

fn ids(orders: &[Order]) -> Vec<&str> {
    orders.iter().map(|order| order.order_id.as_str()).collect()
}

fn sorted_ids(orders: &[Order]) -> Vec<String> {
    let mut ids: Vec<String> = orders.iter().map(|order| order.order_id.clone()).collect();
    ids.sort();
    ids
}

async fn seed_orders() -> Vec<Order> {
    let mut orders = vec![
        order("c-1", "o-1", "open", 10),
        order("c-1", "o-2", "paid", 250),
        order("c-1", "o-3", "paid", 40),
        order("c-1", "o-4", "sent", 120),
        order("c-2", "o-1", "paid", 75),
        order("c-2", "o-2", "open", 300),
    ];
    orders[1].note = Some("gift wrap".to_owned());
    orders[1].tags = vec!["gift".to_owned(), "priority".to_owned()];
    orders[3].tags = vec!["priority".to_owned()];
    orders[3]
        .details
        .insert("color".to_owned(), "red".to_owned());
    Order::save_many(&mut orders).await.unwrap();
    orders
}

#[laravel::test(app = create)]
async fn a_model_is_created_and_found_by_its_simple_or_composite_key(app: Application) {
    let tables = tables().await;

    let created = User::create(user("u-1", "Ada")).await.unwrap();
    assert_eq!(created.name, "Ada");
    assert!(created.created_at.is_some());
    assert_eq!(created.created_at, created.updated_at);

    let found = User::find("u-1").await.unwrap().unwrap();
    assert_eq!(found, created);
    assert_eq!(User::find("u-404").await.unwrap(), None);

    Order::create(order("c-1", "o-1", "open", 10))
        .await
        .unwrap();
    let found = Order::find(("c-1", "o-1")).await.unwrap().unwrap();
    assert_eq!(found.total, 10);
    assert!(Order::find(("c-1", "o-2")).await.unwrap().is_none());

    let missing = Order::find_or_fail(("c-1", "o-2")).await.unwrap_err();
    assert_eq!(
        missing.to_string(),
        "No Order matches customer_id = \"c-1\", order_id = \"o-2\"."
    );
    assert!(matches!(
        Order::find("c-1").await.unwrap_err(),
        Error::InvalidKey { .. }
    ));

    #[derive(Debug, PartialEq, Deserialize)]
    struct Summary {
        status: String,
        total: u32,
        customer_id: Option<String>,
    }
    let partial: Option<Summary> = Order::find(("c-1", "o-1"))
        .select_as(["status", "total"])
        .await
        .unwrap();
    assert_eq!(
        partial.unwrap(),
        Summary {
            status: "open".to_owned(),
            total: 10,
            customer_id: None,
        }
    );

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn create_refuses_an_existing_key_unless_it_may_replace(app: Application) {
    let tables = tables().await;

    Order::create(order("c-1", "o-1", "open", 10))
        .await
        .unwrap();
    let error = Order::create(order("c-1", "o-1", "paid", 99))
        .await
        .unwrap_err();
    assert!(error.is_condition_failed());
    assert_eq!(error.code(), Some("ConditionalCheckFailedException"));
    assert_eq!(
        Order::find(("c-1", "o-1")).await.unwrap().unwrap().total,
        10
    );

    Order::create(order("c-1", "o-1", "paid", 99))
        .or_replace()
        .await
        .unwrap();
    assert_eq!(
        Order::find(("c-1", "o-1")).await.unwrap().unwrap().total,
        99
    );

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn save_writes_the_whole_item_and_keeps_its_timestamps(app: Application) {
    let tables = tables().await;

    let mut ada = user("u-1", "Ada");
    ada.save().await.unwrap();
    let created_at = ada.created_at.expect("save sets created_at");
    assert!(ada.updated_at.is_some());

    ada.name = "Ada Lovelace".to_owned();
    ada.nickname = Some("Countess".to_owned());
    ada.save().await.unwrap();
    assert_eq!(ada.created_at, Some(created_at));
    assert!(ada.updated_at >= Some(created_at));

    let stored = User::find("u-1").await.unwrap().unwrap();
    assert_eq!(stored.name, "Ada Lovelace");
    assert_eq!(stored.nickname.as_deref(), Some("Countess"));

    // A `None` is left out of the item instead of being written as NULL.
    ada.nickname = None;
    ada.save().await.unwrap();
    let raw = laravel_dynamodb::table("users")
        .set("Key", marshal_item(&json!({ "id": "u-1" })).unwrap())
        .get_item()
        .await
        .unwrap();
    assert!(raw["Item"].get("nickname").is_none());
    assert_eq!(raw["Item"]["name"], json!({ "S": "Ada Lovelace" }));
    // Saved again from the model, the times keep their form, so they sort as text.
    for name in ["created_at", "updated_at"] {
        let stamp = raw["Item"][name]["S"].as_str().unwrap();
        assert_eq!(stamp.len(), "2026-12-07T12:00:00.000000Z".len(), "{stamp}");
        assert!(stamp.ends_with('Z'));
    }
    let stored = User::find("u-1").await.unwrap().unwrap();
    assert_eq!(stored.created_at, Some(created_at));

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn writes_with_a_condition_fail_when_it_doesnt_hold(app: Application) {
    let tables = tables().await;

    let mut first = Order::create(order("c-1", "o-1", "open", 10))
        .await
        .unwrap();
    let mut second = first.clone();

    // Optimistic locking: the first writer wins, the second sees a changed version.
    first.version = 2;
    first.save().when(attr("version").eq(1)).await.unwrap();
    second.version = 2;
    let error = second.save().when(attr("version").eq(1)).await.unwrap_err();
    assert!(
        matches!(error, Error::ConditionFailed { ref operation, .. } if operation == "PutItem")
    );

    let mut stranger = order("c-9", "o-9", "open", 1);
    assert!(
        stranger
            .save()
            .if_exists()
            .await
            .unwrap_err()
            .is_condition_failed()
    );
    stranger.save().unless_exists().await.unwrap();
    assert!(
        stranger
            .save()
            .unless_exists()
            .await
            .unwrap_err()
            .is_condition_failed()
    );

    let error = first
        .delete()
        .when(attr("status").eq("paid"))
        .await
        .unwrap_err();
    assert!(
        matches!(error, Error::ConditionFailed { ref operation, .. } if operation == "DeleteItem")
    );
    assert!(Order::find(("c-1", "o-1")).await.unwrap().is_some());

    let error = Order::update_by_key(("c-1", "o-1"))
        .when(attr("total").gt(100))
        .set("status", "paid")
        .await
        .unwrap_err();
    assert!(error.is_condition_failed());

    first
        .delete()
        .when(attr("status").eq("open"))
        .await
        .unwrap();
    assert!(Order::find(("c-1", "o-1")).await.unwrap().is_none());
    assert!(
        Order::destroy(("c-1", "o-1"))
            .if_exists()
            .await
            .unwrap_err()
            .is_condition_failed()
    );
    Order::destroy(("c-1", "o-1")).await.unwrap();

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn an_update_changes_some_attributes_and_reads_the_item_back(app: Application) {
    let tables = tables().await;

    let mut stored = Order::create(order("c-1", "o-1", "open", 10))
        .await
        .unwrap();
    stored
        .update()
        .set("status", "paid")
        .set("details.color", "blue")
        .set_if_missing("note", "first note")
        .append("tags", ["gift"])
        .increment("total", 5)
        .await
        .unwrap();
    assert_eq!(stored.status, "paid");
    assert_eq!(stored.total, 15);
    assert_eq!(stored.note.as_deref(), Some("first note"));
    assert_eq!(stored.tags, ["gift"]);
    assert_eq!(stored.details["color"], "blue");

    let changed = Order::update_by_key(("c-1", "o-1"))
        .set_if_missing("note", "second note")
        .prepend("tags", ["first"])
        .decrement("total", 3)
        .remove("details.color")
        .await
        .unwrap();
    assert_eq!(changed.note.as_deref(), Some("first note"));
    assert_eq!(changed.tags, ["first", "gift"]);
    assert_eq!(changed.total, 12);
    assert!(changed.details.is_empty());

    // An update of a key that has no item fails, unless it may create one.
    assert!(
        Order::update_by_key(("c-1", "o-404"))
            .set("status", "paid")
            .await
            .unwrap_err()
            .is_condition_failed()
    );
    let created = Order::update_by_key(("c-1", "o-404"))
        .set("status", "draft")
        .set("total", 0)
        .upsert()
        .await
        .unwrap();
    assert_eq!((created.status.as_str(), created.total), ("draft", 0));

    // Timestamps: an update touches updated_at, and an upsert sets created_at once.
    let mut ada = User::create(user("u-1", "Ada")).await.unwrap();
    let before = ada.updated_at;
    ada.update().set("name", "Ada L.").await.unwrap();
    assert_eq!(ada.name, "Ada L.");
    assert!(ada.updated_at >= before);
    let fresh = User::update_by_key("u-2")
        .set("name", "Grace")
        .set("email", "grace@example.com")
        .upsert()
        .await
        .unwrap();
    assert!(fresh.created_at.is_some() && fresh.updated_at.is_some());

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn counters_and_sets_change_atomically(app: Application) {
    let tables = tables().await;

    let mut home = PageView::create(page("/", 0)).await.unwrap();
    home.increment("views", 1).await.unwrap();
    assert_eq!(home.views, 1);

    // Twenty increments at once lose nothing.
    let increments =
        (0..20).map(|_| async { PageView::update_by_key("/").increment("views", 1).await });
    let results = futures_join(increments).await;
    assert!(results.iter().all(Result::is_ok));
    home.refresh().await.unwrap();
    assert_eq!(home.views, 21);

    home.decrement("views", 6).await.unwrap();
    assert_eq!(home.views, 15);

    // A counter that doesn't exist yet starts at 0.
    let fresh = PageView::update_by_key("/new")
        .increment("views", 3)
        .upsert()
        .await
        .unwrap();
    assert_eq!(fresh.views, 3);

    let with_set = PageView::update_by_key("/")
        .add("referrers", StringSet(vec!["google", "bing"]))
        .add("views", 10)
        .await
        .unwrap();
    let mut referrers = with_set.referrers.clone();
    referrers.sort();
    assert_eq!(referrers, ["bing", "google"]);
    assert_eq!(with_set.views, 25);
    let without = PageView::update_by_key("/")
        .delete_from_set("referrers", StringSet(vec!["bing"]))
        .await
        .unwrap();
    assert_eq!(without.referrers, ["google"]);

    let _ = app;
    tables.finish().await;
}

/// Run the futures at once, on the test's thread.
async fn futures_join<F: std::future::Future>(
    futures: impl IntoIterator<Item = F>,
) -> Vec<F::Output> {
    laravel::stream::iter(futures)
        .buffer_unordered(20)
        .collect()
        .await
}

#[laravel::test(app = create)]
async fn attributes_are_removed_from_a_model_or_through_a_query(app: Application) {
    let tables = tables().await;
    let orders = seed_orders().await;

    let mut sent = orders[3].clone();
    sent.remove_attributes(["details.color", "tags[0]"])
        .await
        .unwrap();
    assert!(sent.details.is_empty());
    assert!(sent.tags.is_empty());

    let changed = Order::query()
        .where_eq("customer_id", "c-1")
        .where_eq("order_id", "o-2")
        .remove_attributes(["note", "tags"])
        .await
        .unwrap();
    assert_eq!(changed.note, None);
    assert!(changed.tags.is_empty());
    assert_eq!(
        Order::find(("c-1", "o-2")).await.unwrap().unwrap().note,
        None
    );

    let error = Order::query()
        .where_eq("customer_id", "c-1")
        .remove_attributes(["note"])
        .await
        .unwrap_err();
    assert!(matches!(error, Error::InvalidRequest(_)));

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn every_comparison_finds_its_items(app: Application) {
    let tables = tables().await;
    seed_orders().await;
    let c1 = || Order::query().where_eq("customer_id", "c-1");

    let cases: Vec<(Query<Order>, Vec<&str>)> = vec![
        (c1().where_eq("status", "paid"), vec!["o-2", "o-3"]),
        (c1().where_ne("status", "paid"), vec!["o-1", "o-4"]),
        (c1().where_gt("total", 40), vec!["o-2", "o-4"]),
        (c1().where_ge("total", 40), vec!["o-2", "o-3", "o-4"]),
        (c1().where_lt("total", 40), vec!["o-1"]),
        (c1().where_le("total", 40), vec!["o-1", "o-3"]),
        (c1().where_between("total", 40, 120), vec!["o-3", "o-4"]),
        (c1().where_begins_with("status", "pa"), vec!["o-2", "o-3"]),
        (c1().where_contains("note", "wrap"), vec!["o-2"]),
        (c1().where_contains("tags", "priority"), vec!["o-2", "o-4"]),
        (
            c1().where_not_contains("tags", "gift"),
            vec!["o-1", "o-3", "o-4"],
        ),
        (
            c1().where_in("status", ["open", "sent"]),
            vec!["o-1", "o-4"],
        ),
        (c1().where_exists("note"), vec!["o-2"]),
        (c1().where_not_exists("note"), vec!["o-1", "o-3", "o-4"]),
        (c1().where_exists("details.color"), vec!["o-4"]),
        (c1().where_eq("details.color", "red"), vec!["o-4"]),
        (c1().where_eq("tags[1]", "priority"), vec!["o-2"]),
        (
            c1().filter(attr("tags").size().ge(1) & attr("total").is_type(AttributeType::Number)),
            vec!["o-2", "o-4"],
        ),
        (
            c1().where_group(|query| query.where_eq("status", "open").or_where_gt("total", 200)),
            vec!["o-1", "o-2"],
        ),
        (
            c1().filter(!(attr("status").eq("paid") | attr("status").eq("sent"))),
            vec!["o-1"],
        ),
        (
            c1().filter(
                Condition::raw("#r_total > :r_min")
                    .with_name("#r_total", "total")
                    .with_value(":r_min", 100),
            ),
            vec!["o-2", "o-4"],
        ),
        (
            Order::query()
                .where_eq("status", "open")
                .or_where_eq("total", 75),
            vec!["o-1", "o-1", "o-2"],
        ),
        (
            Order::query().where_begins_with("order_id", "o-2"),
            vec!["o-2", "o-2"],
        ),
    ];

    for (query, expected) in cases {
        let description = format!("{:?}", query.to_dynamodb_query().unwrap().query);
        let found = query.get().await.unwrap();
        let mut found = sorted_ids(&found);
        found.sort();
        assert_eq!(found, expected, "{description}");
    }

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn the_query_says_how_it_reads(app: Application) {
    let tables = tables().await;
    seed_orders().await;

    let raw = Order::query()
        .where_eq("customer_id", "c-1")
        .where_eq("order_id", "o-2")
        .to_dynamodb_query()
        .unwrap();
    assert_eq!(raw.op, Operation::GetItem);
    assert_eq!(raw.query["ConsistentRead"], true);
    assert_eq!(
        Order::query()
            .where_eq("customer_id", "c-1")
            .where_eq("order_id", "o-2")
            .get()
            .await
            .unwrap()
            .len(),
        1
    );

    let raw = Order::query()
        .where_eq("customer_id", "c-1")
        .where_begins_with("order_id", "o-")
        .where_eq("status", "paid")
        .to_dynamodb_query()
        .unwrap();
    assert_eq!(raw.op, Operation::Query);
    assert!(raw.query.get("IndexName").is_none());
    assert_eq!(
        raw.query["KeyConditionExpression"],
        "#customer_id = :v1 AND begins_with(#order_id, :v2)"
    );
    assert_eq!(raw.query["FilterExpression"], "#status = :v3");
    assert!(raw.query["TableName"].as_str().unwrap().ends_with("orders"));

    // A global index: the status, and the total as its sort key.
    let query = Order::query()
        .where_eq("status", "paid")
        .where_gt("total", 50);
    let raw = query.to_dynamodb_query().unwrap();
    assert_eq!(
        (raw.op.clone(), raw.query["IndexName"].clone()),
        (Operation::Query, json!("status_index"))
    );
    let mut found = sorted_ids(&query.get().await.unwrap());
    found.sort();
    assert_eq!(found, ["o-1", "o-2"]);

    // A local index: the customer, and the total as its sort key.
    let query = Order::query()
        .where_eq("customer_id", "c-1")
        .where_between("total", 30, 200);
    assert_eq!(
        query.to_dynamodb_query().unwrap().query["IndexName"],
        "customer_total_index"
    );
    assert_eq!(ids(&query.get().await.unwrap()), ["o-3", "o-4"]);

    // Without a partition key compared with `=`, or with an `or`, it scans.
    assert_eq!(
        Order::query().where_gt("total", 1).operation(),
        Operation::Scan
    );
    assert_eq!(
        Order::query()
            .where_eq("customer_id", "c-1")
            .or_where_eq("customer_id", "c-2")
            .operation(),
        Operation::Scan
    );
    assert_eq!(
        User::query()
            .where_eq("email", "ada@example.com")
            .operation(),
        Operation::Query
    );

    // An index can be chosen, and a scan can run on it.
    let raw = Order::query()
        .with_index("status_index")
        .where_gt("total", 100)
        .to_dynamodb_query()
        .unwrap();
    assert_eq!(raw.op, Operation::Scan);
    assert_eq!(raw.query["IndexName"], "status_index");
    let mut found = sorted_ids(
        &Order::query()
            .with_index("status_index")
            .where_gt("total", 100)
            .get()
            .await
            .unwrap(),
    );
    found.sort();
    assert_eq!(found, ["o-2", "o-2", "o-4"]);

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn queries_order_by_the_sort_key_and_decorate_their_request(app: Application) {
    let tables = tables().await;
    let mut readings: Vec<Reading> = (1..=5)
        .map(|at| Reading {
            sensor: "s-1".to_owned(),
            at,
            value: at as f64 / 2.0,
        })
        .collect();
    Reading::save_many(&mut readings).await.unwrap();

    let ascending = Reading::query()
        .where_eq("sensor", "s-1")
        .get()
        .await
        .unwrap();
    assert_eq!(
        ascending.iter().map(|r| r.at).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5]
    );

    let descending = Reading::query()
        .where_eq("sensor", "s-1")
        .descending()
        .limit(2)
        .get()
        .await
        .unwrap();
    assert_eq!(descending.iter().map(|r| r.at).collect::<Vec<_>>(), [5, 4]);

    let decorated = Reading::query()
        .where_eq("sensor", "s-1")
        .where_between("at", 2, 4)
        .decorate(|raw| raw.query["ScanIndexForward"] = false.into())
        .get()
        .await
        .unwrap();
    assert_eq!(
        decorated.iter().map(|r| r.at).collect::<Vec<_>>(),
        [4, 3, 2]
    );

    // `decorate` may even turn a scan into a query, as the PHP README shows.
    let forced = Reading::query()
        .filter(
            Condition::raw("#r_sensor = :r_sensor")
                .with_name("#r_sensor", "sensor")
                .with_value(":r_sensor", "s-1"),
        )
        .decorate(|raw| {
            raw.op = Operation::Query;
            let filter = raw.query["FilterExpression"].take();
            raw.query["KeyConditionExpression"] = filter;
            if let Some(body) = raw.query.as_object_mut() {
                body.remove("FilterExpression");
            }
        });
    assert_eq!(forced.to_dynamodb_query().unwrap().op, Operation::Query);
    assert_eq!(forced.get().await.unwrap().len(), 5);

    let numbers = Reading::query()
        .where_eq("sensor", "s-1")
        .where_gt("value", 1.5)
        .get()
        .await
        .unwrap();
    assert_eq!(numbers.iter().map(|r| r.at).collect::<Vec<_>>(), [4, 5]);

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn many_items_are_read_a_page_at_a_time(app: Application) {
    let tables = tables().await;
    let mut orders: Vec<Order> = (0..130)
        .map(|n| {
            order(
                "c-big",
                &format!("o-{n:03}"),
                if n % 5 == 0 { "paid" } else { "open" },
                n,
            )
        })
        .collect();
    Order::save_many(&mut orders).await.unwrap();
    let all = || Order::query().where_eq("customer_id", "c-big");

    assert_eq!(all().count().await.unwrap(), 130);
    assert_eq!(all().where_eq("status", "paid").count().await.unwrap(), 26);
    assert_eq!(all().limit(7).count().await.unwrap(), 7);
    assert_eq!(all().get().await.unwrap().len(), 130);

    // Pages follow each other by the last key, with no item twice and none left out.
    let mut seen = Vec::new();
    let mut last = None;
    loop {
        let page = all().after_key(last.clone()).page(25).await.unwrap();
        seen.extend(page.items().iter().map(|order| order.order_id.clone()));
        if !page.has_more() {
            break;
        }
        last = page.last_key().cloned();
    }
    let expected: Vec<String> = (0..130).map(|n| format!("o-{n:03}")).collect();
    assert_eq!(seen, expected);

    // A limit counts the items that match, even when DynamoDB reads more to find them.
    let paid = all()
        .where_eq("status", "paid")
        .limit(10)
        .get()
        .await
        .unwrap();
    assert_eq!(paid.len(), 10);
    assert!(paid.iter().all(|order| order.status == "paid"));
    assert_eq!(paid[9].order_id, "o-045");

    // A filtered page carries on from the last item read, by cursor.
    let first = all().where_eq("status", "paid").page(4).await.unwrap();
    assert_eq!(ids(first.items()), ["o-000", "o-005", "o-010", "o-015"]);
    let cursor = first.next_cursor().unwrap();
    let second = all()
        .where_eq("status", "paid")
        .after_cursor(Some(&cursor))
        .page(4)
        .await
        .unwrap();
    assert_eq!(ids(second.items()), ["o-020", "o-025", "o-030", "o-035"]);

    // `after` takes the last model, for the table and for an index.
    let next = all().after(&orders[2]).limit(2).get().await.unwrap();
    assert_eq!(ids(&next), ["o-003", "o-004"]);
    let by_total = Order::query()
        .where_eq("status", "open")
        .where_ge("total", 100)
        .limit(3)
        .get()
        .await
        .unwrap();
    assert_eq!(
        by_total.iter().map(|o| o.total).collect::<Vec<_>>(),
        [101, 102, 103]
    );
    let after = Order::query()
        .where_eq("status", "open")
        .where_ge("total", 100)
        .after(&by_total[2])
        .limit(2)
        .get()
        .await
        .unwrap();
    assert_eq!(
        after.iter().map(|o| o.total).collect::<Vec<_>>(),
        [104, 106]
    );

    // Scans page too.
    let scanned = Order::query()
        .where_gt("total", 100)
        .page(10)
        .await
        .unwrap();
    assert_eq!(scanned.len(), 10);
    let rest = Order::query()
        .where_gt("total", 100)
        .after_key(scanned.last_key().cloned())
        .get()
        .await
        .unwrap();
    assert_eq!(scanned.len() + rest.len(), 29);

    // Chunks are read as the stream gets to them.
    let mut chunks = all().chunk(40);
    let mut sizes = Vec::new();
    while let Some(chunk) = chunks.try_next().await.unwrap() {
        sizes.push(chunk.len());
    }
    assert_eq!(sizes, [40, 40, 40, 10]);

    assert_eq!(all().first().await.unwrap().unwrap().order_id, "o-000");
    assert!(
        all()
            .where_eq("status", "void")
            .first()
            .await
            .unwrap()
            .is_none()
    );
    let error = all()
        .where_eq("status", "void")
        .first_or_fail()
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "No Order matches the query `customer_id = \"c-big\" AND status = \"void\"`."
    );

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn batches_read_and_write_many_items(app: Application) {
    let tables = tables().await;
    let mut orders: Vec<Order> = (0..150)
        .map(|n| order("c-batch", &format!("o-{n:03}"), "open", n))
        .collect();
    Order::save_many(&mut orders).await.unwrap();

    // 150 keys take two requests; the items come back in the order of the keys.
    let mut keys: Vec<(String, String)> = (0..150)
        .rev()
        .map(|n| ("c-batch".to_owned(), format!("o-{n:03}")))
        .collect();
    keys.push(("c-batch".to_owned(), "o-999".to_owned()));
    let found = Order::find_many(keys).await.unwrap();
    assert_eq!(found.len(), 150);
    assert_eq!(found[0].order_id, "o-149");
    assert_eq!(found[149].order_id, "o-000");

    Order::destroy_many((0..100).map(|n| ("c-batch", format!("o-{n:03}"))))
        .await
        .unwrap();
    assert_eq!(
        Order::query()
            .where_eq("customer_id", "c-batch")
            .count()
            .await
            .unwrap(),
        50
    );

    let mut grace = user("u-2", "Grace");
    grace.save().await.unwrap();
    laravel_dynamodb::batch_write()
        .put(&order("c-batch", "o-new", "open", 1))
        .delete::<User>("u-2")
        .delete::<Order>(("c-batch", "o-149"))
        .await
        .unwrap();
    assert!(Order::find(("c-batch", "o-new")).await.unwrap().is_some());
    assert!(Order::find(("c-batch", "o-149")).await.unwrap().is_none());
    assert!(User::find("u-2").await.unwrap().is_none());

    // Users saved in a batch get their timestamps.
    let mut users = vec![user("u-3", "Linus"), user("u-4", "Barbara")];
    User::save_many(&mut users).await.unwrap();
    assert!(users.iter().all(|user| user.created_at.is_some()));
    assert_eq!(
        User::find_many(["u-4", "u-3"]).await.unwrap()[0].name,
        "Barbara"
    );

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn scopes_add_to_queries(app: Application) {
    let tables = tables().await;
    let mut pages = vec![page("/a", 3), page("/b", 8), page("/c", 12)];
    pages[2].archived = true;
    PageView::save_many(&mut pages).await.unwrap();

    let visible = PageView::all().await.unwrap();
    assert_eq!(visible.len(), 2);
    assert_eq!(
        PageView::query()
            .without_global_scope()
            .count()
            .await
            .unwrap(),
        3
    );

    fn popular(query: Query<PageView>) -> Query<PageView> {
        query.where_gt("views", 5)
    }
    let found = PageView::query().scope(popular).get().await.unwrap();
    assert_eq!(
        found.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(),
        ["/b"]
    );
    let found = PageView::query()
        .without_global_scope()
        .scope(popular)
        .count()
        .await
        .unwrap();
    assert_eq!(found, 2);

    let mut chunks = PageView::query().chunk(1);
    let mut total = 0;
    while let Some(chunk) = chunks.try_next().await.unwrap() {
        total += chunk.len();
    }
    assert_eq!(total, 2);

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn raw_requests_are_written_as_the_api_reference_writes_them(app: Application) {
    let tables = tables().await;
    seed_orders().await;

    let scanned = laravel_dynamodb::table("orders")
        .set("FilterExpression", "#status = :status")
        .set_expression_attribute_name("#status", "status")
        .set_expression_attribute_value(":status", "paid")
        .scan()
        .await
        .unwrap();
    assert_eq!(scanned["Count"], 3);

    let queried = laravel_dynamodb::table("orders")
        .set("IndexName", "status_index")
        .set("KeyConditionExpression", "#status = :status")
        .set("ProjectionExpression", "order_id, #status")
        .set_expression_attribute_name("#status", "status")
        .set_expression_attribute_value(":status", "open")
        .query()
        .await
        .unwrap();
    assert_eq!(queried["Count"], 2);
    assert!(queried["Items"][0].get("total").is_none());

    laravel_dynamodb::table("orders")
        .set(
            "Key",
            marshal_item(&json!({ "customer_id": "c-1", "order_id": "o-2" })).unwrap(),
        )
        .set("UpdateExpression", "REMOVE #n, #t")
        .set_expression_attribute_name("#n", "note")
        .set_expression_attribute_name("#t", "tags")
        .update_item()
        .await
        .unwrap();
    let changed = Order::find(("c-1", "o-2")).await.unwrap().unwrap();
    assert_eq!((changed.note, changed.tags.len()), (None, 0));

    laravel_dynamodb::table("orders")
        .set(
            "Item",
            marshal_item(&order("c-3", "o-1", "open", 5)).unwrap(),
        )
        .put_item()
        .await
        .unwrap();
    laravel_dynamodb::table("orders")
        .set(
            "Key",
            marshal_item(&json!({ "customer_id": "c-1", "order_id": "o-1" })).unwrap(),
        )
        .delete_item()
        .await
        .unwrap();
    assert!(Order::find(("c-3", "o-1")).await.unwrap().is_some());
    assert!(Order::find(("c-1", "o-1")).await.unwrap().is_none());

    let item = laravel_dynamodb::table("orders")
        .set(
            "Key",
            marshal_item(&json!({ "customer_id": "c-3", "order_id": "o-1" })).unwrap(),
        )
        .get_item()
        .await
        .unwrap();
    let item: Item = serde_json::from_value(item["Item"].clone()).unwrap();
    let read: Order = unmarshal_item(item).unwrap();
    assert_eq!(read.total, 5);
    assert_eq!(
        marshal_value(&5).unwrap(),
        AttributeValue::N("5".to_owned())
    );

    // A refused request says what DynamoDB said.
    let error = laravel_dynamodb::table("orders")
        .set("KeyConditionExpression", "#nope = :nope")
        .query()
        .await
        .unwrap_err();
    assert!(
        matches!(error, Error::Service { ref code, .. } if code == "ValidationException"),
        "{error:?}"
    );
    let error = laravel_dynamodb::table("missing").scan().await.unwrap_err();
    assert!(error.is_missing_table(), "{error:?}");

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn tables_are_created_and_dropped_from_their_models(app: Application) {
    let tables = tables().await;

    assert!(Schema::has::<Order>().await.unwrap());
    let description = Schema::describe::<Order>().await.unwrap().unwrap();
    assert_eq!(
        description["GlobalSecondaryIndexes"][0]["IndexName"],
        "status_index"
    );
    assert_eq!(
        description["LocalSecondaryIndexes"][0]["IndexName"],
        "customer_total_index"
    );
    assert_eq!(description["KeySchema"][1]["AttributeName"], "order_id");
    let names = Schema::tables(None).await.unwrap();
    assert!(names.iter().any(|name| name.ends_with("orders")));

    assert!(Schema::drop_if_exists::<Reading>().await.unwrap());
    assert!(!Schema::has::<Reading>().await.unwrap());
    assert!(!Schema::drop_if_exists::<Reading>().await.unwrap());
    assert!(Schema::create_if_missing::<Reading>().await.unwrap());
    assert!(!Schema::create_if_missing::<Reading>().await.unwrap());
    assert!(
        Schema::create::<Reading>().await.unwrap_err().code() == Some("ResourceInUseException")
    );

    app.command("dynamodb:tables")
        .await
        .assert_successful()
        .assert_output_contains("customer_total_index");
    Schema::drop::<User>().await.unwrap();
    app.command("dynamodb:migrate")
        .await
        .assert_successful()
        .assert_error_output_contains("users on the");
    assert!(Schema::has::<User>().await.unwrap());

    User::create(user("u-1", "Ada")).await.unwrap();
    app.command("dynamodb:migrate --fresh")
        .await
        .assert_successful();
    assert!(User::find("u-1").await.unwrap().is_none());

    tables.finish().await;
}

#[laravel::test(app = create)]
async fn handlers_answer_404_and_409_for_missing_items_and_failed_conditions(app: Application) {
    let tables = tables().await;

    app.get("/api/orders/c-1/o-1").await.assert_not_found();
    app.post("/api/orders")
        .json(order("c-1", "o-1", "open", 10))
        .await
        .assert_status(201)
        .assert_json_path("total", 10);
    app.post("/api/orders")
        .json(order("c-1", "o-1", "open", 10))
        .await
        .assert_status(409);
    app.get("/api/orders/c-1/o-1")
        .await
        .assert_ok()
        .assert_json_path("status", "open");
    app.post("/api/orders/c-1/o-1/pay")
        .await
        .assert_ok()
        .assert_json_path("status", "paid");
    app.post("/api/orders/c-1/o-1/pay").await.assert_status(409);

    for n in 2..=5 {
        Order::create(order("c-1", &format!("o-{n}"), "open", n))
            .await
            .unwrap();
    }
    let first = app
        .get("/api/customers/c-1/orders")
        .await
        .assert_ok()
        .json();
    assert_eq!(first["data"].as_array().unwrap().len(), 2);
    let cursor = first["next_cursor"].as_str().unwrap().to_owned();
    let second = app
        .get(format!("/api/customers/c-1/orders?cursor={cursor}"))
        .await
        .assert_ok()
        .json();
    assert_eq!(second["data"][0]["order_id"], "o-3");
    app.get("/api/customers/c-1/orders?cursor=garbage")
        .await
        .assert_bad_request();

    tables.finish().await;
}

#[laravel::test(app = create)]
async fn concurrent_requests_share_the_connection(app: Application) {
    let tables = tables().await;

    let (a, b) = task::try_join!(
        User::create(user("u-1", "Ada")).into_future(),
        User::create(user("u-2", "Grace")).into_future(),
    )
    .unwrap();
    assert_eq!((a.id.as_str(), b.id.as_str()), ("u-1", "u-2"));
    let found = User::query()
        .where_eq("email", "grace@example.com")
        .get()
        .await
        .unwrap();
    assert_eq!(found.len(), 1);

    let _ = app;
    tables.finish().await;
}

#[laravel::test(app = create)]
async fn the_readme_says_how_a_query_reads(app: Application) {
    let tables = tables().await;

    let raw = Order::query()
        .where_eq("status", "paid")
        .where_gt("total", 100)
        .where_contains("note", "gift")
        .to_dynamodb_query()
        .unwrap();

    assert_eq!(raw.op, Operation::Query);
    assert_eq!(raw.query["IndexName"], "status_index");
    assert_eq!(
        raw.query["KeyConditionExpression"],
        "#status = :v1 AND #total > :v2"
    );
    assert_eq!(raw.query["FilterExpression"], "contains(#note, :v3)");
    assert_eq!(
        Order::query().where_gt("total", 100).operation(),
        Operation::Scan
    );

    let _ = app;
    tables.finish().await;
}
