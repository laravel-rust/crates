//! The fake's own methods, for your application's tests.

use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel_dynamodb::{
    AttributeValue, DynamoDbConfig, DynamoDbServiceProvider, Index, KeySchema, KeyType, Model,
    Schema,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// The README's `Article`, as "Defining models" writes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Article {
    id: String,
    title: String,
    author_name: String,
    #[serde(default)]
    views: u32,
    #[serde(with = "laravel_dynamodb::serde_dynamo::string_set", default)]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
}

impl Model for Article {
    const TABLE: &'static str = "articles";
    const KEY: KeySchema = KeySchema::hash("id", KeyType::String);
    const INDEXES: &'static [Index] = &[Index::global(
        "author_index",
        KeySchema::hash("author_name", KeyType::String),
    )];
}

fn article(id: &str) -> Article {
    Article {
        id: id.to_owned(),
        title: "Hello".to_owned(),
        author_name: "Bao".to_owned(),
        views: 0,
        tags: Vec::new(),
    }
}

/// A model on another connection, whose table isn't registered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Report {
    day: String,
    total: u64,
}

impl Model for Report {
    const TABLE: &'static str = "reports";
    const KEY: KeySchema = KeySchema::hash("day", KeyType::String);
    const CONNECTION: Option<&'static str> = Some("local");
}

fn create() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(DynamoDbServiceProvider);
        })
        .with_env("DYNAMODB_TABLE_PREFIX", "testing_")
        .with_config(|config, _| {
            config.section_mut::<DynamoDbConfig>().table::<Article>();
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.post("/articles/{id}/view", view);
            });
        })
        .create()
}

/// The README's handler, as "Testing your application" writes it.
async fn view(Params(id): Params<String>) -> laravel::Result<Json<Article>> {
    let article = Article::update_by_key(id).increment("views", 1).await?;

    Ok(Json(article))
}

/// The test in the README's "Testing your application", as it is written there.
#[laravel::test(app = create)]
async fn viewing_an_article_counts_the_view(app: Application) {
    let dynamodb = laravel_dynamodb::fake();
    let article = Article {
        id: "a-1".to_owned(),
        title: "Hello".to_owned(),
        author_name: "Bao".to_owned(),
        views: 0,
        tags: Vec::new(),
    };
    Article::create(article).await.unwrap();

    app.post("/api/articles/a-1/view")
        .await
        .assert_ok()
        .assert_json_path("views", 1);
    app.post("/api/articles/a-2/view").await.assert_status(409);

    dynamodb
        .assert_exists::<Article>("a-1")
        .assert_missing::<Article>("a-2")
        .assert_sent(|request| request.operation == "UpdateItem")
        .assert_not_sent(|request| request.operation == "Scan");
    assert_eq!(dynamodb.item::<Article>("a-1").unwrap().views, 1);
    assert_eq!(
        dynamodb.raw_items::<Article>()[0]["title"],
        AttributeValue::S("Hello".to_owned())
    );
}

#[laravel::test(app = create)]
async fn registered_tables_start_empty_and_keep_what_is_written(app: Application) {
    let dynamodb = laravel_dynamodb::fake();

    assert!(dynamodb.items::<Article>().is_empty());
    Article::create(article("a-1")).await.unwrap();

    app.post("/api/articles/a-1/view")
        .await
        .assert_ok()
        .assert_json_path("views", 1);
    app.post("/api/articles/a-2/view").await.assert_status(409);

    dynamodb
        .assert_exists::<Article>("a-1")
        .assert_missing::<Article>("a-2")
        .assert_sent(|request| {
            request.operation == "UpdateItem"
                && request.table() == Some("testing_articles")
                && request.body["UpdateExpression"]
                    .as_str()
                    .is_some_and(|update| update.starts_with("SET #views = if_not_exists"))
        })
        .assert_not_sent(|request| request.operation == "Scan")
        .assert_sent_count(3);
    assert_eq!(dynamodb.item::<Article>("a-1").unwrap().views, 1);
    assert_eq!(
        dynamodb.raw_items::<Article>()[0]["title"],
        AttributeValue::S("Hello".to_owned())
    );
}

#[laravel::test(app = create)]
async fn a_failure_can_be_staged_for_the_next_request(app: Application) {
    let dynamodb = laravel_dynamodb::fake();
    dynamodb.fail_next("PutItem", "ProvisionedThroughputExceededException");

    let error = Article::create(article("a-1")).await.unwrap_err();
    assert!(error.is_throttled());
    dynamodb.assert_missing::<Article>("a-1");

    // Only the next one.
    Article::create(article("a-1")).await.unwrap();
    dynamodb.assert_exists::<Article>("a-1");

    let _ = app;
}

#[laravel::test(app = create)]
async fn tables_of_other_connections_are_created_when_asked(app: Application) {
    let dynamodb = laravel_dynamodb::fake();

    let error = Report::find("2026-12-07").await.unwrap_err();
    assert!(error.is_missing_table(), "{error:?}");

    dynamodb.create_table::<Report>();
    Report::create(Report {
        day: "2026-12-07".to_owned(),
        total: 3,
    })
    .await
    .unwrap();
    assert_eq!(dynamodb.items::<Report>().len(), 1);
    dynamodb.assert_sent(|request| request.connection == "local" && request.operation == "PutItem");

    // Each connection has tables of its own.
    assert_eq!(
        Schema::tables(Some("local")).await.unwrap(),
        ["testing_reports"]
    );
    assert_eq!(Schema::tables(None).await.unwrap(), ["testing_articles"]);

    let _ = app;
}

#[laravel::test(app = create)]
async fn each_test_application_has_tables_of_its_own(app: Application) {
    let dynamodb = laravel_dynamodb::fake();
    assert!(dynamodb.items::<Article>().is_empty());
    assert_eq!(
        laravel_dynamodb::table("articles").scan().await.unwrap()["Count"],
        json!(0)
    );

    let _ = app;
}
