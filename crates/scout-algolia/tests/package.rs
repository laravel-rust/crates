//! The engine inside a booted application with a database: model writes indexed, searches with
//! filters, orders and pages, the commands, queued syncs, `algolia:sync`, and search keys, all
//! answered by the in-memory Algolia of `laravel_scout_algolia::fake()`.

use std::sync::atomic::{AtomicUsize, Ordering};

use base64::Engine as _;
use laravel::config::search::{EngineConfig, Search};
use laravel::db::Builder;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{create, model, update};
use laravel::pagination::Paginator;
use laravel::prelude::*;
use laravel::search::{self, Searchable};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use laravel_scout_algolia::{
    AlgoliaConfig, AlgoliaServiceProvider, Error, IndexSettings, SearchKey,
};
use serde_json::{Value, json};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

/// A blog post, searched by its title, body and category.
#[model(searchable)]
struct Post {
    id: i64,
    #[search(weight = 3)]
    title: String,
    #[search]
    body: String,
    #[search(text, filterable)]
    category: String,
    #[search(filterable)]
    published: bool,
    #[search(filterable, sortable)]
    views: i64,
    #[search(filterable, sortable)]
    published_at: Option<Timestamp>,
    created_at: Timestamp,
    updated_at: Timestamp,
}

impl Searchable for Post {}

/// A team, whose key is a UUID, and which leaves the index when it closes.
#[model(searchable)]
struct Team {
    id: Uuid,
    #[search]
    name: String,
    #[search(filterable)]
    plan: String,
}

impl Searchable for Team {
    fn indexed(query: Builder<Self>) -> Builder<Self> {
        query.filter(Team::plan.ne("closed"))
    }
}

/// A database file that no other test of this run uses, so tests don't wait for each other.
fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    format!(
        "sqlite://{}/algolia-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

#[laravel::query]
#[derive(Debug)]
struct PostSearch {
    #[default]
    q: String,
}

async fn posts(Query(search): Query<PostSearch>) -> laravel::Result<Json<Paginator<Post>>> {
    Ok(Json(Post::search(&search.q).paginate(2).await?))
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(migrations())
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_env("SEARCH_ENGINE", "algolia")
        .with_providers(|providers| {
            providers.add(AlgoliaServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/posts", posts);
            });
        })
        .refresh_database()
}

fn create() -> Application {
    configure().create()
}

/// An application that gives `Post`'s index settings of its own.
fn create_with_settings() -> Application {
    configure()
        .with_config(|config, _| {
            config.section_mut::<AlgoliaConfig>().index::<Post>(
                IndexSettings::new()
                    .custom_ranking(["desc(views)"])
                    .set("typoTolerance", "min"),
            );
        })
        .create()
}

fn create_with_virtual_replicas() -> Application {
    configure().with_env("ALGOLIA_REPLICAS", "virtual").create()
}

fn create_with_queued_syncs() -> Application {
    configure()
        .with_env("SEARCH_QUEUE", "true")
        .with_env("QUEUE_CONNECTION", "database")
        .create()
}

fn create_with_keys() -> Application {
    configure()
        .with_env("ALGOLIA_APP_ID", "LATENCY")
        .with_env("ALGOLIA_SEARCH_KEY", "search-only-key")
        .create()
}

fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}

/// Three posts: two published, one about rust in its body only, one never published.
async fn seed() -> laravel::Result<Vec<Post>> {
    Ok(vec![
        create!(Post {
            title: "Rust tips",
            body: "Ownership and borrowing",
            category: "rust",
            published: true,
            views: 10,
            published_at: at(1_700_000_000),
        })
        .await?,
        create!(Post {
            title: "Go tips",
            body: "Goroutines for rust fans",
            category: "go",
            published: true,
            views: 30,
            published_at: at(1_700_000_100),
        })
        .await?,
        create!(Post {
            title: "Rusty nails",
            body: "Fixing old furniture",
            category: "tools",
            published: false,
            views: 20,
        })
        .await?,
    ])
}

