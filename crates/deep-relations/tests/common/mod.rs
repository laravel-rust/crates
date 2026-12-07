//! Models, deep relations, seed rows and databases that the tests share.
//!
//! Every test runs on SQLite. It also runs on PostgreSQL when `LARAVEL_DEEP_RELATIONS_PGSQL_URL`
//! names a database, such as `postgres://deep:secret@127.0.0.1:5432/deep_tests`, and on MySQL when
//! `LARAVEL_DEEP_RELATIONS_MYSQL_URL` does, such as `mysql://deep:secret@127.0.0.1:3306/deep_tests`.
//! The user must be allowed to create databases, because each test gets a copy. Without a
//! variable, the test on that database passes without doing anything.

#![allow(dead_code, missing_docs)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use laravel::db::{self, values};
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, MorphTo, MorphType, model, morph};
use laravel::testing::prelude::*;
use laravel_deep_relations::{BelongsToThrough, HasManyDeep, HasOneDeep, MorphPivot, Pivot};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

#[model]
pub struct Country {
    pub id: i64,
    pub name: String,
    pub code: String,
}

#[model]
pub struct User {
    pub id: i64,
    pub country_id: Option<i64>,
    pub country_code: Option<String>,
    pub name: String,
}

#[model]
pub struct Post {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    #[default]
    pub published: bool,
}

#[model]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub user_id: i64,
    pub parent_id: Option<i64>,
    pub body: String,
    #[default]
    pub approved: bool,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

/// The comments table read through a connection that the tests never configure, to show
/// where a deep relation's queries go.
#[model(table = "comments", connection = "elsewhere")]
pub struct RemoteComment {
    pub id: i64,
    pub post_id: i64,
}

#[model]
pub struct Role {
    pub id: i64,
    pub name: String,
}

#[model]
pub struct Permission {
    pub id: i64,
    pub role_id: i64,
    pub name: String,
}

#[model]
pub struct Video {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
}

#[morph]
pub enum Likeable {
    Post(Post),
    Video(Video),
}

#[model]
pub struct Like {
    pub id: i64,
    pub likeable_type: MorphType<Likeable>,
    pub likeable_id: i64,
    pub user_id: i64,

    #[morph_to]
    pub likeable: MorphTo<Likeable>,
}

#[model]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

impl Country {
    /// Country → has many → User → has many → Post → has many → Comment.
    pub fn comments() -> HasManyDeep<Country, Comment> {
        HasManyDeep::new("comments")
            .has_many(User::country_id)
            .has_many(Post::user_id)
            .has_many(Comment::post_id)
    }

    /// The comments that authors wrote on their own posts: a key of two columns.
    pub fn own_comments() -> HasManyDeep<Country, Comment> {
        HasManyDeep::new("own_comments")
            .has_many(User::country_id)
            .has_many(Post::user_id)
            .has_many(Comment::post_id)
            .and_on("user_id", "user_id")
    }

    /// The comments on published posts: a condition on an intermediate table.
    pub fn published_comments() -> HasManyDeep<Country, Comment> {
        Self::comments().filter(Post::published.eq(true))
    }

    /// The posts of the users whose `country_code` holds the country's code, which isn't its key.
    pub fn posts_by_code() -> HasManyDeep<Country, Post> {
        HasManyDeep::new("posts_by_code")
            .has_many_on(User::country_code, Country::code)
            .has_many(Post::user_id)
    }

    /// The latest comment, by key.
    pub fn latest_comment() -> HasOneDeep<Country, Comment> {
        HasOneDeep::new("latest_comment")
            .has_many(User::country_id)
            .has_many(Post::user_id)
            .has_many(Comment::post_id)
            .order_by(Comment::id.desc())
    }
}

impl Country {
    /// The comments of a model on another connection.
    pub fn remote_comments() -> HasManyDeep<Country, RemoteComment> {
        HasManyDeep::new("remote_comments")
            .has_many(User::country_id)
            .has_many(Post::user_id)
            .has_many(RemoteComment::post_id)
    }

    /// The users table as a join table with other names on every side: users' `country_code`
    /// holds the country's `code`, and posts' `user_id` holds users' `id`.
    pub fn posts_through_codes() -> HasManyDeep<Country, Post> {
        HasManyDeep::new("posts_through_codes").belongs_to_many::<Post>(
            Pivot::table("users")
                .foreign_join_key("country_code")
                .local_key("code")
                .related_join_key("id")
                .related_key("user_id"),
        )
    }
}

