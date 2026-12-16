//! The application's log in a real cluster.
//!
//! Most of these tests run when `LARAVEL_ELASTICSEARCH_URL` names one, and pass without
//! doing anything otherwise; `LARAVEL_ELASTICSEARCH_USER`, `LARAVEL_ELASTICSEARCH_PASSWORD`
//! and `LARAVEL_ELASTICSEARCH_CA` sign them in where the cluster wants that. The tests of
//! a cluster that is away or says nothing need none. Laravel installs the layer when an
//! application runs; a test installs it itself, for the thread it runs on.

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use laravel::http::{Method, client};
use laravel_elasticsearch::testing::{flush_last_logs, flush_logs, log_layer, waiting_logs};
use laravel_elasticsearch::{
    ConnectionConfig, Elasticsearch, ElasticsearchConfig, ElasticsearchServiceProvider,
    TraceContext,
};
use serde_json::{Value, json};
use tracing::span::{Attributes, Id};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::registry::{LookupSpan, Registry};

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn cluster() -> Option<String> {
    var("LARAVEL_ELASTICSEARCH_URL")
}

/// A data stream of this test alone.
fn stream() -> String {
    format!("logs-laraveltest.{}-default", laravel::str::uuid().simple())
}

fn configure(url: &str, index: &str, more: &[(&str, &str)]) -> ApplicationBuilder {
    let mut envs = vec![
        ("APP_NAME".to_owned(), "Notebook".to_owned()),
        ("ELASTICSEARCH_HOSTS".to_owned(), url.to_owned()),
        ("ELASTICSEARCH_LOGS".to_owned(), "true".to_owned()),
        ("ELASTICSEARCH_LOGS_INDEX".to_owned(), index.to_owned()),
        (
            "ELASTICSEARCH_LOGS_SERVICE_VERSION".to_owned(),
            "2.0.0".to_owned(),
        ),
    ];
    for (ours, its) in [
        ("LARAVEL_ELASTICSEARCH_USER", "ELASTICSEARCH_USER"),
        ("LARAVEL_ELASTICSEARCH_PASSWORD", "ELASTICSEARCH_PASS"),
        ("LARAVEL_ELASTICSEARCH_CA", "ELASTICSEARCH_SSL_VERIFICATION"),
    ] {
        if let Some(value) = var(ours) {
            envs.push((its.to_owned(), value));
        }
    }
    envs.extend(
        more.iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
    );

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs(envs)
        .with_providers(|providers| {
            providers.add(ElasticsearchServiceProvider::new());
        })
}

/// A connection of a test's own, signed in as the cluster under test wants it.
fn signed_in(mut connection: ConnectionConfig) -> ConnectionConfig {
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

/// What a tracer does: it knows the trace of a span, and says so to the lines inside it.
struct Tracer;

impl<S: tracing::Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Tracer {
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        if attributes.metadata().name() == "traced" {
            let span = context.span(id).unwrap();
            span.extensions_mut().insert(
                TraceContext::new("0af7651916cd43dd8448eb211c80319c")
                    .span("b7ad6b7169203331")
                    .transaction("00f067aa0ba902b7"),
            );
        }
    }
}

/// What the crate itself logs, as the application's other log channels get it.
#[derive(Clone, Default)]
struct Heard(Arc<Mutex<Vec<String>>>);

impl Heard {
    fn said(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

impl<S: tracing::Subscriber> Layer<S> for Heard {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        struct Message(String);

        impl tracing::field::Visit for Message {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                }
            }
        }

        if event.metadata().target() == "laravel_elasticsearch::logs" {
            let mut message = Message(String::new());
            event.record(&mut message);
            self.0.lock().unwrap().push(message.0);
        }
    }
}

/// The documents of a data stream or an index, oldest first.
async fn documents(index: &str) -> Vec<Value> {
    Elasticsearch::index(index).refresh().await.unwrap();

    Elasticsearch::index(index)
        .search(json!({ "size": 100, "sort": [{ "@timestamp": "asc" }] }))
        .await
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit.source)
        .collect()
}

async fn delete_stream(index: &str) {
    let _ = Elasticsearch::request(Method::DELETE, format!("/_data_stream/{index}"))
        .unwrap()
        .send_any()
        .await;
}

