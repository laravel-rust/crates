//! The crate inside a booted application, with Elasticsearch faked by the HTTP client's
//! fake: the requests each call sends, as Elasticsearch's API documents them, what is read
//! from its answers and its errors, the settings, and the console commands.

use std::io::Write;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::Method;
use laravel::http::client::{self, Request as Sent};
use laravel::testing::prelude::*;
use laravel_elasticsearch::{
    ConnectionConfig, Credentials, Elasticsearch, ElasticsearchConfig,
    ElasticsearchServiceProvider, Error, Verification,
};
use serde_json::{Value, json};

const HOST: &str = "http://localhost:9200";

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ElasticsearchServiceProvider::new());
        })
}

fn create() -> Application {
    configure().create()
}

/// The settings an application reads from these variables.
fn settings<const N: usize>(envs: [(&str, &str); N]) -> ElasticsearchConfig {
    let app = configure().with_envs(envs).create();

    app.config().section::<ElasticsearchConfig>().clone()
}

/// What was sent, as `METHOD url`.
fn lines(sent: &[Sent]) -> Vec<String> {
    sent.iter()
        .map(|request| format!("{} {}", request.method(), request.url()))
        .collect()
}

fn acknowledged() -> Value {
    json!({ "acknowledged": true })
}

// The settings.

#[test]
fn the_connection_is_read_from_the_environment() {
    let defaults = settings([]);
    assert_eq!(defaults.default, "default");
    assert_eq!(defaults.connections["default"], ConnectionConfig::default());
    assert_eq!(defaults.connections["default"].hosts, [HOST]);
    assert!(!defaults.logs.enabled);
    assert_eq!(defaults.logs.index, "logs-laravel-testing");

    let one = settings([
        ("ELASTICSEARCH_HOST", "search.internal"),
        ("ELASTICSEARCH_PORT", "9243"),
        ("ELASTICSEARCH_SCHEME", "https"),
    ]);
    assert_eq!(
        one.connections["default"].hosts,
        ["https://search.internal:9243"]
    );

    let several = settings([
        ("ELASTICSEARCH_HOSTS", "https://es-1:9200, es-2 ,es-3:9201/"),
        ("ELASTICSEARCH_HOST", "ignored"),
    ]);
    assert_eq!(
        several.connections["default"].hosts,
        ["https://es-1:9200", "http://es-2:9200", "http://es-3:9201"]
    );

    // Elastic Cloud: the deployment's address is in its Cloud ID.
    let cloud = settings([
        (
            "ELASTICSEARCH_CLOUD_ID",
            "shop:dXMtZWFzdC0xLmF3cy5mb3VuZC5pbyRhYmMxMjMkZGVmNDU2",
        ),
        ("ELASTICSEARCH_HOST", "ignored"),
    ]);
    assert_eq!(
        cloud.connections["default"].hosts,
        ["https://abc123.us-east-1.aws.found.io"]
    );

    let tuned = settings([
        ("ELASTICSEARCH_TIMEOUT", "5"),
        ("ELASTICSEARCH_RETRIES", "3"),
        ("ELASTICSEARCH_CONNECTION", "analytics"),
    ]);
    assert_eq!(tuned.connections["default"].timeout.as_secs(), 5);
    assert_eq!(tuned.connections["default"].retries, Some(3));
    assert_eq!(tuned.default, "analytics");
}

#[test]
fn credentials_and_certificate_checks_are_read_from_the_environment() {
    let of = |envs: &[(&str, &str)]| {
        let app = configure().with_envs(envs.to_vec()).create();
        app.config().section::<ElasticsearchConfig>().connections["default"].clone()
    };

    assert_eq!(of(&[]).credentials, Credentials::None);
    assert_eq!(
        of(&[
            ("ELASTICSEARCH_USER", "elastic"),
            ("ELASTICSEARCH_PASS", "secret")
        ])
        .credentials,
        Credentials::Basic {
            username: "elastic".to_owned(),
            password: "secret".to_owned()
        }
    );
    assert_eq!(
        of(&[
            ("ELASTICSEARCH_USER", "elastic"),
            ("ELASTICSEARCH_PASSWORD", "other")
        ])
        .credentials,
        Credentials::Basic {
            username: "elastic".to_owned(),
            password: "other".to_owned()
        }
    );
    // An encoded key as Kibana hands it out, and the PHP package's id and key.
    assert_eq!(
        of(&[("ELASTICSEARCH_API_KEY", "ZW5jb2RlZA==")]).credentials,
        Credentials::ApiKey("ZW5jb2RlZA==".to_owned())
    );
    assert_eq!(
        of(&[
            ("ELASTICSEARCH_API_ID", "id"),
            ("ELASTICSEARCH_API_KEY", "key"),
            ("ELASTICSEARCH_USER", "ignored")
        ])
        .credentials,
        Credentials::ApiKey("aWQ6a2V5".to_owned())
    );
    assert_eq!(
        of(&[("ELASTICSEARCH_TOKEN", "service-token")]).credentials,
        Credentials::Bearer("service-token".to_owned())
    );

    assert_eq!(of(&[]).verification, Verification::System);
    assert_eq!(
        of(&[("ELASTICSEARCH_SSL_VERIFICATION", "true")]).verification,
        Verification::System
    );
    assert_eq!(
        of(&[("ELASTICSEARCH_SSL_VERIFICATION", "false")]).verification,
        Verification::None
    );
    assert_eq!(
        of(&[(
            "ELASTICSEARCH_SSL_VERIFICATION",
            "/etc/elasticsearch/certs/http_ca.crt"
        )])
        .verification,
        Verification::CaFile("/etc/elasticsearch/certs/http_ca.crt".into())
    );
}

