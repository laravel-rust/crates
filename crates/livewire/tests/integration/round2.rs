//! Security review, round 2: the fixes of 4022665. Each `r2_*` test asserts what a safe
//! implementation does, so a failing one is a finding; `ok_*` tests are checks that came out
//! sound. Run with `cargo test -p laravel-livewire --test integration round2::`.
//!
//! Two are adapted to how the fixes refuse. A raw model inside a type of one's own, or behind
//! an alias, no longer compiles (the `compile_fail` examples of `Wireable` and `ModelKey` hold
//! the review's shapes), so the test holds its models by `ModelKey` and asserts the same. And
//! a middleware with settings can't be persistent any more, so the page with `RequireRole`
//! checks the role in `authorize`, as the refusal says to.

#![allow(
    dead_code,
    missing_docs,
    clippy::unused_self,
    clippy::needless_pass_by_value,
    clippy::unused_async
)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::{Middleware, Next, Request, Response};
use laravel::model::{create, model};
use laravel::routing::{Params, RouteModel};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::url::RouteParam;
use laravel::validation::{Field, InputValue, RuleError, ValidationRule};
use laravel_livewire::prelude::*;
use laravel_livewire::{Livewire, LivewireServiceProvider, ModelKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::review::Note;
use crate::{payload, snapshot_attribute};

laravel::db::migrations!(fn round2_migrations = "tests/round2/migrations");

/// The same tables for the third round's tests.
pub(crate) fn migrations() -> laravel::db::Migrations {
    round2_migrations()
}

fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "sqlite://{}/livewire-round2-{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(round2_migrations())
        .with_env(
            "APP_KEY",
            "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=",
        )
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_providers(|providers| {
            providers.add(
                // `RequireRole("editor")` can't be persistent: see
                // `r2_persistent_middleware_with_settings_is_refused`.
                LivewireServiceProvider::new()
                    .persistent_middleware(AdminOnly2)
                    .persistent_middleware(RefusesAfterwards),
            );
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/r2/role/{role}", set_role);
                route
                    .get("/r2/admin-page", laravel_livewire::page::<RolePanel>)
                    .middleware(RequireRole("admin"));
                route.middleware(AdminOnly2).group(|route| {
                    route.get("/r2/grouped", laravel_livewire::page::<Grouped>);
                });
                route
                    .view("/r2/view", "r2-view-page")
                    .middleware(AdminOnly2);
                route
                    .get("/r2/afterwards", laravel_livewire::page::<Afterwards>)
                    .middleware(RefusesAfterwards);
                route.get(
                    "/r2/gallery",
                    laravel_livewire::page::<crate::review::Gallery>,
                );
                route.get("/r2/credentials", laravel_livewire::page::<Credentials>);
            });
        })
        .refresh_database()
}

fn round2_app() -> Application {
    configure().create()
}

/// An application whose requests mount at most 20 components.
fn small_app() -> Application {
    configure().with_env("LIVEWIRE_MAX_MOUNTS", "20").create()
}

fn call(method: &str, params: Value) -> Value {
    json!([{ "path": "", "method": method, "params": params }])
}

fn status(response: &TestResponse) -> u16 {
    response.status().as_u16()
}

// ---------------------------------------------------------------------------------------------
// Persistent middleware.

/// A role check with a per-route setting, as `RequireRole::new("admin")` would be.
#[derive(Debug, Clone, Copy)]
struct RequireRole(&'static str);

impl Middleware for RequireRole {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let role = request
            .session()
            .ok()
            .and_then(|session| session.get::<String>("role"));
        if role.as_deref() != Some(self.0) && role.as_deref() != Some("admin") {
            return Err(laravel::abort(403));
        }
        Ok(next.run(request).await)
    }
}

#[derive(Debug, Clone, Copy)]
struct AdminOnly2;

impl Middleware for AdminOnly2 {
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

/// Sets the session's role, or forgets it with `none`; the session (and its CSRF token) stays.
async fn set_role(Params(role): Params<String>, request: Request) -> laravel::Result<&'static str> {
    let session = request.session()?;
    if role == "none" {
        session.forget("role");
    } else {
        session.put("role", role);
    }
    Ok("role set")
}

