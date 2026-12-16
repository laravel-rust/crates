//! Deep relations in a booted application, on SQLite, PostgreSQL and MySQL: the rows each
//! relation finds and the statements it sends.

mod common;

use common::{Backend, Comment, Country, Like, Permission, Post, Statements, Tag, User, ids, seed};
use laravel::db::{self, Condition, col};
use laravel::model::{Joined, ModelList};
use laravel_deep_relations::{Error, HasManyDeep, Many, One};

/// Runs `scenario` inside an application on `backend`, or does nothing when the tests don't run
/// on that database.
async fn run(
    backend: Backend,
    scenario: impl AsyncFnOnce() -> laravel::Result<()>,
) -> laravel::Result<()> {
    let Some(app) = backend.app() else {
        return Ok(());
    };
    app.scope(scenario).await
}

/// Makes a test of each scenario for each database.
macro_rules! on_every_database {
    ($($scenario:ident),* $(,)?) => {
        mod sqlite {
            $(
                #[laravel::test]
                async fn $scenario() -> laravel::Result<()> {
                    super::run(super::Backend::Sqlite, super::$scenario).await
                }
            )*
        }

        mod postgres {
            $(
                #[laravel::test]
                async fn $scenario() -> laravel::Result<()> {
                    super::run(super::Backend::Postgres, super::$scenario).await
                }
            )*
        }

        mod mysql {
            $(
                #[laravel::test]
                async fn $scenario() -> laravel::Result<()> {
                    super::run(super::Backend::MySql, super::$scenario).await
                }
            )*
        }
    };
}

on_every_database!(
    has_many_steps_reach_a_countrys_comments,
    eager_loading_runs_one_query_for_every_parent,
    nested_relations_load_with_one_query_each,
    a_first_step_on_another_column_joins_the_parent,
    a_key_of_two_columns_joins_on_both,
    conditions_on_intermediate_tables_apply,
    many_to_many_then_has_many_with_join_table_columns,
    a_repeated_column_name_is_an_error,
    the_same_join_table_twice_in_a_self_relation,
    polymorphic_steps_keep_to_their_type,
    has_one_deep_picks_the_first_in_order,
    belongs_to_through_finds_the_ancestor,
    a_reversed_relation_goes_back,
    existence_and_counts_filter_the_parents,
    table_aliases_tell_one_table_from_itself,
    limits_per_parent_and_nested_responses,
    a_thousand_parents_make_one_query,
    no_parents_make_no_query,
    join_tables_take_their_own_column_names,
    intermediate_columns_come_with_each_row,
    queries_run_on_the_related_models_connection,
);

/// The keys of comments, sorted.
fn sorted(comments: &[Comment]) -> Vec<i64> {
    let mut keys = ids(comments, |comment| comment.id);
    keys.sort_unstable();
    keys
}

fn sorted_keys(mut keys: Vec<i64>) -> Vec<i64> {
    keys.sort_unstable();
    keys
}

async fn has_many_steps_reach_a_countrys_comments() -> laravel::Result<()> {
    let seeded = seed().await?;
    let statements = Statements::listen();

    let comments = Country::comments().get(&seeded.norway).await?;
    assert_eq!(sorted(&comments), seeded.comment_keys(&[1, 2, 3, 4, 7]));
    let sent = statements.take();
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert!(
        sent[0].contains(
            "from comments inner join posts on comments.post_id = posts.id \
             inner join users on posts.user_id = users.id where users.country_id in"
        ),
        "{}",
        sent[0]
    );
    assert!(
        sent[0].starts_with("select comments.*, users.country_id as laravel_through_key"),
        "{}",
        sent[0]
    );

    // The scope gives a query of comments with every clause of a model query.
    let scoped = Comment::query()
        .scope(Country::comments().of(&seeded.norway))
        .order_by(Comment::id.desc())
        .get()
        .await?;
    let mut expected = seeded.comment_keys(&[1, 2, 3, 4, 7]);
    expected.reverse();
    assert_eq!(ids(&scoped, |comment| comment.id), expected);
    let counted = Comment::query()
        .scope(Country::comments().of(&seeded.sweden))
        .count()
        .await?;
    assert_eq!(counted, 1);
    let none = Comment::query()
        .scope(Country::comments().of(&seeded.denmark))
        .exists()
        .await?;
    assert!(!none);
    let sent = statements.take();
    assert_eq!(sent.len(), 3, "{sent:#?}");
    assert!(
        sent[0].starts_with("select comments.")
            && sent[0].contains(" from comments inner join posts"),
        "{}",
        sent[0]
    );
    Ok(())
}

