//! What the engine sends over HTTP, through the framework's HTTP client: the hosts, the headers
//! and the bodies, and what it does when a host fails or Algolia refuses a request.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::foundation::ApplicationBuilder;
use laravel::http::Method;
use laravel::http::client::{self, Request};
use laravel::model::{create, model};
use laravel::search::Searchable;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_scout_algolia::AlgoliaServiceProvider;
use serde_json::json;

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

/// A blog post, searched by its title, body and category.
#[model(searchable)]
struct Post {
    id: i64,
    #[search(weight = 3)]
    title: String,
    #[search]
    body: String,
    #[search(text, filterable)]
    category: String,
    #[search(filterable)]
    published: bool,
    #[search(filterable, sortable)]
    views: i64,
    #[search(filterable, sortable)]
    published_at: Option<Timestamp>,
    created_at: Timestamp,
    updated_at: Timestamp,
}

impl Searchable for Post {}

/// A team, whose index has no replicas.
#[model(searchable)]
struct Team {
    id: Uuid,
    #[search]
    name: String,
    #[search(filterable)]
    plan: String,
}

impl Searchable for Team {}

const SEARCH_URL: &str = "https://latency-dsn.algolia.net/1/indexes/posts/query";

fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    format!(
        "sqlite://{}/algolia-http-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

fn bare() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(migrations())
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_env("SEARCH_ENGINE", "algolia")
        .with_providers(|providers| {
            providers.add(AlgoliaServiceProvider);
        })
        .refresh_database()
}

fn configure() -> ApplicationBuilder {
    bare()
        .with_env("ALGOLIA_APP_ID", "LATENCY")
        .with_env("ALGOLIA_SECRET", "admin-key")
        .with_env("ALGOLIA_SEARCH_KEY", "search-key")
}

fn create() -> Application {
    configure().create()
}

fn create_with_hosts() -> Application {
    configure()
        .with_env("ALGOLIA_HOSTS", "http://127.0.0.1:8841")
        .create()
}

fn create_with_prefix() -> Application {
    configure().with_env("SEARCH_PREFIX", "dev team_").create()
}

fn create_without_credentials() -> Application {
    bare().create()
}

fn found(ids: &[&str]) -> serde_json::Value {
    let hits: Vec<_> = ids.iter().map(|id| json!({ "objectID": id })).collect();
    json!({ "hits": hits, "nbHits": ids.len(), "page": 0, "nbPages": 1, "hitsPerPage": 1000 })
}