impl Post {
    /// The likes table as a polymorphic join table: the users who liked a post.
    pub fn likers() -> HasManyDeep<Post, User> {
        HasManyDeep::new("likers").morph_to_many::<User>(
            MorphPivot::new("likes", "likeable")
                .columns("likeable_type", "likeable_id")
                .join_key("user_id"),
        )
    }
}

impl User {
    /// The posts a user liked, through the likes table, without the videos.
    pub fn liked_posts() -> HasManyDeep<User, Post> {
        HasManyDeep::new("liked_posts")
            .morphed_by_many::<Post>(MorphPivot::new("likes", "likeable").join_key("user_id"))
    }

    /// User → many to many → Role → has many → Permission.
    pub fn permissions() -> HasManyDeep<User, Permission> {
        HasManyDeep::new("permissions")
            .belongs_to_many::<Role>(Pivot::new())
            .has_many(Permission::role_id)
    }

    /// The users who share a role: the join table twice, and the users table at both ends.
    pub fn teammates() -> HasManyDeep<User, User> {
        HasManyDeep::new("teammates")
            .belongs_to_many::<Role>(Pivot::table("role_user"))
            .belongs_to_many::<User>(Pivot::table("role_user").alias("memberships"))
    }

    /// User → has many → Post → morph many → Like.
    pub fn post_likes() -> HasManyDeep<User, Like> {
        HasManyDeep::new("post_likes")
            .has_many(Post::user_id)
            .morph_many(Like::likeable_type, Like::likeable_id)
    }

    /// User → has many → Post → morph to many → Tag.
    pub fn post_tags() -> HasManyDeep<User, Tag> {
        HasManyDeep::new("post_tags")
            .has_many(Post::user_id)
            .morph_to_many::<Tag>(MorphPivot::new("taggables", "taggable"))
    }
}

impl Post {
    /// The replies to a post's comments: the comments table twice, the first with an alias.
    pub fn replies() -> HasManyDeep<Post, Comment> {
        HasManyDeep::new("replies")
            .has_many(Comment::post_id)
            .alias("parents")
            .has_many(Comment::parent_id)
    }

    /// The same path without an alias, so the first comments table gets one by itself.
    pub fn replies_aliased_by_position() -> HasManyDeep<Post, Comment> {
        HasManyDeep::new("replies")
            .has_many(Comment::post_id)
            .has_many(Comment::parent_id)
    }
}

impl Comment {
    /// Comment → belongs to → Post → belongs to → User → belongs to → Country.
    pub fn country() -> BelongsToThrough<Comment, Country> {
        BelongsToThrough::new("country")
            .belongs_to(Comment::post_id, Post::id)
            .belongs_to(Post::user_id, User::id)
            .belongs_to(User::country_id, Country::id)
    }
}

impl Like {
    /// Like → morph to (posts only) → Post → belongs to → User → belongs to → Country.
    pub fn country() -> BelongsToThrough<Like, Country> {
        BelongsToThrough::new("country")
            .morph_to(Like::likeable_type, Like::likeable_id, Post::id)
            .belongs_to(Post::user_id, User::id)
            .belongs_to(User::country_id, Country::id)
    }
}

impl Tag {
    /// Tag → morphed by many → Post → has many → Comment.
    pub fn post_comments() -> HasManyDeep<Tag, Comment> {
        HasManyDeep::new("post_comments")
            .morphed_by_many::<Post>(MorphPivot::new("taggables", "taggable"))
            .has_many(Comment::post_id)
    }

    /// Tag → morphed by many → Post → belongs to → User.
    pub fn post_authors() -> HasManyDeep<Tag, User> {
        HasManyDeep::new("post_authors")
            .morphed_by_many::<Post>(MorphPivot::new("taggables", "taggable"))
            .belongs_to(Post::user_id, User::id)
    }
}

