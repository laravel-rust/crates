//! `src/Features/SupportModels/UnitTest.php`.
//!
//! PHP's `Article` model is the test application's `posts` table here. Laravel Rust has no query
//! log, so "one query per request" isn't counted.

use laravel::Application;
use laravel::model::create;
use laravel::view::{View, data, view};
use laravel_livewire::Livewire;
use laravel_livewire::prelude::*;
use serde_json::Value;

use crate::{Post, create as create_app};

async fn seed() -> laravel::Result<()> {
    for title in ["First", "Second"] {
        create!(Post {
            title: title,
            body: "A body",
            secret: "s3cret"
        })
        .await?;
    }
    Ok(())
}

fn article_view() -> View {
    view("livewire.conformance.models.article", data! {})
}

fn articles_view() -> View {
    view("livewire.conformance.models.articles", data! {})
}

#[derive(Debug, Default, Component)]
pub struct HoldsAnArticle {
    pub article: Option<Post>,
}

#[component(name = "conformance.models.holds-an-article")]
impl HoldsAnArticle {
    async fn mount(&mut self) -> laravel::Result<()> {
        self.article = Post::query().order_by(Post::id).first().await?;
        Ok(())
    }

    fn render(&self) -> View {
        article_view()
    }
}

#[laravel::test(app = create_app)]
async fn test_model_properties_are_persisted(app: Application) -> laravel::Result<()> {
    seed().await?;
    let mut component = Livewire::test::<HoldsAnArticle>(&app).await;
    component.assert_see("First");
    component.refresh().await.assert_ok().assert_see("First");
    Ok(())
}

/// PHP throws "Can't set model properties directly"; the update is refused (README: `419`).
#[laravel::test(app = create_app)]
async fn test_cant_update_a_model_property(app: Application) -> laravel::Result<()> {
    seed().await?;
    let mut component = Livewire::test::<HoldsAnArticle>(&app).await;
    component.assert_see("First");
    component
        .set("article.title", "bar")
        .await
        .assert_status(419);
    Ok(())
}

#[laravel::test(app = create_app)]
async fn test_cant_view_model_data_in_javascript(app: Application) -> laravel::Result<()> {
    seed().await?;
    let component = Livewire::test::<HoldsAnArticle>(&app).await;
    // What livewire.js reads: the data of a model tuple, which is null, and its key.
    let snapshot: Value = serde_json::from_str(component.snapshot().unwrap()).unwrap();
    let article = &snapshot["data"]["article"];
    assert_eq!(article[0], Value::Null, "{article}");
    assert_eq!(article[1]["s"], "mdl", "{article}");
    assert!(!component.snapshot().unwrap().contains("First"));
    assert!(!component.snapshot().unwrap().contains("s3cret"));
    Ok(())
}

#[derive(Debug, Default, Component)]
pub struct HoldsANewArticle {
    pub article: Option<Post>,
}

#[component(name = "conformance.models.holds-a-new-article")]
impl HoldsANewArticle {
    /// `new Article()`: a model that isn't in the database.
    fn mount(&mut self) {
        self.article = Some(Post {
            id: 0,
            title: String::new(),
            body: String::new(),
            secret: String::new(),
            __connection: Default::default(),
        });
    }

    fn render(&self) -> View {
        article_view()
    }
}

/// The next request gets no model, and the snapshot holds no data for it. Livewire's next request
/// gets a new, empty model; Laravel Rust models have no `exists`, so an `Option` holds `None`
/// there (README, "Models").
#[laravel::test(app = create_app)]
async fn test_unpersisted_models_can_be_assigned_but_no_data_is_persisted_between_requests(
    app: Application,
) {
    let mut component = Livewire::test::<HoldsANewArticle>(&app).await;
    component.assert_ok();
    let snapshot: Value = serde_json::from_str(component.snapshot().unwrap()).unwrap();
    assert_eq!(snapshot["data"]["article"][1].get("key"), None);
    component.refresh().await.assert_ok();
    assert_eq!(component.get::<Value>("article"), Some(Value::Null));
}

