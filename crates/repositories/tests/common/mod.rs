//! Models, repositories, seed rows and the application that the tests share.
//!
//! Every test runs on its own SQLite file, migrated by `refresh_database`.

#![allow(dead_code, missing_docs)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use laravel::db::{self, Builder};
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, BelongsToMany, Draft, Fill, HasMany, Hooks, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel_repositories::{
    Action, Criterion, FractalPresenter, Operator, Repository, RepositoryServiceProvider,
    RequestCriteria, Scope, Transformer,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Draft,
    Published,
    Archived,
}

#[model]
#[derive(Deserialize)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[has_many]
    pub posts: HasMany<Post>,
}

#[model]
#[derive(Deserialize)]
pub struct Category {
    pub id: i64,
    pub name: String,
}

#[model]
#[derive(Deserialize)]
pub struct Post {
    pub id: i64,
    pub user_id: i64,
    pub category_id: Option<i64>,
    pub title: String,
    pub slug: String,
    pub body: Option<String>,
    #[default]
    pub status: Status,
    #[default]
    pub votes: i64,
    #[default]
    pub price: i64,
    #[default]
    pub published: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub category: BelongsTo<Option<Category>>,
    #[has_many]
    pub comments: HasMany<Comment>,
    #[belongs_to_many]
    pub tags: BelongsToMany<Tag>,
}

#[model]
#[derive(Deserialize)]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub user_id: i64,
    pub body: String,
    #[default]
    pub approved: bool,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

/// Tags lowercase their names in a `creating` hook, which shows that repository writes run
/// model hooks.
#[model(hooks)]
#[derive(Deserialize)]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

impl Hooks for Tag {
    async fn creating(tag: &mut Draft<Self>) -> laravel::Result<()> {
        if let Some(name) = tag.get(Tag::name).map(|name| name.to_lowercase()) {
            tag.set(Tag::name, name);
        }
        Ok(())
    }
}

/// The input of a new post.
#[derive(Debug, Clone, Serialize, Fill)]
#[fills(Post)]
pub struct NewPost {
    pub user_id: i64,
    pub title: String,
    pub slug: String,
    pub body: Option<String>,
    pub votes: i64,
}

impl NewPost {
    pub fn new(user_id: i64, title: &str) -> Self {
        Self {
            user_id,
            title: title.to_owned(),
            slug: title.to_lowercase().replace(' ', "-"),
            body: None,
            votes: 0,
        }
    }
}

/// The input of a post's edit.
#[derive(Debug, Clone, Serialize, Fill)]
#[fills(Post)]
pub struct EditPost {
    pub title: String,
    pub slug: String,
}

#[derive(Debug, Clone, Serialize, Fill)]
#[fills(Tag)]
pub struct NewTag {
    pub name: String,
}

/// The repository of posts the tests use.
pub fn posts() -> Repository<Post> {
    Repository::new()
        .searchable("id", Post::id, Operator::Equals)
        .searchable("title", Post::title, Operator::Like)
        .searchable("body", Post::body, Operator::Like)
        .searchable("status", Post::status, Operator::Equals)
        .searchable("votes", Post::votes, Operator::Equals)
        .searchable("price", Post::price, Operator::Between)
        .searchable("published", Post::published, Operator::Equals)
        .searchable_related("author.name", Post::user, User::name, Operator::Like)
        .searchable_related("author.email", Post::user, User::email, Operator::Equals)
        .searchable_related(
            "category.name",
            Post::category,
            Category::name,
            Operator::Equals,
        )
        .relation("comments", Post::comments)
        .relation("tags", Post::tags)
}

/// Only published posts.
pub struct Published;

impl Criterion<Post> for Published {
    fn apply(&self, query: Builder<Post>, _: &Repository<Post>) -> laravel::Result<Builder<Post>> {
        Ok(query.filter(Post::published.eq(true)))
    }
}

/// Only the posts of one user.
pub struct OwnedBy(pub i64);

impl Criterion<Post> for OwnedBy {
    fn apply(&self, query: Builder<Post>, _: &Repository<Post>) -> laravel::Result<Builder<Post>> {
        Ok(query.filter(Post::user_id.eq(self.0)))
    }
}

