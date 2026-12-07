//! `RequestCriteria`: the PHP package's query-string grammar, checked against what the repository
//! declares, on SQLite.

mod common;

use common::{Post, posts, seed, titles};
use laravel::model::Model;
use laravel::testing::prelude::*;
use laravel_repositories::{Operator, Repository, RequestCriteria};
use serde_json::{Value, json};

/// The titles of the posts that `query` selects through the test repository.
async fn search(query: &str) -> laravel::Result<Vec<String>> {
    let found = posts()
        .push_criteria(RequestCriteria::from_query(query))
        .all()
        .await?;
    Ok(titles(&found).into_iter().map(str::to_owned).collect())
}

/// The validation errors of `query`, keyed by parameter.
async fn errors(query: &str) -> Value {
    let error = posts()
        .push_criteria(RequestCriteria::from_query(query))
        .all()
        .await
        .expect_err(query);
    assert_eq!(error.status(), 422, "{query}: {error}");
    let errors = error
        .downcast_ref::<laravel::validation::InvalidInput>()
        .unwrap_or_else(|| panic!("{query}: {error} isn't InvalidInput"));
    serde_json::to_value(errors.errors()).unwrap()
}

#[laravel::test(app = common::create)]
async fn searching_every_field_and_named_fields(_app: Application) -> laravel::Result<()> {
    seed().await?;

    // The PHP package's own tests...
    let mut found = search("search=Alpha").await?;
    found.sort();
    assert_eq!(
        found,
        ["Alpha post", "Gamma entry"],
        "the body `alpha tail` matches too"
    );
    assert_eq!(search("search=title:Alpha").await?, ["Alpha post"]);
    assert_eq!(
        search("orderBy=title&sortedBy=asc").await?[..3],
        ["Alpha post", "Beta post", "Delta entry"]
    );
    assert_eq!(
        search("search=post&orderBy=title&sortedBy=desc").await?,
        ["Epsilon post", "Beta post", "Alpha post"]
    );

    // OR by default, AND with searchJoin=and...
    assert_eq!(
        search("search=status:published;votes:20&orderBy=id").await?,
        ["Alpha post", "Gamma entry", "Epsilon post"]
    );
    assert_eq!(
        search("search=status:published;votes:20&searchJoin=and").await?,
        ["Gamma entry"]
    );
    assert_eq!(
        search("search=status:published;votes:20&searchJoin=AND").await?,
        ["Gamma entry"]
    );

    // A bare value and named values together...
    assert_eq!(
        search("search=Gamma;status:draft&orderBy=id").await?,
        ["Beta post", "Gamma entry", "Zeta note"]
    );

    // Between and in...
    assert_eq!(
        search("search=price:100,300&orderBy=price").await?,
        ["Alpha post", "Beta post", "Epsilon post"]
    );
    let seeded_ids: Vec<i64> = Post::query().order_by(Post::id).pluck(Post::id).await?;
    let query = format!(
        "search=id:{},{}&searchFields=id:in&orderBy=id",
        seeded_ids[1], seeded_ids[4]
    );
    assert_eq!(search(&query).await?, ["Beta post", "Epsilon post"]);

    // Related fields search through the relation...
    assert_eq!(
        search("search=author.name:Abigail&orderBy=id").await?,
        ["Gamma entry", "Delta entry", "Zeta note"]
    );
    assert_eq!(
        search("search=category.name:Tech&orderBy=id").await?,
        ["Beta post", "Epsilon post", "Zeta note"]
    );
    assert_eq!(
        search("search=author.email:taylor@laravel.com;status:draft&searchJoin=and").await?,
        ["Beta post"]
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn search_fields_choose_fields_and_conditions(_app: Application) -> laravel::Result<()> {
    seed().await?;

    assert_eq!(
        search("search=Alpha&searchFields=title").await?,
        ["Alpha post"]
    );
    assert_eq!(
        search("search=John&searchFields=title;body:like").await?,
        ["Zeta note"]
    );
    assert_eq!(
        search("search=Alpha+post&searchFields=title:%3D").await?,
        ["Alpha post"]
    );
    assert!(
        search("search=Alpha&searchFields=title:%3D")
            .await?
            .is_empty()
    );
    assert_eq!(
        search("search=Alpha&searchFields[]=title&searchFields[]=status").await?,
        ["Alpha post"]
    );

    // A field the search names counts even when searchFields leaves it out, as in PHP...
    assert_eq!(
        search("search=votes:3&searchFields=title").await?,
        ["Zeta note"]
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn values_are_bound_never_written_into_the_sql(_app: Application) -> laravel::Result<()> {
    seed().await?;

    assert!(search("search=title:'+OR+1%3D1+--").await?.is_empty());
    assert!(
        search("search=%27%29%3B+DROP+TABLE+posts%3B+--")
            .await?
            .is_empty()
    );
    assert_eq!(Post::query().count().await?, 6);

    // `like` matches `%` and `_` literally...
    assert_eq!(search("search=body:%25").await?, ["Delta entry"]);
    assert_eq!(search("search=body:_").await?, ["Delta entry"]);
    assert!(search("search=title:%25%25%25").await?.is_empty());

    // A colon inside a value that doesn't name a field is part of the value...
    assert!(search("search=12:30").await?.is_empty());
    assert!(search("search=http://example.com/?a=b").await?.is_empty());
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_bare_value_that_fits_no_field_matches_nothing(_app: Application) -> laravel::Result<()> {
    seed().await?;

    let numbers = Repository::<Post>::new().searchable("votes", Post::votes, Operator::Equals);
    let found = numbers
        .push_criteria(RequestCriteria::from_query("search=abc"))
        .all()
        .await?;
    assert!(found.is_empty());
    let found = numbers
        .push_criteria(RequestCriteria::from_query("search=20"))
        .all()
        .await?;
    assert_eq!(titles(&found), ["Gamma entry"]);

    // With searchJoin=and, a field the value doesn't fit fails the whole search...
    assert!(search("search=Alpha&searchJoin=and").await?.is_empty());

    // A repository without searchable fields ignores the search, as in PHP...
    let found = Repository::<Post>::new()
        .push_criteria(RequestCriteria::from_query("search=Alpha"))
        .all()
        .await?;
    assert_eq!(found.len(), 6);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn sorting_by_fields_and_by_related_columns(_app: Application) -> laravel::Result<()> {
    seed().await?;

    assert_eq!(
        search("orderBy=votes&sortedBy=desc").await?[..2],
        ["Gamma entry", "Alpha post"]
    );
    // Several sorts, each with its own direction or the first one...
    assert_eq!(
        search("orderBy=status;votes&sortedBy=desc;asc").await?,
        [
            "Epsilon post",
            "Alpha post",
            "Gamma entry",
            "Zeta note",
            "Beta post",
            "Delta entry",
        ]
    );
    assert_eq!(
        search("orderBy=published;votes&sortedBy=desc").await?[..3],
        ["Gamma entry", "Alpha post", "Epsilon post"]
    );

    // A related column, through the relation's name or its table, as `posts|title` in PHP...
    let taylor_first = [
        "Alpha post",
        "Beta post",
        "Epsilon post",
        "Gamma entry",
        "Delta entry",
        "Zeta note",
    ];
    assert_eq!(
        search("orderBy=author|name;id&sortedBy=desc;asc").await?,
        taylor_first
    );
    assert_eq!(
        search("orderBy=users|users.name;id&sortedBy=desc;asc").await?,
        taylor_first
    );
    assert_eq!(
        search("orderBy=users:user_id|name;id&sortedBy=desc;asc").await?,
        taylor_first
    );
    assert_eq!(
        search("orderBy=users:user_id,id|users.name;id&sortedBy=desc;asc").await?,
        taylor_first
    );

    // A nullable relation keeps the posts without one...
    let by_category = search("orderBy=category|name;id&sortedBy=desc;asc").await?;
    assert_eq!(by_category.len(), 6);
    assert_eq!(by_category[..3], ["Beta post", "Epsilon post", "Zeta note"]);

    // A sort by a related column combines with a search on the same relation...
    assert_eq!(
        search("search=author.name:Otwell&orderBy=author|name;votes&sortedBy=asc;desc").await?[..3],
        ["Gamma entry", "Zeta note", "Delta entry"]
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn with_and_with_count_load_declared_relations(_app: Application) -> laravel::Result<()> {
    seed().await?;

    let found = posts()
        .push_criteria(RequestCriteria::from_query(
            "with=comments;author&withCount=tags&orderBy=id",
        ))
        .all()
        .await?;
    assert_eq!(found[0].comments.len(), 3);
    assert_eq!(found[0].user.name, "Taylor Otwell");
    assert_eq!(found[0].tags.count(), 2);
    assert_eq!(found[1].tags.count(), 0);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn invalid_parameters_are_validation_errors(_app: Application) -> laravel::Result<()> {
    seed().await?;

    let cases: &[(&str, &str, &str)] = &[
        (
            "orderBy=password",
            "orderBy",
            "`password`, which isn't searchable",
        ),
        ("orderBy=author.name", "orderBy", "author|name"),
        (
            "orderBy=secrets|name",
            "orderBy",
            "`secrets`, which isn't a relation",
        ),
        (
            "orderBy=author:nope|name",
            "orderBy",
            "`nope`, which isn't a column of posts",
        ),
        (
            "orderBy=author:user_id,nope|name",
            "orderBy",
            "`nope`, which isn't a column of users",
        ),
        (
            "orderBy=author|password",
            "orderBy",
            "`author.password`, which isn't searchable",
        ),
        (
            "orderBy=author|posts.name",
            "orderBy",
            "`posts.name`, which isn't a column of author",
        ),
        ("orderBy=title&sortedBy=sideways", "sortedBy", "asc or desc"),
        ("search=id:abc", "search", "wrong type: `abc`"),
        ("search=votes:1.5", "search", "wrong type"),
        ("search=price:100", "search", "two values"),
        ("search=price:1,2,3", "search", "two values"),
        (
            "search=Alpha&searchFields=nope",
            "searchFields",
            "`nope`, which isn't searchable",
        ),
        (
            "search=Alpha&searchFields=title:between",
            "searchFields",
            "`between`, which isn't accepted",
        ),
        (
            "search=Alpha&searchFields=title:drop",
            "searchFields",
            "`drop`, which isn't accepted",
        ),
        ("search=Alpha&searchJoin=xor", "searchJoin", "and or or"),
        ("with=secrets", "with", "`secrets`, which isn't a relation"),
        ("with=comments.user", "with", "`comments.user`"),
        ("withCount=secrets", "withCount", "`secrets`"),
        (
            "filter=password_hash",
            "filter",
            "`password_hash`, which isn't a column of posts",
        ),
        (
            "orderBy=id;DROP+TABLE+posts",
            "orderBy",
            "`DROP TABLE posts`",
        ),
    ];
    for (query, parameter, message) in cases {
        let found = errors(query).await;
        let text = found[*parameter].to_string();
        assert!(text.contains(message), "{query}: {found}");
    }

    // Every parameter's errors come back together...
    let together = errors("orderBy=nope&with=nope&searchJoin=nope&search=Alpha").await;
    assert_eq!(together.as_object().unwrap().len(), 3, "{together}");

    // Too many entries or values...
    let many = vec!["id"; 51].join(";");
    assert!(
        errors(&format!("orderBy={many}")).await["orderBy"]
            .to_string()
            .contains("at most 50")
    );
    let values = (0..1001)
        .map(|value| value.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let query = format!("search=id:{values}&searchFields=id:in");
    assert!(
        errors(&query).await["search"]
            .to_string()
            .contains("at most 1000")
    );

    assert_eq!(Post::query().count().await?, 6);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn hostile_query_strings_answer_but_never_fail(_app: Application) -> laravel::Result<()> {
    seed().await?;

    let long = "a".repeat(20_000);
    for query in [
        "search=%00%01%02",
        "search=;;;;;;;;:::::::;;;;",
        "search=:&searchFields=:&orderBy=|&sortedBy=;",
        "orderBy=|||&sortedBy=desc",
        "orderBy=:|:",
        "orderBy=author:|",
        "orderBy=author:,|name",
        "search[]=a&search[]=b&searchJoin[]=and",
        "=&&&=&==&search",
        "search=%E0%A4%A&orderBy=%",
        "search=%FF%FE%FD",
        &format!("search={long}"),
        &format!("search=title:{long}"),
        &format!("orderBy={long}"),
        "search=id:9223372036854775808",
        "search=id:-9223372036854775809",
        "search=price:1e400,2",
        "search=votes:NaN",
        "search=published:maybe",
        "search=status:%27draft%27",
    ] {
        let result = posts()
            .push_criteria(RequestCriteria::from_query(query))
            .all()
            .await;
        match result {
            Ok(_) => {}
            Err(error) => assert_eq!(error.status(), 422, "{query}: {error}"),
        }
    }
    assert_eq!(Post::query().count().await?, 6);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_criterion_reads_the_current_request(app: Application) -> laravel::Result<()> {
    seed().await?;

    let response = app.get("/api/posts?search=title:Alpha").await;
    response.assert_ok();
    let body: Value = response.json();
    assert_eq!(body.as_array().map(Vec::len), Some(1));
    assert_eq!(body[0]["title"], "Alpha post");

    // `filter` keeps only the columns it names, and the loaded relations...
    let response = app
        .get("/api/posts?filter=id;title&with=comments&orderBy=id&search=status:published")
        .await;
    response.assert_ok();
    let body: Value = response.json();
    let first = body[0].as_object().unwrap();
    let mut keys: Vec<&str> = first.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["comments", "id", "title"]);
    assert_eq!(body[0]["comments"].as_array().map(Vec::len), Some(3));

    // An invalid parameter is a 422 with the errors, not a 500...
    let response = app.get("/api/posts?orderBy=password&sortedBy=up").await;
    response.assert_status(422);
    response.assert_json_path_where("errors.orderBy.0", |message: String| {
        message.contains("isn't searchable")
    });
    response.assert_json_path_where("errors.sortedBy.0", |message: String| {
        message.contains("asc or desc")
    });
    response.assert_json_path_where("message", |message: String| {
        message.starts_with("The orderBy parameter names `password`")
            && message.ends_with("(and 1 more error)")
    });
    // ...and a direction that serves two sorts is reported once.
    let response = app.get("/api/posts?orderBy=title;votes&sortedBy=up").await;
    response.assert_status(422);
    response.assert_json_path_where("errors.sortedBy", |messages: Vec<String>| {
        messages.len() == 1
    });

    // The names of the parameters come from the configuration...
    let app = common::configure()
        .with_envs([
            ("REPOSITORY_SEARCH_PARAM", "q"),
            ("REPOSITORY_ORDER_BY_PARAM", "sort"),
        ])
        .create();
    app.boot().await?;
    let response = app
        .get("/api/posts?q=title:Beta&search=title:Alpha&sort=nope")
        .await;
    response.assert_status(422);
    response.assert_json_path_where("errors.sort.0", |message: String| {
        message.contains("`nope`")
    });
    Ok(())
}

#[laravel::test]
async fn criteria_answer_through_the_extractor() {
    let request = laravel::http::Request::from_http(
        laravel::axum::http::Request::builder()
            .uri("/posts?search=title%3AAlpha&orderBy=id")
            .body(laravel::axum::body::Body::empty())
            .unwrap(),
    );
    let criteria = RequestCriteria::from_request(&request);
    let rendered = format!("{criteria:?}");
    assert!(rendered.contains("title:Alpha"), "{rendered}");
    let _ = json!(Post::META.name);
}