async fn eager_loading_runs_one_query_for_every_parent() -> laravel::Result<()> {
    let seeded = seed().await?;
    let countries = Country::query().order_by(Country::id.asc()).get().await?;
    let statements = Statements::listen();

    let comments = Country::comments().load(&countries).await?;
    assert_eq!(statements.take().len(), 1);
    assert_eq!(
        sorted(comments.get(&seeded.norway)),
        seeded.comment_keys(&[1, 2, 3, 4, 7])
    );
    assert_eq!(
        sorted(comments.get(&seeded.sweden)),
        seeded.comment_keys(&[5])
    );
    assert!(comments.get(&seeded.denmark).is_empty());
    assert_eq!(comments.len(), 2);
    assert_eq!(comments.name(), "comments");

    // The same parent twice shares its comments, and still one query runs.
    let twice = vec![seeded.norway.clone(), seeded.norway.clone()];
    let loaded = Country::comments().load(&twice).await?;
    assert_eq!(loaded.get(&twice[1]).len(), 5);
    let sent = statements.take();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].matches('?').count() + sent[0].matches('$').count(),
        1,
        "{}",
        sent[0]
    );
    Ok(())
}

async fn nested_relations_load_with_one_query_each() -> laravel::Result<()> {
    let seeded = seed().await?;
    let countries = Country::all().await?;
    let statements = Statements::listen();

    let comments = Country::comments()
        .query(|query| {
            query
                .filter(Comment::approved.eq(true))
                .order_by(Comment::id.asc())
        })
        .with(Comment::user)
        .load(&countries)
        .await?;
    let sent = statements.take();
    assert_eq!(sent.len(), 2, "{sent:#?}");
    // The second is the ORM's own eager load of the comments' authors.
    assert!(sent[1].starts_with("select users."), "{}", sent[1]);
    assert!(
        sent[1].contains("from users where users.id in (?, ?)")
            || sent[1].contains("from users where users.id in ($1, $2)"),
        "{}",
        sent[1]
    );

    let norway = comments.get(&seeded.norway);
    assert_eq!(
        ids(norway, |comment| comment.id),
        seeded.comment_keys(&[1, 3, 4, 7])
    );
    let authors: Vec<&str> = norway
        .iter()
        .map(|comment| comment.user.name.as_str())
        .collect();
    assert_eq!(authors, ["Bob", "Bob", "Bob", "Alice"]);
    Ok(())
}

async fn a_first_step_on_another_column_joins_the_parent() -> laravel::Result<()> {
    let seeded = seed().await?;
    let statements = Statements::listen();

    let posts = Country::posts_by_code()
        .load(&[seeded.norway.clone(), seeded.sweden.clone()])
        .await?;
    let norway = sorted_keys(ids(posts.get(&seeded.norway), |post| post.id));
    assert_eq!(
        norway,
        [seeded.posts[0].id, seeded.posts[1].id, seeded.posts[2].id]
    );
    assert_eq!(
        ids(posts.get(&seeded.sweden), |post| post.id),
        [seeded.posts[3].id]
    );
    let sent = statements.take();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains(
            "inner join countries as laravel_parent on users.country_code = laravel_parent.code"
        ),
        "{}",
        sent[0]
    );
    assert!(
        sent[0].contains("where laravel_parent.id in"),
        "{}",
        sent[0]
    );

    let scoped = Post::query()
        .scope(Country::posts_by_code().of(&seeded.sweden))
        .get()
        .await?;
    assert_eq!(ids(&scoped, |post| post.id), [seeded.posts[3].id]);
    let with_posts = Country::query()
        .filter(Country::posts_by_code().exists())
        .order_by(Country::id.asc())
        .get()
        .await?;
    assert_eq!(
        ids(&with_posts, |country| country.id),
        [seeded.norway.id, seeded.sweden.id]
    );
    Ok(())
}

