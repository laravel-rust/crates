//! The security review of 2df9465: each test asserts what a safe implementation does, and its
//! failure message names the finding it guards against. Some are adapted to how the fixes
//! refuse: a snapshot from another session, for instance, gets a `419` before any middleware.

#![allow(
    dead_code,
    missing_docs,
    clippy::unused_self,
    clippy::needless_pass_by_value,
    clippy::unused_async
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::{Middleware, Next, Request, Response};
use laravel::model::{HasMany, create, model};
use laravel::routing::Bound;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel_livewire::prelude::*;
use laravel_livewire::{Livewire, LivewireServiceProvider, ModelKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::support::Post;
use crate::{payload, snapshot_attribute};

laravel::db::migrations!(fn review_migrations = "tests/review/migrations");

fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "sqlite://{}/livewire-review-{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

const KEY: &str = "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=";

fn configure() -> ApplicationBuilder {
    base().refresh_database()
}

fn base() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(review_migrations())
        .with_env("APP_KEY", KEY)
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_providers(|providers| {
            providers.add(LivewireServiceProvider::new().persistent_middleware(AdminOnly));
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/review/login", login);
                route.get("/review/demote", demote);
                route.get("/review/logout", logout);
                route.get("/review/tally", laravel_livewire::page::<Tally>);
                route.get("/review/nest/{depth}", laravel_livewire::page::<Nest>);
                route.get(
                    "/review/by-name/projects/{project:name}",
                    laravel_livewire::page::<ProjectPage>,
                );
                route.get(
                    "/review/plain/by-name/projects/{project:name}",
                    show_project_by_name,
                );
                route
                    .get("/review/admin", laravel_livewire::page::<AdminTools>)
                    .middleware(AdminOnly);
                route
                    .get(
                        "/review/teams/{team}/projects/{project}",
                        laravel_livewire::page::<ProjectPage>,
                    )
                    .scope_bindings();
                route
                    .get(
                        "/review/plain/teams/{team}/projects/{project}",
                        show_project,
                    )
                    .scope_bindings();
            });
        })
}

fn review_app() -> Application {
    configure().create()
}

fn call(method: &str, params: Value) -> Value {
    json!([{ "path": "", "method": method, "params": params }])
}

/// The `data-csrf` token of a page.
fn csrf(page: &TestResponse) -> String {
    let html = page.text();
    let start = html.find("data-csrf=\"").expect("the page has a token") + "data-csrf=\"".len();
    html[start..start + html[start..].find('"').unwrap()].to_owned()
}

// ---------------------------------------------------------------------------------------------
// A route middleware stands for `auth`, `can:..`, `verified`, `password.confirm`: what PHP
// Livewire re-applies to every update of a component mounted on that route (persistent middleware).

#[derive(Debug, Clone, Copy)]
struct AdminOnly;

impl Middleware for AdminOnly {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let role = request
            .session()
            .ok()
            .and_then(|session| session.get::<String>("role"));
        if role.as_deref() != Some("admin") {
            return Err(laravel::abort(403));
        }
        Ok(next.run(request).await)
    }
}

async fn login(request: Request) -> laravel::Result<&'static str> {
    request.session()?.put("role", "admin");
    Ok("logged in")
}

async fn logout(request: Request) -> laravel::Result<&'static str> {
    request.session()?.invalidate()?;
    Ok("logged out")
}

/// Takes the admin role away without ending the session, as an admin panel does to someone else.
async fn demote(request: Request) -> laravel::Result<&'static str> {
    request.session()?.forget("role");
    Ok("demoted")
}

static WIPES: AtomicUsize = AtomicUsize::new(0);

/// Two tests count wipes, and one of them wipes as an admin: they take turns, or the one that
/// expects none could count the other's.
static COUNTING_WIPES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// An admin page's component that trusts its route's middleware, as PHP components do.
#[derive(Debug, Default, Component)]
pub struct AdminTools {
    pub wipes: u32,
}

#[component(name = "review.admin-tools")]
impl AdminTools {
    #[action]
    fn wipe(&mut self) {
        WIPES.fetch_add(1, Ordering::SeqCst);
        self.wipes += 1;
    }
}