#[test]
fn the_log_s_settings_are_read_from_the_environment() {
    let logs = settings([
        ("APP_NAME", "Shop"),
        ("APP_ENV", "production"),
        ("APP_VERSION", "3.1.0"),
        ("ELASTICSEARCH_LOGS", "true"),
        ("ELASTICSEARCH_LOGS_LEVEL", "warn"),
        ("ELASTICSEARCH_LOGS_CONNECTION", "logs"),
        ("ELASTICSEARCH_LOGS_BATCH", "50"),
        ("ELASTICSEARCH_LOGS_BUFFER", "2000"),
        ("ELASTICSEARCH_LOGS_FLUSH_SECONDS", "10"),
    ])
    .logs;

    assert!(logs.enabled);
    assert_eq!(logs.index, "logs-laravel-production");
    assert_eq!(
        (
            logs.service.as_str(),
            logs.environment.as_str(),
            logs.version.as_deref()
        ),
        ("Shop", "production", Some("3.1.0"))
    );
    assert_eq!(
        (logs.level.as_deref(), logs.connection.as_deref()),
        (Some("warn"), Some("logs"))
    );
    assert_eq!(
        (logs.batch, logs.buffer, logs.flush.as_secs()),
        (50, 2_000, 10)
    );

    let named = settings([
        ("ELASTICSEARCH_LOGS_INDEX", "shop-logs"),
        ("ELASTICSEARCH_LOGS_SERVICE_VERSION", "9"),
    ])
    .logs;
    assert_eq!(
        (named.index.as_str(), named.version.as_deref(), named.level),
        ("shop-logs", Some("9"), None)
    );
}

#[laravel::test]
async fn a_level_that_can_not_be_read_stops_the_application_by_the_setting_s_name() {
    let app = configure()
        .with_envs([
            ("ELASTICSEARCH_LOGS", "true"),
            ("ELASTICSEARCH_LOGS_LEVEL", "verbose"),
        ])
        .create();

    let ran = app.command("elasticsearch:indices").await;
    ran.assert_failed();
    assert!(
        ran.error_output()
            .contains("`ELASTICSEARCH_LOGS_LEVEL` is `verbose`: "),
        "stdout: {}\nstderr: {}",
        ran.output(),
        ran.error_output()
    );
}

#[laravel::test]
async fn a_connection_for_the_log_that_does_not_exist_stops_the_application_too() {
    let app = configure()
        .with_envs([
            ("ELASTICSEARCH_LOGS", "true"),
            ("ELASTICSEARCH_LOGS_CONNECTION", "logging"),
        ])
        .create();

    let ran = app.command("elasticsearch:indices").await;
    ran.assert_failed();
    assert!(
        ran.error_output().contains("`ELASTICSEARCH_LOGS_CONNECTION` is `logging`: no Elasticsearch connection has that name"),
        "{}",
        ran.error_output()
    );

    // With the log off the setting is nobody's business.
    let off = configure()
        .with_envs([("ELASTICSEARCH_LOGS_CONNECTION", "logging")])
        .create();
    off.scope(async || {
        let _http = client::fake().with("*", json!([]));
    })
    .await;
    off.command("elasticsearch:index-exists posts")
        .await
        .assert_error_output_missing("ELASTICSEARCH_LOGS_CONNECTION");
}

fn create_with_a_filter() -> Application {
    configure()
        .with_envs([
            ("ELASTICSEARCH_LOGS", "true"),
            ("ELASTICSEARCH_LOGS_LEVEL", "warning,my_app=debug"),
        ])
        .create()
}

#[laravel::test(app = create_with_a_filter)]
async fn a_level_in_the_words_of_log_level_is_taken(app: Application) {
    let _http = client::fake().with("*", json!([]));

    app.command("elasticsearch:indices")
        .await
        .assert_successful();
}

// The requests.

#[laravel::test(app = create)]
async fn an_index_s_calls_are_elasticsearch_s_own() {
    let http = client::fake()
        .with(
            "*/posts/_mapping",
            json!({ "posts": { "mappings": { "properties": {} } } }),
        )
        .with("*/posts/_settings", json!({ "posts": { "settings": {} } }))
        .with("*", acknowledged());
    let posts = Elasticsearch::index("posts");

    posts.create().await.unwrap();
    posts
        .create_with(json!({ "settings": { "number_of_shards": 1 } }))
        .await
        .unwrap();
    assert!(posts.exists().await.unwrap());
    posts.refresh().await.unwrap();
    posts.mapping().await.unwrap();
    posts
        .put_mapping(json!({ "properties": { "title": { "type": "text" } } }))
        .await
        .unwrap();
    posts.settings().await.unwrap();
    posts
        .put_settings(json!({ "index": { "refresh_interval": "5s" } }))
        .await
        .unwrap();
    posts.put_alias("articles").await.unwrap();
    assert!(posts.has_alias("articles").await.unwrap());
    assert!(posts.delete_alias("articles").await.unwrap());
    assert!(posts.delete().await.unwrap());

    let sent = http.sent();
    assert_eq!(
        lines(&sent),
        [
            format!("PUT {HOST}/posts"),
            format!("PUT {HOST}/posts"),
            format!("HEAD {HOST}/posts"),
            format!("POST {HOST}/posts/_refresh"),
            format!("GET {HOST}/posts/_mapping"),
            format!("PUT {HOST}/posts/_mapping"),
            format!("GET {HOST}/posts/_settings"),
            format!("PUT {HOST}/posts/_settings"),
            format!("PUT {HOST}/posts/_alias/articles"),
            format!("HEAD {HOST}/posts/_alias/articles"),
            format!("DELETE {HOST}/posts/_alias/articles"),
            format!("DELETE {HOST}/posts"),
        ]
    );
    assert!(
        sent[0].body().is_empty(),
        "an index of defaults is created without a body"
    );
    assert_eq!(
        sent[1].data(),
        json!({ "settings": { "number_of_shards": 1 } })
    );
    assert!(sent[3].body().is_empty(), "a refresh takes no body");
    assert_eq!(
        sent[5].data(),
        json!({ "properties": { "title": { "type": "text" } } })
    );
    assert_eq!(
        sent[7].data(),
        json!({ "index": { "refresh_interval": "5s" } })
    );

    // Every request asks for JSON, and says who it is from.
    for request in &sent {
        assert_eq!(request.header("accept"), Some("application/json"));
        assert_eq!(
            request.header("user-agent"),
            Some(concat!("laravel-elasticsearch/", env!("CARGO_PKG_VERSION")))
        );
        assert_eq!(request.header("authorization"), None);
    }
    assert_eq!(sent[1].header("content-type"), Some("application/json"));
}