async fn a_key_of_two_columns_joins_on_both() -> laravel::Result<()> {
    let seeded = seed().await?;
    let own = Country::own_comments().get(&seeded.norway).await?;
    assert_eq!(sorted(&own), seeded.comment_keys(&[4, 7]));
    assert!(
        Country::own_comments()
            .get(&seeded.sweden)
            .await?
            .is_empty()
    );
    Ok(())
}

async fn conditions_on_intermediate_tables_apply() -> laravel::Result<()> {
    let seeded = seed().await?;

    let published = Country::published_comments().get(&seeded.norway).await?;
    assert_eq!(sorted(&published), seeded.comment_keys(&[1, 2, 3, 4]));

    let by_bob = Country::comments()
        .query(|query| query.filter(User::name.eq("Bob")))
        .get(&seeded.norway)
        .await?;
    assert_eq!(sorted(&by_bob), seeded.comment_keys(&[4]));

    let on_fjords = Comment::query()
        .scope(Country::comments().of(&seeded.norway))
        .filter(Post::title.eq("Fjords"))
        .get()
        .await?;
    assert_eq!(sorted(&on_fjords), seeded.comment_keys(&[1, 2, 3]));

    let drafts = Country::query()
        .filter(Country::comments().exists_where(Post::published.eq(false)))
        .get()
        .await?;
    assert_eq!(ids(&drafts, |country| country.id), [seeded.norway.id]);
    Ok(())
}

/// The level of a user's membership of a role, read from `role_user`.
#[derive(Clone, Debug, db::FromRow)]
struct Grant {
    #[db(rename = "grant_level")]
    level: String,
}

async fn many_to_many_then_has_many_with_join_table_columns() -> laravel::Result<()> {
    let seeded = seed().await?;
    let users = vec![
        seeded.alice.clone(),
        seeded.bob.clone(),
        seeded.carol.clone(),
        seeded.dave.clone(),
    ];
    let statements = Statements::listen();

    let permissions = User::permissions().load(&users).await?;
    let names = |user: &User| {
        let mut names: Vec<String> = permissions
            .get(user)
            .iter()
            .map(|permission| permission.name.clone())
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(&seeded.alice), ["ban", "delete", "edit"]);
    assert_eq!(names(&seeded.bob), ["edit"]);
    assert_eq!(names(&seeded.carol), ["view"]);
    assert!(names(&seeded.dave).is_empty());
    let sent = statements.take();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains(
            "from permissions inner join roles on permissions.role_id = roles.id \
             inner join role_user on roles.id = role_user.role_id where role_user.user_id in"
        ),
        "{}",
        sent[0]
    );

    let granted = User::permissions()
        .with_columns::<Grant>(["role_user.level as grant_level"])
        .query(|query| query.order_by(Permission::id.asc()))
        .get(&seeded.alice)
        .await?;
    let levels: Vec<(&str, &str)> = granted
        .iter()
        .map(|permission: &Joined<Permission, Grant>| {
            (permission.name.as_str(), permission.join.level.as_str())
        })
        .collect();
    assert_eq!(
        levels,
        [("delete", "owner"), ("ban", "owner"), ("edit", "member")]
    );
    Ok(())
}

/// A column selected under the name of a related table's column.
#[derive(Clone, Debug, db::FromRow)]
struct Clash {
    #[allow(dead_code)]
    name: String,
}

async fn a_repeated_column_name_is_an_error() -> laravel::Result<()> {
    let seeded = seed().await?;
    let error = User::permissions()
        .with_columns::<Clash>(["role_user.level as name"])
        .get(&seeded.alice)
        .await
        .expect_err("`name` is a column of permissions");
    assert_eq!(
        error.downcast_ref::<Error>(),
        Some(&Error::RepeatedColumn("name".to_owned())),
        "{error}"
    );
    Ok(())
}