/// The rows every test starts from, with the keys the database gave them.
pub struct Seeded {
    pub norway: Country,
    pub sweden: Country,
    pub denmark: Country,
    pub alice: User,
    pub bob: User,
    pub carol: User,
    pub dave: User,
    /// The posts: alice's published and draft, bob's, carol's, dave's.
    pub posts: [Post; 5],
    /// The comments, in the order they were made.
    pub comments: [Comment; 7],
    pub roles: [Role; 3],
    pub permissions: [Permission; 4],
    pub video: Video,
    pub likes: [Like; 4],
    pub tags: [Tag; 2],
}

impl Seeded {
    /// The keys of `comments`, by their positions in [`Seeded::comments`] counted from 1.
    pub fn comment_keys(&self, positions: &[usize]) -> Vec<i64> {
        positions
            .iter()
            .map(|position| self.comments[position - 1].id)
            .collect()
    }
}

async fn country(name: &str, code: &str) -> laravel::Result<Country> {
    Country::create().name(name).code(code).await
}

async fn user(name: &str, country: Option<&Country>) -> laravel::Result<User> {
    User::create()
        .name(name)
        .country_id(country.map(|country| country.id))
        .country_code(country.map(|country| country.code.clone()))
        .await
}

async fn post(user: &User, title: &str, published: bool) -> laravel::Result<Post> {
    Post::create()
        .user_id(user.id)
        .title(title)
        .published(published)
        .await
}

async fn comment(
    post: &Post,
    user: &User,
    parent: Option<&Comment>,
    approved: bool,
    body: &str,
) -> laravel::Result<Comment> {
    Comment::create()
        .post_id(post.id)
        .user_id(user.id)
        .parent_id(parent.map(|parent| parent.id))
        .body(body)
        .approved(approved)
        .await
}

/// Writes the rows the tests read.
///
/// - Norway: alice (posts 1 and 2, the second a draft) and bob (post 3).
/// - Sweden: carol (post 4). Denmark: nobody. Dave has no country (post 5).
/// - Comments: 1 bob on post 1, 2 carol on post 1 (not approved), 3 bob on post 1 in reply to 1,
///   4 bob on his post 3, 5 alice on post 4, 6 dave on his post 5, 7 alice on her draft.
/// - Roles: admin (delete, ban), editor (edit), viewer (view). Alice is the admin's owner and an
///   editor's member, bob an editor's member, carol a viewer's guest.
/// - Bob has a video, whose key is the same number as alice's first post's.
/// - Likes: carol and bob like post 1, alice likes the video and post 4.
/// - Tags: rust on post 1 and the video, travel on posts 1 and 4.
pub async fn seed() -> laravel::Result<Seeded> {
    let norway = country("Norway", "NO").await?;
    let sweden = country("Sweden", "SE").await?;
    let denmark = country("Denmark", "DK").await?;

    let alice = user("Alice", Some(&norway)).await?;
    let bob = user("Bob", Some(&norway)).await?;
    let carol = user("Carol", Some(&sweden)).await?;
    let dave = user("Dave", None).await?;

    let posts = [
        post(&alice, "Fjords", true).await?,
        post(&alice, "Draft", false).await?,
        post(&bob, "Bergen", true).await?,
        post(&carol, "Stockholm", true).await?,
        post(&dave, "Nowhere", true).await?,
    ];

    let first = comment(&posts[0], &bob, None, true, "Lovely").await?;
    let comments = [
        first.clone(),
        comment(&posts[0], &carol, None, false, "Spam").await?,
        comment(&posts[0], &bob, Some(&first), true, "Again").await?,
        comment(&posts[2], &bob, None, true, "My own").await?,
        comment(&posts[3], &alice, None, true, "Nice").await?,
        comment(&posts[4], &dave, None, true, "Alone").await?,
        comment(&posts[1], &alice, None, true, "Note to self").await?,
    ];

    let roles = [
        Role::create().name("admin").await?,
        Role::create().name("editor").await?,
        Role::create().name("viewer").await?,
    ];
    for (user, role, level) in [
        (&alice, &roles[0], "owner"),
        (&alice, &roles[1], "member"),
        (&bob, &roles[1], "member"),
        (&carol, &roles[2], "guest"),
    ] {
        db::table("role_user")
            .insert(values! { user_id: user.id, role_id: role.id, level: level })
            .await?;
    }
    let permissions = [
        Permission::create()
            .role_id(roles[0].id)
            .name("delete")
            .await?,
        Permission::create()
            .role_id(roles[0].id)
            .name("ban")
            .await?,
        Permission::create()
            .role_id(roles[1].id)
            .name("edit")
            .await?,
        Permission::create()
            .role_id(roles[2].id)
            .name("view")
            .await?,
    ];

    // The video's key is the first post's key, so only the type column tells their rows apart.
    let video = Video::create()
        .id(posts[0].id)
        .user_id(bob.id)
        .title("Trip")
        .await?;
    let likes = [
        Like::create().likeable(&posts[0]).user_id(carol.id).await?,
        Like::create().likeable(&posts[0]).user_id(bob.id).await?,
        Like::create().likeable(&video).user_id(alice.id).await?,
        Like::create().likeable(&posts[3]).user_id(alice.id).await?,
    ];

    let tags = [
        Tag::create().name("rust").await?,
        Tag::create().name("travel").await?,
    ];
    for (tag, kind, id) in [
        (&tags[0], "post", posts[0].id),
        (&tags[0], "video", video.id),
        (&tags[1], "post", posts[0].id),
        (&tags[1], "post", posts[3].id),
    ] {
        db::table("taggables")
            .insert(values! { tag_id: tag.id, taggable_type: kind, taggable_id: id })
            .await?;
    }

    Ok(Seeded {
        norway,
        sweden,
        denmark,
        alice,
        bob,
        carol,
        dave,
        posts,
        comments,
        roles,
        permissions,
        video,
        likes,
        tags,
    })
}

