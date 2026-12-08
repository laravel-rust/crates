//! What the configuration changes: the update endpoint and its middleware, views, layouts, the
//! assets, redirects and limits.

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::{IntoResponse, Next, Request, Response, StatusCode, middleware};
use laravel::testing::prelude::*;
use laravel_livewire::{Livewire, LivewireConfig, LivewireServiceProvider};
use serde_json::json;

use crate::payload;
use crate::support::{self, Counter, Redirector};

fn with_env(
    builder: ApplicationBuilder,
    variables: &[(&'static str, &'static str)],
) -> Application {
    variables
        .iter()
        .fold(builder, |builder, (key, value)| {
            builder.with_env(*key, *value)
        })
        .create()
}

fn moved_endpoint() -> Application {
    with_env(
        support::configure(),
        &[("LIVEWIRE_UPDATE_URI", "app/livewire")],
    )
}

#[laravel::test(app = moved_endpoint)]
async fn the_update_endpoint_moves_with_its_variable(app: Application) {
    app.get("/counter")
        .await
        .assert_ok()
        .assert_see_html("data-update-uri=\"/app/livewire\"");
    let mut counter = Livewire::test::<Counter>(&app).await;
    counter
        .call("increment", ())
        .await
        .assert_ok()
        .assert_set("count", 1);

    let snapshot = counter.snapshot().unwrap().to_owned();
    let response = app
        .post("/livewire/update")
        .json(payload(&snapshot, json!({}), json!([])))
        .await;
    assert!(
        !response.status().is_success(),
        "the old path is gone: {}",
        response.status()
    );
}

fn configured_in_code() -> Application {
    support::configure()
        .with_env("LIVEWIRE_UPDATE_URI", "/from/env")
        .with_config(|config, _| {
            let livewire = config.section_mut::<LivewireConfig>();
            livewire.update_uri = "/from/code".to_owned();
            livewire.layout = "layouts.plain".to_owned();
        })
        .create()
}

#[laravel::test(app = configured_in_code)]
async fn with_config_wins_over_the_environment(app: Application) {
    app.get("/counter")
        .await
        .assert_ok()
        .assert_see_html("data-update-uri=\"/from/code\"")
        .assert_see_html("<body class=\"plain\">");
    Livewire::test::<Counter>(&app)
        .await
        .call("increment", ())
        .await
        .assert_ok()
        .assert_set("count", 1);
}

fn other_views() -> Application {
    with_env(
        support::configure(),
        &[
            ("LIVEWIRE_VIEW_PREFIX", "components"),
            ("LIVEWIRE_LAYOUT", "layouts.plain"),
        ],
    )
}

#[laravel::test(app = other_views)]
async fn views_and_layouts_follow_their_variables(app: Application) {
    app.get("/counter")
        .await
        .assert_ok()
        .assert_see("<title>Counter (plain)</title>")
        .assert_see("A counter from the components directory: 0");
}

fn views_under_a_slashed_prefix() -> Application {
    with_env(
        support::configure(),
        &[("LIVEWIRE_VIEW_PREFIX", "components/live")],
    )
}

/// `make:livewire` takes `components/live` as the directories `components` and `live`, and writes
/// the component's view there: a component without a `render` method finds it there too.
#[laravel::test(app = views_under_a_slashed_prefix)]
async fn a_prefix_with_slashes_names_directories(app: Application) {
    app.get("/counter")
        .await
        .assert_ok()
        .assert_see("A counter from components/live: 0");
    Livewire::test::<Counter>(&app)
        .await
        .call("increment", ())
        .await
        .assert_ok()
        .assert_see("A counter from components/live: 1");
}

fn without_assets() -> Application {
    with_env(support::configure(), &[("LIVEWIRE_INJECT_ASSETS", "false")])
}

#[laravel::test(app = without_assets)]
async fn pages_can_go_without_the_assets(app: Application) {
    let response = app.get("/counter").await;
    response.assert_ok().assert_see("Count: 0");
    assert!(!response.text().contains("livewire.js"));
    assert!(!response.text().contains("<style"));

    // A view that asks for them still gets them...
    app.get("/embedded")
        .await
        .assert_ok()
        .assert_see_html("data-update-uri=");
}