fn new_post() -> Post {
    Post {
        id: 0,
        title: "Draft".to_owned(),
        body: String::new(),
        secret: String::new(),
        __connection: Default::default(),
    }
}

/// Not a PHP test. Where PHP's ModelSynth restores a new, empty model, a model property that isn't
/// an `Option` has nothing to come back as: the render fails, naming the property (LW-9).
#[derive(Debug, Component)]
pub struct HoldsANewArticleAlways {
    pub article: Post,
}

impl Default for HoldsANewArticleAlways {
    fn default() -> Self {
        Self {
            article: new_post(),
        }
    }
}

#[component(name = "conformance.models.holds-a-new-article-always")]
impl HoldsANewArticleAlways {
    fn render(&self) -> View {
        article_view()
    }
}

#[laravel::test(app = create_app)]
async fn an_unsaved_model_in_a_model_property_fails_with_the_property_named(app: Application) {
    let component = Livewire::test::<HoldsANewArticleAlways>(&app).await;
    let response = component.response().unwrap();
    assert_eq!(response.status().as_u16(), 500);
    // The error page escapes the apostrophe of "isn't".
    let body = response.text();
    assert!(
        body.contains("the `article` property holds a `post` model that isn")
            && body.contains("make the property an `Option`"),
        "the error should name the property and say what to do"
    );
}

/// Not a PHP test: an unsaved model in a list of models fails the render too, naming the property
/// and the item (LW-9).
#[derive(Debug, Default, Component)]
pub struct HoldsArticlesAndANewOne {
    pub articles: Vec<Post>,
}

#[component(name = "conformance.models.holds-articles-and-a-new-one")]
impl HoldsArticlesAndANewOne {
    async fn mount(&mut self) -> laravel::Result<()> {
        self.articles = Post::query().order_by(Post::id).get().await?;
        self.articles.push(new_post());
        Ok(())
    }

    fn render(&self) -> View {
        articles_view()
    }
}

#[laravel::test(app = create_app)]
async fn an_unsaved_model_in_a_list_of_models_fails_with_the_property_named(
    app: Application,
) -> laravel::Result<()> {
    seed().await?;
    let component = Livewire::test::<HoldsArticlesAndANewOne>(&app).await;
    let response = component.response().unwrap();
    assert_eq!(response.status().as_u16(), 500);
    let body = response.text();
    assert!(
        body.contains("item 2 of the `articles` property is a `post` model that isn")
            && body.contains("save it before it goes in the list"),
        "the error should name the property and the item"
    );
    Ok(())
}

#[derive(Debug, Default, Component)]
pub struct HoldsArticles {
    pub articles: Vec<Post>,
    pub reversed: bool,
}

#[component(name = "conformance.models.holds-articles")]
impl HoldsArticles {
    async fn mount(&mut self, reversed: bool) -> laravel::Result<()> {
        if reversed {
            self.articles = Post::query().order_by(Post::id).get().await?;
            self.articles.reverse();
        } else {
            let first = Post::query().order_by(Post::id).first().await?;
            self.articles = first.into_iter().collect();
            self.articles.extend(self.articles.clone());
        }
        Ok(())
    }

    fn render(&self) -> View {
        articles_view()
    }
}

#[laravel::test(app = create_app)]
async fn test_collections_with_duplicate_models_are_available_when_hydrating(
    app: Application,
) -> laravel::Result<()> {
    seed().await?;
    let mut component = Livewire::test::<HoldsArticles>(&app)
        .with("reversed", false)
        .await;
    component.assert_see("First-0").assert_see("First-1");
    component
        .refresh()
        .await
        .assert_ok()
        .assert_see("First-0")
        .assert_see("First-1");
    Ok(())
}

#[laravel::test(app = create_app)]
async fn test_collections_retain_their_order_on_hydration(app: Application) -> laravel::Result<()> {
    seed().await?;
    let mut component = Livewire::test::<HoldsArticles>(&app)
        .with("reversed", true)
        .await;
    component.assert_see("Second-0").assert_see("First-1");
    component
        .refresh()
        .await
        .assert_ok()
        .assert_see("Second-0")
        .assert_see("First-1");
    Ok(())
}