fn ids(posts: &[Post]) -> Vec<i64> {
    posts.iter().map(|post| post.id).collect()
}

#[laravel::test(app = create)]
async fn a_created_post_is_saved_with_its_key_and_marked_fields(
    _app: Application,
) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();

    let posts = seed().await?;

    assert_eq!(
        algolia.record::<Post>(&posts[2].id),
        Some(json!({
            "objectID": posts[2].id.to_string(),
            "id": posts[2].id,
            "title": "Rusty nails",
            "body": "Fixing old furniture",
            "category": "tools",
            "published": false,
            "views": 20,
            "published_at": null,
            "_nulls": ["published_at"],
        }))
    );
    assert_eq!(
        algolia.record::<Post>(&posts[0].id).unwrap()["published_at"],
        1_700_000_000
    );
    assert_eq!(algolia.records::<Post>().len(), 3);

    let saves: Vec<_> = algolia
        .requests()
        .into_iter()
        .filter(|request| request.path == "/1/indexes/posts/batch")
        .collect();
    assert_eq!(saves.len(), 3);
    assert_eq!(saves[0].method, "POST");
    assert_eq!(saves[0].body["requests"][0]["action"], "updateObject");

    Ok(())
}

#[laravel::test(app = create)]
async fn an_update_saves_the_record_again_and_a_delete_removes_it(
    _app: Application,
) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();
    let mut posts = seed().await?;

    let mut post = posts.remove(2);
    update!(post {
        title: "Rusty hinges",
        published_at: at(1_700_000_200)
    })
    .await?;
    let record = algolia.record::<Post>(&post.id).unwrap();
    assert_eq!(record["title"], "Rusty hinges");
    assert_eq!(record["published_at"], 1_700_000_200);
    // The field isn't empty any more.
    assert!(record.get("_nulls").is_none());

    let id = post.id;
    post.delete().await?;
    algolia.assert_not_indexed::<Post>(&id);
    algolia.assert_indexed::<Post>(&posts[0].id);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_key_that_isnt_a_number_is_the_object_id_and_rows_indexed_leaves_out_go(
    _app: Application,
) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();

    let mut team = create!(Team {
        name: "Platform",
        plan: "pro"
    })
    .await?;
    let closed = create!(Team {
        name: "Archive",
        plan: "closed"
    })
    .await?;

    assert_eq!(
        algolia.record::<Team>(&team.id),
        Some(
            json!({ "objectID": team.id.to_string(), "id": team.id.to_string(), "name": "Platform", "plan": "pro" })
        )
    );
    algolia.assert_not_indexed::<Team>(&closed.id);
    assert_eq!(Team::search("plat").keys().await?, [team.id]);

    // A row that stops matching `indexed` leaves the index when it syncs.
    update!(team { plan: "closed" }).await?;
    algolia.assert_not_indexed::<Team>(&team.id);

    Ok(())
}