async fn the_same_join_table_twice_in_a_self_relation() -> laravel::Result<()> {
    let seeded = seed().await?;
    let statements = Statements::listen();

    // Alice is the admin, alone, and an editor, with bob, so she meets herself twice.
    let teammates = User::teammates().get(&seeded.alice).await?;
    assert_eq!(
        sorted_keys(ids(&teammates, |user| user.id)),
        [seeded.alice.id, seeded.alice.id, seeded.bob.id]
    );
    let sent = statements.take();
    assert!(
        sent[0].contains(
            "from users inner join role_user as memberships on users.id = memberships.user_id \
             inner join roles on memberships.role_id = roles.id \
             inner join role_user on roles.id = role_user.role_id where role_user.user_id in"
        ),
        "{}",
        sent[0]
    );

    let distinct = User::teammates()
        .query(|query| query.distinct())
        .get(&seeded.alice)
        .await?;
    assert_eq!(
        sorted_keys(ids(&distinct, |user| user.id)),
        [seeded.alice.id, seeded.bob.id]
    );
    let scoped = User::query()
        .scope(User::teammates().of(&seeded.alice))
        .distinct();
    assert_eq!(scoped.count().await?, 2);
    assert_eq!(
        sorted_keys(ids(&scoped.get().await?, |user| user.id)),
        [seeded.alice.id, seeded.bob.id]
    );
    let all = User::query().scope(User::teammates().of(&seeded.alice));
    assert_eq!(all.count().await?, 3);

    let crowded = User::query()
        .filter(User::teammates().count().ge(2))
        .order_by(User::id.asc())
        .get()
        .await?;
    assert_eq!(
        ids(&crowded, |user| user.id),
        [seeded.alice.id, seeded.bob.id]
    );
    let alone = User::query()
        .filter(!User::teammates().exists())
        .get()
        .await?;
    assert_eq!(ids(&alone, |user| user.id), [seeded.dave.id]);
    Ok(())
}

async fn polymorphic_steps_keep_to_their_type() -> laravel::Result<()> {
    let seeded = seed().await?;
    let users = vec![
        seeded.alice.clone(),
        seeded.bob.clone(),
        seeded.carol.clone(),
    ];

    // The video's like points at the same key as alice's first post, under another type.
    let likes = User::post_likes().load(&users).await?;
    assert_eq!(
        sorted_keys(ids(likes.get(&seeded.alice), |like| like.id)),
        [seeded.likes[0].id, seeded.likes[1].id]
    );
    assert!(likes.get(&seeded.bob).is_empty());
    assert_eq!(
        ids(likes.get(&seeded.carol), |like| like.id),
        [seeded.likes[3].id]
    );

    let tags = User::post_tags().load(&users).await?;
    assert_eq!(
        sorted_keys(ids(tags.get(&seeded.alice), |tag| tag.id)),
        [seeded.tags[0].id, seeded.tags[1].id]
    );
    assert!(tags.get(&seeded.bob).is_empty());
    assert_eq!(
        ids(tags.get(&seeded.carol), |tag| tag.id),
        [seeded.tags[1].id]
    );

    let comments = Tag::post_comments().load(&seeded.tags).await?;
    assert_eq!(
        sorted(comments.get(&seeded.tags[0])),
        seeded.comment_keys(&[1, 2, 3])
    );
    assert_eq!(
        sorted(comments.get(&seeded.tags[1])),
        seeded.comment_keys(&[1, 2, 3, 5])
    );

    let authors = Tag::post_authors().load(&seeded.tags).await?;
    assert_eq!(
        ids(authors.get(&seeded.tags[0]), |user| user.id),
        [seeded.alice.id]
    );
    assert_eq!(
        sorted_keys(ids(authors.get(&seeded.tags[1]), |user| user.id)),
        [seeded.alice.id, seeded.carol.id]
    );

    let tagged = User::query()
        .filter(User::post_tags().exists_where(Tag::name.eq("rust")))
        .get()
        .await?;
    assert_eq!(ids(&tagged, |user| user.id), [seeded.alice.id]);
    Ok(())
}