#[laravel::test(app = create)]
async fn a_document_s_calls_are_elasticsearch_s_own() {
    let http = client::fake()
        .with("*/posts/_source/1", json!({ "title": "Hello" }))
        .with("*/posts/_source/missing", client::response().status(404).json(json!({ "error": { "type": "resource_not_found_exception", "reason": "Document not found [posts]/[missing]" }, "status": 404 })))
        .with("*/posts/_doc/missing", client::response().status(404).json(json!({ "_index": "posts", "_id": "missing", "result": "not_found" })))
        .with("*/posts/_create/taken*", client::response().status(409).json(json!({ "error": { "type": "version_conflict_engine_exception", "reason": "[taken]: version conflict, document already exists" }, "status": 409 })))
        .with("*/posts/_update/missing*", client::response().status(404).json(json!({ "error": { "type": "document_missing_exception", "reason": "[missing]: document missing" }, "status": 404 })))
        .with("*/posts/_count", json!({ "count": 7 }))
        .with("*/posts/_delete_by_query*", json!({ "deleted": 3 }))
        .with("*/posts/_doc", client::response().status(201).json(json!({ "_index": "posts", "_id": "generated-id", "result": "created" })))
        .with("*", json!({ "_index": "posts", "_id": "1", "result": "updated" }));
    let posts = Elasticsearch::index("posts");

    posts.put("1", &json!({ "title": "Hello" })).await.unwrap();
    assert_eq!(
        posts.add(&json!({ "title": "New" })).await.unwrap(),
        "generated-id"
    );
    assert!(
        posts
            .insert("2", &json!({ "title": "Second" }))
            .await
            .unwrap()
    );
    assert!(
        !posts
            .insert("taken", &json!({ "title": "No" }))
            .await
            .unwrap()
    );
    assert_eq!(
        posts.get::<Value>("1").await.unwrap(),
        Some(json!({ "title": "Hello" }))
    );
    assert_eq!(posts.get::<Value>("missing").await.unwrap(), None);
    assert!(posts.has("1").await.unwrap());
    assert!(!posts.has("missing").await.unwrap());
    assert!(posts.update("1", &json!({ "views": 2 })).await.unwrap());
    assert!(
        !posts
            .update("missing", &json!({ "views": 2 }))
            .await
            .unwrap()
    );
    posts.upsert("3", &json!({ "views": 1 })).await.unwrap();
    assert!(posts.remove("1").await.unwrap());
    assert!(!posts.remove("missing").await.unwrap());
    assert_eq!(posts.count().await.unwrap(), 7);
    assert_eq!(
        posts
            .count_where(json!({ "term": { "author": "ada" } }))
            .await
            .unwrap(),
        7
    );
    assert_eq!(
        posts
            .delete_where(json!({ "term": { "author": "ada" } }))
            .await
            .unwrap(),
        3
    );

    let sent = http.sent();
    assert_eq!(
        lines(&sent),
        [
            format!("PUT {HOST}/posts/_doc/1"),
            format!("POST {HOST}/posts/_doc"),
            format!("PUT {HOST}/posts/_create/2"),
            format!("PUT {HOST}/posts/_create/taken"),
            format!("GET {HOST}/posts/_source/1"),
            format!("GET {HOST}/posts/_source/missing"),
            format!("HEAD {HOST}/posts/_doc/1"),
            format!("HEAD {HOST}/posts/_doc/missing"),
            format!("POST {HOST}/posts/_update/1"),
            format!("POST {HOST}/posts/_update/missing"),
            format!("POST {HOST}/posts/_update/3"),
            format!("DELETE {HOST}/posts/_doc/1"),
            format!("DELETE {HOST}/posts/_doc/missing"),
            format!("GET {HOST}/posts/_count"),
            format!("POST {HOST}/posts/_count"),
            format!("POST {HOST}/posts/_delete_by_query"),
        ]
    );
    assert_eq!(sent[0].data(), json!({ "title": "Hello" }));
    assert_eq!(sent[8].data(), json!({ "doc": { "views": 2 } }));
    assert_eq!(
        sent[10].data(),
        json!({ "doc": { "views": 1 }, "doc_as_upsert": true })
    );
    assert_eq!(
        sent[14].data(),
        json!({ "query": { "term": { "author": "ada" } } })
    );
    assert_eq!(
        sent[15].data(),
        json!({ "query": { "term": { "author": "ada" } } })
    );
}