pub struct UserTransformer;

impl Transformer<User> for UserTransformer {
    fn transform(&self, user: &User) -> Value {
        json!({ "id": user.id, "name": user.name })
    }
}

pub struct CommentTransformer;

impl Transformer<Comment> for CommentTransformer {
    fn transform(&self, comment: &Comment) -> Value {
        json!({ "id": comment.id, "body": comment.body })
    }

    fn available_includes(&self) -> &[&'static str] {
        &["author"]
    }

    fn include(
        &self,
        name: &str,
        comment: &Comment,
        scope: &Scope<'_>,
    ) -> laravel::Result<Option<Value>> {
        match (name, comment.user.try_loaded()) {
            ("author", Some(user)) => Ok(Some(scope.item(user, &UserTransformer)?)),
            _ => Ok(None),
        }
    }
}

pub struct PostTransformer;

impl Transformer<Post> for PostTransformer {
    fn transform(&self, post: &Post) -> Value {
        json!({ "id": post.id, "title": post.title, "votes": post.votes })
    }

    fn available_includes(&self) -> &[&'static str] {
        &["author", "comments"]
    }

    fn include(
        &self,
        name: &str,
        post: &Post,
        scope: &Scope<'_>,
    ) -> laravel::Result<Option<Value>> {
        match name {
            "author" => match post.user.try_loaded() {
                Some(user) => Ok(Some(scope.item(user, &UserTransformer)?)),
                None => Ok(None),
            },
            "comments" => match post.comments.try_loaded() {
                Some(comments) => Ok(Some(scope.collection(comments, &CommentTransformer)?)),
                None => Ok(None),
            },
            _ => Ok(None),
        }
    }
}

pub struct PostPresenter;

impl FractalPresenter<Post> for PostPresenter {
    type Transformer = PostTransformer;

    fn transformer(&self) -> PostTransformer {
        PostTransformer
    }
}

/// Validation rules for posts.
pub fn post_rules(action: Action<'_, Post>) -> laravel::validation::Rules {
    use laravel::validation::{Rule, Rules};

    let slug = match action {
        Action::Create => Rule::unique(Post::slug),
        Action::Update(id) => Rule::unique(Post::slug).ignore(*id),
    };
    Rules::new()
        .field("title", [Rule::required(), Rule::min_length(3)])
        .field("slug", (Rule::required(), slug))
}

/// The posts index that the HTTP tests call.
pub async fn index() -> laravel::Result<Json<Value>> {
    let posts = posts().push_criteria(RequestCriteria::new());
    let found = posts.all().await?;
    Ok(Json(posts.present(&found)?))
}

/// The paginated posts index, presented with `PostPresenter`.
pub async fn presented() -> laravel::Result<Json<Value>> {
    let posts = posts()
        .presenter(PostPresenter)
        .push_criteria(RequestCriteria::new());
    let page = posts.paginate(2).await?;
    Ok(Json(posts.present(&page)?))
}

/// A cacheable posts index, which answers how many statements read the posts table.
pub async fn cached_index() -> laravel::Result<Json<Value>> {
    let posts = posts().cacheable().push_criteria(RequestCriteria::new());
    let found = posts.all().await?;
    Ok(Json(posts.present(&found)?))
}

/// Stores a post through a repository with a validator.
pub async fn store(Json(input): Json<Value>) -> laravel::Result<Json<Post>> {
    let input = NewPost {
        user_id: input["user_id"].as_i64().unwrap_or_default(),
        title: input["title"].as_str().unwrap_or_default().to_owned(),
        slug: input["slug"].as_str().unwrap_or_default().to_owned(),
        body: None,
        votes: 0,
    };
    Ok(Json(posts().rules(post_rules).create(input).await?))
}

/// A configured application on its own SQLite file.
pub fn configure() -> ApplicationBuilder {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let url = format!(
        "sqlite://{}/repositories-{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    );

    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", url)
        .with_migrations(migrations())
        .with_providers(|providers| {
            providers.add(RepositoryServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.get("/posts", index);
                route.get("/posts/presented", presented);
                route.get("/posts/cached", cached_index);
                route.post("/posts", store);
            });
        })
        .refresh_database()
}

