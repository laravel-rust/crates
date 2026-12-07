//! Presenters, transformers, includes and the `data` / `meta.pagination` envelope.

mod common;

use common::{Comment, Post, PostPresenter, posts, seed};
use laravel::model::{Relation, model};
use laravel::testing::prelude::*;
use laravel_repositories::{ModelPresenter, Repository, RequestCriteria, Transformable};
use serde_json::{Value, json};

#[laravel::test(app = common::create)]
async fn a_page_has_fractals_pagination_block(app: Application) -> laravel::Result<()> {
    seed().await?;

    let response = app.get("/api/posts/presented?orderBy=id").await;
    response.assert_ok();
    let body: Value = response.json();
    assert_eq!(body["data"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        body["data"][0],
        json!({ "id": body["data"][0]["id"], "title": "Alpha post", "votes": 10 })
    );
    let pagination = &body["meta"]["pagination"];
    assert_eq!(pagination["total"], 6);
    assert_eq!(pagination["count"], 2);
    assert_eq!(pagination["per_page"], 2);
    assert_eq!(pagination["current_page"], 1);
    assert_eq!(pagination["total_pages"], 3);
    assert_eq!(
        pagination["links"].as_object().map(|links| links.len()),
        Some(1)
    );
    let next = pagination["links"]["next"].as_str().unwrap();
    assert!(
        next.ends_with("/api/posts/presented?orderBy=id&page=2"),
        "{next}"
    );

    let body: Value = app
        .get("/api/posts/presented?orderBy=id&page=2")
        .await
        .json();
    let links = &body["meta"]["pagination"]["links"];
    assert!(
        links["previous"]
            .as_str()
            .unwrap()
            .ends_with("orderBy=id&page=1")
    );
    assert!(
        links["next"]
            .as_str()
            .unwrap()
            .ends_with("orderBy=id&page=3")
    );

    let body: Value = app
        .get("/api/posts/presented?orderBy=id&page=3")
        .await
        .json();
    assert!(body["meta"]["pagination"]["links"].get("next").is_none());

    // An empty page keeps the links an object, as Fractal does...
    let body: Value = app
        .get("/api/posts/presented?search=title:nothing")
        .await
        .json();
    assert_eq!(body["data"], json!([]));
    assert_eq!(body["meta"]["pagination"]["links"], json!({}));
    assert_eq!(body["meta"]["pagination"]["total_pages"], 1);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn includes_come_from_the_request_and_nest(app: Application) -> laravel::Result<()> {
    seed().await?;

    let body: Value = app
        .get("/api/posts/presented?orderBy=id&with=author;comments&include=author,comments")
        .await
        .json();
    let first = &body["data"][0];
    assert_eq!(
        first["author"],
        json!({ "data": { "id": first["author"]["data"]["id"], "name": "Taylor Otwell" } })
    );
    assert_eq!(first["comments"]["data"].as_array().map(Vec::len), Some(3));
    assert_eq!(first["comments"]["data"][0]["body"], "First!");

    // An include the transformer doesn't offer is left out, and so is one whose relation isn't
    // loaded...
    let body: Value = app
        .get("/api/posts/presented?orderBy=id&include=author,secrets")
        .await
        .json();
    assert!(body["data"][0].get("author").is_none());
    assert!(body["data"][0].get("secrets").is_none());

    // Nested includes, from the repository...
    let repository = posts()
        .presenter(PostPresenter)
        .with_eager(|| Post::comments.with(Comment::user))
        .includes(["comments.author"])
        .order_by(Post::id);
    let found = repository.all().await?;
    let presented = repository.present(&found)?;
    let comment = &presented["data"][0]["comments"]["data"][0];
    assert_eq!(comment["author"]["data"]["name"], "Abigail Otwell");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn items_collections_filters_and_skipping_the_presenter(
    _app: Application,
) -> laravel::Result<()> {
    let seeded = seed().await?;
    let presented = posts().presenter(PostPresenter);

    let post = presented.find(seeded.posts[0].id).await?;
    assert_eq!(presented.present(&post)?["data"]["title"], "Alpha post");

    let all = presented.order_by(Post::id).all().await?;
    let value = presented.present(&all)?;
    assert_eq!(value["data"].as_array().map(Vec::len), Some(6));
    assert!(value.get("meta").is_none());
    assert_eq!(presented.present(all.as_slice())?, value);

    // `filter` keeps the transformer's fields it names...
    let filtered = presented.push_criteria(RequestCriteria::from_query("filter=title"));
    assert_eq!(
        filtered.present(&post)?,
        json!({ "data": { "title": "Alpha post" } })
    );
    assert_eq!(
        presented.visible(["id"]).hidden(["id"]).present(&post)?,
        json!({ "data": {} })
    );

    // skip_presenter gives the model's own JSON...
    let plain = presented.skip_presenter(true).present(&post)?;
    assert_eq!(plain["slug"], "alpha-post");
    assert_eq!(plain["status"], "published");
    assert!(plain.get("data").is_none());

    // Without a presenter, a page is the framework's paginator, filtered...
    let page = posts().order_by(Post::id).paginate(2).await?;
    let plain = posts().hidden(["body", "slug"]).present(&page)?;
    assert_eq!(plain["total"], 6);
    assert_eq!(plain["data"][0]["title"], "Alpha post");
    assert!(plain["data"][0].get("body").is_none());
    assert!(plain["data"][0].get("slug").is_none());

    // A simple page has no totals...
    let simple = presented.order_by(Post::id).simple_paginate(4).await?;
    let value = presented.present(&simple)?;
    let pagination = &value["meta"]["pagination"];
    assert_eq!(pagination["count"], 4);
    assert!(pagination.get("total").is_none());
    assert!(pagination["links"]["next"].is_string());
    Ok(())
}

#[laravel::test(app = common::create)]
async fn plain_presentation_keeps_relations_and_counts(_app: Application) -> laravel::Result<()> {
    seed().await?;
    let repository = posts()
        .with(Post::user)
        .with_count(Post::comments)
        .push_criteria(RequestCriteria::from_query("filter=id;title&orderBy=id"));
    let found = repository.all().await?;
    let value = repository.present(&found)?;
    let first = value[0].as_object().unwrap();
    assert_eq!(first["title"], "Alpha post");
    assert_eq!(first["user"]["name"], "Taylor Otwell");
    assert!(first.keys().any(|key| key.contains("count")), "{first:?}");
    assert!(first.get("votes").is_none());
    let _ = Post::comments.count();
    Ok(())
}

fn array_serializer() -> Application {
    common::configure()
        .with_env("REPOSITORY_FRACTAL_SERIALIZER", "array")
        .create()
}

#[laravel::test(app = array_serializer)]
async fn the_array_serializer_leaves_items_unwrapped(app: Application) -> laravel::Result<()> {
    seed().await?;
    let body: Value = app
        .get("/api/posts/presented?orderBy=id&with=author&include=author")
        .await
        .json();
    // A list is still under `data`, an included item isn't wrapped...
    assert_eq!(body["data"][0]["author"]["name"], "Taylor Otwell");
    assert_eq!(body["meta"]["pagination"]["total"], 6);
    Ok(())
}

/// A model that presents itself.
#[model(table = "tags")]
pub struct Label {
    /// The key.
    pub id: i64,
    /// The name.
    pub name: String,
}

impl Transformable for Label {}

#[laravel::test(app = common::create)]
async fn transformable_models_present_themselves(_app: Application) -> laravel::Result<()> {
    seed().await?;
    let labels = Repository::<Label>::new()
        .presenter(ModelPresenter)
        .order_by(Label::id);
    let all = labels.all().await?;
    let value = labels.present(&all)?;
    assert_eq!(value["data"][0]["name"], "rust");
    assert_eq!(value["data"][1]["name"], "laravel");
    Ok(())
}

#[laravel::test(app = common::cached)]
async fn a_request_can_skip_the_cache(app: Application) -> laravel::Result<()> {
    seed().await?;
    let statements = common::Statements::listen();
    let reads = |statements: &common::Statements| {
        statements
            .take()
            .iter()
            .filter(|sql| sql.starts_with("select") && sql.contains("from posts"))
            .count()
    };

    app.get("/api/posts/cached").await.assert_ok();
    app.get("/api/posts/cached").await.assert_ok();
    assert_eq!(reads(&statements), 1);
    app.get("/api/posts/cached?skipCache=true")
        .await
        .assert_ok();
    app.get("/api/posts/cached?skipCache=1").await.assert_ok();
    assert_eq!(reads(&statements), 2);
    // `0` doesn't skip, and a parameter that changes nothing in the read doesn't change the key...
    app.get("/api/posts/cached?skipCache=0&unrelated=1")
        .await
        .assert_ok();
    assert_eq!(reads(&statements), 0);
    // ...while a search does.
    app.get("/api/posts/cached?search=title:Alpha")
        .await
        .assert_ok();
    app.get("/api/posts/cached?search=title:Alpha")
        .await
        .assert_ok();
    assert_eq!(reads(&statements), 1);
    Ok(())
}