async fn has_one_deep_picks_the_first_in_order() -> laravel::Result<()> {
    let seeded = seed().await?;
    let countries = vec![
        seeded.norway.clone(),
        seeded.sweden.clone(),
        seeded.denmark.clone(),
    ];
    let statements = Statements::listen();

    let latest = Country::latest_comment().load(&countries).await?;
    assert_eq!(statements.take().len(), 1);
    assert_eq!(
        latest.get(&seeded.norway).map(|comment| comment.id),
        Some(seeded.comments[6].id)
    );
    assert_eq!(
        latest.get(&seeded.sweden).map(|comment| comment.id),
        Some(seeded.comments[4].id)
    );
    assert!(latest.get(&seeded.denmark).is_none());

    let one = Country::latest_comment().get(&seeded.norway).await?;
    assert_eq!(one.map(|comment| comment.id), Some(seeded.comments[6].id));
    let first = Comment::query()
        .scope(Country::latest_comment().of(&seeded.norway))
        .first()
        .await?;
    assert_eq!(first.map(|comment| comment.id), Some(seeded.comments[6].id));
    Ok(())
}

async fn belongs_to_through_finds_the_ancestor() -> laravel::Result<()> {
    let seeded = seed().await?;
    let statements = Statements::listen();

    let countries = Comment::country().load(&seeded.comments).await?;
    assert_eq!(statements.take().len(), 1);
    let codes: Vec<Option<&str>> = seeded
        .comments
        .iter()
        .map(|comment| countries.get(comment).map(|country| country.code.as_str()))
        .collect();
    assert_eq!(
        codes,
        [
            Some("NO"),
            Some("NO"),
            Some("NO"),
            Some("NO"),
            Some("SE"),
            None,
            Some("NO")
        ]
    );

    let sweden = Comment::country().get(&seeded.comments[4]).await?;
    assert_eq!(sweden.map(|country| country.id), Some(seeded.sweden.id));
    let scoped = Country::query()
        .scope(Comment::country().of(&seeded.comments[0]))
        .first()
        .await?;
    assert_eq!(scoped.map(|country| country.id), Some(seeded.norway.id));
    let sent = statements.take();
    assert!(
        sent[0].contains(
            "from countries inner join users on countries.id = users.country_id \
             inner join posts on users.id = posts.user_id \
             inner join comments as laravel_parent on posts.id = laravel_parent.post_id"
        ),
        "{}",
        sent[0]
    );

    // A morph_to step reads only rows of its model: the video's like has no country.
    let likes = Like::country().load(&seeded.likes).await?;
    let codes: Vec<Option<&str>> = seeded
        .likes
        .iter()
        .map(|like| likes.get(like).map(|country| country.code.as_str()))
        .collect();
    assert_eq!(codes, [Some("NO"), Some("NO"), None, Some("SE")]);

    let swedish = Comment::query()
        .filter(Comment::country().exists_where(Country::code.eq("SE")))
        .get()
        .await?;
    assert_eq!(sorted(&swedish), seeded.comment_keys(&[5]));
    let homeless = Comment::query()
        .filter(!Comment::country().exists())
        .get()
        .await?;
    assert_eq!(sorted(&homeless), seeded.comment_keys(&[6]));
    Ok(())
}

async fn a_reversed_relation_goes_back() -> laravel::Result<()> {
    let seeded = seed().await?;

    let country = Country::comments().reverse::<One>("country");
    let reversed = country.load(&seeded.comments).await?;
    let through = Comment::country().load(&seeded.comments).await?;
    for comment in &seeded.comments {
        assert_eq!(
            reversed.get(comment).map(|country| country.id),
            through.get(comment).map(|country| country.id)
        );
    }

    let holders = User::permissions().reverse::<Many>("users");
    let users = holders.load(&seeded.permissions).await?;
    assert_eq!(
        ids(users.get(&seeded.permissions[0]), |user| user.id),
        [seeded.alice.id]
    );
    assert_eq!(
        sorted_keys(ids(users.get(&seeded.permissions[2]), |user| user.id)),
        [seeded.alice.id, seeded.bob.id]
    );
    Ok(())
}