#[laravel::test(app = create)]
async fn search_index_sends_the_settings_the_marks_derive(app: Application) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();

    app.command("search:index").await.assert_successful();

    let settings = algolia.settings::<Post>().unwrap();
    assert_eq!(
        settings["searchableAttributes"],
        json!(["title", "body,category"])
    );
    assert_eq!(
        settings["attributesForFaceting"],
        json!(["category", "published", "filterOnly(_nulls)"])
    );
    assert_eq!(
        settings["replicas"],
        json!([
            "posts_views_asc",
            "posts_views_desc",
            "posts_published_at_asc",
            "posts_published_at_desc",
        ])
    );
    assert_eq!(
        settings["userData"]["laravel"]["keys"],
        json!(["searchableAttributes", "attributesForFaceting"])
    );

    let replica = algolia.settings_of("posts_views_desc").unwrap();
    assert_eq!(replica["primary"], "posts");
    assert_eq!(
        replica["ranking"],
        json!([
            "desc(views)",
            "typo",
            "geo",
            "words",
            "filters",
            "proximity",
            "attribute",
            "exact",
            "custom"
        ])
    );
    assert_eq!(
        replica["searchableAttributes"],
        settings["searchableAttributes"]
    );

    let teams = algolia.settings::<Team>().unwrap();
    assert_eq!(teams["searchableAttributes"], json!(["name"]));
    assert_eq!(
        teams["attributesForFaceting"],
        json!(["plan", "filterOnly(id)"])
    );

    // Nothing changed, so a second run only reads.
    let before = algolia.requests().len();
    app.command("search:index").await.assert_successful();
    let writes: Vec<_> = algolia.requests()[before..]
        .iter()
        .filter(|request| request.method != "GET")
        .cloned()
        .collect();
    assert!(writes.is_empty(), "{writes:?}");

    Ok(())
}

#[laravel::test(app = create_with_settings)]
async fn settings_from_code_go_to_the_index_and_its_replicas(
    app: Application,
) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();

    app.command("search:index Post").await.assert_successful();

    let settings = algolia.settings::<Post>().unwrap();
    assert_eq!(settings["customRanking"], json!(["desc(views)"]));
    assert_eq!(settings["typoTolerance"], "min");
    let replica = algolia.settings_of("posts_published_at_asc").unwrap();
    assert_eq!(replica["customRanking"], json!(["desc(views)"]));
    assert_eq!(replica["ranking"][0], "asc(published_at)");
    // Only `Post` was asked for.
    assert!(algolia.settings::<Team>().is_none());

    Ok(())
}