pub fn create() -> Application {
    configure().create()
}

/// The application with the cache of repository reads on.
pub fn cached() -> Application {
    configure()
        .with_envs([
            ("REPOSITORY_CACHE_ENABLED", "true"),
            ("CACHE_STORE", "memory"),
        ])
        .create()
}

/// The statements the application runs, as `db::listen` sees them.
#[derive(Clone, Default)]
pub struct Statements(Arc<Mutex<Vec<String>>>);

impl Statements {
    /// Starts listening. Call it once in a test, inside the application.
    pub fn listen() -> Self {
        let statements = Self::default();
        let log = Arc::clone(&statements.0);
        db::listen(move |query| {
            log.lock()
                .expect("the log isn't poisoned")
                .push(query.sql.clone());
        });
        statements
    }

    /// The statements seen since the last call, in lowercase and without quotes, so they read the
    /// same on every database.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().expect("the log isn't poisoned"))
            .into_iter()
            .map(|sql| sql.replace(['"', '`'], "").to_lowercase())
            .collect()
    }

    /// How many statements against `table` ran since the last call.
    pub fn count(&self, table: &str) -> usize {
        self.take().iter().filter(|sql| sql.contains(table)).count()
    }
}

/// The rows the tests share: two users, two categories, six posts, comments and tags.
pub struct Seeded {
    pub taylor: User,
    pub abigail: User,
    pub posts: Vec<Post>,
}

pub async fn seed() -> laravel::Result<Seeded> {
    use laravel::model::create;

    let taylor = create!(User {
        name: "Taylor Otwell",
        email: "taylor@laravel.com"
    })
    .await?;
    let abigail = create!(User {
        name: "Abigail Otwell",
        email: "abigail@laravel.com"
    })
    .await?;
    let news = create!(Category { name: "News" }).await?;
    let tech = create!(Category { name: "Tech" }).await?;

    let rows = [
        (
            "Alpha post",
            "lorem ipsum",
            &taylor,
            Some(&news),
            Status::Published,
            10,
            100,
            true,
        ),
        (
            "Beta post",
            "dolor sit",
            &taylor,
            Some(&tech),
            Status::Draft,
            5,
            250,
            false,
        ),
        (
            "Gamma entry",
            "alpha tail",
            &abigail,
            Some(&news),
            Status::Published,
            20,
            400,
            true,
        ),
        (
            "Delta entry",
            "50% off_sale",
            &abigail,
            None,
            Status::Archived,
            0,
            900,
            false,
        ),
        (
            "Epsilon post",
            "nothing here",
            &taylor,
            Some(&tech),
            Status::Published,
            7,
            300,
            true,
        ),
        (
            "Zeta note",
            "John's notes",
            &abigail,
            Some(&tech),
            Status::Draft,
            3,
            50,
            false,
        ),
    ];
    let mut posts = Vec::new();
    for (title, body, user, category, status, votes, price, published) in rows {
        let post = create!(Post {
            user_id: user.id,
            category_id: category.map(|category| category.id),
            title,
            slug: title.to_lowercase().replace(' ', "-"),
            body: body.to_owned(),
            status,
            votes,
            price,
            published,
        })
        .await?;
        posts.push(post);
    }

    for (post, body, user, approved) in [
        (&posts[0], "First!", &abigail, true),
        (&posts[0], "Nice", &taylor, true),
        (&posts[0], "Spam", &abigail, false),
        (&posts[2], "Agreed", &taylor, true),
    ] {
        create!(Comment {
            post_id: post.id,
            user_id: user.id,
            body,
            approved
        })
        .await?;
    }

    let rust = create!(Tag { name: "rust" }).await?;
    let laravel_tag = create!(Tag { name: "laravel" }).await?;
    posts[0].tags().attach([&rust, &laravel_tag]).await?;
    posts[2].tags().attach(&rust).await?;

    Ok(Seeded {
        taylor,
        abigail,
        posts,
    })
}

/// The titles of `posts`, in order.
pub fn titles(posts: &[Post]) -> Vec<&str> {
    posts.iter().map(|post| post.title.as_str()).collect()
}
