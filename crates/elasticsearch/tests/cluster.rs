//! The crate against a real cluster.
//!
//! These tests run when `LARAVEL_ELASTICSEARCH_URL` names one, such as
//! `http://127.0.0.1:9200`, and pass without doing anything otherwise. When that cluster
//! wants to know who is asking, `LARAVEL_ELASTICSEARCH_USER`, `LARAVEL_ELASTICSEARCH_PASSWORD`
//! and `LARAVEL_ELASTICSEARCH_CA` say so. Signing in itself is tested when
//! `LARAVEL_ELASTICSEARCH_SECURE_URL` names a cluster with security, with
//! `LARAVEL_ELASTICSEARCH_SECURE_USER`, `LARAVEL_ELASTICSEARCH_SECURE_PASSWORD` and, for a
//! certificate of the cluster's own authority, `LARAVEL_ELASTICSEARCH_SECURE_CA`.
//!
//! Every test works in indices of its own, named after it and a random id, and deletes
//! them when it is done.

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::Method;
use laravel_elasticsearch::{
    ConnectionConfig, Elasticsearch, ElasticsearchConfig, ElasticsearchServiceProvider, Error,
    Manager,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn cluster() -> Option<String> {
    var("LARAVEL_ELASTICSEARCH_URL")
}

fn configure(url: &str) -> ApplicationBuilder {
    let mut envs = vec![("ELASTICSEARCH_HOSTS".to_owned(), url.to_owned())];
    for (ours, its) in [
        ("LARAVEL_ELASTICSEARCH_USER", "ELASTICSEARCH_USER"),
        ("LARAVEL_ELASTICSEARCH_PASSWORD", "ELASTICSEARCH_PASS"),
        ("LARAVEL_ELASTICSEARCH_CA", "ELASTICSEARCH_SSL_VERIFICATION"),
    ] {
        if let Some(value) = var(ours) {
            envs.push((its.to_owned(), value));
        }
    }

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs(envs)
        .with_providers(|providers| {
            providers.add(ElasticsearchServiceProvider::new());
        })
}

/// A connection to these nodes, signed in as the cluster under test wants it.
fn nodes<const N: usize>(hosts: [&str; N]) -> ConnectionConfig {
    let mut connection = ConnectionConfig::new(hosts);
    if let (Some(user), Some(password)) = (
        var("LARAVEL_ELASTICSEARCH_USER"),
        var("LARAVEL_ELASTICSEARCH_PASSWORD"),
    ) {
        connection = connection.basic_auth(user, password);
    }
    if let Some(authority) = var("LARAVEL_ELASTICSEARCH_CA") {
        connection = connection.ca_file(authority);
    }

    connection
}

/// A name no other test or run has used.
fn unique(name: &str) -> String {
    format!("laravel-test-{name}-{}", laravel::str::uuid().simple())
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Post {
    title: String,
    author: String,
    views: u32,
}

fn post(title: &str, author: &str, views: u32) -> Post {
    Post {
        title: title.to_owned(),
        author: author.to_owned(),
        views,
    }
}

#[laravel::test]
async fn the_cluster_says_who_it_is() {
    let Some(url) = cluster() else { return };
    configure(&url)
        .create()
        .scope(async || {
            assert!(Elasticsearch::ping().await);

            let info = Elasticsearch::info().await.expect("the cluster answers");
            assert!(!info.cluster_name.is_empty());
            assert!(
                info.version.number.split('.').count() >= 3,
                "{}",
                info.version.number
            );
            assert_eq!(info.tagline, "You Know, for Search");

            let health = Elasticsearch::health().await.unwrap();
            assert!(
                matches!(health["status"].as_str(), Some("green" | "yellow")),
                "{health}"
            );

            // The manager from the container is the facade's.
            let manager = laravel::resolve::<Manager>().await.unwrap();
            assert_eq!(manager.default_name(), "default");
            assert!(manager.default_connection().unwrap().ping().await);
        })
        .await;
}

#[laravel::test]
async fn an_index_is_created_described_and_deleted() {
    let Some(url) = cluster() else { return };
    configure(&url)
        .create()
        .scope(async || {
            let name = unique("index");
            let index = Elasticsearch::index(&name);

            assert!(!index.exists().await.unwrap());
            index
                .create_with(json!({
                    "settings": { "number_of_shards": 1, "number_of_replicas": 0 },
                    "mappings": { "properties": { "title": { "type": "text" }, "author": { "type": "keyword" } } },
                }))
                .await
                .unwrap();
            assert!(index.exists().await.unwrap());

            // Creating it again is Elasticsearch's error, by its name.
            let again = index.create().await.unwrap_err();
            assert_eq!(again.status(), Some(400));
            assert_eq!(again.kind(), Some("resource_already_exists_exception"));

            let mapping = index.mapping().await.unwrap();
            assert_eq!(mapping[&name]["mappings"]["properties"]["author"]["type"], "keyword");

            index.put_mapping(json!({ "properties": { "views": { "type": "integer" } } })).await.unwrap();
            assert_eq!(index.mapping().await.unwrap()[&name]["mappings"]["properties"]["views"]["type"], "integer");

            let settings = index.settings().await.unwrap();
            assert_eq!(settings[&name]["settings"]["index"]["number_of_shards"], "1");
            index.put_settings(json!({ "index": { "refresh_interval": "5s" } })).await.unwrap();
            assert_eq!(index.settings().await.unwrap()[&name]["settings"]["index"]["refresh_interval"], "5s");

            // Aliases: one index, then moved to another in a single step.
            let alias = unique("alias");
            assert!(!index.has_alias(&alias).await.unwrap());
            index.put_alias(&alias).await.unwrap();
            assert!(index.has_alias(&alias).await.unwrap());
            assert!(Elasticsearch::index(&alias).exists().await.unwrap(), "an alias answers for its index");

            let second = unique("index-2");
            Elasticsearch::index(&second).create().await.unwrap();
            Elasticsearch::default_connection()
                .unwrap()
                .update_aliases(json!([
                    { "remove": { "index": name, "alias": alias } },
                    { "add": { "index": second, "alias": alias } },
                ]))
                .await
                .unwrap();
            assert!(!index.has_alias(&alias).await.unwrap());
            assert!(Elasticsearch::index(&second).has_alias(&alias).await.unwrap());
            assert!(Elasticsearch::index(&second).delete_alias(&alias).await.unwrap());
            assert!(!Elasticsearch::index(&second).delete_alias(&alias).await.unwrap(), "it is gone already");

            let listed = Elasticsearch::default_connection().unwrap().indices().await.unwrap();
            assert!(listed.iter().any(|row| row["index"] == name.as_str()), "{listed:?}");

            assert!(index.delete().await.unwrap());
            assert!(!index.delete().await.unwrap(), "there is nothing left to delete");
            assert!(Elasticsearch::index(&second).delete().await.unwrap());
        })
        .await;
}

#[laravel::test]
async fn documents_are_written_read_changed_and_removed() {
    let Some(url) = cluster() else { return };
    configure(&url)
        .create()
        .scope(async || {
            let name = unique("documents");
            let posts = Elasticsearch::index(&name).wait_for_refresh();

            posts.put("1", &post("Hello", "ada", 10)).await.unwrap();
            assert_eq!(
                posts.get::<Post>("1").await.unwrap(),
                Some(post("Hello", "ada", 10))
            );
            assert_eq!(posts.get::<Post>("missing").await.unwrap(), None);
            assert!(posts.has("1").await.unwrap());
            assert!(!posts.has("missing").await.unwrap());

            // An id Elasticsearch gives.
            let id = posts.add(&post("World", "grace", 4)).await.unwrap();
            assert!(!id.is_empty());
            assert_eq!(
                posts.get::<Post>(&id).await.unwrap().unwrap().title,
                "World"
            );

            // Only when the id is free.
            assert!(posts.insert("2", &post("Second", "ada", 1)).await.unwrap());
            assert!(
                !posts
                    .insert("2", &post("Not this one", "eve", 0))
                    .await
                    .unwrap()
            );
            assert_eq!(
                posts.get::<Post>("2").await.unwrap().unwrap().title,
                "Second"
            );

            // Some fields, and the others stay.
            assert!(posts.update("1", &json!({ "views": 11 })).await.unwrap());
            assert_eq!(
                posts.get::<Post>("1").await.unwrap(),
                Some(post("Hello", "ada", 11))
            );
            assert!(
                !posts
                    .update("missing", &json!({ "views": 1 }))
                    .await
                    .unwrap()
            );
            posts.upsert("3", &post("Third", "grace", 7)).await.unwrap();
            posts.upsert("3", &json!({ "views": 8 })).await.unwrap();
            assert_eq!(
                posts.get::<Post>("3").await.unwrap(),
                Some(post("Third", "grace", 8))
            );

            // Ids that are not plain words are one document each.
            for id in ["a/b", "50% off?", "naïve id", "c++"] {
                posts.put(id, &post(id, "ids", 0)).await.unwrap();
                assert_eq!(posts.get::<Post>(id).await.unwrap().unwrap().title, id);
                assert!(posts.has(id).await.unwrap());
            }
            assert_eq!(posts.count().await.unwrap(), 8);
            for id in ["a/b", "50% off?", "naïve id", "c++"] {
                assert!(posts.remove(id).await.unwrap());
            }

            assert_eq!(posts.count().await.unwrap(), 4);
            assert_eq!(
                posts
                    .count_where(json!({ "term": { "author.keyword": "ada" } }))
                    .await
                    .unwrap(),
                2
            );

            assert!(posts.remove("2").await.unwrap());
            assert!(!posts.remove("2").await.unwrap());
            assert_eq!(
                posts
                    .delete_where(json!({ "term": { "author.keyword": "grace" } }))
                    .await
                    .unwrap(),
                2
            );
            assert_eq!(posts.count().await.unwrap(), 1);

            // A document of another shape than the type that is asked for.
            let wrong = posts.get::<Vec<String>>("1").await.unwrap_err();
            assert!(matches!(wrong, Error::Decode { .. }), "{wrong}");

            // No index at all is an error, and not "no such document".
            let nowhere = Elasticsearch::index(unique("nowhere"))
                .get::<Post>("1")
                .await
                .unwrap_err();
            assert!(nowhere.is_not_found());
            assert_eq!(nowhere.kind(), Some("index_not_found_exception"));

            Elasticsearch::index(&name).delete().await.unwrap();
        })
        .await;
}

#[laravel::test]
async fn a_search_finds_sorts_highlights_and_aggregates() {
    let Some(url) = cluster() else { return };
    configure(&url)
        .create()
        .scope(async || {
            let name = unique("search");
            let posts = Elasticsearch::index(&name);
            posts
                .create_with(json!({ "mappings": { "properties": {
                    "title": { "type": "text" }, "author": { "type": "keyword" }, "views": { "type": "integer" },
                } } }))
                .await
                .unwrap();

            let written = posts
                .bulk()
                .index("1", &post("Rust for search", "ada", 30))
                .unwrap()
                .index("2", &post("Search with Laravel", "grace", 20))
                .unwrap()
                .index("3", &post("Queues and jobs", "ada", 10))
                .unwrap()
                .wait_for_refresh()
                .send()
                .await
                .unwrap();
            assert!(!written.has_failures());
            assert_eq!(written.items.len(), 3);

            let found = posts
                .search(json!({
                    "query": { "match": { "title": "search" } },
                    "sort": [{ "views": "desc" }],
                    "highlight": { "fields": { "title": {} } },
                    "aggs": { "authors": { "terms": { "field": "author" } }, "views": { "sum": { "field": "views" } } },
                }))
                .await
                .unwrap();

            assert_eq!((found.total, found.total_is_exact), (2, true));
            assert_eq!(found.hits.iter().map(|hit| hit.id.as_str()).collect::<Vec<_>>(), ["1", "2"]);
            assert_eq!(found.hits[0].index, name);
            assert_eq!(found.hits[0].sort, vec![json!(30)]);
            assert!(found.hits[0].highlight["title"][0].as_str().unwrap().contains("<em>search</em>"));
            assert_eq!(found.documents::<Post>().unwrap()[1], post("Search with Laravel", "grace", 20));
            assert_eq!(found.aggregation("views").unwrap()["value"], 50.0);
            let authors = found.aggregation("authors").unwrap()["buckets"].as_array().unwrap();
            assert_eq!(authors.len(), 2);

            // The page after a hit, by what it was sorted by.
            let next = posts
                .search(json!({ "size": 1, "sort": [{ "views": "desc" }], "search_after": [30] }))
                .await
                .unwrap();
            assert_eq!(next.hits[0].id, "2");
            assert_eq!(next.total, 3);

            // The whole cluster can be searched, and a query that can't be read is an error.
            let everywhere = Elasticsearch::search(json!({ "query": { "ids": { "values": ["3"] } }, "size": 1 })).await.unwrap();
            assert!(everywhere.total >= 1);
            let unread = posts.search(json!({ "query": { "matc": { "title": "x" } } })).await.unwrap_err();
            assert_eq!(unread.status(), Some(400));
            assert!(unread.to_string().contains("matc"), "{unread}");

            posts.delete().await.unwrap();
        })
        .await;
}

#[laravel::test]
async fn a_point_in_time_is_walked_through_page_by_page() {
    let Some(url) = cluster() else { return };
    configure(&url)
        .create()
        .scope(async || {
            let name = unique("pit");
            let posts = Elasticsearch::index(&name).refresh_now();
            posts
                .create_with(
                    json!({ "mappings": { "properties": { "views": { "type": "integer" } } } }),
                )
                .await
                .unwrap();
            let mut bulk = posts.bulk();
            for number in 0..25_u32 {
                // Ties, by the handful: only a tiebreaker tells these apart.
                bulk = bulk
                    .index(&number.to_string(), &post("A post", "ada", number % 3))
                    .unwrap();
            }
            bulk.send().await.unwrap().ensure_successful().unwrap();

            let mut pit = posts.open_point_in_time("1m").await.unwrap();
            assert!(!pit.is_empty());
            // What is written after the point in time is not in it.
            posts.put("late", &post("Late", "grace", 9)).await.unwrap();

            let mut seen = Vec::new();
            let mut after: Option<Vec<Value>> = None;
            loop {
                let mut search = json!({
                    "pit": { "id": pit, "keep_alive": "1m" },
                    "sort": [{ "views": "desc" }],
                    "size": 10,
                });
                if let Some(after) = &after {
                    search["search_after"] = json!(after);
                }

                let page = Elasticsearch::search(search).await.unwrap();
                if let Some(id) = page.pit_id.clone() {
                    pit = id;
                }
                let Some(last) = page.hits.last() else { break };
                assert_eq!(
                    last.sort.len(),
                    2,
                    "Elasticsearch adds its tiebreaker: {:?}",
                    last.sort
                );
                after = Some(last.sort.clone());
                seen.extend(page.hits.iter().map(|hit| hit.id.clone()));
            }

            assert_eq!(seen.len(), 25, "{seen:?}");
            let mut distinct = seen.clone();
            distinct.sort();
            distinct.dedup();
            assert_eq!(distinct.len(), 25, "no hit twice, none left out: {seen:?}");
            assert!(!seen.contains(&"late".to_owned()));

            assert!(Elasticsearch::close_point_in_time(&pit).await.unwrap());
            assert!(
                !Elasticsearch::close_point_in_time(&pit).await.unwrap(),
                "closed already"
            );

            assert!(posts.delete().await.unwrap());
        })
        .await;
}

#[laravel::test]
async fn a_search_that_fails_says_why() {
    let Some(url) = cluster() else { return };
    configure(&url)
        .create()
        .scope(async || {
            let name = unique("why");
            let posts = Elasticsearch::index(&name).refresh_now();
            posts.put("1", &post("Hello", "ada", 1)).await.unwrap();

            // Elasticsearch doesn't sort by `_id` unless the cluster is told to allow it.
            let error = posts
                .search(json!({ "sort": [{ "_id": "asc" }] }))
                .await
                .unwrap_err();

            assert_eq!(error.status(), Some(400));
            assert_eq!(error.kind(), Some("search_phase_execution_exception"));
            let said = error.to_string();
            assert!(said.contains("all shards failed: "), "{said}");
            assert!(
                said.contains("_id"),
                "the first cause is in the text: {said}"
            );

            assert!(posts.delete().await.unwrap());
        })
        .await;
}

#[laravel::test]
async fn a_bulk_request_carries_many_actions_and_says_which_failed() {
    let Some(url) = cluster() else { return };
    configure(&url)
        .create()
        .scope(async || {
            let name = unique("bulk");
            let other = unique("bulk-other");
            let posts = Elasticsearch::index(&name);

            // More actions than one request takes: sent as several, answered as one.
            let mut bulk = posts.bulk().wait_for_refresh();
            for n in 0..2_500_u32 {
                bulk = bulk
                    .index(&n.to_string(), &post(&format!("Post {n}"), "bulk", n))
                    .unwrap();
            }
            assert_eq!(bulk.len(), 2_500);
            let written = bulk.send().await.unwrap();
            assert_eq!(written.items.len(), 2_500);
            assert!(!written.has_failures());
            assert_eq!(written.items[2_499].id, "2499");
            assert_eq!(posts.count().await.unwrap(), 2_500);

            // Every kind of action, two indices, and two that can't be done.
            let mixed = Elasticsearch::bulk()
                .to(&name)
                .create(Some("0"), &post("Taken", "bulk", 0))
                .unwrap()
                .update("1", &json!({ "views": 1_000 }))
                .unwrap()
                .update("never-there", &json!({ "views": 1 }))
                .unwrap()
                .upsert("new", &post("New", "bulk", 5))
                .unwrap()
                .delete("2")
                .delete("never-there")
                .to(&other)
                .add(&post("Elsewhere", "bulk", 1))
                .unwrap()
                .wait_for_refresh()
                .send()
                .await
                .unwrap();

            let statuses: Vec<(String, u16)> = mixed
                .items
                .iter()
                .map(|item| (item.action.clone(), item.status))
                .collect();
            assert_eq!(
                statuses,
                [
                    ("create".to_owned(), 409),
                    ("update".to_owned(), 200),
                    ("update".to_owned(), 404),
                    ("update".to_owned(), 201),
                    ("delete".to_owned(), 200),
                    ("delete".to_owned(), 404),
                    ("index".to_owned(), 201),
                ]
            );
            assert_eq!(
                mixed.failures().count(),
                2,
                "{:?}",
                mixed.failures().collect::<Vec<_>>()
            );
            assert_eq!(mixed.items[0].kind, "version_conflict_engine_exception");
            assert_eq!(mixed.items[2].kind, "document_missing_exception");
            assert!(
                !mixed.items[5].failed(),
                "a delete of nothing is no failure"
            );
            assert!(!mixed.items[6].id.is_empty(), "Elasticsearch gave it an id");
            assert_eq!(mixed.items[6].index, other);
            let error = mixed.ensure_successful().unwrap_err();
            assert!(
                error.to_string().starts_with("2 of 7 bulk actions failed"),
                "{error}"
            );

            assert_eq!(posts.get::<Post>("1").await.unwrap().unwrap().views, 1_000);
            assert_eq!(posts.get::<Post>("2").await.unwrap(), None);
            assert_eq!(posts.count().await.unwrap(), 2_500);
            assert_eq!(Elasticsearch::index(&other).count().await.unwrap(), 1);

            // Nothing to send asks nothing.
            assert!(Elasticsearch::bulk().send().await.unwrap().items.is_empty());

            posts.delete().await.unwrap();
            Elasticsearch::index(&other).delete().await.unwrap();
        })
        .await;
}

#[laravel::test]
async fn any_api_is_a_request_away() {
    let Some(url) = cluster() else { return };
    configure(&url)
        .create()
        .scope(async || {
            let name = unique("raw");
            Elasticsearch::put(
                format!("/{name}"),
                json!({ "settings": { "number_of_replicas": 0 } }),
            )
            .await
            .unwrap();
            Elasticsearch::post(
                format!("/{name}/_doc?refresh=true"),
                json!({ "title": "Raw" }),
            )
            .await
            .unwrap();

            let stats = Elasticsearch::get(format!("/{name}/_stats/docs"))
                .await
                .unwrap()
                .value()
                .unwrap();
            assert_eq!(stats["indices"][&name]["primaries"]["docs"]["count"], 1);

            // The crate asks for JSON, and the `_cat` APIs answer with it. Their tables are
            // a header away.
            let cat = |accept: Option<&'static str>| {
                let request = Elasticsearch::request(Method::GET, "/_cat/indices")
                    .unwrap()
                    .query("index", &name)
                    .query("h", "index,docs.count");
                match accept {
                    Some(accept) => request.header("Accept", accept),
                    None => request,
                }
            };
            let rows = cat(None).send().await.unwrap().value().unwrap();
            assert_eq!(rows, json!([{ "index": name, "docs.count": "1" }]));
            let table = cat(Some("text/plain")).send().await.unwrap();
            assert_eq!(
                table.text().split_whitespace().collect::<Vec<_>>(),
                [name.as_str(), "1"]
            );

            // Lines of JSON, as `_msearch` takes them.
            let searches = Elasticsearch::request(Method::POST, format!("/{name}/_msearch"))
                .unwrap()
                .ndjson("{}\n{\"query\":{\"match_all\":{}}}\n{}\n{\"size\":0}")
                .send()
                .await
                .unwrap()
                .value()
                .unwrap();
            assert_eq!(searches["responses"].as_array().unwrap().len(), 2);

            // An answer of any status, when a status is an answer like another.
            let missing = Elasticsearch::request(Method::GET, format!("/{name}/_doc/nope"))
                .unwrap()
                .send_any()
                .await
                .unwrap();
            assert_eq!(missing.status(), 404);
            assert_eq!(missing.value().unwrap()["found"], false);

            Elasticsearch::delete(format!("/{name}")).await.unwrap();
            let gone = Elasticsearch::delete(format!("/{name}")).await.unwrap_err();
            assert!(gone.is_not_found());
        })
        .await;
}

#[laravel::test]
async fn a_request_goes_on_to_the_next_node_when_one_does_not_answer() {
    let Some(url) = cluster() else { return };
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ElasticsearchServiceProvider::new());
        })
        .with_config(move |config, _| {
            let elasticsearch = config.section_mut::<ElasticsearchConfig>();
            // Nothing listens on the first two.
            elasticsearch.connections.insert(
                "default".to_owned(),
                nodes(["http://127.0.0.1:9", "http://127.0.0.1:19", url.as_str()]),
            );
            elasticsearch.connections.insert(
                "nowhere".to_owned(),
                ConnectionConfig::new(["http://127.0.0.1:9", "http://127.0.0.1:19"]),
            );
            elasticsearch.connections.insert(
                "impatient".to_owned(),
                nodes(["http://127.0.0.1:9", url.as_str()]).retries(0),
            );
        })
        .create()
        .scope(async || {
            // Whichever node a request starts with, it ends at the one that is there.
            for _ in 0..6 {
                assert!(Elasticsearch::ping().await);
                assert!(!Elasticsearch::info().await.unwrap().cluster_name.is_empty());
            }

            let nowhere = Elasticsearch::connection("nowhere").unwrap();
            assert!(!nowhere.ping().await);
            let error = nowhere.info().await.unwrap_err();
            assert!(matches!(error, Error::Unreachable { .. }), "{error}");
            assert!(
                error
                    .to_string()
                    .starts_with("Elasticsearch didn't answer at http://127.0.0.1:"),
                "{error}"
            );

            // Without retries a request stays with the node whose turn it is.
            let impatient = Elasticsearch::connection("impatient").unwrap();
            let answers: Vec<bool> = [
                impatient.ping().await,
                impatient.ping().await,
                impatient.ping().await,
                impatient.ping().await,
            ]
            .to_vec();
            assert_eq!(answers.iter().filter(|up| **up).count(), 2, "{answers:?}");

            let unknown = Elasticsearch::connection("analytics").unwrap_err();
            assert!(
                matches!(unknown, Error::UnknownConnection(ref name) if name == "analytics"),
                "{unknown}"
            );
        })
        .await;
}