#[laravel::test(app = create)]
async fn a_handle_s_refresh_routing_and_pipeline_go_with_its_writes() {
    let http = client::fake()
        .with("*/_search*", json!({ "hits": { "total": { "value": 0, "relation": "eq" }, "hits": [] } }))
        .with("*/_bulk*", json!({ "took": 1, "errors": false, "items": [{ "index": { "_index": "posts", "_id": "1", "status": 201, "result": "created" } }] }))
        .with("*/_delete_by_query*", json!({ "deleted": 0 }))
        .with("*", json!({ "_id": "1", "result": "created" }));
    let posts = Elasticsearch::index("posts")
        .wait_for_refresh()
        .routing("tenant 7")
        .pipeline("clean");

    posts.put("a/b", &json!({})).await.unwrap();
    posts.remove("1").await.unwrap();
    posts.search(json!({})).await.unwrap();
    posts
        .delete_where(json!({ "match_all": {} }))
        .await
        .unwrap();
    posts
        .bulk()
        .index("1", &json!({ "title": "Hello" }))
        .unwrap()
        .send()
        .await
        .unwrap();
    Elasticsearch::index("posts")
        .refresh_now()
        .put("1", &json!({}))
        .await
        .unwrap();
    Elasticsearch::index("logs-*,metrics-2026.12")
        .search(json!({}))
        .await
        .unwrap();

    let sent = http.sent();
    assert_eq!(
        lines(&sent),
        [
            format!("PUT {HOST}/posts/_doc/a%2Fb?refresh=wait_for&routing=tenant+7&pipeline=clean"),
            format!("DELETE {HOST}/posts/_doc/1?refresh=wait_for&routing=tenant+7"),
            format!("POST {HOST}/posts/_search?routing=tenant+7"),
            // Deleting by a query has no `wait_for`: it refreshes when it is done.
            format!("POST {HOST}/posts/_delete_by_query?refresh=true&routing=tenant+7"),
            format!("POST {HOST}/_bulk?refresh=wait_for&pipeline=clean"),
            format!("PUT {HOST}/posts/_doc/1?refresh=true"),
            format!("POST {HOST}/logs-*,metrics-2026.12/_search"),
        ]
    );
    // In a bulk request the routing is the action's.
    let bulk = String::from_utf8(sent[4].body().to_vec()).unwrap();
    let first: Value = serde_json::from_str(bulk.lines().next().unwrap()).unwrap();
    assert_eq!(
        first,
        json!({ "index": { "_index": "posts", "_id": "1", "routing": "tenant 7" } })
    );
    assert_eq!(sent[4].header("content-type"), Some("application/x-ndjson"));
    assert!(bulk.ends_with('\n'));
}

#[laravel::test(app = create)]
async fn a_search_and_a_bulk_request_are_read() {
    let http = client::fake()
        .with("*/posts/_search", json!({
            "took": 2, "timed_out": false,
            "hits": { "total": { "value": 1, "relation": "eq" }, "max_score": 0.3, "hits": [{ "_index": "posts", "_id": "1", "_score": 0.3, "_source": { "title": "Hello" } }] },
            "aggregations": { "authors": { "buckets": [{ "key": "ada", "doc_count": 1 }] } },
        }))
        .with("*/_search", json!({ "hits": { "total": { "value": 0, "relation": "eq" }, "hits": [] } }))
        .with("*/_bulk", json!({ "took": 5, "errors": true, "items": [
            { "index": { "_index": "posts", "_id": "1", "status": 201, "result": "created" } },
            { "delete": { "_index": "posts", "_id": "2", "status": 404, "result": "not_found" } },
            { "create": { "_index": "comments", "_id": "c1", "status": 409, "error": { "type": "version_conflict_engine_exception", "reason": "exists" } } },
        ] }));

    let found = Elasticsearch::index("posts")
        .search(json!({ "query": { "match": { "title": "hello" } }, "size": 5 }))
        .await
        .unwrap();
    assert_eq!(
        (found.total, found.took, found.hits[0].id.as_str()),
        (1, 2, "1")
    );
    assert_eq!(
        found.aggregation("authors").unwrap()["buckets"][0]["key"],
        "ada"
    );
    assert!(
        Elasticsearch::search(json!({ "query": { "match_all": {} } }))
            .await
            .unwrap()
            .is_empty()
    );

    let written = Elasticsearch::bulk()
        .to("posts")
        .index("1", &json!({ "title": "Hello" }))
        .unwrap()
        .delete("2")
        .to("comments")
        .create(Some("c1"), &json!({ "body": "First" }))
        .unwrap()
        .send()
        .await
        .unwrap();
    assert_eq!(written.took, 5);
    assert_eq!(
        written
            .failures()
            .map(|item| item.id.clone())
            .collect::<Vec<_>>(),
        ["c1"]
    );

    let sent = http.sent();
    assert_eq!(
        sent[0].data(),
        json!({ "query": { "match": { "title": "hello" } }, "size": 5 })
    );
    let bulk: Vec<Value> = String::from_utf8(sent[2].body().to_vec())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        bulk,
        [
            json!({ "index": { "_index": "posts", "_id": "1" } }),
            json!({ "title": "Hello" }),
            json!({ "delete": { "_index": "posts", "_id": "2" } }),
            json!({ "create": { "_index": "comments", "_id": "c1" } }),
            json!({ "body": "First" }),
        ]
    );

    // Nothing to send sends nothing.
    assert!(Elasticsearch::bulk().send().await.unwrap().items.is_empty());
    http.assert_sent_count(3);
}

