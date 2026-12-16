//! Reads, criteria, scopes and writes of a repository, on SQLite.

mod common;

use common::{
    EditPost, NewPost, NewTag, OwnedBy, Post, Published, Statements, Status, Tag, posts, seed,
    titles,
};
use laravel::db::Builder;
use laravel::event;
use laravel::model::{Created, Deleted, Updated, model};
use laravel::testing::prelude::*;
use laravel_repositories::events::{
    RepositoryEntityCreated, RepositoryEntityCreating, RepositoryEntityDeleted,
    RepositoryEntityDeleting, RepositoryEntityUpdated, RepositoryEntityUpdating,
};
use laravel_repositories::{FirstOrNew, Repository};

#[laravel::test(app = common::create)]
async fn all_find_and_first(app: Application) -> laravel::Result<()> {
    let seeded = seed().await?;
    let _ = app;

    let all = posts().order_by(Post::id).all().await?;
    assert_eq!(all.len(), 6);
    assert_eq!(posts().get().await?.len(), 6);

    let found = posts().find(seeded.posts[2].id).await?;
    assert_eq!(found.title, "Gamma entry");

    let missing = posts().find(999_999).await.unwrap_err();
    assert_eq!(missing.status(), 404);
    assert!(
        missing
            .to_string()
            .contains("No query results for model `Post` with the key `999999`"),
        "{missing}"
    );

    let first = posts().order_by(Post::votes.desc()).first().await?.unwrap();
    assert_eq!(first.title, "Gamma entry");

    assert_eq!(
        titles(&posts().order_by(Post::title).limit(2).await?),
        ["Alpha post", "Beta post"]
    );
    assert_eq!(posts().count().await?, 6);
    assert_eq!(posts().count_where(Post::published.eq(true)).await?, 3);

    let mut votes = posts().pluck(Post::votes).await?;
    votes.sort_unstable();
    assert_eq!(votes, [0, 3, 5, 7, 10, 20]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn find_by_field_and_where_variants(_app: Application) -> laravel::Result<()> {
    let seeded = seed().await?;
    let ids: Vec<i64> = seeded.posts.iter().map(|post| post.id).collect();

    let taylors = posts()
        .order_by(Post::id)
        .find_by_field(Post::user_id, seeded.taylor.id)
        .await?;
    assert_eq!(
        titles(&taylors),
        ["Alpha post", "Beta post", "Epsilon post"]
    );

    let found = posts()
        .order_by(Post::id)
        .find_where(Post::status.eq(Status::Published) & Post::votes.gt(8))
        .await?;
    assert_eq!(titles(&found), ["Alpha post", "Gamma entry"]);

    let found = posts()
        .order_by(Post::id)
        .find_where_in(Post::id, [ids[0], ids[3]])
        .await?;
    assert_eq!(titles(&found), ["Alpha post", "Delta entry"]);

    let found = posts()
        .order_by(Post::id)
        .find_where_not_in(Post::id, [ids[0], ids[1], ids[2], ids[3]])
        .await?;
    assert_eq!(titles(&found), ["Epsilon post", "Zeta note"]);

    let found = posts()
        .order_by(Post::price)
        .find_where_between(Post::price, 100, 300)
        .await?;
    assert_eq!(titles(&found), ["Alpha post", "Beta post", "Epsilon post"]);

    // The PHP condition arrays, as typed conditions...
    let found = posts()
        .order_by(Post::id)
        .find_where(
            Post::user_id.eq(seeded.abigail.id)
                & !Post::price.between(100, 500)
                & Post::status.is_in([Status::Archived, Status::Draft]),
        )
        .await?;
    assert_eq!(titles(&found), ["Delta entry", "Zeta note"]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn criteria_push_pop_skip_and_reset(_app: Application) -> laravel::Result<()> {
    let seeded = seed().await?;

    let published = posts().push_criteria(Published);
    assert_eq!(published.all().await?.len(), 3);
    assert_eq!(published.get_criteria().len(), 1);
    assert!(published.get_criteria()[0].is::<Published>());

    let both = published.push_criteria(OwnedBy(seeded.taylor.id));
    assert_eq!(
        titles(&both.order_by(Post::id).all().await?),
        ["Alpha post", "Epsilon post"]
    );

    // Popping by type, skipping and resetting...
    assert_eq!(both.pop_criteria::<Published>().all().await?.len(), 3);
    assert_eq!(both.skip_criteria(true).all().await?.len(), 6);
    assert_eq!(
        both.skip_criteria(true)
            .skip_criteria(false)
            .all()
            .await?
            .len(),
        2
    );
    assert_eq!(both.reset_criteria().all().await?.len(), 6);

    // The repository a method was called on doesn't change...
    assert_eq!(published.get_criteria().len(), 1);

    // A closure is a criterion, and get_by_criteria applies only the one it gets...
    let votes = |query: Builder<Post>| query.filter(Post::votes.ge(10));
    assert_eq!(both.get_by_criteria(votes).await?.len(), 2);
    assert_eq!(posts().push_criteria(votes).count().await?, 2);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn scopes_and_clauses(_app: Application) -> laravel::Result<()> {
    seed().await?;

    let sorted = posts().scope_query(|query| query.order_by(Post::votes.desc()));
    assert_eq!(
        titles(&sorted.limit(2).await?),
        ["Gamma entry", "Alpha post"]
    );
    assert_eq!(
        sorted
            .reset_scope()
            .order_by(Post::votes)
            .first()
            .await?
            .unwrap()
            .title,
        "Delta entry"
    );

    let with_comments = posts().has(Post::comments).order_by(Post::id).all().await?;
    assert_eq!(titles(&with_comments), ["Alpha post", "Gamma entry"]);

    let approved = posts()
        .where_has(Post::comments, common::Comment::approved.eq(false))
        .all()
        .await?;
    assert_eq!(titles(&approved), ["Alpha post"]);

    let loaded = posts()
        .with((Post::user, Post::comments))
        .with_count(Post::tags)
        .order_by(Post::id)
        .all()
        .await?;
    assert_eq!(loaded[0].user.name, "Taylor Otwell");
    assert_eq!(loaded[0].comments.len(), 3);
    assert_eq!(loaded[0].tags.count(), 2);
    assert_eq!(loaded[1].tags.count(), 0);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn pagination_reads_the_page_from_the_request(app: Application) -> laravel::Result<()> {
    seed().await?;

    let page = posts().order_by(Post::id).paginate(4).await?;
    assert_eq!(page.total(), 6);
    assert_eq!(page.items().len(), 4);
    assert_eq!(page.last_page(), 2);

    let simple = posts().order_by(Post::id).simple_paginate(4).await?;
    assert_eq!(simple.items().len(), 4);
    assert!(simple.has_more_pages());

    // The configured limit is 15 unless the environment says otherwise...
    assert_eq!(posts().paginate(None).await?.per_page(), 15);
    let _ = app;
    Ok(())
}

#[laravel::test(app = common::create)]
async fn create_update_and_delete_dispatch_both_kinds_of_events(
    _app: Application,
) -> laravel::Result<()> {
    let seeded = seed().await?;
    let events = event::fake();

    let post = posts()
        .create(NewPost::new(seeded.taylor.id, "Fresh post"))
        .await?;
    assert_eq!(post.title, "Fresh post");
    assert_eq!(post.status, Status::Draft);

    events.assert_dispatched_where::<RepositoryEntityCreating<Post>>(|event| {
        event.repository == "Post"
            && event.attributes["title"] == "Fresh post"
            && event.action() == "creating"
    });
    events.assert_dispatched_where::<RepositoryEntityCreated<Post>>(|event| {
        event.model.id == post.id
    });
    events.assert_dispatched::<Created<Post>>();

    let edited = posts()
        .named("admin_posts")
        .update(
            EditPost {
                title: "Edited post".to_owned(),
                slug: "edited-post".to_owned(),
            },
            post.id,
        )
        .await?;
    assert_eq!(edited.title, "Edited post");
    events.assert_dispatched_where::<RepositoryEntityUpdating<Post>>(|event| {
        event.repository == "admin_posts" && event.model.title == "Fresh post"
    });
    events.assert_dispatched_where::<RepositoryEntityUpdated<Post>>(|event| {
        event.model.title == "Edited post"
    });
    events.assert_dispatched::<Updated<Post>>();

    posts().delete(post.id).await?;
    events.assert_dispatched_where::<RepositoryEntityDeleting<Post>>(|event| {
        event
            .model
            .as_ref()
            .is_some_and(|model| model.id == post.id)
    });
    events.assert_dispatched_where::<RepositoryEntityDeleted<Post>>(|event| event.deleted == 1);
    events.assert_dispatched::<Deleted<Post>>();
    assert!(Post::find(post.id).await?.is_none());

    let missing = posts().delete(post.id).await.unwrap_err();
    assert_eq!(missing.status(), 404);

    let deleted = posts()
        .delete_where(Post::user_id.eq(seeded.abigail.id))
        .await?;
    assert_eq!(deleted, 3);
    events.assert_dispatched_where::<RepositoryEntityDeleted<Post>>(|event| {
        event.model.is_none() && event.deleted == 3
    });
    assert_eq!(Post::query().count().await?, 3);

    // A condition that isn't there leaves the statement without a filter, as it leaves a query.
    let deleted = posts()
        .delete_where(Post::user_id.eq_if_some(None::<i64>))
        .await?;
    assert_eq!(deleted, 3);
    assert_eq!(Post::query().count().await?, 0);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn writes_run_the_model_hooks(_app: Application) -> laravel::Result<()> {
    let tags = Repository::<Tag>::new();
    let tag = tags
        .create(NewTag {
            name: "RUST".to_owned(),
        })
        .await?;
    assert_eq!(tag.name, "rust");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn delete_looks_up_through_the_criteria_and_update_doesnt(
    _app: Application,
) -> laravel::Result<()> {
    let seeded = seed().await?;
    let mine = posts().push_criteria(OwnedBy(seeded.taylor.id));
    let theirs = seeded.posts[2].id;

    // As in the PHP package, update finds the model without the criteria...
    let edited = mine
        .update(
            EditPost {
                title: "Gamma edited".to_owned(),
                slug: "gamma-edited".to_owned(),
            },
            theirs,
        )
        .await?;
    assert_eq!(edited.title, "Gamma edited");

    // ...and delete with them, as `find` does.
    assert_eq!(mine.delete(theirs).await.unwrap_err().status(), 404);
    assert!(Post::find(theirs).await?.is_some());
    Ok(())
}

#[laravel::test(app = common::create)]
async fn first_or_create_first_or_new_and_update_or_create(
    _app: Application,
) -> laravel::Result<()> {
    let seeded = seed().await?;
    let statements = Statements::listen();

    let found = posts()
        .first_or_create(
            Post::slug.eq("alpha-post"),
            NewPost::new(seeded.taylor.id, "Never"),
        )
        .await?;
    assert_eq!(found.id, seeded.posts[0].id);

    let created = posts()
        .first_or_create(
            Post::slug.eq("omega"),
            NewPost::new(seeded.taylor.id, "Omega"),
        )
        .await?;
    assert_eq!(created.slug, "omega");
    assert_eq!(created.title, "Omega");
    statements.take();

    match posts()
        .first_or_new(
            Post::slug.eq("alpha-post"),
            NewPost::new(seeded.taylor.id, "x"),
        )
        .await?
    {
        FirstOrNew::Found(post) => assert_eq!(post.title, "Alpha post"),
        FirstOrNew::New(_) => panic!("alpha-post exists"),
    }
    match posts()
        .first_or_new(Post::slug.eq("psi"), NewPost::new(seeded.taylor.id, "Psi"))
        .await?
    {
        FirstOrNew::Found(_) => panic!("psi doesn't exist"),
        FirstOrNew::New(create) => {
            // Nothing was inserted until the create runs...
            assert!(
                statements
                    .take()
                    .iter()
                    .all(|sql| !sql.starts_with("insert"))
            );
            let post = create.votes(99).await?;
            assert_eq!((post.title.as_str(), post.votes), ("Psi", 99));
        }
    }

    let updated = posts()
        .update_or_create(
            Post::slug.eq("alpha-post"),
            EditPost {
                title: "Alpha again".to_owned(),
                slug: "alpha-post".to_owned(),
            },
        )
        .await?;
    assert_eq!(
        (updated.id, updated.title.as_str()),
        (seeded.posts[0].id, "Alpha again")
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn sync_attaches_and_detaches(_app: Application) -> laravel::Result<()> {
    let seeded = seed().await?;
    let tags: Vec<Tag> = Tag::query().order_by(Tag::id).get().await?;
    let post = &seeded.posts[1];

    let changes = posts().sync(post.id, Post::tags, [tags[0].id]).await?;
    assert_eq!(changes.attached, [tags[0].id]);

    let changes = posts()
        .sync_without_detaching(post.id, Post::tags, [tags[0].id, tags[1].id])
        .await?;
    assert_eq!(changes.attached, [tags[1].id]);
    assert!(changes.detached.is_empty());

    let changes = posts().sync(post.id, Post::tags, [tags[1].id]).await?;
    assert_eq!(changes.detached, [tags[0].id]);
    assert_eq!(post.tags().count().await?, 1);
    Ok(())
}

/// A model without a table, for the tests that run no query.
#[model]
pub struct Plain {
    /// The key.
    pub id: i64,
}

#[test]
fn repositories_are_values() {
    let base = Repository::<Plain>::new();
    let pushed = base.push_criteria(|query: Builder<Plain>| query);
    assert!(base.get_criteria().is_empty());
    assert_eq!(pushed.get_criteria().len(), 1);
    assert_eq!(base.name(), "Plain");
    assert_eq!(base.named("plains").name(), "plains");
}