#[laravel::test]
async fn a_cluster_with_security_takes_a_password_a_key_and_its_own_authority() {
    let (Some(url), Some(user), Some(password)) = (
        var("LARAVEL_ELASTICSEARCH_SECURE_URL"),
        var("LARAVEL_ELASTICSEARCH_SECURE_USER"),
        var("LARAVEL_ELASTICSEARCH_SECURE_PASSWORD"),
    ) else {
        return;
    };
    let ca = var("LARAVEL_ELASTICSEARCH_SECURE_CA");

    let with = |config: ConnectionConfig| match &ca {
        Some(path) => config.ca_file(path),
        None => config,
    };
    let signed_in = with(ConnectionConfig::new([url.as_str()]).basic_auth(&user, &password));
    let anonymous = with(ConnectionConfig::new([url.as_str()]));
    let wrong = with(ConnectionConfig::new([url.as_str()]).basic_auth(&user, "not the password"));
    let untrusting = ConnectionConfig::new([url.as_str()]).basic_auth(&user, &password);
    let careless = ConnectionConfig::new([url.as_str()])
        .basic_auth(&user, &password)
        .without_verification();
    let has_ca = ca.is_some();

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ElasticsearchServiceProvider::new());
        })
        .with_config(move |config, _| {
            let elasticsearch = config.section_mut::<ElasticsearchConfig>();
            elasticsearch
                .connections
                .insert("default".to_owned(), signed_in.clone());
            elasticsearch
                .connections
                .insert("anonymous".to_owned(), anonymous.clone());
            elasticsearch
                .connections
                .insert("wrong".to_owned(), wrong.clone());
            elasticsearch
                .connections
                .insert("untrusting".to_owned(), untrusting.clone());
            elasticsearch
                .connections
                .insert("careless".to_owned(), careless.clone());
        })
        .create()
        .scope(async || {
            let info = Elasticsearch::info().await.expect("the password is taken");
            assert!(!info.version.number.is_empty());

            // No credentials, and the wrong ones.
            let anonymous = Elasticsearch::connection("anonymous").unwrap();
            assert!(!anonymous.ping().await);
            let refused = anonymous.info().await.unwrap_err();
            assert_eq!(refused.status(), Some(401));
            assert!(refused.is_unauthorized());
            assert_eq!(refused.kind(), Some("security_exception"));
            assert!(
                Elasticsearch::connection("wrong")
                    .unwrap()
                    .info()
                    .await
                    .unwrap_err()
                    .is_unauthorized()
            );

            // The cluster's certificate is signed by an authority of its own: without that
            // authority the connection isn't made, and with checks off it is.
            if has_ca {
                let untrusted = Elasticsearch::connection("untrusting")
                    .unwrap()
                    .info()
                    .await
                    .unwrap_err();
                assert!(
                    matches!(untrusted, Error::Unreachable { .. }),
                    "{untrusted}"
                );
            }
            assert!(Elasticsearch::connection("careless").unwrap().ping().await);

            // An API key made by the cluster, in the encoded form and as id and secret.
            let name = unique("key");
            let made: Value = Elasticsearch::post("/_security/api_key", json!({ "name": name }))
                .await
                .unwrap()
                .value()
                .unwrap();
            let (id, secret, encoded) = (
                made["id"].as_str().unwrap().to_owned(),
                made["api_key"].as_str().unwrap().to_owned(),
                made["encoded"].as_str().unwrap().to_owned(),
            );
            let manager = Manager::new({
                let mut config = ElasticsearchConfig::default();
                config.connections.insert(
                    "encoded".to_owned(),
                    with(ConnectionConfig::new([url.as_str()]).api_key(&encoded)),
                );
                config.connections.insert(
                    "pair".to_owned(),
                    with(ConnectionConfig::new([url.as_str()]).api_key_pair(&id, &secret)),
                );
                config.connections.insert(
                    "bad".to_owned(),
                    with(ConnectionConfig::new([url.as_str()]).api_key("bm90OmFrZXk=")),
                );
                config
            });
            assert!(manager.connection("encoded").unwrap().ping().await);
            assert!(manager.connection("pair").unwrap().ping().await);
            assert!(
                manager
                    .connection("bad")
                    .unwrap()
                    .info()
                    .await
                    .unwrap_err()
                    .is_unauthorized()
            );

            // A document through the secured connection, to be sure more than `/` works.
            let index = unique("secure");
            let posts = Elasticsearch::index(&index).wait_for_refresh();
            posts.put("1", &post("Secured", "ada", 1)).await.unwrap();
            assert_eq!(
                posts
                    .search(json!({ "query": { "match_all": {} } }))
                    .await
                    .unwrap()
                    .total,
                1
            );
            posts.delete().await.unwrap();

            Elasticsearch::request(Method::DELETE, "/_security/api_key")
                .unwrap()
                .json(&json!({ "ids": [id] }))
                .unwrap()
                .send()
                .await
                .unwrap();
        })
        .await;
}

#[laravel::test]
async fn a_file_of_authorities_that_is_not_there_is_said_by_name() {
    let error = laravel_elasticsearch::Connection::new(
        "default",
        ConnectionConfig::new(["https://localhost:9200"]).ca_file("/nowhere/http_ca.crt"),
    )
    .unwrap_err();

    assert!(matches!(error, Error::Config { .. }));
    assert!(
        error
            .to_string()
            .contains("`/nowhere/http_ca.crt`, couldn't be read"),
        "{error}"
    );

    let empty = laravel_elasticsearch::Connection::new(
        "default",
        ConnectionConfig {
            hosts: Vec::new(),
            ..ConnectionConfig::default()
        },
    )
    .unwrap_err();
    assert!(empty.to_string().contains("it has no hosts"), "{empty}");
}