#[laravel::test(app = create)]
async fn any_api_is_reached_with_a_request_of_your_own() {
    let http = client::fake().with("*", json!({ "ok": true }));

    let answer = Elasticsearch::request(Method::POST, "_snapshot/backups/nightly/_restore")
        .unwrap()
        .query("wait_for_completion", true)
        .query_if("master_timeout", Some("30s"))
        .query_if("ignored", None::<&str>)
        .header("X-Opaque-Id", "restore-1")
        .json(&json!({ "indices": "posts" }))
        .unwrap()
        .send()
        .await
        .unwrap();
    assert_eq!(answer.value().unwrap()["ok"], true);
    Elasticsearch::get("/_cluster/health").await.unwrap();
    Elasticsearch::post("/_aliases", json!({ "actions": [] }))
        .await
        .unwrap();
    Elasticsearch::put(
        "/_index_template/posts",
        json!({ "index_patterns": ["posts-*"] }),
    )
    .await
    .unwrap();
    Elasticsearch::delete("/_index_template/posts")
        .await
        .unwrap();
    Elasticsearch::request(Method::POST, "/_msearch")
        .unwrap()
        .ndjson("{}\n{\"size\":0}")
        .send()
        .await
        .unwrap();

    let sent = http.sent();
    assert_eq!(
        lines(&sent),
        [
            format!(
                "POST {HOST}/_snapshot/backups/nightly/_restore?wait_for_completion=true&master_timeout=30s"
            ),
            format!("GET {HOST}/_cluster/health"),
            format!("POST {HOST}/_aliases"),
            format!("PUT {HOST}/_index_template/posts"),
            format!("DELETE {HOST}/_index_template/posts"),
            format!("POST {HOST}/_msearch"),
        ]
    );
    assert_eq!(sent[0].header("x-opaque-id"), Some("restore-1"));
    assert_eq!(
        sent[5].body(),
        b"{}\n{\"size\":0}\n",
        "the last line is ended for you"
    );
}

// Who the application is.

#[laravel::test(app = create)]
async fn a_point_in_time_is_opened_on_an_index_and_closed_by_its_id() {
    let http = client::fake()
        .with(
            "*/posts/_pit*",
            json!({ "id": "46ToAwMDaWR5", "_shards": { "total": 1, "successful": 1, "skipped": 0, "failed": 0 } }),
        )
        .with(
            "*/_pit",
            client::sequence()
                .push(json!({ "succeeded": true, "num_freed": 1 }))
                .push(client::response().status(404).json(json!({ "succeeded": false, "num_freed": 0 }))),
        );

    let pit = Elasticsearch::index("posts")
        .open_point_in_time("1m")
        .await
        .unwrap();
    assert_eq!(pit, "46ToAwMDaWR5");
    assert!(Elasticsearch::close_point_in_time(&pit).await.unwrap());
    assert!(
        !Elasticsearch::close_point_in_time(&pit).await.unwrap(),
        "closed already"
    );

    let sent = http.sent();
    assert_eq!(
        lines(&sent),
        [
            "POST http://localhost:9200/posts/_pit?keep_alive=1m",
            "DELETE http://localhost:9200/_pit",
            "DELETE http://localhost:9200/_pit",
        ]
    );
    assert_eq!(sent[1].data(), json!({ "id": "46ToAwMDaWR5" }));
}

#[laravel::test]
async fn each_kind_of_credentials_is_the_header_elasticsearch_expects() {
    configure()
        .with_config(|config, _| {
            let connections = &mut config.section_mut::<ElasticsearchConfig>().connections;
            connections.insert(
                "password".to_owned(),
                ConnectionConfig::new(["https://es:9200"]).basic_auth("elastic", "s3cret"),
            );
            connections.insert(
                "key".to_owned(),
                ConnectionConfig::new(["https://es:9200"]).api_key("ZW5jb2RlZA=="),
            );
            connections.insert(
                "pair".to_owned(),
                ConnectionConfig::new(["https://es:9200"]).api_key_pair("id", "key"),
            );
            connections.insert(
                "token".to_owned(),
                ConnectionConfig::new(["https://es:9200"])
                    .bearer("service-token")
                    .header("X-Opaque-Id", "shop"),
            );
        })
        .create()
        .scope(async || {
            let http = client::fake().with(
                "*",
                json!({ "cluster_name": "c", "version": { "number": "9.6.0" } }),
            );

            for name in ["password", "key", "pair", "token", "default"] {
                Elasticsearch::connection(name)
                    .unwrap()
                    .info()
                    .await
                    .unwrap();
            }

            let headers: Vec<Option<String>> = http
                .sent()
                .iter()
                .map(|request| request.header("authorization").map(str::to_owned))
                .collect();
            assert_eq!(
                headers,
                [
                    Some("Basic ZWxhc3RpYzpzM2NyZXQ=".to_owned()),
                    Some("ApiKey ZW5jb2RlZA==".to_owned()),
                    Some("ApiKey aWQ6a2V5".to_owned()),
                    Some("Bearer service-token".to_owned()),
                    None,
                ]
            );
            assert_eq!(http.sent()[3].header("x-opaque-id"), Some("shop"));
            assert_eq!(http.sent()[4].header("x-opaque-id"), None);
        })
        .await;
}

// Nodes, and what goes wrong.