#[laravel::test(app = review_app)]
async fn f1_route_middleware_is_not_reapplied_and_snapshots_outlive_the_session(app: Application) {
    let _turn = COUNTING_WIPES.lock().await;
    let login = app.get("/review/login").await;
    login.assert_ok();
    let page = app.get("/review/admin").with_cookies_from(&login).await;
    page.assert_ok();
    let snapshot = snapshot_attribute(&page.text());

    let logout = app.get("/review/logout").with_cookies_from(&login).await;
    logout.assert_ok();
    app.get("/review/admin")
        .with_cookies_from(&logout)
        .await
        .assert_status(403);

    // A stranger with a session and token of their own (any public page gives both) and the
    // admin's old snapshot, from a cross-site client such as curl:
    let public = app.get("/review/tally").await;
    let mut body = payload(&snapshot, json!({}), call("wipe", json!([])));
    body["_token"] = json!(csrf(&public));
    let before = WIPES.load(Ordering::SeqCst);
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&public)
        .header("sec-fetch-site", "cross-site")
        .json(body)
        .await;
    let ran = WIPES.load(Ordering::SeqCst) - before;
    assert!(
        ran == 0 && matches!(response.status().as_u16(), 403 | 419),
        "F1: the admin-only action ran {ran} time(s) for a guest holding a logged-out admin's \
         snapshot (status {}); PHP Livewire re-runs the page route's middleware on updates",
        response.status()
    );

    // The logged-out browser itself, with its new session's token, is refused too...
    let page = app.get("/review/tally").with_cookies_from(&logout).await;
    let mut body = payload(&snapshot, json!({}), call("wipe", json!([])));
    body["_token"] = json!(csrf(&page));
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .json(body)
        .await;
    let ran = WIPES.load(Ordering::SeqCst) - before;
    assert!(
        ran == 0 && response.status().as_u16() == 419,
        "F1: a snapshot outlived the session it was made in (status {}, ran {ran})",
        response.status()
    );
}

#[laravel::test(app = review_app)]
async fn f1_the_page_middleware_runs_again_on_every_update(app: Application) {
    let _turn = COUNTING_WIPES.lock().await;
    let login = app.get("/review/login").await;
    let page = app.get("/review/admin").with_cookies_from(&login).await;
    page.assert_ok();
    let snapshot = snapshot_attribute(&page.text());
    let mut body = payload(&snapshot, json!({}), call("wipe", json!([])));
    body["_token"] = json!(csrf(&page));

    let before = WIPES.load(Ordering::SeqCst);
    app.post("/livewire/update")
        .with_cookies_from(&page)
        .json(body.clone())
        .await
        .assert_ok();
    assert_eq!(
        WIPES.load(Ordering::SeqCst) - before,
        1,
        "the admin's own update works"
    );

    // The same session loses the role: the page's middleware refuses the next update...
    let demoted = app.get("/review/demote").with_cookies_from(&page).await;
    demoted.assert_ok();
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&demoted)
        .json(body)
        .await;
    assert!(
        response.status().as_u16() == 403 && WIPES.load(Ordering::SeqCst) - before == 1,
        "F1: the page's middleware wasn't run again: {}",
        response.status()
    );
}

fn short_lived() -> Application {
    configure()
        .with_env("LIVEWIRE_SNAPSHOT_LIFETIME", "5")
        .create()
}

#[laravel::test(app = short_lived)]
async fn f1_snapshots_expire(app: Application) {
    let mut tally = Livewire::test::<Tally>(&app).await;
    tally
        .call("add", ())
        .await
        .assert_ok()
        .assert_set("count", 1);
    // Every response makes a new snapshot, so a page in use doesn't expire...
    app.travel(4.minutes());
    tally
        .call("add", ())
        .await
        .assert_ok()
        .assert_set("count", 2);
    app.travel(6.minutes());
    tally.call("add", ()).await.assert_status(419);
    app.travel_back();
}

// ---------------------------------------------------------------------------------------------
// F2: a model inside another type (a struct field, Option<Vec<_>>, a map, a tuple, Box) is not
// recognised as a model: it travels whole, secrets included, and the browser can rewrite it.