fn quiet_navigation() -> Application {
    with_env(
        support::configure(),
        &[
            ("LIVEWIRE_NAVIGATE_PROGRESS_BAR", "false"),
            (
                "LIVEWIRE_NAVIGATE_PROGRESS_BAR_COLOR",
                "#ff6600</style><script>",
            ),
        ],
    )
}

#[laravel::test(app = quiet_navigation)]
async fn the_progress_bar_follows_its_variables(app: Application) {
    let response = app.get("/counter").await;
    response
        .assert_ok()
        .assert_see_html(" data-no-progress-bar ")
        .assert_see_html("--livewire-progress-bar-color: #ff6600");
    assert_eq!(
        response.text().matches("</style>").count(),
        1,
        "the colour can't close the style element"
    );
}

fn rendering_redirects() -> Application {
    with_env(
        support::configure(),
        &[("LIVEWIRE_RENDER_ON_REDIRECT", "true")],
    )
}

#[laravel::test(app = rendering_redirects)]
async fn components_may_render_while_they_redirect(app: Application) {
    let mut redirector = Livewire::test::<Redirector>(&app).await;
    redirector.call("go", ()).await.assert_redirect("/counter");
    assert!(redirector.effects().contains_key("html"));
}

fn few_calls() -> Application {
    with_env(
        support::configure(),
        &[("LIVEWIRE_MAX_CALLS", "1"), ("LIVEWIRE_MAX_UPDATES", "1")],
    )
}

#[laravel::test(app = few_calls)]
async fn limits_follow_their_variables(app: Application) {
    let mut counter = Livewire::test::<Counter>(&app).await;
    counter.call("increment", ()).await.assert_ok();
    counter
        .update(
            serde_json::Map::new(),
            vec![
                ("increment".to_owned(), Vec::new()),
                ("increment".to_owned(), Vec::new()),
            ],
        )
        .await
        .assert_status(413);
    let mut updates = serde_json::Map::new();
    updates.insert("count".to_owned(), json!(1));
    counter
        .update(updates.clone(), Vec::new())
        .await
        .assert_ok()
        .assert_set("count", 1);
    updates.insert("tally".to_owned(), json!(2));
    counter.update(updates, Vec::new()).await.assert_status(413);
}

#[middleware]
async fn with_nonce(request: Request, next: Next) -> Response {
    laravel::view::use_csp_nonce("n0nce");
    next.run(request).await
}

fn with_csp() -> Application {
    support::configure()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route
                    .get("/csp", laravel_livewire::page::<Counter>)
                    .middleware(with_nonce);
            });
        })
        .create()
}

#[laravel::test(app = with_csp)]
async fn the_script_and_styles_carry_the_csp_nonce(app: Application) {
    let response = app.get("/csp").await;
    response
        .assert_ok()
        .assert_see_html("<style nonce=\"n0nce\" data-livewire-style>")
        .assert_see_html(" nonce=\"n0nce\" data-csrf=");
    app.get("/counter")
        .await
        .assert_ok()
        .assert_dont_see("nonce=");
}

#[middleware]
async fn members_only(request: Request, next: Next) -> Response {
    if request.header("x-member").is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(request).await
}

fn members() -> Application {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env(
            "APP_KEY",
            "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=",
        )
        .with_providers(|providers| {
            providers.add(LivewireServiceProvider::new().update_middleware(members_only));
        })
        .create()
}

#[laravel::test(app = members)]
async fn the_update_endpoint_takes_more_middleware(app: Application) {
    let mut guest = Livewire::test::<Counter>(&app).await;
    guest.call("increment", ()).await.assert_status(401);

    let mut member = Livewire::test::<Counter>(&app)
        .with_request(|request| request.header("x-member", "yes"))
        .await;
    member
        .call("increment", ())
        .await
        .assert_ok()
        .assert_set("count", 1);
}