/// A database the tests run on.
#[derive(Clone, Copy, Debug)]
pub enum Backend {
    Sqlite,
    Postgres,
    MySql,
}

impl Backend {
    /// The database's URL, or `None` when the tests don't run on it.
    fn url(self) -> Option<String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);

        let variable = match self {
            // A file for each test, so that tests don't wait on each other's write locks.
            Self::Sqlite => {
                return Some(format!(
                    "sqlite://{}/deep-relations-{}.sqlite?mode=rwc",
                    env!("CARGO_TARGET_TMPDIR"),
                    NEXT.fetch_add(1, Ordering::SeqCst)
                ));
            }
            Self::Postgres => "LARAVEL_DEEP_RELATIONS_PGSQL_URL",
            Self::MySql => "LARAVEL_DEEP_RELATIONS_MYSQL_URL",
        };
        std::env::var(variable).ok().filter(|url| !url.is_empty())
    }

    const fn connection(self) -> &'static str {
        match self {
            Self::Sqlite => "sqlite",
            Self::Postgres => "pgsql",
            Self::MySql => "mysql",
        }
    }

    /// An application on this database, refreshed with the test migrations, or `None` when the
    /// tests don't run on it.
    pub fn app(self) -> Option<Application> {
        Some(self.configure(&self.url()?).create())
    }

    fn configure(self, url: &str) -> ApplicationBuilder {
        Application::configure()
            .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
            .with_env("DB_CONNECTION", self.connection())
            .with_env("DATABASE_URL", url)
            .with_migrations(migrations())
            .refresh_database()
    }
}

/// The `select` statements the application runs, as `db::listen` sees them.
#[derive(Clone, Default)]
pub struct Statements(Arc<Mutex<Vec<String>>>);

impl Statements {
    /// Starts listening. Call it once in a test, inside the application.
    pub fn listen() -> Self {
        let statements = Self::default();
        let log = Arc::clone(&statements.0);
        db::listen(move |query| {
            if query.sql.trim_start().to_lowercase().starts_with("select") {
                log.lock()
                    .expect("the log isn't poisoned")
                    .push(query.sql.clone());
            }
        });
        statements
    }

    /// Forgets the statements seen so far.
    pub fn clear(&self) {
        self.0.lock().expect("the log isn't poisoned").clear();
    }

    /// The statements seen since the last `clear`, without quotes and in lowercase, so that the
    /// three databases' quoting reads alike.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().expect("the log isn't poisoned"))
            .into_iter()
            .map(|sql| sql.replace(['"', '`'], "").to_lowercase())
            .collect()
    }
}

/// The keys of `models`, in order.
pub fn ids<'a, M: 'a>(
    models: impl IntoIterator<Item = &'a M>,
    key: impl Fn(&M) -> i64,
) -> Vec<i64> {
    models.into_iter().map(key).collect()
}