#[model]
#[derive(Deserialize)]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub secret: String,
}

/// A form object holds its model by key. The review's own shape, `note: Option<Note>`, no
/// longer compiles, with or without `Deserialize` on the model: `Note` isn't `Wireable`, so
/// neither is a struct, an enum or an alias that holds one (see the `compile_fail` examples in
/// the documentation of `Wireable` and `ModelKey`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
pub struct NoteForm {
    pub note: Option<ModelKey<Note>>,
    pub comment: String,
}

#[derive(Debug, Default, Component)]
pub struct NoteEditor {
    /// A real model property: keys only, refused for updates.
    pub direct: Option<Note>,
    /// The same model inside a form struct, by key.
    pub form: NoteForm,
}

#[component(name = "review.note-editor")]
impl NoteEditor {
    fn mount(&mut self, note: Note) {
        self.direct = Some(note.clone());
        self.form.note = Some(ModelKey::new(&note));
    }

    /// What a save action would write to: the record the form holds, read again.
    #[action]
    async fn editing(&mut self) -> laravel::Result<Value> {
        let Some(key) = &mut self.form.note else {
            return Ok(Value::Null);
        };
        let note = key.load().await?;
        Ok(json!({ "id": note.id, "title": note.title, "secret": note.secret }))
    }
}