#[laravel::test]
async fn requests_take_the_nodes_in_turn_and_go_on_when_one_fails() {
    configure()
        .with_envs([("ELASTICSEARCH_HOSTS", "http://es-1:9200,http://es-2:9200,http://es-3:9200")])
        .create()
        .scope(async || {
            // Each node its turn.
            let http = client::fake().with("*", json!({}));
            for _ in 0..6 {
                Elasticsearch::get("/_cluster/health").await.unwrap();
            }
            let hosts: Vec<String> = http.sent().iter().map(|request| request.url().replace("/_cluster/health", "")).collect();
            for node in ["http://es-1:9200", "http://es-2:9200", "http://es-3:9200"] {
                assert_eq!(hosts.iter().filter(|host| host.as_str() == node).count(), 2, "{hosts:?}");
            }
            drop(http);

            // A node that doesn't answer, and one that is overloaded: the next one is asked.
            let http = client::fake()
                .with("es-1:9200/*", client::failed_connection())
                .with("es-2:9200/*", client::response().status(503).json(json!({ "error": "overloaded" })))
                .with("es-3:9200/*", json!({ "status": "green" }));
            for _ in 0..3 {
                assert_eq!(Elasticsearch::health().await.unwrap()["status"], "green");
            }
            assert!(http.sent().len() > 3, "some of them had to ask again");
            assert_eq!(http.sent().last().unwrap().url(), "http://es-3:9200/_cluster/health");
            drop(http);

            // Every node away: the error names the last one that was tried.
            let http = client::fake().with("*", client::failed_connection());
            let error = Elasticsearch::info().await.unwrap_err();
            assert!(matches!(error, Error::Unreachable { .. }), "{error}");
            assert!(error.to_string().starts_with("Elasticsearch didn't answer at http://es-"), "{error}");
            http.assert_sent_count(3);
            assert!(!Elasticsearch::ping().await);
            drop(http);

            // Every node overloaded: the last answer is the error.
            let http = client::fake().with("*", client::response().status(503).json(json!({ "error": { "type": "es_rejected_execution_exception", "reason": "rejected execution" }, "status": 503 })));
            let error = Elasticsearch::info().await.unwrap_err();
            assert_eq!((error.status(), error.kind()), (Some(503), Some("es_rejected_execution_exception")));
            http.assert_sent_count(3);
            drop(http);

            // An answer that is Elasticsearch's own "no" is not asked for again.
            let http = client::fake().with("*", client::response().status(400).json(json!({ "error": { "type": "parsing_exception", "reason": "unknown query [matc]" }, "status": 400 })));
            let error = Elasticsearch::index("posts").search(json!({ "query": { "matc": {} } })).await.unwrap_err();
            assert_eq!(error.to_string(), "Elasticsearch answered 400 to POST /posts/_search: unknown query [matc]");
            http.assert_sent_count(1);
        })
        .await;
}

#[laravel::test]
async fn retries_are_as_many_as_the_setting_says() {
    configure()
        .with_envs([
            ("ELASTICSEARCH_HOSTS", "http://es-1:9200,http://es-2:9200"),
            ("ELASTICSEARCH_RETRIES", "0"),
        ])
        .create()
        .scope(async || {
            let http = client::fake().with("*", client::failed_connection());
            assert!(Elasticsearch::info().await.is_err());
            http.assert_sent_count(1);
        })
        .await;

    configure()
        .with_envs([("ELASTICSEARCH_RETRIES", "4")])
        .create()
        .scope(async || {
            // One node, asked again and again: it comes back.
            let http = client::fake().with(
                "*",
                client::sequence()
                    .push(client::failed_connection())
                    .push(503)
                    .push(502)
                    .push(json!({ "cluster_name": "back" })),
            );
            assert_eq!(Elasticsearch::info().await.unwrap().cluster_name, "back");
            http.assert_sent_count(4);
        })
        .await;
}

#[laravel::test(app = create)]
async fn an_error_says_what_elasticsearch_said() {
    let _http = client::fake()
        .with("*/missing/_search", client::response().status(404).json(json!({ "error": { "root_cause": [{ "type": "index_not_found_exception", "reason": "no such index [missing]" }], "type": "index_not_found_exception", "reason": "no such index [missing]", "index": "missing" }, "status": 404 })))
        .with("*/missing/_source/1", client::response().status(404).json(json!({ "error": { "type": "index_not_found_exception", "reason": "no such index [missing]" }, "status": 404 })))
        .with("*/locked*", client::response().status(403).json(json!({ "error": { "type": "security_exception", "reason": "action [indices:data/read/search] is unauthorized for user [reader]" }, "status": 403 })))
        .with("*/proxy*", client::response().status(502).body("<html>Bad Gateway</html>"))
        .with("*/odd/_count", json!({ "acknowledged": true }))
        .with("*/odd/_search", "not json at all");

    let missing = Elasticsearch::index("missing")
        .search(json!({}))
        .await
        .unwrap_err();
    assert!(missing.is_not_found() && !missing.is_conflict() && !missing.is_unauthorized());
    assert_eq!(missing.kind(), Some("index_not_found_exception"));
    let Error::Response {
        body, method, path, ..
    } = &missing
    else {
        panic!("{missing}")
    };
    assert_eq!(
        (method.as_str(), path.as_str()),
        ("POST", "/missing/_search")
    );
    assert_eq!(body["error"]["index"], "missing");

    // A document that isn't there is `None`; an index that isn't there is an error.
    assert!(
        Elasticsearch::index("missing")
            .get::<Value>("1")
            .await
            .unwrap_err()
            .is_not_found()
    );

    let locked = Elasticsearch::index("locked")
        .search(json!({}))
        .await
        .unwrap_err();
    assert!(locked.is_unauthorized());
    assert!(
        locked
            .to_string()
            .contains("is unauthorized for user [reader]"),
        "{locked}"
    );

    let proxy = Elasticsearch::get("/proxy").await.unwrap_err();
    assert_eq!(
        proxy.to_string(),
        "Elasticsearch answered 502 to GET /proxy: <html>Bad Gateway</html>"
    );
    assert_eq!(proxy.kind(), None);

    // Answers of another shape than the call reads.
    assert!(matches!(
        Elasticsearch::index("odd").count().await.unwrap_err(),
        Error::Decode { .. }
    ));
    let unread = Elasticsearch::index("odd")
        .search(json!({}))
        .await
        .unwrap_err();
    assert!(
        unread
            .to_string()
            .starts_with("Elasticsearch's answer to POST /odd/_search couldn't be read"),
        "{unread}"
    );

    let unknown = Elasticsearch::connection("analytics").unwrap_err();
    assert_eq!(
        unknown.to_string(),
        "the Elasticsearch connection `analytics` isn't defined: the connections are in `ElasticsearchConfig::connections`"
    );
    // A handle of the default connection is made without asking for it: the call says.
    assert!(matches!(
        Elasticsearch::index("posts")
            .bulk()
            .index("1", &json!({}))
            .unwrap()
            .to("x")
            .send()
            .await,
        Ok(_) | Err(_)
    ));
}