static PURGES: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct RolePanel {
    pub purges: u32,
}

#[component(name = "r2.role-panel")]
impl RolePanel {
    /// What depends on the route's own settings, here the role its middleware asks for, is
    /// checked again with every update.
    fn authorize(&self, request: &Request) -> laravel::Result<bool> {
        let role = request.session()?.get::<String>("role");
        Ok(role.as_deref() == Some("admin"))
    }

    #[action]
    fn purge(&mut self) {
        PURGES.fetch_add(1, Ordering::SeqCst);
        self.purges += 1;
    }
}

#[derive(Debug, Default, Component)]
pub struct Grouped {
    pub purges: u32,
}

#[component(name = "r2.grouped")]
impl Grouped {
    #[action]
    fn purge(&mut self) {
        PURGES.fetch_add(1, Ordering::SeqCst);
        self.purges += 1;
    }
}

#[derive(Debug, Default, Component)]
pub struct ViewWidget {
    pub purges: u32,
}

#[component(name = "r2.view-widget")]
impl ViewWidget {
    #[action]
    fn purge(&mut self) {
        PURGES.fetch_add(1, Ordering::SeqCst);
        self.purges += 1;
    }
}

/// Logs in with `role`, loads `page`, then changes the session's role to `then`, and posts the
/// component's old snapshot with a `purge` call. Returns the response, how many purges ran and
/// the snapshot.
async fn purge_after_role_change(
    app: &Application,
    role: &str,
    page: &str,
    then: &str,
) -> (u16, usize, String) {
    let login = app.get(format!("/r2/role/{role}")).await;
    let page = app.get(page).with_cookies_from(&login).await;
    page.assert_ok();
    let snapshot = snapshot_attribute(&page.text());
    let changed = app
        .get(format!("/r2/role/{then}"))
        .with_cookies_from(&page)
        .await;
    let before = PURGES.load(Ordering::SeqCst);
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&changed)
        .json(payload(&snapshot, json!({}), call("purge", json!([]))))
        .await;
    (
        status(&response),
        PURGES.load(Ordering::SeqCst) - before,
        snapshot,
    )
}

#[laravel::test(app = round2_app)]
async fn r2_persistent_middleware_runs_the_providers_copy_not_the_routes(app: Application) {
    // The admin page needs RequireRole("admin"), which can't be persistent, so its component
    // checks the role in `authorize`...
    let (status, ran, _) = purge_after_role_change(&app, "admin", "/r2/admin-page", "editor").await;
    assert!(
        status == 403 && ran == 0,
        "R2-PM1: an admin demoted to editor (same session) still ran the admin page's action: \
         status {status}, purges {ran}"
    );
}

#[test]
fn r2_persistent_middleware_with_settings_is_refused() {
    // The provider would run its own copy, RequireRole("editor"), for a route that has
    // RequireRole("admin"), so it takes no middleware that has fields...
    let refused = std::panic::catch_unwind(|| {
        LivewireServiceProvider::new().persistent_middleware(RequireRole("editor"))
    });
    let message = refused
        .err()
        .and_then(|panic| panic.downcast::<String>().ok())
        .expect("R2-PM1: a middleware with settings was accepted as persistent");
    assert!(
        message.contains("RequireRole") && message.contains("`authorize`"),
        "the refusal doesn't say what to do instead: {message}"
    );
    // ...and one without fields has only one way to be.
    let _ = LivewireServiceProvider::new().persistent_middleware(AdminOnly2);
}

#[laravel::test(app = round2_app)]
async fn ok_persistent_middleware_of_a_route_group_runs_again(app: Application) {
    let (status, ran, _) = purge_after_role_change(&app, "admin", "/r2/grouped", "none").await;
    assert!(
        status == 403 && ran == 0,
        "a route group's persistent middleware wasn't run again: status {status}, purges {ran}"
    );
}

