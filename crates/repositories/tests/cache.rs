//! The cache of repository reads: what is cached, the keys, and the writes that clear it.

mod common;

use common::{NewPost, Post, Statements, posts, seed};
use laravel::db::Builder;
use laravel::model::Relation;
use laravel::prelude::*;
use laravel_repositories::{CacheMethod, Repository, RequestCriteria};

/// How many statements read the `posts` table.
fn reads(statements: &Statements) -> usize {
    statements
        .take()
        .iter()
        .filter(|sql| sql.starts_with("select") && sql.contains("from posts"))
        .count()
}

#[laravel::test(app = common::cached)]
async fn reads_are_cached_until_a_write_clears_them(_app: Application) -> laravel::Result<()> {
    let seeded = seed().await?;
    let cached = posts().cacheable();
    let statements = Statements::listen();

    assert_eq!(cached.all().await?.len(), 6);
    assert_eq!(reads(&statements), 1);
    assert_eq!(cached.all().await?.len(), 6);
    assert_eq!(
        reads(&statements),
        0,
        "the second read comes from the cache"
    );

    // Each method and each query has its own key...
    let first = seeded.posts[0].id;
    assert_eq!(cached.find(first).await?.title, "Alpha post");
    assert_eq!(cached.find(seeded.posts[1].id).await?.title, "Beta post");
    assert_eq!(reads(&statements), 2);
    assert_eq!(cached.find(first).await?.title, "Alpha post");
    assert_eq!(
        cached
            .find_by_field(Post::user_id, seeded.taylor.id)
            .await?
            .len(),
        3
    );
    assert_eq!(
        cached
            .find_by_field(Post::user_id, seeded.taylor.id)
            .await?
            .len(),
        3
    );
    assert_eq!(cached.find_where(Post::votes.ge(10)).await?.len(), 2);
    assert_eq!(cached.find_where(Post::votes.ge(10)).await?.len(), 2);
    assert_eq!(cached.find_where(Post::votes.ge(20)).await?.len(), 1);
    assert_eq!(reads(&statements), 3);

    // A create through any repository of the model clears every cached read of the model...
    Repository::<Post>::new()
        .create(NewPost::new(seeded.taylor.id, "Cleared"))
        .await?;
    statements.take();
    assert_eq!(cached.all().await?.len(), 7);
    assert_eq!(reads(&statements), 1);
    assert_eq!(cached.all().await?.len(), 7);
    assert_eq!(reads(&statements), 0);

    // ...and so do updates and deletes.
    cached.delete(first).await?;
    statements.take();
    assert_eq!(cached.all().await?.len(), 6);
    assert_eq!(reads(&statements), 1);
    let missing = cached.find(first).await.unwrap_err();
    assert_eq!(missing.status(), 404);
    Ok(())
}

#[laravel::test(app = common::cached)]
async fn cached_models_keep_their_loaded_relations_and_counts(
    _app: Application,
) -> laravel::Result<()> {
    seed().await?;
    let cached = posts()
        .cacheable()
        .with(Post::user)
        .with_count(Post::comments)
        .order_by(Post::id);
    let statements = Statements::listen();

    let fresh = cached.all().await?;
    statements.take();
    let again = cached.all().await?;
    assert!(
        statements.take().is_empty(),
        "no statement at all, the relations come from the cache too"
    );

    assert_eq!(again[0].user.name, "Taylor Otwell");
    assert_eq!(again[0].comments.count(), 3);
    assert_eq!(again.len(), fresh.len());
    assert_eq!(again[2].user.name, fresh[2].user.name);

    // A read that loads other relations has its own key...
    let plain = posts().cacheable().order_by(Post::id).all().await?;
    assert!(!plain[0].user.is_loaded());
    Ok(())
}

#[laravel::test(app = common::cached)]
async fn pages_are_cached_per_page(_app: Application) -> laravel::Result<()> {
    seed().await?;
    let cached = posts().cacheable().order_by(Post::id);
    let statements = Statements::listen();

    let page = cached.paginate(4).await?;
    assert_eq!((page.total(), page.items().len()), (6, 4));
    assert_eq!(reads(&statements), 2, "a count and a page");

    let again = cached.paginate(4).await?;
    assert_eq!(
        (again.total(), again.items().len(), again.last_page()),
        (6, 4, 2)
    );
    assert_eq!(again.items()[0].title, "Alpha post");
    assert_eq!(reads(&statements), 0);

    // Another page size is another key...
    cached.paginate(3).await?;
    assert_eq!(reads(&statements), 2);

    // simple_paginate isn't cached...
    cached.simple_paginate(4).await?;
    cached.simple_paginate(4).await?;
    assert_eq!(reads(&statements), 2);
    Ok(())
}