#[laravel::test(app = create_with_virtual_replicas)]
async fn virtual_replicas_sort_with_their_custom_ranking(app: Application) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();
    seed().await?;

    app.command("search:index Post").await.assert_successful();

    assert_eq!(
        algolia.settings::<Post>().unwrap()["replicas"][1],
        "virtual(posts_views_desc)"
    );
    let replica = algolia.settings_of("posts_views_desc").unwrap();
    assert_eq!(replica["customRanking"], json!(["desc(views)"]));
    assert!(replica.get("ranking").is_none());

    let posts = Post::search("").latest(Post::views).get().await?;
    assert_eq!(
        posts.iter().map(|post| post.views).collect::<Vec<_>>(),
        [30, 20, 10]
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn replicas_the_engine_no_longer_needs_are_deleted_and_others_kept(
    app: Application,
) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();
    app.command("search:index Post").await.assert_successful();

    // As though a field were sortable before, and someone added a replica of their own.
    let mut user_data = algolia.settings::<Post>().unwrap()["userData"].clone();
    user_data["laravel"]["replicas"]
        .as_array_mut()
        .unwrap()
        .push(json!("posts_rating_desc"));
    let mut replicas = algolia.settings::<Post>().unwrap()["replicas"].clone();
    replicas
        .as_array_mut()
        .unwrap()
        .extend([json!("posts_rating_desc"), json!("posts_editors_pick")]);
    algolia.edit_settings::<Post>(json!({ "userData": user_data, "replicas": replicas }));

    app.command("search:index Post").await.assert_successful();

    let replicas = algolia.settings::<Post>().unwrap()["replicas"].clone();
    assert_eq!(
        replicas,
        json!([
            "posts_views_asc",
            "posts_views_desc",
            "posts_published_at_asc",
            "posts_published_at_desc",
            "posts_editors_pick",
        ])
    );
    assert!(
        !algolia
            .index_names()
            .contains(&"posts_rating_desc".to_owned())
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn a_search_ranks_the_matches_by_relevance(app: Application) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();
    let posts = seed().await?;
    app.command("search:index").await.assert_successful();

    let found = Post::search("rust").get().await?;
    assert_eq!(ids(&found), [posts[0].id, posts[2].id, posts[1].id]);
    assert_eq!(Post::search("rust").keys().await?, ids(&found));
    assert_eq!(
        Post::search("rust").first().await?.map(|post| post.id),
        Some(posts[0].id)
    );
    assert_eq!(Post::search("").get().await?.len(), 3);

    algolia.assert_searched(|search| {
        search.index == "posts"
            && search.query() == "rust"
            && search.params["attributesToRetrieve"] == json!(["objectID"])
            && search.params["attributesToHighlight"] == json!([])
            && search.params["page"] == 0
            && search.params["hitsPerPage"] == 1000
            && search.filters().is_none()
    });
    algolia.assert_searched(|search| search.params["hitsPerPage"] == 1);

    Ok(())
}

#[laravel::test(app = create)]
async fn filters_become_algolias_filter_expression(app: Application) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();
    let posts = seed().await?;
    app.command("search:index").await.assert_successful();

    let published = Post::search("rust")
        .filter(Post::published.eq(true))
        .keys()
        .await?;
    assert_eq!(published, [posts[0].id, posts[1].id]);
    algolia.assert_searched(|search| search.filters() == Some("published:true"));

    let popular = Post::search("rust")
        .filter(Post::views.ge(20))
        .filter(Post::category.is_in(["go", "tools"]))
        .keys()
        .await?;
    assert_eq!(popular, [posts[2].id, posts[1].id]);
    algolia.assert_searched(|search| {
        search.filters() == Some("views >= 20 AND (category:'go' OR category:'tools')")
    });

    let others = Post::search("")
        .filter(Post::category.ne("go"))
        .filter(Post::id.is_not_in([posts[0].id]))
        .keys()
        .await?;
    assert_eq!(others, [posts[2].id]);

    let drafts = Post::search("")
        .filter(Post::published_at.is_null())
        .keys()
        .await?;
    assert_eq!(drafts, [posts[2].id]);
    algolia.assert_searched(|search| search.filters() == Some("_nulls:'published_at'"));
    let released = Post::search("")
        .filter(Post::published_at.is_not_null())
        .keys()
        .await?;
    assert_eq!(released, [posts[0].id, posts[1].id]);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_filter_no_record_can_pass_asks_nothing(app: Application) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();
    seed().await?;
    app.command("search:index").await.assert_successful();

    let none = Post::search("rust")
        .filter(Post::category.is_in(Vec::<String>::new()))
        .get()
        .await?;

    assert!(none.is_empty());
    assert!(algolia.searches().is_empty());

    Ok(())
}

#[laravel::test(app = create)]
async fn an_order_searches_the_fields_replica(app: Application) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();
    let posts = seed().await?;
    app.command("search:index").await.assert_successful();

    let by_views = Post::search("").latest(Post::views).keys().await?;
    assert_eq!(by_views, [posts[1].id, posts[2].id, posts[0].id]);
    algolia.assert_searched(|search| search.index == "posts_views_desc");

    // A post without a date comes last.
    let by_date = Post::search("").oldest(Post::published_at).keys().await?;
    assert_eq!(by_date, [posts[0].id, posts[1].id, posts[2].id]);

    let rust_by_views = Post::search("rust")
        .order_by(Post::views.asc())
        .keys()
        .await?;
    assert_eq!(rust_by_views, [posts[0].id, posts[2].id, posts[1].id]);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_page_counts_every_match(app: Application) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();
    let posts = seed().await?;
    app.command("search:index").await.assert_successful();

    app.get("/posts?q=rust&page=2")
        .await
        .assert_ok()
        .assert_json(json!({ "total": 3, "data": [{ "id": posts[1].id }] }));

    algolia
        .assert_searched(|search| search.params["page"] == 1 && search.params["hitsPerPage"] == 2);

    Ok(())
}