#[laravel::test(app = round2_app)]
async fn ok_persistent_middleware_of_an_ordinary_view_runs_again(app: Application) {
    let (status, ran, snapshot) = purge_after_role_change(&app, "admin", "/r2/view", "none").await;
    let memo: Value = serde_json::from_str(&snapshot).unwrap();
    assert!(
        status == 403 && ran == 0,
        "a view route's persistent middleware wasn't run again: status {status}, purges {ran}, \
         memo.route {}",
        memo["memo"]["route"]
    );
}

/// Lets every request through to the page, and turns the page's answer into a `403` for
/// anyone but an admin: the page's own handler has run by then.
#[derive(Debug, Clone, Copy)]
struct RefusesAfterwards;

impl Middleware for RefusesAfterwards {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let role = request
            .session()
            .ok()
            .and_then(|session| session.get::<String>("role"));
        let response = next.run(request).await;
        if role.as_deref() == Some("admin") {
            Ok(response)
        } else {
            Ok(response.with_status(403))
        }
    }
}

#[derive(Debug, Default, Component)]
pub struct Afterwards {
    pub purges: u32,
}

#[component(name = "r2.afterwards")]
impl Afterwards {
    #[action]
    fn purge(&mut self) {
        PURGES.fetch_add(1, Ordering::SeqCst);
        self.purges += 1;
    }
}

#[laravel::test(app = round2_app)]
async fn r2_persistent_middleware_that_refuses_on_the_way_back_isnt_passed(app: Application) {
    let (status, ran, _) = purge_after_role_change(&app, "admin", "/r2/afterwards", "none").await;
    assert!(
        status == 403 && ran == 0,
        "a middleware that let the probe through and then answered 403 counted as passed: \
         status {status}, purges {ran}"
    );
}

// ---------------------------------------------------------------------------------------------
// F2 residual: a raw model inside a type the derive can't see into.

#[model]
#[derive(Deserialize)]
pub struct Secret {
    pub id: i64,
    pub owner: String,
    pub token: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
pub struct SecretForm {
    pub secret: Option<ModelKey<Secret>>,
    pub note: String,
}

/// The shape the derive refused in round 1, behind an alias: with `Secret` itself it doesn't
/// compile either now.
pub type Pinned = Option<Vec<ModelKey<Secret>>>;

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
pub enum Slot {
    #[default]
    Empty,
    One(ModelKey<Secret>),
}

#[derive(Debug, Default, Component)]
pub struct SecretHolder {
    pub form: SecretForm,
    pub pinned: Pinned,
    pub slot: Slot,
}

#[component(name = "r2.secret-holder")]
impl SecretHolder {
    fn mount(&mut self, secret: Secret) {
        self.form.secret = Some(ModelKey::new(&secret));
        self.pinned = Some(vec![ModelKey::new(&secret)]);
        self.slot = Slot::One(ModelKey::new(&secret));
    }