async fn existence_and_counts_filter_the_parents() -> laravel::Result<()> {
    let seeded = seed().await?;
    let names = |countries: &[Country]| -> Vec<String> {
        countries
            .iter()
            .map(|country| country.code.clone())
            .collect()
    };
    let statements = Statements::listen();

    let commented = Country::query()
        .filter(Country::comments().exists())
        .order_by(Country::id.asc())
        .get()
        .await?;
    assert_eq!(names(&commented), ["NO", "SE"]);
    let sent = statements.take();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains(
            "where countries.id in (select users.country_id from comments inner join posts"
        ),
        "{}",
        sent[0]
    );
    assert!(
        sent[0].contains("users.country_id is not null"),
        "{}",
        sent[0]
    );

    // Dave's comment has no country, and a NULL key mustn't hide Denmark here.
    let quiet = Country::query()
        .filter(!Country::comments().exists())
        .get()
        .await?;
    assert_eq!(names(&quiet), ["DK"]);

    let unapproved = Country::query()
        .filter(Country::comments().exists_where(Comment::approved.eq(false)))
        .get()
        .await?;
    assert_eq!(names(&unapproved), ["NO"]);

    let busy = Country::query()
        .filter(Country::comments().count().ge(2))
        .get()
        .await?;
    assert_eq!(names(&busy), ["NO"]);
    let approved = Country::query()
        .filter(
            Country::comments()
                .count_where(Comment::approved.eq(true))
                .eq(4),
        )
        .get()
        .await?;
    assert_eq!(names(&approved), ["NO"]);

    let ranked = Country::query()
        .order_by(Country::comments().count().desc())
        .get()
        .await?;
    assert_eq!(names(&ranked), ["NO", "SE", "DK"]);

    let either = Country::query()
        .filter(Country::comments().exists() & Country::code.ne("NO") | Country::code.eq("DK"))
        .order_by(Country::id.asc())
        .get()
        .await?;
    assert_eq!(names(&either), ["SE", "DK"]);

    statements.clear();
    let countries = vec![
        seeded.norway.clone(),
        seeded.sweden.clone(),
        seeded.denmark.clone(),
    ];
    let counts = Country::comments().count_for(&countries).await?;
    assert_eq!(
        (
            counts.get(&seeded.norway),
            counts.get(&seeded.sweden),
            counts.get(&seeded.denmark)
        ),
        (5, 1, 0)
    );
    let sent = statements.take();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("group by users.country_id"), "{}", sent[0]);

    let published = Country::published_comments().count_for(&countries).await?;
    assert_eq!(published.get(&seeded.norway), 4);

    // The condition nests in the ORM's own conditions.
    let none: Option<Condition> = None;
    let all = Country::query()
        .filter(none)
        .filter(Country::comments().exists())
        .count()
        .await?;
    assert_eq!(all, 2);
    Ok(())
}

async fn table_aliases_tell_one_table_from_itself() -> laravel::Result<()> {
    let seeded = seed().await?;
    let statements = Statements::listen();

    let replies = Post::replies().load(&seeded.posts).await?;
    assert_eq!(
        ids(replies.get(&seeded.posts[0]), |comment| comment.id),
        seeded.comment_keys(&[3])
    );
    assert!(replies.get(&seeded.posts[2]).is_empty());
    let sent = statements.take();
    assert!(
        sent[0].contains("from comments inner join comments as parents on comments.parent_id = parents.id where parents.post_id in"),
        "{}",
        sent[0]
    );

    let by_position = Post::replies_aliased_by_position()
        .get(&seeded.posts[0])
        .await?;
    assert_eq!(sorted(&by_position), seeded.comment_keys(&[3]));
    let sent = statements.take();
    assert!(
        sent[0].contains("inner join comments as laravel_deep_1 on"),
        "{}",
        sent[0]
    );

    let approved_parents = Post::replies()
        .query(|query| query.filter(col("parents.approved").eq(false)))
        .get(&seeded.posts[0])
        .await?;
    assert!(approved_parents.is_empty());
    Ok(())
}