#[laravel::test]
async fn without_the_provider_every_call_says_so() {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create()
        .scope(async || {
            let said = "Elasticsearch isn't set up: add `ElasticsearchServiceProvider` to the application's `with_providers`";

            assert_eq!(Elasticsearch::default_connection().unwrap_err().to_string(), said);
            assert_eq!(Elasticsearch::index("posts").count().await.unwrap_err().to_string(), said);
            assert_eq!(Elasticsearch::bulk().delete("1").send().await.unwrap_err().to_string(), said);
            assert_eq!(Elasticsearch::info().await.unwrap_err().to_string(), said);
            assert!(!Elasticsearch::ping().await);
        })
        .await;
}

// The console commands.

fn cluster() -> client::HttpFake {
    client::fake()
        .with("*/_cluster/health", json!({ "cluster_name": "shop", "status": "yellow", "number_of_nodes": 3, "unassigned_shards": 2 }))
        .with("*/_cat/indices*", json!([
            { "health": "green", "status": "open", "index": "posts", "pri": "1", "rep": "1", "docs.count": "1204", "store.size": "5242880" },
            { "health": "yellow", "status": "open", "index": "comments", "pri": "3", "rep": "0", "docs.count": "0", "store.size": "249" },
        ]))
        .with("*9200/", json!({ "name": "es-1", "cluster_name": "shop", "version": { "number": "9.6.0" }, "tagline": "You Know, for Search" }))
}

#[laravel::test(app = create)]
async fn the_info_command_shows_the_cluster(app: Application) {
    let http = cluster();

    app.command("elasticsearch:info")
        .await
        .assert_successful()
        .assert_output_contains("shop")
        .assert_output_contains("9.6.0")
        .assert_output_contains("es-1")
        .assert_output_contains("yellow")
        .assert_output_contains("http://localhost:9200");
    drop(http);

    // A cluster that is red, and one that isn't there, fail the command.
    let red = client::fake()
        .with("*/_cluster/health", json!({ "status": "red" }))
        .with(
            "*",
            json!({ "cluster_name": "shop", "version": { "number": "9.6.0" } }),
        );
    app.command("elasticsearch:info")
        .await
        .assert_exit_code(1)
        .assert_output_contains("red");
    drop(red);

    let _away = client::fake().with("*", client::failed_connection());
    app.command("elasticsearch:info")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Elasticsearch didn't answer at http://localhost:9200/");

    app.command("elasticsearch:info --connection=analytics")
        .await
        .assert_failed()
        .assert_error_output_contains("the Elasticsearch connection `analytics` isn't defined");
}

#[laravel::test(app = create)]
async fn the_indices_command_lists_them(app: Application) {
    let http = cluster();

    app.command("elasticsearch:indices")
        .await
        .assert_successful()
        .assert_output_contains("posts")
        .assert_output_contains("1204")
        .assert_output_contains("5.0 MB")
        .assert_output_contains("comments")
        .assert_output_contains("249 B");
    assert!(
        http.sent()[0]
            .url()
            .starts_with("http://localhost:9200/_cat/indices?format=json"),
        "{}",
        http.sent()[0].url()
    );
    drop(http);

    let _empty = client::fake().with("*", json!([]));
    app.command("elasticsearch:indices")
        .await
        .assert_successful()
        .assert_error_output_contains("has no indices");
}