    /// The record a save action would write: the one the form holds, read again.
    #[action]
    async fn editing(&mut self) -> laravel::Result<Value> {
        let Some(secret) = &mut self.form.secret else {
            return Ok(Value::Null);
        };
        Ok(json!(secret.load().await?))
    }
}

#[laravel::test(app = round2_app)]
async fn r2_a_raw_model_inside_a_user_type_or_alias_still_travels_whole(
    app: Application,
) -> laravel::Result<()> {
    let mine = create!(Secret {
        owner: "me",
        token: "my-api-token"
    })
    .await?;
    let theirs = create!(Secret {
        owner: "them",
        token: "their-api-token"
    })
    .await?;
    let mut holder = Livewire::test::<SecretHolder>(&app)
        .with("secret", mine.id)
        .await;
    holder.assert_ok();
    let snapshot: Value = serde_json::from_str(holder.snapshot().unwrap()).unwrap();
    let in_form = snapshot["data"]["form"]
        .to_string()
        .contains("my-api-token");
    let in_alias = snapshot["data"]["pinned"]
        .to_string()
        .contains("my-api-token");
    let in_enum = snapshot["data"]["slot"]
        .to_string()
        .contains("my-api-token");
    holder.set("form.secret.id", theirs.id).await;
    let rewritten = status(holder.response().unwrap());
    holder.set("form.secret.token", "forged").await;
    let forged = status(holder.response().unwrap());
    holder.set("pinned.0.key", theirs.id.to_string()).await;
    let in_the_alias = status(holder.response().unwrap());
    holder.set("slot.One.key", theirs.id.to_string()).await;
    let in_the_enum = status(holder.response().unwrap());
    holder.call("editing", ()).await;
    let returned = holder.effects()["returns"][0].clone();
    assert!(
        !in_form
            && !in_alias
            && !in_enum
            && rewritten == 419
            && forged == 419
            && in_the_alias == 419
            && in_the_enum == 419
            && returned["id"] == json!(mine.id)
            && returned["token"] == json!("my-api-token"),
        "R2-F2: a model inside a struct, a type alias of Option<Vec<..>> or an enum travels \
         whole or is writable: secret in form={in_form}, alias={in_alias}, enum={in_enum}; \
         setting form.secret.id={} answered {rewritten}, form.secret.token {forged}, the \
         alias's key {in_the_alias}, the enum's {in_the_enum}; the action sees {returned}",
        theirs.id
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// ModelKey forged from two path updates: values are checked for the marker key, paths aren't.

#[derive(Debug, Clone, Serialize, Deserialize, Wireable)]
#[serde(untagged)]
pub enum Attachment {
    Kept(ModelKey<Note>),
    Other(Value),
}

impl Default for Attachment {
    fn default() -> Self {
        Self::Other(Value::Null)
    }
}

#[derive(Debug, Default, Component)]
pub struct Attacher {
    pub attachment: Attachment,
}

#[component(name = "r2.attacher")]
impl Attacher {
    #[action]
    async fn open(&mut self) -> laravel::Result<Value> {
        match &mut self.attachment {
            Attachment::Kept(key) => {
                let note = key.load().await?;
                Ok(json!({ "id": note.id, "secret": note.secret }))
            }
            Attachment::Other(value) => Ok(value.clone()),
        }
    }
}

#[laravel::test(app = round2_app)]
async fn r2_a_model_key_can_be_assembled_from_two_paths(app: Application) -> laravel::Result<()> {
    let theirs = create!(Note {
        title: "Theirs",
        secret: "their-secret"
    })
    .await?;
    let mut attacher = Livewire::test::<Attacher>(&app).await;
    attacher.set("attachment.key", theirs.id.to_string()).await;
    let first = status(attacher.response().unwrap());
    attacher.set("attachment.\u{0}livewire:model", "note").await;
    let second = status(attacher.response().unwrap());
    attacher.call("open", ()).await;
    let opened = attacher.effects().get("returns").cloned();
    let raw: Value = serde_json::from_str(attacher.snapshot().unwrap()).unwrap();
    assert!(
        !opened
            .as_ref()
            .is_some_and(|returns| returns.to_string().contains("their-secret")),
        "R2-MK: a ModelKey was assembled from `attachment.key` ({first}) then \
         `attachment.\\u0000livewire:model` ({second}); the server signed it as \
         {} and `load()` read note {}: {opened:?}",
        raw["data"]["attachment"],
        theirs.id
    );
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
pub struct KeyForm {
    pub note: Option<ModelKey<Note>>,
    pub body: String,
}

#[derive(Debug, Default, Component)]
pub struct KeyedForm {
    pub form: KeyForm,
}

#[component(name = "r2.keyed-form")]
impl KeyedForm {
    #[action]
    fn editing(&self) -> Value {
        json!(self.form.note.as_ref().map(|note| note.key().to_owned()))
    }
}

#[laravel::test(app = round2_app)]
async fn ok_a_model_key_in_an_option_cant_be_assembled(app: Application) -> laravel::Result<()> {
    // The common shape, Option<ModelKey<T>> in a form, refuses each half on its own...
    let theirs = create!(Note {
        title: "Theirs",
        secret: "their-secret"
    })
    .await?;
    let mut form = Livewire::test::<KeyedForm>(&app).await;
    form.assert_ok();
    form.set("form.note.key", theirs.id.to_string()).await;
    let first = status(form.response().unwrap());
    form.set("form.note.\u{0}livewire:model", "note").await;
    let second = status(form.response().unwrap());
    form.call("editing", ()).await.assert_ok();
    assert_eq!(
        form.effects()["returns"][0],
        Value::Null,
        "statuses {first} then {second}"
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Child mount digests: a child the parent stops rendering loses its digest.

static MOUNTED_WITH: Mutex<Vec<i64>> = Mutex::new(Vec::new());

#[derive(Debug, Default, Component)]
pub struct Picker {
    pub show: bool,
    pub selected: i64,
}

#[component(name = "r2.picker")]
impl Picker {
    fn mount(&mut self) {
        self.show = true;
        self.selected = 1;
    }
}

#[derive(Debug, Default, Component)]
pub struct Mounter {
    #[locked]
    pub note_id: i64,
}

#[component(name = "r2.mounter")]
impl Mounter {
    fn mount(&mut self, note: i64) {
        MOUNTED_WITH.lock().unwrap().push(note);
        self.note_id = note;
    }

    fn authorize(&self, _attempt: &Attempt) -> bool {
        self.note_id == 1
    }
}

// The review's R2-MD. A child that its parent stopped rendering mounts afresh when the parent
// renders it again, with what the parent's state gives it then, as in PHP: remembering the
// parameters of hidden children instead broke panels under a fixed key that a parent hides,
// points at another record and shows again. So `mount` can run with a parameter the browser
// chose; what stands between it and the child is the child's own `authorize`, which the README
// says, and which this test holds the crate to.
#[laravel::test(app = round2_app)]
async fn a_child_shown_again_mounts_afresh_and_its_authorize_still_decides(app: Application) {
    let mut picker = Livewire::test::<Picker>(&app).await;
    picker.assert_ok();
    // Hide the child, then show it again as it was: it mounts again, and is allowed.
    picker.set("show", false).await.assert_ok();
    picker.set("show", true).await.assert_ok();
    assert_eq!(*MOUNTED_WITH.lock().unwrap(), [1, 1]);

    // Hide it, point the parent at a note the visitor may not see, and show it: the child's
    // `mount` runs with it, and its `authorize` refuses the request before anything renders.
    picker.set("show", false).await.assert_ok();
    let mut updates = serde_json::Map::new();
    updates.insert("selected".to_owned(), json!(777));
    updates.insert("show".to_owned(), json!(true));
    picker.update(updates, Vec::new()).await;
    assert_eq!(*MOUNTED_WITH.lock().unwrap(), [1, 1, 777]);
    assert_eq!(picker.response().unwrap().status(), 403);
}

// ---------------------------------------------------------------------------------------------
// Validation shortcut: a custom rule that reads another field, through `Field::input`.

struct DiffersFromUsername;

static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

impl ValidationRule for DiffersFromUsername {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let username = field.get("username").and_then(InputValue::as_str);
        let value = field.value.and_then(InputValue::as_str);
        SEEN.lock().unwrap().push(format!(
            "value={value:?} username={username:?} input_keys={:?}",
            field.input.keys().collect::<Vec<_>>()
        ));
        if value.is_some() && value == username {
            return Err(field.reject("The :attribute must differ from the username."));
        }
        Ok(())
    }
}

static SAVED_ONLY: AtomicUsize = AtomicUsize::new(0);
static SAVED_ALL: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct Credentials {
    #[validate(required)]
    pub username: String,
    #[validate(DiffersFromUsername)]
    pub password: String,
}

#[component(name = "r2.credentials")]
impl Credentials {
    #[action]
    async fn save_only(&mut self) -> laravel::Result<()> {
        self.validate_only("password").await?;
        SAVED_ONLY.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    #[action]
    async fn save_all(&mut self) -> laravel::Result<()> {
        self.validate().await?;
        SAVED_ALL.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[laravel::test(app = round2_app)]
async fn r2_validate_only_hides_other_fields_from_custom_rules(app: Application) {
    let mut credentials = Livewire::test::<Credentials>(&app).await;
    credentials.set("username", "bob").await.assert_ok();
    credentials.set("password", "bob").await.assert_ok();
    let live_errors = credentials.errors().has("password");
    let (only, all) = (
        SAVED_ONLY.load(Ordering::SeqCst),
        SAVED_ALL.load(Ordering::SeqCst),
    );
    credentials.call("save_all", ()).await.assert_ok();
    credentials.call("save_only", ()).await.assert_ok();
    let (only, all) = (
        SAVED_ONLY.load(Ordering::SeqCst) - only,
        SAVED_ALL.load(Ordering::SeqCst) - all,
    );
    eprintln!("R2-V seen by the rule: {:?}", SEEN.lock().unwrap());
    assert!(
        only == 0 && all == 0 && live_errors,
        "R2-V: with password == username, validate() saved {all} time(s), validate_only(\"password\") \
         saved {only} time(s); the live check after the update flagged it = {live_errors}"
    );
}

/// A rule reads a property that has no rules of its own: `confirmed` reads
/// `password_confirmation`.
#[derive(Debug, Default, Component)]
pub struct NewPassword {
    #[validate(required, confirmed)]
    pub password: String,
    pub password_confirmation: String,
}

#[component(name = "r2.new-password")]
impl NewPassword {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await
    }
}

#[laravel::test(app = round2_app)]
async fn r2_rules_see_properties_without_rules(app: Application) {
    let mut form = Livewire::test::<NewPassword>(&app).await;
    form.set("password_confirmation", "another")
        .await
        .assert_ok();
    form.set("password", "correct horse").await.assert_ok();
    form.assert_has_errors(&["password"]);
    form.call("save", ()).await.assert_has_errors(&["password"]);

    form.set("password_confirmation", "correct horse")
        .await
        .assert_ok();
    form.call("save", ()).await.assert_has_no_errors(&[]);
    form.set("password", "correct horse")
        .await
        .assert_has_no_errors(&[]);
}

// ---------------------------------------------------------------------------------------------
// F6 residual: the cap is per argument; a request carries 50 calls for each of 50 components.

#[laravel::test(app = round2_app)]
async fn r2_model_lookups_have_no_per_request_budget(app: Application) {
    let first = app.get("/r2/gallery").await;
    first.assert_ok();
    let mut components = Vec::new();
    let mut cookies = first;
    for _ in 0..10 {
        let page = app.get("/r2/gallery").with_cookies_from(&cookies).await;
        page.assert_ok();
        let keys: Vec<i64> = (1..=100).collect();
        let calls: Vec<Value> = (0..50)
            .map(|_| json!({ "path": "", "method": "pick", "params": [keys] }))
            .collect();
        components.push(json!({
            "snapshot": snapshot_attribute(&page.text()),
            "updates": {},
            "calls": calls,
        }));
        cookies = page;
    }
    let body = json!({ "_token": "", "components": components });
    let size = body.to_string().len();
    let started = Instant::now();
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&cookies)
        .json(body)
        .await;
    let elapsed = started.elapsed();
    eprintln!(
        "R2-F6: 10 components x 50 calls x 100 keys ({size} bytes): {} in {elapsed:?}",
        response.status()
    );
    assert!(
        matches!(status(&response), 400 | 413),
        "R2-F6: one {size}-byte request made 50,000 model lookups ({elapsed:?}, status {}); \
         50 components would make 250,000",
        response.status()
    );
}

// ---------------------------------------------------------------------------------------------
// Redirect filter: what passes and what doesn't.

#[derive(Debug, Default, Component)]
pub struct Bouncer2 {}

#[component(name = "r2.bouncer")]
impl Bouncer2 {
    #[action]
    fn back(&mut self, to: String) {
        self.redirect(to);
    }
}

#[laravel::test(app = round2_app)]
async fn ok_redirects_with_a_script_scheme_are_refused(app: Application) {
    let mut refused = Vec::new();
    let mut passed = Vec::new();
    for url in [
        "javascript:alert(1)",
        "JaVaScRiPt:alert(1)",
        " javascript:alert(1)",
        "\u{0}javascript:alert(1)",
        "\u{1f}javascript:alert(1)",
        "\t\njava\tscr\nipt:alert(1)",
        "javascript\t:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "vbscript:msgbox(1)",
        "blob:https://example.com/x",
        "\u{a0}javascript:alert(1)",
        "\u{feff}javascript:alert(1)",
        "\u{2028}javascript:alert(1)",
        "javascript%3Aalert(1)",
        "%6Aavascript:alert(1)",
        "jav&#x61;script:alert(1)",
        "javascript\u{0}:alert(1)",
        "//evil.example/path",
        "/\\evil.example/path",
        "\\\\evil.example",
        "https://evil.example",
        "http:javascript:alert(1)",
    ] {
        let mut bouncer = Livewire::test::<Bouncer2>(&app).await;
        bouncer.call("back", url).await;
        let code = status(bouncer.response().unwrap());
        if code == 400 {
            refused.push(url);
        } else {
            passed.push((url, bouncer.effects().get("redirect").cloned()));
        }
    }
    eprintln!("refused: {refused:?}");
    eprintln!("passed: {passed:?}");
    for (url, _) in &passed {
        let lower = url.to_ascii_lowercase();
        let cleaned: String = lower
            .chars()
            .filter(|character| !matches!(character, '\t' | '\n' | '\r'))
            .collect();
        let cleaned = cleaned.trim_matches(|character: char| character <= ' ');
        assert!(
            !cleaned.starts_with("javascript:")
                && !cleaned.starts_with("data:")
                && !cleaned.starts_with("vbscript:"),
            "{url:?} passed the redirect filter"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// A request mounts a limited number of components, however wide the page's templates fan out.

#[derive(Debug, Default, Component)]
pub struct Fanout {
    pub count: u32,
}

#[component(name = "r2.fanout")]
impl Fanout {}

#[derive(Debug, Default, Component)]
pub struct Leaf {}

#[component(name = "r2.leaf")]
impl Leaf {}

#[laravel::test(app = small_app)]
async fn r2_a_request_mounts_a_limited_number_of_components(app: Application) {
    // One component and its 19 children are 20 mounts...
    let mut fanout = Livewire::test::<Fanout>(&app).with("count", 19).await;
    fanout.assert_ok();
    // ...and the page can't ask for hundreds more in one request: the 19 stay, 481 would mount.
    fanout.set("count", 500).await;
    assert_eq!(status(fanout.response().unwrap()), 500);
    // Neither can a first render.
    Livewire::test::<Fanout>(&app)
        .with("count", 20)
        .await
        .assert_status(500);
}

// ---------------------------------------------------------------------------------------------
// The request's memory of models: read once, until a component's own code runs.

static FINDS: AtomicUsize = AtomicUsize::new(0);

/// A model that counts how often it is read.
#[derive(Debug, Clone, Serialize)]
pub struct Counted {
    pub id: i64,
}

impl RouteModel for Counted {
    const PARAMETER: &'static str = "counted";

    type Key = i64;

    async fn find(key: i64) -> laravel::Result<Option<Self>> {
        FINDS.fetch_add(1, Ordering::SeqCst);
        Ok((key < 1000).then_some(Self { id: key }))
    }
}

impl RouteParam for Counted {
    fn to_route_param(&self) -> String {
        self.id.to_string()
    }
}

#[derive(Debug, Default, Component)]
pub struct Reader {
    pub first: Option<Counted>,
    pub again: Vec<Counted>,
    pub touched: u32,
}

#[component(name = "r2.reader")]
impl Reader {
    #[action]
    fn touch(&mut self, counted: Counted) -> i64 {
        self.touched += 1;
        counted.id
    }
}

#[laravel::test(app = round2_app)]
async fn r2_a_request_reads_a_model_once_until_component_code_runs(app: Application) {
    let mut reader = Livewire::test::<Reader>(&app)
        .with("first", 7)
        .with("again", json!([7, 7, 8]))
        .await;
    reader.assert_ok();

    // Coming back from the snapshot, `first` and `again` name 7 three times and 8 once...
    let before = FINDS.load(Ordering::SeqCst);
    reader.refresh().await.assert_ok();
    assert_eq!(
        FINDS.load(Ordering::SeqCst) - before,
        2,
        "7 and 8, each once"
    );

    // ...and an argument that names 7 again is answered from memory, until the action has run:
    // it may have changed the record, so the next call reads it again.
    let before = FINDS.load(Ordering::SeqCst);
    reader
        .update(
            serde_json::Map::new(),
            vec![
                ("touch".to_owned(), vec![json!(7)]),
                ("touch".to_owned(), vec![json!(7)]),
            ],
        )
        .await
        .assert_ok();
    assert_eq!(
        FINDS.load(Ordering::SeqCst) - before,
        3,
        "7 and 8 for the properties, nothing for the first call, 7 again for the second"
    );
    assert_eq!(reader.effects()["returns"], json!([7, 7]));
}

/// An application whose update requests read at most three models.
fn frugal_app() -> Application {
    configure()
        .with_env("LIVEWIRE_MAX_MODEL_LOOKUPS", "3")
        .create()
}

#[laravel::test(app = frugal_app)]
async fn r2_the_lookup_budget_counts_properties_and_arguments(app: Application) {
    // A page's own render isn't an update, and reads what its templates ask for...
    let mut reader = Livewire::test::<Reader>(&app)
        .with("first", 7)
        .with("again", json!([7, 8, 9, 10]))
        .await;
    reader.assert_ok();
    // ...but an update that brings back five models is over a budget of three.
    reader.refresh().await.assert_status(413);

    // Three are within it, whether the database or the request's memory answers...
    let mut reader = Livewire::test::<Reader>(&app)
        .with("first", 7)
        .with("again", json!([7, 8]))
        .await;
    reader.refresh().await.assert_ok();
    // ...and an argument is one more.
    reader.call("touch", 7).await.assert_status(413);
}

// ---------------------------------------------------------------------------------------------
// A property's rules run once in a request, however many of its paths the request changes.

static RULE_RUNS: AtomicUsize = AtomicUsize::new(0);

struct Counts;

impl ValidationRule for Counts {
    async fn validate(&self, _field: &Field<'_>) -> Result<(), RuleError> {
        RULE_RUNS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[derive(
    Debug, Clone, Default, Serialize, Deserialize, laravel::validation::Validate, Wireable,
)]
pub struct SignUp {
    #[validate(required, Counts)]
    pub name: String,
    #[validate(required, Counts)]
    pub email: String,
    pub newsletter: bool,
}

#[derive(Debug, Default, Component)]
pub struct SignUpForm {
    #[validate]
    pub form: SignUp,
}

#[component(name = "r2.sign-up-form")]
impl SignUpForm {}

#[laravel::test(app = round2_app)]
async fn r2_a_propertys_rules_run_once_for_all_its_changes(app: Application) {
    let mut form = Livewire::test::<SignUpForm>(&app).await;
    form.assert_ok();
    let before = RULE_RUNS.load(Ordering::SeqCst);
    let mut updates = serde_json::Map::new();
    updates.insert("form.name".to_owned(), json!("Taylor"));
    updates.insert("form.email".to_owned(), json!(""));
    updates.insert("form.newsletter".to_owned(), json!(true));
    form.update(updates, Vec::new()).await.assert_ok();
    assert_eq!(
        RULE_RUNS.load(Ordering::SeqCst) - before,
        1,
        "the name's rule once, and the empty email's not at all, for three changes of `form`"
    );
    // Each changed field has its own messages, as if it had been checked alone.
    form.assert_has_errors(&["form.email"])
        .assert_has_no_errors(&["form.name", "form.newsletter"]);
}