#[laravel::test(app = review_app)]
async fn f2_models_nested_in_other_types_leak_and_are_writable(
    app: Application,
) -> laravel::Result<()> {
    let mine = create!(Note {
        title: "Mine",
        secret: "my-api-token"
    })
    .await?;
    let theirs = create!(Note {
        title: "Theirs",
        secret: "their-api-token"
    })
    .await?;

    let mut editor = Livewire::test::<NoteEditor>(&app)
        .with("note", mine.id)
        .await;
    editor.assert_ok();
    let snapshot = editor.snapshot().unwrap().to_owned();
    let leaked = snapshot.contains("my-api-token");

    // The review's own steps: another record's ID, then a forged field...
    editor.set("form.note.id", theirs.id).await;
    let renamed = editor.response().unwrap().status().as_u16();
    editor.set("form.note.secret", "forged").await;
    let forged_field = editor.response().unwrap().status().as_u16();
    // ...and what the key's own shape invites.
    editor.set("form.note.key", theirs.id).await;
    let rewritten = editor.response().unwrap().status().as_u16();
    editor
        .set("form.note", json!({ "id": theirs.id, "secret": "forged" }))
        .await;
    let replaced = editor.response().unwrap().status().as_u16();
    editor
        .set(
            "form.note",
            json!({ "\u{0}livewire:model": "note", "key": theirs.id.to_string() }),
        )
        .await;
    let forged = editor.response().unwrap().status().as_u16();
    editor
        .set("form", json!({ "note": null, "comment": "x" }))
        .await;
    let dropped = editor.response().unwrap().status().as_u16();
    editor.set("form.comment", "fine").await.assert_ok();
    editor.call("editing", ()).await.assert_ok();
    let returned = editor.effects()["returns"][0].clone();

    assert!(
        !leaked
            && renamed == 419
            && forged_field == 419
            && rewritten == 419
            && replaced == 419
            && forged == 419
            && dropped == 419
            && returned["id"] == json!(mine.id)
            && returned["secret"] == json!("my-api-token"),
        "F2: a model inside a struct field travels whole or is writable: snapshot holds the \
         secret = {leaked}; setting form.note.id = {} answered {renamed}, form.note.secret \
         {forged_field}, form.note.key {rewritten}, replacing form.note {replaced}, a forged key \
         {forged}, dropping it {dropped}; the action sees {returned}",
        theirs.id
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// F3: page components ignore scoped route bindings.

#[model]
pub struct Team {
    pub id: i64,
    pub name: String,
    #[has_many]
    pub projects: HasMany<Project>,
}

#[model]
pub struct Project {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
    pub budget: i64,
}

#[derive(Debug, Default, Component)]
pub struct ProjectPage {
    pub project: Option<Project>,
}

#[component(name = "review.project-page")]
impl ProjectPage {
    fn mount(&mut self, project: Project) {
        self.project = Some(project);
    }
}

async fn show_project_by_name(Bound(project): Bound<Project>) -> String {
    format!("{}: {}", project.name, project.budget)
}

async fn show_project(Bound(team): Bound<Team>, Bound(project): Bound<Project>) -> String {
    format!("{} / {}: {}", team.name, project.name, project.budget)
}

#[laravel::test(app = review_app)]
async fn f3_page_components_ignore_scoped_bindings(app: Application) -> laravel::Result<()> {
    let ours = create!(Team { name: "Ours" }).await?;
    let rival = create!(Team { name: "Rival" }).await?;
    let secret = create!(Project {
        team_id: rival.id,
        name: "Rival plan",
        budget: 987_654
    })
    .await?;

    // The framework's own binding keeps the rival's project out of our team's URL...
    app.get(format!(
        "/review/plain/teams/{}/projects/{}",
        ours.id, secret.id
    ))
    .await
    .assert_not_found();

    // ...the same route shape with a Livewire page doesn't.
    let page = app
        .get(format!("/review/teams/{}/projects/{}", ours.id, secret.id))
        .await;
    let shown = page.text().contains("987654");
    let plain = app
        .get("/review/plain/by-name/projects/Rival%20plan")
        .await
        .status();
    let by_name = app.get("/review/by-name/projects/Rival%20plan").await;
    assert!(
        plain.as_u16() == 200
            && by_name.status().as_u16() == 200
            && by_name.text().contains("987654"),
        "F3: {{project:name}} binding: framework {plain}, livewire page {}",
        by_name.status()
    );
    assert!(
        page.status().as_u16() == 404 && !shown,
        "F3: /teams/{}/projects/{} rendered another team's project (status {}, budget shown = \
         {shown}) on a route with scope_bindings()",
        ours.id,
        secret.id,
        page.status()
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// F4: a listener is an action that `Attempt::calls_action` doesn't see.

static PURGES: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct Vault {
    pub purged: u32,
}

#[component(name = "review.vault")]
impl Vault {
    fn authorize(&self, request: &Request, attempt: &Attempt) -> bool {
        if attempt.is_mounting() {
            return true;
        }
        let admin = request.header("x-role") == Some("admin");
        !attempt.calls_action("purge") || admin
    }

    #[action]
    #[on("purge-requested")]
    fn purge(&mut self) {
        PURGES.fetch_add(1, Ordering::SeqCst);
        self.purged += 1;
    }
}

#[laravel::test(app = review_app)]
async fn f4_events_reach_methods_that_calls_action_guards(app: Application) {
    let mut vault = Livewire::test::<Vault>(&app).await;
    vault.call("purge", ()).await.assert_forbidden();

    let before = PURGES.load(Ordering::SeqCst);
    vault.dispatch("purge-requested", ()).await;
    let ran = PURGES.load(Ordering::SeqCst) - before;
    assert!(
        ran == 0,
        "F4: `authorize` refused the `purge` action, but the `purge-requested` event ran `purge` \
         {ran} time(s) (status {})",
        vault.response().unwrap().status()
    );
}

// ---------------------------------------------------------------------------------------------
// F5: hooks run before `authorize` refuses.

static BOOTS: AtomicUsize = AtomicUsize::new(0);
static HYDRATES: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct Audited {
    pub note: String,
}

#[component(name = "review.audited")]
impl Audited {
    fn boot(&mut self) {
        BOOTS.fetch_add(1, Ordering::SeqCst);
    }

    fn hydrate(&mut self) {
        HYDRATES.fetch_add(1, Ordering::SeqCst);
    }

    fn authorize(&self, request: &Request, attempt: &Attempt) -> bool {
        attempt.is_mounting() || request.header("x-role") == Some("admin")
    }
}

#[laravel::test(app = review_app)]
async fn f5_hooks_run_before_authorize_refuses(app: Application) {
    let mut audited = Livewire::test::<Audited>(&app).await;
    let (boots, hydrates) = (
        BOOTS.load(Ordering::SeqCst),
        HYDRATES.load(Ordering::SeqCst),
    );
    audited.set("note", "x").await.assert_forbidden();
    let (boots, hydrates) = (
        BOOTS.load(Ordering::SeqCst) - boots,
        HYDRATES.load(Ordering::SeqCst) - hydrates,
    );
    assert!(
        boots == 0 && hydrates == 0,
        "F5: a request that `authorize` refused still ran boot {boots}x and hydrate {hydrates}x"
    );
}

// ---------------------------------------------------------------------------------------------
// F6: one request, one argument, one database query per key, no limit.

#[derive(Debug, Default, Component)]
pub struct Gallery {
    pub picked: Vec<Post>,
}

#[component(name = "review.gallery")]
impl Gallery {
    #[action]
    fn pick(&mut self, posts: Vec<Post>) -> usize {
        self.picked = posts;
        self.picked.len()
    }
}

#[laravel::test(app = review_app)]
async fn f6_a_list_of_models_argument_has_no_limit(app: Application) -> laravel::Result<()> {
    create!(Post {
        title: "Hello",
        body: "Body",
        secret: "s"
    })
    .await?;
    let mut gallery = Livewire::test::<Gallery>(&app).await;
    let keys: Vec<i64> = vec![1; 40_000];
    let started = Instant::now();
    gallery.call("pick", vec![keys]).await;
    let first = started.elapsed();
    let status = gallery.response().unwrap().status().as_u16();
    let started = Instant::now();
    gallery.refresh().await;
    let second = started.elapsed();
    eprintln!(
        "F6: pick([1; 40000]) answered {status} in {first:?}; the next empty request, which re-reads \
         every stored key, took {second:?}; body size {} bytes",
        gallery.snapshot().map_or(0, str::len)
    );
    assert!(
        status == 413 || status == 400,
        "F6: 40,000 keys in one argument were accepted (status {status}): one query per key, \
         {first:?}, and every later request re-reads them ({second:?})"
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// F7: snapshots replay single-use actions, 50 times per request.

static REDEMPTIONS: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct Coupon {
    #[locked]
    pub redeemed: bool,
}

#[component(name = "review.coupon")]
impl Coupon {
    #[action]
    fn redeem(&mut self) -> bool {
        if self.redeemed {
            return false;
        }
        REDEMPTIONS.fetch_add(1, Ordering::SeqCst);
        self.redeemed = true;
        true
    }
}

#[laravel::test(app = review_app)]
async fn f7_an_old_snapshot_replays_a_single_use_action(app: Application) {
    let coupon = Livewire::test::<Coupon>(&app).await;
    let fresh = coupon.snapshot().unwrap().to_owned();
    let before = REDEMPTIONS.load(Ordering::SeqCst);
    let one = json!({"snapshot": fresh, "updates": {}, "calls": call("redeem", json!([]))});
    let fifty: Vec<Value> = (0..50).map(|_| one.clone()).collect();
    let response = app
        .post("/livewire/update")
        .with_cookies_from(coupon.response().unwrap())
        .json(json!({"_token": "", "components": fifty}))
        .await;
    let redeemed = REDEMPTIONS.load(Ordering::SeqCst) - before;
    assert!(
        redeemed == 0 && response.status().as_u16() == 400,
        "F7: one request with 50 copies of a fresh snapshot redeemed the coupon {redeemed} times \
         (status {})",
        response.status()
    );
}

// ---------------------------------------------------------------------------------------------
// F8: redirect() passes javascript: URLs to livewire.js, which assigns window.location.href.

#[derive(Debug, Default, Component)]
pub struct Bouncer {}

#[component(name = "review.bouncer")]
impl Bouncer {
    /// A "return to where you came from" action, as login and wizard flows have.
    #[action]
    fn back(&mut self, to: String) {
        self.redirect(to);
    }

    #[action]
    fn fail(&self) -> laravel::Result<()> {
        Err(laravel::Error::msg(
            "connection to postgres://app:hunter2@10.0.0.5/app refused",
        ))
    }
}

#[laravel::test(app = review_app)]
async fn f8_redirect_accepts_javascript_urls(app: Application) {
    let mut bouncer = Livewire::test::<Bouncer>(&app).await;
    bouncer
        .call("back", "javascript:alert(document.domain)")
        .await;
    let redirect = bouncer.effects().get("redirect").cloned();
    assert!(
        !redirect
            .as_ref()
            .and_then(Value::as_str)
            .is_some_and(|url| url.to_ascii_lowercase().starts_with("javascript:")),
        "F8: the redirect effect is {redirect:?}; livewire.js runs `window.location.href = url`"
    );
}

// ---------------------------------------------------------------------------------------------
// F9: the origin check trusts the Host header.

#[derive(Debug, Default, Component)]
pub struct Tally {
    pub count: u32,
}

#[component(name = "review.tally")]
impl Tally {
    #[action]
    fn add(&mut self) {
        self.count += 1;
    }
}

#[laravel::test(app = review_app)]
async fn f9_state_from_another_site_with_the_same_key_is_accepted(app: Application) {
    // "staging" and "production" share APP_KEY; production doesn't list its hosts.
    let staging = app
        .get("/review/tally")
        .header("host", "staging.example")
        .await;
    staging.assert_ok();
    let snapshot = snapshot_attribute(&staging.text());
    assert!(snapshot.contains("staging.example"));

    let production = configure()
        .with_env("APP_URL", "http://app.example")
        .create();
    let page = production.get("/review/tally").await;
    let response = production
        .post("/livewire/update")
        .with_cookies_from(&page)
        .header("host", "staging.example")
        .json(payload(&snapshot, json!({}), call("add", json!([]))))
        .await;
    assert!(
        matches!(response.status().as_u16(), 404 | 419),
        "F9: production accepted staging's snapshot (status {}) because the request said \
         `Host: staging.example`",
        response.status()
    );
}

// ---------------------------------------------------------------------------------------------
// F10: a value the endpoint accepts makes the next snapshot unreadable (dehydrate doubles depth,
// serde_json reads 128 levels).

#[derive(Debug, Default, Component)]
pub struct Broken {
    pub any: Value,
}

#[component(name = "review.broken")]
impl Broken {}

#[laravel::test(app = review_app)]
async fn f10_an_accepted_value_bricks_the_component(app: Application) {
    let mut broken = Livewire::test::<Broken>(&app).await;
    let mut deep = json!(1);
    for _ in 0..70 {
        deep = json!([deep]);
    }
    broken.set("any", deep).await.assert_status(400);
    broken.refresh().await;
    let status = broken.response().unwrap().status().as_u16();
    assert!(
        status == 200,
        "F10: the server accepted and signed a 70-deep value, then refused its own snapshot with \
         {status}: {}",
        broken
            .response()
            .unwrap()
            .text()
            .chars()
            .take(200)
            .collect::<String>()
    );
}

// ---------------------------------------------------------------------------------------------
// Checks that came out sound (they pass).

#[laravel::test(app = review_app)]
async fn ok_errors_from_actions_dont_leak_in_production(app: Application) {
    let mut bouncer = Livewire::test::<Bouncer>(&app).await;
    bouncer.call("fail", ()).await.assert_status(500);
    let debug_body = bouncer.response().unwrap().text();

    let production = base().with_env("APP_DEBUG", "false").create();
    let mut bouncer = Livewire::test::<Bouncer>(&production).await;
    bouncer.call("fail", ()).await.assert_status(500);
    let production_body = bouncer.response().unwrap().text();
    eprintln!(
        "error body mentions the secret: debug {}, production {}; production body starts {:?}",
        debug_body.contains("hunter2"),
        production_body.contains("hunter2"),
        production_body.chars().take(120).collect::<String>()
    );
    assert!(!production_body.contains("hunter2"));
}

#[laravel::test(app = review_app)]
async fn ok_asset_route_doesnt_traverse(app: Application) {
    for path in [
        "/vendor/livewire/../../Cargo.toml",
        "/vendor/livewire/%2e%2e/%2e%2e/Cargo.toml",
        "/vendor/livewire/..%2f..%2fCargo.toml",
        "/vendor/livewire/livewire.js.map",
        "/vendor/livewire/%2fetc%2fpasswd",
    ] {
        let response = app.get(path).await;
        assert!(
            response.status().is_client_error(),
            "{path} answered {}",
            response.status()
        );
    }
    let script = app.get("/vendor/livewire/livewire.min.js").await;
    script.assert_ok();
    eprintln!(
        "livewire.min.js headers: cache-control {:?}, content-type {:?}",
        script.headers().get("cache-control"),
        script.headers().get("content-type")
    );
}

#[laravel::test(app = review_app)]
async fn ok_update_values_cant_name_synthesizers(app: Application) {
    // CVE-2025-54068's shape: a [value, {"s": ..}] tuple in an update. Here it is plain data.
    let mut broken = Livewire::test::<Broken>(&app).await;
    broken
        .set(
            "any",
            json!([null, {"s": "mdl", "class": "post", "key": "1"}]),
        )
        .await
        .assert_ok();
    broken.refresh().await.assert_ok();
    assert_eq!(
        broken.get::<Value>("any"),
        Some(json!([null, {"s": "mdl", "class": "post", "key": "1"}]))
    );
    let raw: Value = serde_json::from_str(broken.snapshot().unwrap()).unwrap();
    assert_eq!(raw["data"]["any"][1], json!({"s": "arr"}));
}

// ---------------------------------------------------------------------------------------------
// F11: nesting depth is unbounded; mount -> render -> resolve_children recurses on the stack.

#[derive(Debug, Default, Component)]
pub struct Nest {
    #[locked]
    pub depth: u32,
}

#[component(name = "review.nest")]
impl Nest {}

/// Before the fix, a deep enough nesting overflowed the stack and aborted the whole process.
#[laravel::test(app = review_app)]
async fn f11_deep_nesting_is_refused_instead_of_overflowing_the_stack(app: Application) {
    for (depth, status) in [(10, 200), (64, 200), (65, 500), (1000, 500)] {
        let started = Instant::now();
        let response = app.get(format!("/review/nest/{depth}")).await;
        eprintln!(
            "F11: depth {depth}: {} in {:?}",
            response.status(),
            started.elapsed()
        );
        assert_eq!(response.status().as_u16(), status, "depth {depth}");
    }
    app.get("/review/tally").await.assert_ok();
}

// ---------------------------------------------------------------------------------------------
// F5b: on an update, a child's `mount` runs with props from browser-writable parent state, and
// before the child's `authorize`. The browser forces the re-mount by dropping the child from the
// unsigned memo.children.

static MOUNTED_WITH: std::sync::Mutex<Vec<i64>> = std::sync::Mutex::new(Vec::new());

#[derive(Debug, Default, Component)]
pub struct Picker {
    pub selected: i64,
}

#[component(name = "review.picker")]
impl Picker {
    fn mount(&mut self) {
        self.selected = 1;
    }
}

#[derive(Debug, Default, Component)]
pub struct Mounter {
    #[locked]
    pub note_id: i64,
}

#[component(name = "review.mounter")]
impl Mounter {
    fn mount(&mut self, note: i64) {
        MOUNTED_WITH.lock().unwrap().push(note);
        self.note_id = note;
    }

    fn authorize(&self, _attempt: &Attempt) -> bool {
        self.note_id == 1
    }
}

#[laravel::test(app = review_app)]
async fn f5b_child_mount_runs_with_browser_chosen_props_before_authorize(app: Application) {
    let picker = Livewire::test::<Picker>(&app).await;
    picker.assert_ok();
    let mut snapshot: Value = serde_json::from_str(picker.snapshot().unwrap()).unwrap();
    snapshot["memo"]["children"] = json!({});
    let response = app
        .post("/livewire/update")
        .with_cookies_from(picker.response().unwrap())
        .json(payload(
            &snapshot.to_string(),
            json!({"selected": 666}),
            json!([]),
        ))
        .await;
    let mounted = MOUNTED_WITH.lock().unwrap().clone();
    assert!(
        !mounted.contains(&666),
        "F5b: the child's mount ran with note = 666 chosen by the browser (mounts: {mounted:?}) \
         before its authorize refused the request with {}",
        response.status()
    );
}

// ---------------------------------------------------------------------------------------------
// F6 (validation): a property's update checks that property's rules only, unless they read
// another field.

static RULE_A: AtomicUsize = AtomicUsize::new(0);
static RULE_B: AtomicUsize = AtomicUsize::new(0);

struct CountA;

impl laravel::validation::ValidationRule for CountA {
    async fn validate(
        &self,
        _field: &laravel::validation::Field<'_>,
    ) -> Result<(), laravel::validation::RuleError> {
        RULE_A.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

struct CountB;

impl laravel::validation::ValidationRule for CountB {
    async fn validate(
        &self,
        _field: &laravel::validation::Field<'_>,
    ) -> Result<(), laravel::validation::RuleError> {
        RULE_B.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[derive(Debug, Default, Component)]
pub struct TwoFields {
    #[validate(required, CountA)]
    pub a: String,
    #[validate(required, CountB)]
    pub b: String,
    #[validate(same(a))]
    pub a_again: String,
}

#[component(name = "review.two-fields")]
impl TwoFields {}

#[laravel::test(app = review_app)]
async fn f6_an_update_checks_only_its_own_property(app: Application) {
    let mut fields = Livewire::test::<TwoFields>(&app).await;
    let (a, b) = (RULE_A.load(Ordering::SeqCst), RULE_B.load(Ordering::SeqCst));
    fields.set("a", "x").await.assert_ok();
    assert_eq!(
        (
            RULE_A.load(Ordering::SeqCst) - a,
            RULE_B.load(Ordering::SeqCst) - b
        ),
        (1, 0),
        "F6: changing `a` ran the rules of `b` too"
    );

    // A rule that reads another field checks the whole component, so it sees that field...
    fields.set("a_again", "y").await.assert_ok();
    fields
        .assert_has_errors(&["a_again"])
        .assert_has_no_errors(&["a", "b"]);
    fields.set("a_again", "x").await.assert_has_no_errors(&[]);
}

// ---------------------------------------------------------------------------------------------
// F12: keys with `$` and `}` don't reach livewire.js's `String.replace` as they are.

#[derive(Debug, Default, Component)]
pub struct KeyedNames {
    pub names: Vec<String>,
    pub clicks: u32,
}

#[component(name = "review.keyed-names")]
impl KeyedNames {
    fn mount(&mut self) {
        self.names = vec![
            "alice".to_owned(),
            "mallory$'".to_owned(),
            "a}b$&".to_owned(),
        ];
    }

    #[action]
    fn add(&mut self) {
        self.clicks += 1;
    }
}

#[derive(Debug, Default, Component)]
pub struct KeyedLine {
    pub name: String,
}

#[component(name = "review.keyed-line")]
impl KeyedLine {}

#[laravel::test(app = review_app)]
async fn f12_child_keys_travel_in_a_safe_alphabet(app: Application) {
    let mut list = Livewire::test::<KeyedNames>(&app).await;
    let snapshot: Value = serde_json::from_str(list.snapshot().unwrap()).unwrap();
    let keys: Vec<String> = snapshot["memo"]["children"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(keys, ["alice", "mallory%24%27", "a%7Db%24%26"]);
    // livewire.js puts the children it still has back with `String.replace`: no `$` there...
    let text = list.snapshot().unwrap();
    let start = text.find("\"children\":{").unwrap();
    let end = start + text[start..].find('}').unwrap();
    assert!(!text[start..end].contains('$'), "{}", &text[start..end]);
    // The parent keeps its children across an update...
    list.call("add", ())
        .await
        .assert_ok()
        .assert_set("clicks", 1);
    assert_eq!(
        list.html().matches("<span wire:id=").count(),
        3,
        "kept as they are"
    );
    assert!(!list.html().contains("wire:snapshot"), "none mounted again");
    let snapshot: Value = serde_json::from_str(list.snapshot().unwrap()).unwrap();
    assert_eq!(snapshot["memo"]["children"].as_object().unwrap().len(), 3);
}