#[laravel::test]
async fn lines_become_documents_of_the_common_schema() {
    let Some(url) = cluster() else { return };
    let index = stream();
    configure(&url, &index, &[])
        .create()
        .scope(async || {
            let subscriber = Registry::default().with(log_layer().await.unwrap()).with(Tracer);
            let logging = tracing::subscriber::set_default(subscriber);

            tracing::info!(target: "app::orders", order = 4029, total = 54.5, paid = true, customer = "hank@globex.example", "Order placed");
            tracing::debug!("Below the level: not written");
            tracing::warn!(target: "app::orders", { upstream.name = "payments", status.code = 503 }, "The payment service is slow");

            // What Laravel logs about a failure, inside the span it opens for a request.
            let request = tracing::info_span!(target: "laravel::request", "request", id = "de1d06697c23844cf508e3981f83e2e8", method = "GET", path = "/orders/7", route = tracing::field::Empty);
            request.in_scope(|| {
                tracing::Span::current().record("route", "/orders/{order}");
                tracing::error!(target: "laravel::errors", r#type = "app::Error::OutOfStock", location = "src/handlers.rs:41:9", causes = "[\"the warehouse answered 409\",\"connection reset by peer\"]", "the order can't be shipped");
            });

            // Laravel's own line for a request it has answered.
            tracing::info_span!(target: "laravel::request", "request", id = "aa11", method = "POST", path = "/orders")
                .in_scope(|| tracing::info!(target: "laravel::request", status = 201_u16, duration_ms = 12.5, "POST /orders 201 12.5ms"));

            // A job, a command and a scheduled task say what they are.
            tracing::info_span!(target: "laravel::queue", "job", id = "j-1", job = "SendReceipt", connection = "database", queue = "mail", attempt = 2)
                .in_scope(|| tracing::info!("Receipt sent"));
            tracing::info_span!(target: "laravel::console", "command", command = "reports:orders")
                .in_scope(|| tracing::info!("Report written"));
            tracing::info_span!(target: "laravel::schedule", "scheduled_task", task = "reports:orders")
                .in_scope(|| tracing::info!("Task ran"));

            // A trace, from a tracer, reaches the lines in the span and in spans inside it.
            tracing::info_span!("traced").in_scope(|| {
                tracing::info_span!("inner").in_scope(|| tracing::info!("Inside a trace"));
            });

            // What a mail or a text message says stays out, and so does Laravel's own work.
            tracing::info!(target: "laravel::mail", to = "hank@globex.example", subject = "Your receipt", "Mail logged");
            tracing::info!(target: "laravel::sms", to = "+15555550123", "SMS logged");
            tracing::debug_span!(target: "laravel::untraced", "untraced").in_scope(|| tracing::info!("Not the application's"));
            // A line of the application's own is sent whatever its fields are called.
            tracing::info!(target: "app::orders", from = "draft", to = "published", subject = "status", "Order moved");

            assert_eq!(waiting_logs().await.unwrap(), 9);
            assert_eq!(flush_logs().await.unwrap(), 9);
            assert_eq!(waiting_logs().await.unwrap(), 0);
            drop(logging);

            let found = documents(&index).await;
            assert_eq!(found.len(), 9, "{found:#?}");
            let by = |message: &str| found.iter().find(|document| document["message"] == message).unwrap_or_else(|| panic!("no line says {message:?}")).clone();

            let placed = by("Order placed");
            assert_eq!(placed["log"]["level"], "info");
            assert_eq!(placed["log"]["logger"], "app::orders");
            assert!(placed["log"]["origin"]["file"]["name"].as_str().unwrap().ends_with("tests/logs.rs"));
            assert!(placed["log"]["origin"]["file"]["line"].as_u64().unwrap() > 0);
            assert_eq!(placed["ecs"]["version"], "8.11.0");
            assert_eq!(placed["service"], json!({ "name": "Notebook", "environment": "testing", "version": "2.0.0" }));
            assert!(!placed["host"]["name"].as_str().unwrap().is_empty());
            assert_eq!(placed["process"]["pid"], std::process::id());
            let (dataset, _) = index.strip_prefix("logs-").unwrap().rsplit_once('-').unwrap();
            assert_eq!(placed["data_stream"], json!({ "type": "logs", "dataset": dataset, "namespace": "default" }));
            assert_eq!(placed["event"]["dataset"], dataset);
            assert_eq!(placed["labels"], json!({ "customer": "hank@globex.example", "paid": "true" }));
            assert_eq!(placed["numeric_labels"], json!({ "order": 4029, "total": 54.5 }));
            let at = placed["@timestamp"].as_str().unwrap();
            assert!(at.len() >= 20 && at.ends_with('Z') && at.contains('T'), "{at}");
            assert!(placed.get("trace").is_none() && placed.get("http").is_none() && placed.get("laravel").is_none());

            let slow = by("The payment service is slow");
            assert_eq!(slow["log"]["level"], "warn");
            assert_eq!(slow["labels"], json!({ "upstream_name": "payments" }));
            assert_eq!(slow["numeric_labels"], json!({ "status_code": 503 }));

            let failed = by("the order can't be shipped");
            assert_eq!(failed["log"]["level"], "error");
            assert_eq!(failed["error"], json!({ "message": "the order can't be shipped", "type": "app::Error::OutOfStock", "stack_trace": "caused by: the warehouse answered 409\ncaused by: connection reset by peer" }));
            assert_eq!(failed["log"]["origin"]["file"], json!({ "name": "src/handlers.rs", "line": 41 }));
            assert_eq!(failed["http"]["request"], json!({ "id": "de1d06697c23844cf508e3981f83e2e8", "method": "GET" }));
            assert_eq!(failed["url"]["path"], "/orders/7");
            assert_eq!(failed["laravel"]["route"], "/orders/{order}");
            assert!(failed.get("labels").is_none(), "its fields went where they belong: {failed}");

            let moved = by("Order moved");
            assert_eq!(moved["labels"], json!({ "from": "draft", "to": "published", "subject": "status" }));

            let answered = by("POST /orders 201 12.5ms");
            assert_eq!(answered["http"], json!({ "request": { "id": "aa11", "method": "POST" }, "response": { "status_code": 201 } }));
            assert_eq!(answered["event"]["duration"], 12_500_000_u64);
            assert_eq!(answered["event"]["dataset"], dataset, "the data stream's part of `event` stays");
            assert!(answered.get("numeric_labels").is_none(), "the status and the time went to fields of their own: {answered}");

            assert_eq!(by("Receipt sent")["laravel"]["job"], json!({ "id": "j-1", "name": "SendReceipt", "queue": "mail", "connection": "database", "attempt": 2 }));
            assert_eq!(by("Report written")["laravel"]["command"], "reports:orders");
            assert_eq!(by("Task ran")["laravel"]["task"], "reports:orders");

            let traced = by("Inside a trace");
            assert_eq!(traced["trace"]["id"], "0af7651916cd43dd8448eb211c80319c");
            assert_eq!(traced["span"]["id"], "b7ad6b7169203331");
            assert_eq!(traced["transaction"]["id"], "00f067aa0ba902b7");

            // The lines are where Kibana looks for logs: a data stream.
            let streams = Elasticsearch::get(format!("/_data_stream/{index}")).await.unwrap().value().unwrap();
            assert_eq!(streams["data_streams"][0]["name"], index.as_str());

            // They are found by what they say and by their fields.
            let orders = Elasticsearch::index(&index)
                .search(json!({ "query": { "bool": { "filter": [
                    { "term": { "log.level": "info" } }, { "range": { "numeric_labels.order": { "gte": 4000 } } },
                ] } } }))
                .await
                .unwrap();
            assert_eq!(orders.total, 1);

            delete_stream(&index).await;
        })
        .await;
}

#[laravel::test]
async fn what_sending_the_log_logs_is_not_sent_too() {
    let Some(url) = cluster() else { return };
    let index = stream();
    configure(
        &url,
        &index,
        &[
            ("ELASTICSEARCH_LOGS_LEVEL", "trace"),
            ("ELASTICSEARCH_LOGS_BATCH", "2"),
        ],
    )
    .create()
    .scope(async || {
        let logging =
            tracing::subscriber::set_default(Registry::default().with(log_layer().await.unwrap()));

        for n in 0..5 {
            tracing::debug!(n, "Line");
        }
        // Three requests, each of which Laravel's HTTP client logs at this level.
        assert_eq!(flush_logs().await.unwrap(), 5);
        assert_eq!(
            waiting_logs().await.unwrap(),
            0,
            "the requests' own lines were queued"
        );
        assert_eq!(flush_logs().await.unwrap(), 0);
        drop(logging);

        let found = documents(&index).await;
        assert_eq!(
            found
                .iter()
                .map(|document| document["message"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["Line"; 5]
        );
        assert_eq!(
            found
                .iter()
                .map(|document| document["numeric_labels"]["n"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            [0, 1, 2, 3, 4]
        );

        delete_stream(&index).await;
    })
    .await;
}

#[laravel::test]
async fn lines_wait_while_the_cluster_is_away_and_the_newest_are_left_out_when_they_do_not_fit() {
    let Some(url) = cluster() else { return };
    let index = stream();
    let there = url.clone();
    configure(
        &url,
        &index,
        &[
            ("ELASTICSEARCH_LOGS_CONNECTION", "logs"),
            ("ELASTICSEARCH_LOGS_BUFFER", "100"),
        ],
    )
    .with_config(move |config, _| {
        let elasticsearch = config.section_mut::<ElasticsearchConfig>();
        // The log's own connection: a node that isn't there, and then one that is.
        elasticsearch.connections.insert(
            "logs".to_owned(),
            ConnectionConfig::new(["http://127.0.0.1:9"]),
        );
        elasticsearch.connections.insert(
            "later".to_owned(),
            signed_in(ConnectionConfig::new([there.as_str()])),
        );
    })
    .create()
    .scope(async || {
        let logging =
            tracing::subscriber::set_default(Registry::default().with(log_layer().await.unwrap()));

        for n in 0..130 {
            tracing::info!(n, "Line");
        }
        assert_eq!(
            waiting_logs().await.unwrap(),
            100,
            "the queue holds what it is set to hold"
        );
        assert_eq!(flush_logs().await.unwrap(), 0);
        assert_eq!(
            waiting_logs().await.unwrap(),
            100,
            "what couldn't be sent waits on"
        );
        drop(logging);

        // Nothing was written anywhere.
        assert!(
            !Elasticsearch::connection("later")
                .unwrap()
                .index(&index)
                .exists()
                .await
                .unwrap()
        );
    })
    .await;
}

#[laravel::test]
async fn a_line_elasticsearch_refuses_is_not_sent_again() {
    let Some(url) = cluster() else { return };
    // An index, not a data stream, that takes no field it doesn't know.
    let index = format!("laravel-test-strict-{}", laravel::str::uuid().simple());
    configure(&url, &index, &[])
        .create()
        .scope(async || {
            Elasticsearch::index(&index)
                .create_with(json!({ "mappings": { "dynamic": "strict", "properties": { "message": { "type": "text" } } } }))
                .await
                .unwrap();
            let heard = Heard::default();
            let logging = tracing::subscriber::set_default(Registry::default().with(log_layer().await.unwrap()).with(heard.clone()));

            tracing::info!("Refused: the index has no @timestamp");
            tracing::info!("Refused too");
            assert_eq!(flush_logs().await.unwrap(), 0);
            assert_eq!(waiting_logs().await.unwrap(), 0, "a refused line would be refused again");
            drop(logging);

            // The application's other log channels are told, in Elasticsearch's words, and
            // the warning is not one more line to send.
            let said = heard.said();
            assert_eq!(said.len(), 1, "{said:?}");
            assert!(said[0].starts_with("Elasticsearch refused lines of the log: strict_dynamic_mapping_exception: "), "{said:?}");

            assert_eq!(Elasticsearch::index(&index).count().await.unwrap(), 0);
            Elasticsearch::index(&index).delete().await.unwrap();
        })
        .await;
}

#[laravel::test]
async fn an_index_that_is_no_data_stream_takes_the_lines_as_well() {
    let Some(url) = cluster() else { return };
    let index = format!("laravel-test-plain-{}", laravel::str::uuid().simple());
    configure(&url, &index, &[("ELASTICSEARCH_LOGS_LEVEL", "warn")])
        .create()
        .scope(async || {
            let logging = tracing::subscriber::set_default(
                Registry::default().with(log_layer().await.unwrap()),
            );

            tracing::info!("Below the level");
            tracing::warn!("At the level");
            tracing::error!("Above it");
            assert_eq!(flush_logs().await.unwrap(), 2);
            drop(logging);

            let found = documents(&index).await;
            assert_eq!(
                found
                    .iter()
                    .map(|document| document["log"]["level"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                ["warn", "error"]
            );
            assert!(
                found[0].get("data_stream").is_none(),
                "the name says nothing of a data stream: {}",
                found[0]
            );
            // It is an index like any other: no data stream has its name.
            let streams = Elasticsearch::request(Method::GET, format!("/_data_stream/{index}"))
                .unwrap()
                .send_any()
                .await
                .unwrap();
            let none = streams.status() == 404
                || streams.value().unwrap()["data_streams"]
                    .as_array()
                    .is_some_and(Vec::is_empty);
            assert!(none, "{}", streams.text());

            Elasticsearch::index(&index).delete().await.unwrap();
        })
        .await;
}

#[laravel::test]
async fn a_cluster_that_does_not_take_the_lines_is_left_alone_for_a_while() {
    configure("http://search.test:9200", "logs-laraveltest-default", &[])
        .create()
        .scope(async || {
            let http = client::fake().with(
                "*/_bulk*",
                client::sequence()
                    .push(client::response().status(503).json(json!({ "error": { "type": "unavailable_shards_exception", "reason": "the node is starting" }, "status": 503 })))
                    .push(client::response().status(503).json(json!({ "error": { "type": "unavailable_shards_exception", "reason": "the node is starting" }, "status": 503 })))
                    .push(json!({ "took": 1, "errors": false, "items": [] })),
            );
            let heard = Heard::default();
            let logging = tracing::subscriber::set_default(Registry::default().with(log_layer().await.unwrap()).with(heard.clone()));

            tracing::info!("First");
            assert_eq!(flush_logs().await.unwrap(), 0);
            http.assert_sent_count(1);
            assert_eq!(waiting_logs().await.unwrap(), 1, "the line waits");

            // The next time comes while the cluster is left alone: it isn't asked.
            tracing::info!("Second");
            assert_eq!(flush_logs().await.unwrap(), 0);
            http.assert_sent_count(1);

            // A process that ends tries once more, whatever came before.
            assert_eq!(flush_last_logs().await.unwrap(), 0);
            http.assert_sent_count(2);
            assert_eq!(waiting_logs().await.unwrap(), 2);

            // Two failures are four seconds of rest. Then the lines go, in their order.
            tokio::time::sleep(Duration::from_millis(4_200)).await;
            assert_eq!(flush_logs().await.unwrap(), 2);
            http.assert_sent_count(3);
            assert_eq!(waiting_logs().await.unwrap(), 0);
            drop(logging);

            let said = heard.said();
            assert_eq!(said.len(), 1, "one warning a minute: {said:?}");
            assert!(said[0].starts_with("The log couldn't be sent to Elasticsearch: Elasticsearch answered 503"), "{said:?}");
            assert_eq!(waiting_logs().await.unwrap(), 0, "the warning is not one more line to send");
        })
        .await;
}

#[laravel::test]
async fn a_process_that_ends_gives_a_cluster_that_says_nothing_three_seconds() {
    // A node that takes every connection and never says a word.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let silent = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });

    configure(&url, "logs-laraveltest-default", &[])
        .create()
        .scope(async || {
            let logging = tracing::subscriber::set_default(
                Registry::default().with(log_layer().await.unwrap()),
            );

            tracing::info!("Left behind");
            let started = Instant::now();
            assert_eq!(flush_last_logs().await.unwrap(), 0);
            let took = started.elapsed();
            drop(logging);

            assert!(
                took >= Duration::from_millis(2_800) && took < Duration::from_millis(4_500),
                "{took:?}"
            );
            assert_eq!(
                waiting_logs().await.unwrap(),
                1,
                "the line is kept while the process lives"
            );
        })
        .await;
    silent.abort();
}

#[laravel::test]
async fn without_the_setting_nothing_is_installed() {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ElasticsearchServiceProvider::new());
        })
        .create()
        .scope(async || {
            assert!(log_layer().await.is_err());
            assert!(flush_logs().await.is_err());
        })
        .await;
}
