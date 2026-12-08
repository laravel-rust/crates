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

/// The next request gets a new, empty model again, and the snapshot holds no data for it.
#[laravel::test(app = create_app)]
#[ignore = "LW-9: a model that isn't in the database makes the next request a 404"]
async fn test_unpersisted_models_can_be_assigned_but_no_data_is_persisted_between_requests(
    app: Application,
) {
    let mut component = Livewire::test::<HoldsANewArticle>(&app).await;
    component.assert_ok();
    component.refresh().await.assert_ok();
    assert_eq!(component.get::<Value>("article"), Some(Value::Null));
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