#[laravel::test(app = create)]
async fn options_reach_algolia_and_raw_returns_its_answer(app: Application) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();
    seed().await?;
    app.command("search:index").await.assert_successful();

    let raw = Post::search("tips")
        .options(json!({ "facets": ["category"], "attributesToRetrieve": ["title"] }))
        .raw()
        .await?;

    assert_eq!(raw["nbHits"], 2);
    assert_eq!(raw["facets"]["category"], json!({ "go": 1, "rust": 1 }));
    assert_eq!(raw["hits"][0]["title"], "Rust tips");
    algolia.assert_searched(|search| search.params["facets"] == json!(["category"]));

    Ok(())
}

#[laravel::test(app = create)]
async fn searches_algolia_cant_run_fail_with_what_to_do(app: Application) -> laravel::Result<()> {
    let _algolia = laravel_scout_algolia::fake();
    seed().await?;
    app.command("search:index").await.assert_successful();

    let error = |result: laravel::Result<Vec<Post>>| result.unwrap_err().to_string();

    let two = error(
        Post::search("rust")
            .latest(Post::views)
            .latest(Post::published_at)
            .get()
            .await,
    );
    assert!(two.contains("orders by 2 fields"), "{two}");

    let key = error(Post::search("rust").latest(Post::id).get().await);
    assert!(
        key.contains("add `#[search(sortable)]` to `Post`'s `id` field"),
        "{key}"
    );

    let range = error(
        Post::search("rust")
            .filter(Post::category.gt("m"))
            .get()
            .await,
    );
    assert!(range.contains("compares only numbers"), "{range}");

    let semantic = error(Post::search("rust").semantic().get().await);
    assert!(semantic.contains("runs text searches"), "{semantic}");

    Ok(())
}

#[laravel::test(app = create)]
async fn a_missing_index_finds_nothing_but_a_missing_replica_says_to_run_search_index(
    _app: Application,
) -> laravel::Result<()> {
    let _algolia = laravel_scout_algolia::fake();

    assert!(Post::search("rust").get().await?.is_empty());
    assert!(
        Post::search("rust")
            .latest(Post::views)
            .get()
            .await?
            .is_empty()
    );
    assert_eq!(Post::search("rust").raw().await?, Value::Null);

    seed().await?;
    let error = Post::search("rust")
        .latest(Post::views)
        .get()
        .await
        .unwrap_err();
    assert!(
        error.to_string().ends_with(
            "Index `posts` has no replica `posts_views_desc` to order it by `views`. Run `search:index` to create it."
        ),
        "{error}"
    );
    assert!(error.downcast_ref::<Error>().is_some());

    Ok(())
}

#[laravel::test(app = create)]
async fn flush_import_and_delete_index(app: Application) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();
    search::without_syncing(async || {
        seed().await?;
        Ok(())
    })
    .await?;
    assert!(algolia.records::<Post>().is_empty());

    app.command("search:import Post")
        .await
        .assert_successful()
        .assert_error_output_contains("3 `Post` rows imported into index `posts`.");
    assert_eq!(algolia.records::<Post>().len(), 3);

    app.command("search:flush Post").await.assert_successful();
    assert!(algolia.records::<Post>().is_empty());

    app.command("search:import Post --fresh")
        .await
        .assert_successful();
    assert_eq!(algolia.records::<Post>().len(), 3);

    app.command("search:index").await.assert_successful();
    assert_eq!(algolia.index_names().len(), 6);
    app.command("search:delete-index Post")
        .await
        .assert_successful()
        .assert_error_output_contains("Index `posts` deleted.");
    // Its replicas went with it, and the other model's index stayed.
    assert_eq!(algolia.index_names(), ["teams"]);
    app.command("search:delete-index Post")
        .await
        .assert_successful()
        .assert_error_output_contains("doesn't exist");

    Ok(())
}