#[laravel::test(app = common::cached)]
async fn what_skips_the_cache(app: Application) -> laravel::Result<()> {
    seed().await?;
    let statements = Statements::listen();

    // A repository that isn't cacheable...
    posts().all().await?;
    posts().all().await?;
    assert_eq!(reads(&statements), 2);

    // skip_cache...
    let cached = posts().cacheable();
    cached.all().await?;
    cached.skip_cache(true).all().await?;
    cached.skip_cache(true).all().await?;
    assert_eq!(reads(&statements), 3);
    cached.all().await?;
    assert_eq!(reads(&statements), 0);

    // Methods the repository leaves out, and the ones the PHP package never caches...
    let only_all = cached.cache_only([CacheMethod::All]);
    only_all.find_where(Post::votes.ge(10)).await?;
    only_all.find_where(Post::votes.ge(10)).await?;
    assert_eq!(reads(&statements), 2);
    let except_find_where = cached.cache_except([CacheMethod::FindWhere]);
    except_find_where.find_where(Post::votes.ge(5)).await?;
    except_find_where.find_where(Post::votes.ge(5)).await?;
    assert_eq!(reads(&statements), 2);
    cached.find_where_in(Post::votes, [5]).await?;
    cached.find_where_in(Post::votes, [5]).await?;
    cached.count().await?;
    cached.count().await?;
    assert_eq!(reads(&statements), 4);

    // An eager load with clauses is named by the closure that builds it...
    let one = cached.with_eager(|| Post::comments.query(|query| query.limit(1)));
    let two = cached.with_eager(|| Post::comments.query(|query| query.limit(2)));
    one.all().await?;
    one.all().await?;
    let found = two.order_by(Post::id).all().await?;
    assert_eq!(found[0].comments.len(), 2);
    assert_eq!(reads(&statements), 2);

    // So is a scope, whose eager loads aren't in the SQL either...
    let scoped = cached.scope_query(|query| query.with(Post::user));
    assert!(scoped.all().await?[0].user.is_loaded());
    assert!(!cached.all().await?[0].user.is_loaded());

    let _ = app;
    Ok(())
}

#[laravel::test(app = common::cached)]
async fn criteria_and_request_parameters_are_part_of_the_key(
    _app: Application,
) -> laravel::Result<()> {
    seed().await?;
    let statements = Statements::listen();
    let cached = posts().cacheable();

    let alpha = cached.push_criteria(RequestCriteria::from_query("search=title:Alpha"));
    let beta = cached.push_criteria(RequestCriteria::from_query("search=title:Beta"));
    assert_eq!(alpha.all().await?[0].title, "Alpha post");
    assert_eq!(beta.all().await?[0].title, "Beta post");
    assert_eq!(alpha.all().await?[0].title, "Alpha post");
    assert_eq!(reads(&statements), 2);

    // `with` from the query string loads relations, so it changes the key...
    let with = cached.push_criteria(RequestCriteria::from_query(
        "search=title:Alpha&with=comments",
    ));
    assert_eq!(with.all().await?[0].comments.len(), 3);
    assert_eq!(with.all().await?[0].comments.len(), 3);
    assert_eq!(reads(&statements), 1);

    // ...and `filter`, which only changes the presentation, doesn't.
    let filtered =
        cached.push_criteria(RequestCriteria::from_query("search=title:Alpha&filter=id"));
    filtered.all().await?;
    assert_eq!(reads(&statements), 0);

    // A closure criterion's values are in the SQL...
    let votes = |minimum: i64| {
        cached.push_criteria(move |query: Builder<Post>| query.filter(Post::votes.ge(minimum)))
    };
    assert_eq!(votes(10).all().await?.len(), 2);
    assert_eq!(votes(20).all().await?.len(), 1);
    assert_eq!(reads(&statements), 2);

    // get_by_criteria keys by the given criterion...
    assert_eq!(cached.get_by_criteria(common::Published).await?.len(), 3);
    assert_eq!(cached.get_by_criteria(common::Published).await?.len(), 3);
    assert_eq!(cached.get_by_criteria(common::OwnedBy(1)).await?.len(), 3);
    assert_eq!(reads(&statements), 2);
    Ok(())
}

#[laravel::test(app = common::cached)]
async fn values_reach_the_database_as_bindings(_app: Application) -> laravel::Result<()> {
    seed().await?;
    let statements = Statements::listen();
    posts()
        .push_criteria(RequestCriteria::from_query(
            "search=title:zz'secret&orderBy=author|name",
        ))
        .all()
        .await?;
    let sql = statements.take().join("\n");
    assert!(!sql.contains("zz'secret"), "{sql}");
    assert!(sql.contains("laravel_order_0"), "{sql}");
    Ok(())
}

fn clean_on_create_off() -> Application {
    common::configure()
        .with_envs([
            ("REPOSITORY_CACHE_ENABLED", "true"),
            ("CACHE_STORE", "memory"),
            ("REPOSITORY_CACHE_CLEAN_ON_CREATE", "false"),
        ])
        .create()
}

#[laravel::test(app = clean_on_create_off)]
async fn the_clean_settings_decide_which_writes_clear(_app: Application) -> laravel::Result<()> {
    let seeded = seed().await?;
    let cached = posts().cacheable();
    assert_eq!(cached.all().await?.len(), 6);

    // On create, the cache stays, so the read is stale until an update clears it...
    cached
        .create(NewPost::new(seeded.taylor.id, "Unseen"))
        .await?;
    assert_eq!(cached.all().await?.len(), 6);
    cached
        .update(
            common::EditPost {
                title: "Seen".to_owned(),
                slug: "seen".to_owned(),
            },
            seeded.posts[0].id,
        )
        .await?;
    assert_eq!(cached.all().await?.len(), 7);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_cache_is_off_unless_the_configuration_enables_it(
    _app: Application,
) -> laravel::Result<()> {
    seed().await?;
    let statements = Statements::listen();
    posts().cacheable().all().await?;
    posts().cacheable().all().await?;
    assert_eq!(reads(&statements), 2);
    Ok(())
}

#[laravel::test(app = common::cached)]
async fn cached_reads_expire(app: Application) -> laravel::Result<()> {
    seed().await?;
    let statements = Statements::listen();
    let cached = posts().cacheable().cache_minutes(5);

    cached.all().await?;
    app.travel(4.minutes());
    cached.all().await?;
    assert_eq!(reads(&statements), 1);
    app.travel(2.minutes());
    cached.all().await?;
    assert_eq!(reads(&statements), 1, "the read expired after five minutes");

    // clear_cache clears by hand...
    cached.clear_cache().await?;
    cached.all().await?;
    assert_eq!(reads(&statements), 1);
    let _ = Post::comments.count();
    Ok(())
}