async fn limits_per_parent_and_nested_responses() -> laravel::Result<()> {
    let seeded = seed().await?;
    let countries = Country::query().order_by(Country::id.asc()).get().await?;

    let latest_two = Country::comments()
        .query(|query| query.order_by(Comment::id.desc()))
        .limit_per_parent(2)
        .load(&countries)
        .await?;
    assert_eq!(
        ids(latest_two.get(&seeded.norway), |comment| comment.id),
        seeded.comment_keys(&[7, 4])
    );
    assert_eq!(
        ids(latest_two.get(&seeded.sweden), |comment| comment.id),
        seeded.comment_keys(&[5])
    );

    let nested = serde_json::to_value(latest_two.nest(countries.clone()))?;
    assert_eq!(nested[0]["name"], "Norway");
    assert_eq!(nested[0]["comments"].as_array().map(Vec::len), Some(2));
    assert_eq!(nested[0]["comments"][0]["body"], "Note to self");
    assert_eq!(nested[2]["comments"], serde_json::json!([]));

    let latest = Country::latest_comment().load(&countries).await?;
    let nested = serde_json::to_value(latest.nest(countries))?;
    assert_eq!(nested[1]["latest_comment"]["body"], "Nice");
    assert_eq!(nested[2]["latest_comment"], serde_json::Value::Null);
    let keys: Vec<&String> = nested[0]
        .as_object()
        .map(|object| object.keys().collect())
        .unwrap_or_default();
    assert!(keys.contains(&&"code".to_owned()) && keys.contains(&&"latest_comment".to_owned()));
    Ok(())
}

async fn a_thousand_parents_make_one_query() -> laravel::Result<()> {
    let seeded = seed().await?;
    let rows: Vec<db::Values> = (0..1001)
        .map(|number| {
            db::Values::new()
                .set("name", format!("Country {number}"))
                .set("code", format!("C{number}"))
        })
        .collect();
    db::table("countries").insert(rows).await?;
    let countries = Country::all().await?;
    assert_eq!(countries.len(), 1004);
    let statements = Statements::listen();

    let comments = Country::comments().load(&countries).await?;
    let sent = statements.take();
    assert_eq!(
        sent.len(),
        2,
        "1004 parents make one query for each thousand"
    );
    assert_eq!(
        sorted(comments.get(&seeded.norway)),
        seeded.comment_keys(&[1, 2, 3, 4, 7])
    );
    assert_eq!(comments.len(), 2);
    assert_eq!(countries.keys().len(), 1004);
    Ok(())
}

async fn no_parents_make_no_query() -> laravel::Result<()> {
    let statements = Statements::listen();
    let comments = Country::comments().load(&[]).await?;
    assert!(comments.is_empty());
    let counts = Country::comments().count_for(&[]).await?;
    assert!(counts.into_map().is_empty());
    assert!(statements.take().is_empty());
    Ok(())
}

#[laravel::test]
fn relations_describe_themselves() {
    let relation: HasManyDeep<Country, Comment> = Country::comments();
    assert_eq!(
        format!("{relation:?}"),
        r#"HasManyDeep(Country::comments)["users", "posts", "comments"]"#
    );
    assert_eq!(
        format!("{:?}", Post::replies()),
        r#"HasManyDeep(Post::replies)["comments as parents", "comments"]"#
    );
    assert_eq!(
        format!("{:?}", Comment::country()),
        r#"BelongsToThrough(Comment::country)["posts", "users", "countries"]"#
    );
}

async fn join_tables_take_their_own_column_names() -> laravel::Result<()> {
    let seeded = seed().await?;
    let statements = Statements::listen();

    let posts = Country::posts_through_codes()
        .load(&[
            seeded.norway.clone(),
            seeded.sweden.clone(),
            seeded.denmark.clone(),
        ])
        .await?;
    assert_eq!(
        sorted_keys(ids(posts.get(&seeded.norway), |post| post.id)),
        [seeded.posts[0].id, seeded.posts[1].id, seeded.posts[2].id]
    );
    assert_eq!(
        ids(posts.get(&seeded.sweden), |post| post.id),
        [seeded.posts[3].id]
    );
    assert!(posts.get(&seeded.denmark).is_empty());
    let sent = statements.take();
    assert!(
        sent[0].contains(
            "from posts inner join users on posts.user_id = users.id \
             inner join countries as laravel_parent on users.country_code = laravel_parent.code"
        ),
        "{}",
        sent[0]
    );

    // Carol and bob like the first post; alice's like of the video with the same key is a video's.
    let likers = Post::likers().get(&seeded.posts[0]).await?;
    assert_eq!(
        sorted_keys(ids(&likers, |user| user.id)),
        [seeded.bob.id, seeded.carol.id]
    );
    let liked = User::liked_posts()
        .load(&[seeded.alice.clone(), seeded.bob.clone()])
        .await?;
    assert_eq!(
        ids(liked.get(&seeded.alice), |post| post.id),
        [seeded.posts[3].id]
    );
    assert_eq!(
        ids(liked.get(&seeded.bob), |post| post.id),
        [seeded.posts[0].id]
    );
    let sent = statements.take();
    assert!(
        sent.iter()
            .any(|sql| sql.contains("likes.likeable_type = ?")
                || sql.contains("likes.likeable_type = $")),
        "{sent:#?}"
    );
    Ok(())
}