#[laravel::test(app = create_with_queued_syncs)]
async fn queued_syncs_reach_algolia_from_the_worker(app: Application) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();
    search::without_syncing(async || {
        seed().await?;
        Ok(())
    })
    .await?;

    search::sync(Post::query()).await?;
    assert!(algolia.records::<Post>().is_empty());

    app.command("queue:work --stop-when-empty")
        .await
        .assert_successful();
    assert_eq!(algolia.records::<Post>().len(), 3);

    Ok(())
}

#[laravel::test(app = create_with_settings)]
async fn algolia_sync_creates_compares_and_sends_settings(app: Application) -> laravel::Result<()> {
    let algolia = laravel_scout_algolia::fake();

    app.command("algolia:sync")
        .await
        .assert_successful()
        .assert_error_output_contains("Index `posts` created with your code's settings.");
    assert_eq!(
        algolia.settings::<Post>().unwrap()["customRanking"],
        json!(["desc(views)"])
    );
    assert!(algolia.settings_of("posts_views_asc").is_some());

    app.command("algolia:sync Post")
        .await
        .assert_successful()
        .assert_error_output_contains("Index `posts` has your code's settings.");

    // Someone changes the ranking in the dashboard.
    algolia.edit_settings::<Post>(json!({ "customRanking": ["asc(views)"] }));

    app.command("algolia:sync --dry-run")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("were changed in the Algolia dashboard")
        .assert_output_contains("customRanking")
        .assert_output_contains(r#"["asc(views)"]"#)
        .assert_error_output_contains(r#".set("customRanking", json!(["asc(views)"]))"#);

    // Without an answer, the dashboard's settings stay.
    app.command("algolia:sync posts")
        .await
        .assert_successful()
        .assert_error_output_contains("Left index `posts` as it is.");
    assert_eq!(
        algolia.settings::<Post>().unwrap()["customRanking"],
        json!(["asc(views)"])
    );

    app.command("algolia:sync")
        .expects_confirmation(
            "Replace them with your code's settings in index `posts`?",
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Sent your code's settings to index `posts`.");
    assert_eq!(
        algolia.settings::<Post>().unwrap()["customRanking"],
        json!(["desc(views)"])
    );

    algolia.edit_settings::<Post>(json!({ "typoTolerance": null }));
    app.command("algolia:sync --force")
        .await
        .assert_successful();
    assert_eq!(algolia.settings::<Post>().unwrap()["typoTolerance"], "min");

    app.command("algolia:sync Comment")
        .await
        .assert_failed()
        .assert_error_output_contains("the registered models are `Post`");

    Ok(())
}

#[laravel::test(app = create)]
async fn algolia_sync_needs_a_registered_model(app: Application) {
    let _algolia = laravel_scout_algolia::fake();

    app.command("algolia:sync")
        .await
        .assert_successful()
        .assert_error_output_contains("No model is registered with `AlgoliaConfig::index`");
}

/// An application whose `Post` settings rank by a field it doesn't have and by one it doesn't
/// mark, which its records leave out. It chooses the engine in capitals, which Laravel matches
/// without regard to case.
fn create_with_unknown_attributes() -> Application {
    configure()
        .with_env("SEARCH_ENGINE", "ALGOLIA")
        .with_config(|config, _| {
            config.section_mut::<AlgoliaConfig>().index::<Post>(
                IndexSettings::new().custom_ranking([
                    "desc(likes)",
                    "desc(created_at)",
                    "desc(views)",
                ]),
            );
        })
        .create()
}

#[laravel::test(app = create_with_unknown_attributes)]
async fn algolia_sync_warns_about_settings_that_name_attributes_the_records_lack(app: Application) {
    let algolia = laravel_scout_algolia::fake();

    app.command("algolia:sync")
        .await
        .assert_successful()
        .assert_error_output_contains("name attributes that its records don't have")
        .assert_error_output_contains("likes, created_at.")
        .assert_error_output_contains("Index `posts` created with your code's settings.");
    assert_eq!(
        algolia.settings::<Post>().unwrap()["customRanking"],
        json!(["desc(likes)", "desc(created_at)", "desc(views)"])
    );
}

fn create_on_the_database_engine() -> Application {
    configure().with_env("SEARCH_ENGINE", "database").create()
}

#[laravel::test(app = create_on_the_database_engine)]
async fn algolia_sync_works_only_on_the_algolia_engine(app: Application) {
    let algolia = laravel_scout_algolia::fake();

    app.command("algolia:sync")
        .await
        .assert_failed()
        .assert_error_output_contains("`algolia:sync` works on the `algolia` search engine")
        .assert_error_output_contains("`SEARCH_ENGINE` chooses `database`");
    assert!(algolia.requests().is_empty());
}

#[laravel::test(app = create_with_keys)]
async fn a_search_key_works_on_the_index_and_its_replicas_for_25_hours(
    _app: Application,
) -> laravel::Result<()> {
    let before = laravel::now().timestamp().as_second();
    let key = laravel_scout_algolia::search_key::<Post>()?;
    let after = laravel::now().timestamp().as_second();

    assert_eq!(key.app_id, "LATENCY");
    assert_eq!(key.index_name, "posts");
    assert!((before + 90_000..=after + 90_000).contains(&key.valid_until));
    let decoded = String::from_utf8(
        base64::engine::general_purpose::STANDARD
            .decode(&key.api_key)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        &decoded[64..],
        format!(
            "restrictIndices=posts%2Cposts_views_asc%2Cposts_views_desc%2Cposts_published_at_asc%2Cposts_published_at_desc&validUntil={}",
            key.valid_until
        )
    );

    let restricted = SearchKey::builder::<Post>()
        .filters("published:true")
        .user_token("42")
        .valid_for(1.hour())
        .param("hitsPerPage", 10)
        .generate()?;
    let decoded = String::from_utf8(
        base64::engine::general_purpose::STANDARD
            .decode(&restricted.api_key)
            .unwrap(),
    )
    .unwrap();
    assert!(
        decoded[64..]
            .starts_with("filters=published%3Atrue&hitsPerPage=10&restrictIndices=posts%2C"),
        "{decoded}"
    );
    assert!(decoded.ends_with(&format!(
        "&userToken=42&validUntil={}",
        restricted.valid_until
    )));
    assert!(restricted.valid_until <= after + 3600 + 1);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_search_key_needs_the_application_and_the_search_only_key(_app: Application) {
    assert_eq!(
        laravel_scout_algolia::search_key::<Post>(),
        Err(Error::MissingAppId)
    );

    let app = configure().with_env("ALGOLIA_APP_ID", "LATENCY").create();
    app.scope(async || {
        assert_eq!(
            laravel_scout_algolia::search_key::<Post>(),
            Err(Error::MissingSearchKey)
        );
    })
    .await;
}

#[laravel::test]
async fn settings_given_in_the_search_configuration_are_refused() {
    let app = configure()
        .with_config(|config, _| {
            config.section_mut::<Search>().engine = EngineConfig::custom("algolia")
                .settings(AlgoliaConfig::default())
                .into();
        })
        .create();

    app.scope(async || {
        let error = Post::search("rust").get().await.unwrap_err().to_string();
        assert!(
            error.contains("reads its settings from `AlgoliaConfig`"),
            "{error}"
        );
    })
    .await;
}

#[laravel::test]
async fn a_host_that_isnt_a_url_stops_the_application_from_booting() {
    let error = configure()
        .with_env("ALGOLIA_HOSTS", "localhost:8841")
        .create()
        .boot()
        .await
        .expect_err("the host has no scheme")
        .to_string();

    assert!(
        error.contains("`localhost:8841` in `ALGOLIA_HOSTS` must be an http or https URL"),
        "{error}"
    );
    create()
        .boot()
        .await
        .expect("the default configuration is valid");
}
