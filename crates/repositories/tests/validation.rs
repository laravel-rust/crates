//! Validators: the create and update rules that writes must pass, with the framework's errors.

mod common;

use std::ops::Deref;
use std::sync::Arc;

use common::{EditPost, NewPost, Post, post_rules, posts, seed};
use laravel::container::Inject;
use laravel::testing::prelude::*;
use laravel::validation::{InvalidInput, Rule, Rules};
use laravel_repositories::{Action, Repository, Validator, validate};
use serde_json::{Value, json};

/// The rules as a validator struct, like the PHP package's `LaravelValidator` subclasses.
struct PostValidator;

impl Validator<Post> for PostValidator {
    fn rules(&self, action: Action<'_, Post>) -> Rules {
        post_rules(action).field("body", [Rule::max_length(5)])
    }
}

#[laravel::test(app = common::create)]
async fn failing_writes_answer_with_the_validation_errors(
    _app: Application,
) -> laravel::Result<()> {
    let seeded = seed().await?;
    let validated = posts().rules(post_rules);

    let error = validated
        .create(NewPost::new(seeded.taylor.id, "ab"))
        .await
        .unwrap_err();
    assert_eq!(error.status(), 422);
    let Some(errors) = error.downcast_ref::<InvalidInput>() else {
        panic!("{error} isn't a validation error");
    };
    assert!(
        errors.errors()["title"][0].contains("at least 3"),
        "{:?}",
        errors.errors()
    );
    assert_eq!(Post::query().count().await?, 6, "nothing was inserted");

    // The slug of another post is taken...
    let error = validated
        .create(NewPost::new(seeded.taylor.id, "Alpha post"))
        .await
        .unwrap_err();
    assert_eq!(error.status(), 422);

    // An update keeps its own slug, but can't take another post's...
    let alpha = &seeded.posts[0];
    let edit = |slug: &str| EditPost {
        title: "Alpha again".to_owned(),
        slug: slug.to_owned(),
    };
    validated.update(edit("alpha-post"), alpha.id).await?;
    let error = validated
        .update(edit("beta-post"), alpha.id)
        .await
        .unwrap_err();
    assert_eq!(error.status(), 422);

    // A validator struct, and update_or_create's create rules...
    let structured = posts().validator(PostValidator);
    let mut input = NewPost::new(seeded.taylor.id, "Fine title");
    input.body = Some("far too long".to_owned());
    assert_eq!(structured.create(input).await.unwrap_err().status(), 422);
    let error = structured
        .update_or_create(Post::slug.eq("nowhere"), edit("alpha-post"))
        .await
        .unwrap_err();
    assert_eq!(error.status(), 422, "alpha-post is taken for a create");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn validation_errors_answer_api_clients_with_422(app: Application) -> laravel::Result<()> {
    let seeded = seed().await?;

    let response = app
        .post("/api/posts")
        .json(json!({ "user_id": seeded.taylor.id, "title": "x", "slug": "alpha-post" }))
        .await;
    response
        .assert_status(422)
        .assert_invalid(&["title", "slug"]);

    let response = app
        .post("/api/posts")
        .json(json!({ "user_id": seeded.taylor.id, "title": "Valid title", "slug": "valid-title" }))
        .await;
    response.assert_ok();
    let body: Value = response.json();
    assert_eq!(body["slug"], "valid-title");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn validating_without_a_repository(_app: Application) -> laravel::Result<()> {
    validate(
        &PostValidator,
        Action::Create,
        &json!({ "title": "Fine", "slug": "fine", "body": "ok" }),
    )
    .await?;
    let error = validate(&PostValidator, Action::Create, &json!({ "title": "" }))
        .await
        .unwrap_err();
    assert_eq!(error.status(), 422);
    let error = validate(
        &PostValidator,
        Action::Create,
        &json!(["not", "an", "object"]),
    )
    .await
    .unwrap_err();
    assert_eq!(error.status(), 500);
    Ok(())
}

/// The contract that handlers ask the container for, as the PHP package's repository interface.
pub trait PostRepository: Deref<Target = Repository<Post>> + Send + Sync {
    /// The published posts.
    fn published(&self) -> Repository<Post>;
}

/// The implementation, as the PHP package's `PostRepositoryEloquent`.
#[derive(Debug)]
pub struct PostRepositoryEloquent(Repository<Post>);

impl Deref for PostRepositoryEloquent {
    type Target = Repository<Post>;

    fn deref(&self) -> &Repository<Post> {
        &self.0
    }
}

impl PostRepository for PostRepositoryEloquent {
    fn published(&self) -> Repository<Post> {
        self.push_criteria(common::Published)
    }
}

/// A handler that only knows the contract.
pub async fn published(
    posts: Inject<dyn PostRepository>,
) -> laravel::Result<laravel::http::Json<Value>> {
    let found = posts.published().order_by(Post::id).all().await?;
    let count = posts.count().await?;
    Ok(laravel::http::Json(
        json!({ "titles": common::titles(&found), "count": count }),
    ))
}

fn bound() -> Application {
    common::configure()
        .with_services(|app| {
            app.bind_as(async |_app| {
                Ok(Arc::new(PostRepositoryEloquent(posts())) as Arc<dyn PostRepository>)
            });
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.get("/published", published);
            });
        })
        .create()
}

#[laravel::test(app = bound)]
async fn handlers_get_the_repository_through_its_trait(app: Application) -> laravel::Result<()> {
    seed().await?;
    let response = app.get("/api/published").await;
    response.assert_ok();
    let body: Value = response.json();
    assert_eq!(
        body,
        json!({ "titles": ["Alpha post", "Gamma entry", "Epsilon post"], "count": 6 })
    );
    Ok(())
}