/// A comment's post title and author name, read from the intermediate tables.
#[derive(Clone, Debug, db::FromRow)]
struct Context {
    #[db(rename = "post_title")]
    title: String,
    #[db(rename = "author_name")]
    author: String,
}

async fn intermediate_columns_come_with_each_row() -> laravel::Result<()> {
    let seeded = seed().await?;
    let countries = vec![seeded.norway.clone(), seeded.sweden.clone()];

    let loaded = Country::comments()
        .with_columns::<Context>(["posts.title as post_title", "users.name as author_name"])
        .query(|query| query.order_by(Comment::id.asc()))
        .load(&countries)
        .await?;
    let norway: Vec<(i64, &str, &str)> = loaded
        .get(&seeded.norway)
        .iter()
        .map(|comment| {
            (
                comment.id,
                comment.join.title.as_str(),
                comment.join.author.as_str(),
            )
        })
        .collect();
    let keys = seeded.comment_keys(&[1, 2, 3, 4, 7]);
    assert_eq!(
        norway,
        [
            (keys[0], "Fjords", "Alice"),
            (keys[1], "Fjords", "Alice"),
            (keys[2], "Fjords", "Alice"),
            (keys[3], "Bergen", "Bob"),
            (keys[4], "Draft", "Alice"),
        ]
    );

    // The containers give each parent's models by model, by key, or all at once.
    let mut comments = Country::comments().load(&countries).await?;
    assert_eq!(comments.get_key(&seeded.sweden.id).len(), 1);
    assert_eq!(
        comments.iter().map(|(_, items)| items.len()).sum::<usize>(),
        6
    );
    assert_eq!(comments.remove(&seeded.sweden).len(), 1);
    assert!(comments.get(&seeded.sweden).is_empty());
    assert_eq!(comments.into_map().len(), 1);

    let mut latest = Country::latest_comment().load(&countries).await?;
    assert_eq!(
        latest.get_key(&seeded.norway.id).map(|comment| comment.id),
        Some(keys[4])
    );
    assert_eq!(latest.iter().count(), 2);
    assert!(latest.remove(&seeded.norway).is_some());
    assert_eq!(latest.len(), 1);
    assert!(!latest.is_empty());
    assert_eq!(latest.into_map().len(), 1);
    Ok(())
}

async fn queries_run_on_the_related_models_connection() -> laravel::Result<()> {
    let seeded = seed().await?;

    // The related model names a connection the application doesn't have, so the query fails there.
    let error = Country::remote_comments()
        .get(&seeded.norway)
        .await
        .expect_err("the `elsewhere` connection isn't configured");
    assert!(error.to_string().contains("elsewhere"), "{error}");
    let error = Country::remote_comments()
        .count_for(std::slice::from_ref(&seeded.norway))
        .await
        .expect_err("the `elsewhere` connection isn't configured");
    assert!(error.to_string().contains("elsewhere"), "{error}");

    // `db::using_connection` moves a model on the default connection.
    let error = db::using_connection("nowhere", Country::comments().get(&seeded.norway))
        .await
        .expect_err("the `nowhere` connection isn't configured");
    assert!(error.to_string().contains("nowhere"), "{error}");

    // On the default connection everything is where it was.
    assert_eq!(Country::comments().get(&seeded.norway).await?.len(), 5);
    Ok(())
}