#[laravel::test(app = create)]
async fn the_index_commands_check_create_and_delete(app: Application) {
    let there = client::fake()
        .with("*/_count", json!({ "count": 12 }))
        .with("*", acknowledged());
    app.command("elasticsearch:index-exists posts")
        .await
        .assert_successful()
        .assert_error_output_contains("Index `posts` exists.");

    // With the body of a file.
    let mut file = tempfile();
    file.1.write_all(br#"{ "settings": { "number_of_shards": 2 }, "mappings": { "properties": { "title": { "type": "text" } } } }"#).unwrap();
    app.command(&format!(
        "elasticsearch:index-create posts --body={}",
        file.0
    ))
    .await
    .assert_successful()
    .assert_error_output_contains("Index `posts` was created.");
    assert_eq!(
        there.sent().last().unwrap().data()["settings"]["number_of_shards"],
        2
    );
    app.command("elasticsearch:index-create comments")
        .await
        .assert_successful();
    assert!(there.sent().last().unwrap().body().is_empty());

    // Deleting asks first, and says how much goes.
    // An answer of no deletes nothing, and the command fails, as Laravel's own commands do
    // when they are not confirmed: a script must not take it for done.
    app.command("elasticsearch:index-delete posts")
        .expects_confirmation("Delete index `posts` and its 12 documents?", false)
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Command cancelled.");
    there.assert_not_sent(|request| request.method() == Method::DELETE);
    app.command("elasticsearch:index-delete posts")
        .expects_confirmation("Delete index `posts` and its 12 documents?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Index `posts` was deleted.");
    app.command("elasticsearch:index-delete posts --force")
        .await
        .assert_successful();
    assert_eq!(
        there
            .sent()
            .iter()
            .filter(|request| request.method() == Method::DELETE)
            .count(),
        2
    );
    drop(there);

    let missing = client::fake()
        .with("*", client::response().status(404).json(json!({ "error": { "type": "index_not_found_exception", "reason": "no such index [posts]" }, "status": 404 })));
    app.command("elasticsearch:index-exists posts")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Index `posts` doesn't exist.");
    app.command("elasticsearch:index-delete posts --force")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Nothing was deleted.");
    drop(missing);

    let _taken = client::fake()
        .with("*", client::response().status(400).json(json!({ "error": { "type": "resource_already_exists_exception", "reason": "index [posts/abc] already exists" }, "status": 400 })));
    app.command("elasticsearch:index-create posts")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("exists already");

    app.command("elasticsearch:index-create posts --body=/nowhere/posts.json")
        .await
        .assert_failed()
        .assert_error_output_contains("`/nowhere/posts.json` couldn't be read");
}

#[laravel::test(app = create)]
async fn the_delete_command_counts_one_document_as_one(app: Application) {
    let _there = client::fake()
        .with("*/_count", json!({ "count": 1 }))
        .with("*", acknowledged());

    app.command("elasticsearch:index-delete posts")
        .expects_confirmation("Delete index `posts` and its 1 document?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Index `posts` was deleted.");
}

#[laravel::test(app = create)]
async fn the_mapping_command_creates_the_index_or_updates_its_mapping(app: Application) {
    let mut plain = tempfile();
    plain
        .1
        .write_all(br#"{ "properties": { "title": { "type": "text" } } }"#)
        .unwrap();
    // As the PHP package's files are written.
    let mut wrapped = tempfile();
    wrapped.1.write_all(br#"{ "body": { "_source": { "enabled": true }, "properties": { "id": { "type": "keyword" } } } }"#).unwrap();
    let mut broken = tempfile();
    broken.1.write_all(b"{ not json").unwrap();

    let there = client::fake().with("*", acknowledged());
    app.command(&format!("elasticsearch:index-mapping posts {}", plain.0))
        .await
        .assert_successful()
        .assert_error_output_contains("The mapping of index `posts` was updated.");
    let sent = there.sent();
    assert_eq!(
        lines(&sent),
        [
            format!("HEAD {HOST}/posts"),
            format!("PUT {HOST}/posts/_mapping")
        ]
    );
    assert_eq!(
        sent[1].data(),
        json!({ "properties": { "title": { "type": "text" } } })
    );
    drop(there);

    let new = client::fake().with("*", |request: &Sent| {
        if request.method() == Method::HEAD {
            client::response().status(404)
        } else {
            client::response().json(json!({ "acknowledged": true }))
        }
    });
    app.command(&format!("elasticsearch:index-mapping posts {}", wrapped.0))
        .await
        .assert_successful()
        .assert_error_output_contains("Index `posts` was created with the mapping.");
    let sent = new.sent();
    assert_eq!(
        lines(&sent),
        [format!("HEAD {HOST}/posts"), format!("PUT {HOST}/posts")]
    );
    assert_eq!(
        sent[1].data(),
        json!({ "mappings": { "_source": { "enabled": true }, "properties": { "id": { "type": "keyword" } } } })
    );

    app.command(&format!("elasticsearch:index-mapping posts {}", broken.0))
        .await
        .assert_failed()
        .assert_error_output_contains("it isn't JSON");
}

#[laravel::test(app = create)]
async fn the_alias_commands_create_remove_and_switch(app: Application) {
    let http = client::fake().with("*", acknowledged());

    app.command("elasticsearch:alias-create posts-v1 posts")
        .await
        .assert_successful()
        .assert_error_output_contains("Alias `posts` now points to index `posts-v1`.");
    app.command("elasticsearch:alias-switch-index posts-v2 posts-v1 posts")
        .await
        .assert_successful()
        .assert_error_output_contains(
            "Alias `posts` moved from index `posts-v1` to index `posts-v2`.",
        );
    app.command("elasticsearch:alias-remove-index posts-v2 posts")
        .await
        .assert_successful()
        .assert_error_output_contains("Alias `posts` no longer points to index `posts-v2`.");

    let sent = http.sent();
    assert_eq!(
        lines(&sent),
        [
            format!("PUT {HOST}/posts-v1/_alias/posts"),
            format!("POST {HOST}/_aliases"),
            format!("DELETE {HOST}/posts-v2/_alias/posts"),
        ]
    );
    // One step: the alias never points to neither or to both.
    assert_eq!(
        sent[1].data(),
        json!({ "actions": [
        { "remove": { "index": "posts-v1", "alias": "posts" } },
        { "add": { "index": "posts-v2", "alias": "posts" } },
    ] })
    );
    drop(http);

    let _none = client::fake().with(
        "*",
        client::response()
            .status(404)
            .json(json!({ "error": "alias [posts] missing", "status": 404 })),
    );
    app.command("elasticsearch:alias-remove-index posts-v2 posts")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("has no alias `posts`");
}

/// A file that is deleted when the test is over, and its path.
fn tempfile() -> (String, std::fs::File) {
    let path = std::env::temp_dir().join(format!(
        "laravel-elasticsearch-{}.json",
        laravel::str::uuid().simple()
    ));
    let file = std::fs::File::create(&path).unwrap();

    (path.to_string_lossy().into_owned(), file)
}