#[laravel::test(app = create)]
async fn a_search_goes_to_the_dsn_host_with_the_search_key(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(SEARCH_URL, found(&["2", "1"]));

    let keys = Post::search("rust")
        .filter(Post::published.eq(true))
        .keys()
        .await?;

    assert_eq!(keys, [2, 1]);
    http.assert_sent_count(1);
    http.assert_sent(|request| {
        request.method() == Method::POST
            && request.url() == SEARCH_URL
            && request.has_header("x-algolia-application-id", "LATENCY")
            && request.has_header("x-algolia-api-key", "search-key")
            && request
                .header("x-algolia-agent")
                .is_some_and(|agent| agent.starts_with("Laravel Rust Scout Algolia ("))
            && request.header("accept") == Some("application/json")
            && request.data()
                == json!({
                    "query": "rust",
                    "filters": "published:true",
                    "page": 0,
                    "hitsPerPage": 1000,
                    "attributesToRetrieve": ["objectID"],
                    "attributesToHighlight": [],
                })
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn a_write_goes_to_the_main_host_with_the_admin_key(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests().with(
        "https://latency.algolia.net/1/indexes/posts/batch",
        json!({ "taskID": 11, "objectIDs": ["1"] }),
    );

    let post = create!(Post {
        title: "Rust tips",
        body: "Ownership",
        category: "rust",
        published: true,
        views: 3,
    })
    .await?;

    http.assert_sent_count(1);
    http.assert_sent(|request| {
        request.method() == Method::POST
            && request.has_header("x-algolia-api-key", "admin-key")
            && request.data()
                == json!({ "requests": [{
                    "action": "updateObject",
                    "body": {
                        "objectID": post.id.to_string(),
                        "id": post.id,
                        "title": "Rust tips",
                        "body": "Ownership",
                        "category": "rust",
                        "published": true,
                        "views": 3,
                        "published_at": null,
                        "_nulls": ["published_at"],
                    },
                }]})
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn a_host_that_fails_is_followed_by_a_fallback_host(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(
            "https://latency-dsn.algolia.net/*",
            client::failed_connection(),
        )
        .with(
            "https://latency-*.algolianet.com/1/indexes/posts/query",
            found(&["4"]),
        );

    assert_eq!(Post::search("rust").keys().await?, [4]);

    let urls: Vec<String> = http
        .sent()
        .iter()
        .map(|request| request.url().to_owned())
        .collect();
    assert_eq!(urls.len(), 2, "{urls:?}");
    assert_eq!(urls[0], SEARCH_URL);
    assert!(
        urls[1].ends_with(".algolianet.com/1/indexes/posts/query"),
        "{urls:?}"
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn server_errors_on_every_host_mean_algolia_cant_be_reached(_app: Application) {
    let http = client::fake().prevent_stray_requests().with("*", 503);

    let error = Post::search("rust").keys().await.unwrap_err().to_string();

    assert!(
        error.starts_with("Algolia couldn't be reached to search index `posts`: https://LATENCY-"),
        "{error}"
    );
    assert!(error.ends_with("answered with HTTP 503"), "{error}");
    // The application's host and its three fallbacks.
    http.assert_sent_count(4);
}

#[laravel::test(app = create)]
async fn a_refusal_isnt_sent_again(_app: Application) {
    let http = client::fake().prevent_stray_requests().with(
        SEARCH_URL,
        client::response()
            .status(403)
            .json(json!({ "message": "Invalid Application-ID or API key", "status": 403 })),
    );

    let error = Post::search("rust").keys().await.unwrap_err().to_string();

    assert_eq!(
        error,
        "Algolia refused to search index `posts` (HTTP 403): Invalid Application-ID or API key"
    );
    http.assert_sent_count(1);
}

#[laravel::test(app = create)]
async fn a_rate_limit_is_waited_out_on_the_same_host(_app: Application) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests().with(
        SEARCH_URL,
        client::sequence()
            .push(client::response().status(429).header("retry-after", "0"))
            .push(found(&["7"])),
    );

    assert_eq!(Post::search("rust").keys().await?, [7]);
    let urls: Vec<String> = http
        .sent()
        .iter()
        .map(|request| request.url().to_owned())
        .collect();
    assert_eq!(urls, [SEARCH_URL, SEARCH_URL]);

    Ok(())
}

#[laravel::test(app = create_with_hosts)]
async fn configured_hosts_take_the_place_of_algolias(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("http://127.0.0.1:8841/1/indexes/posts/query", found(&[]));

    assert!(Post::search("rust").keys().await?.is_empty());
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test(app = create_with_prefix)]
async fn index_names_are_encoded_in_the_path(_app: Application) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests().with(
        "https://latency-dsn.algolia.net/1/indexes/dev%20team_posts/query",
        found(&["1"]),
    );

    assert_eq!(Post::search("rust").keys().await?, [1]);
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test(app = create_without_credentials)]
async fn without_credentials_nothing_is_sent(app: Application) {
    let http = client::fake().prevent_stray_requests();

    let error = Post::search("rust").keys().await.unwrap_err().to_string();
    assert_eq!(
        error,
        "No Algolia application is configured. Set `ALGOLIA_APP_ID`, or `app_id` in the `AlgoliaConfig` you give \
         `AlgoliaEngine::new`."
    );

    app.command("search:index")
        .await
        .assert_failed()
        .assert_error_output_contains("No Algolia application is configured");
    http.assert_nothing_sent();
}

#[laravel::test(app = create)]
async fn search_index_waits_until_algolia_has_applied_the_settings(app: Application) {
    let settings = "https://latency.algolia.net/1/indexes/teams/settings";
    let http = client::fake()
        .prevent_stray_requests()
        .with(settings, |request: &Request| {
            if request.method() == Method::GET {
                client::response()
                    .status(404)
                    .json(json!({ "message": "Index does not exist", "status": 404 }))
            } else {
                client::response().json(json!({ "taskID": 7, "updatedAt": "2026-12-07T10:00:00Z" }))
            }
        })
        .with(
            "https://latency.algolia.net/1/indexes/teams/task/7",
            client::sequence()
                .push(json!({ "status": "notPublished" }))
                .push(json!({ "status": "published" })),
        );

    app.command("search:index Team")
        .await
        .assert_successful()
        .assert_error_output_contains("Index `teams` synced.");

    let sent = http.sent();
    let calls: Vec<String> = sent
        .iter()
        .map(|request| format!("{} {}", request.method(), request.url()))
        .collect();
    assert_eq!(
        calls,
        [
            format!("GET {settings}"),
            format!("PUT {settings}"),
            "GET https://latency.algolia.net/1/indexes/teams/task/7".to_owned(),
            "GET https://latency.algolia.net/1/indexes/teams/task/7".to_owned(),
        ]
    );
    let put = sent[1].data();
    assert_eq!(put["searchableAttributes"], json!(["name"]));
    assert_eq!(
        put["attributesForFaceting"],
        json!(["plan", "filterOnly(id)"])
    );
    assert_eq!(put["replicas"], json!([]));
    assert_eq!(
        put["userData"]["laravel"]["keys"],
        json!(["searchableAttributes", "attributesForFaceting"])
    );
    assert!(sent[1].has_header("x-algolia-api-key", "admin-key"));
}
