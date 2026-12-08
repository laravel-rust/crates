//! What 0.2 adds: names for the browser, pages set up by a handler, persistent middleware from
//! another provider, the current component, children placed by Rust, `#[url]` properties,
//! downloads, effects of one's own and pagination. Each part has its hostile requests.

#![allow(
    dead_code,
    missing_docs,
    clippy::unused_self,
    clippy::needless_pass_by_value,
    clippy::unused_async
)]

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::Application;
use laravel::container::Registrar;
use laravel::foundation::{ApplicationBuilder, ServiceProvider};
use laravel::http::{Middleware, Next, Request, Response};
use laravel::model::create;
use laravel::pagination::Paginator;
use laravel::routing::Params;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Download, Livewire, LivewireServiceProvider, ModelKey, Page, Paginators};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::review::{Note, NoteForm, Project};
use crate::{payload, snapshot_attribute};

fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "sqlite://{}/livewire-phase2-{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

fn base() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env(
            "APP_KEY",
            "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=",
        )
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
}

fn configure() -> ApplicationBuilder {
    base()
        .with_providers(|providers| {
            // The panel's provider comes first: the order doesn't matter.
            providers.add(PanelProvider);
            providers.add(LivewireServiceProvider::new());
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/p2/role/{role}", set_role);
                route.get("/p2/admin/posts", posts_page);
                route.get("/p2/admin/{resource}/list", listed_page);
                route.get("/p2/typo", typo_page);
                route.get("/p2/panel", panel_page).middleware(PanelAccess);
                route.get("/p2/current", current_in_a_handler);
                route.get("/p2/fragment", fragment_page);
                route.get("/p2/sidebar", sidebar_page);
                route.get("/p2/dashboard", laravel_livewire::page::<Dashboard>);
                route.get("/p2/catalog", laravel_livewire::page::<Catalog>);
            });
        })
}

fn phase2_app() -> Application {
    configure().create()
}

fn call(method: &str, params: Value) -> Value {
    json!([{ "path": "", "method": method, "params": params }])
}

fn status(response: &TestResponse) -> u16 {
    response.status().as_u16()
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

// ---------------------------------------------------------------------------------------------
// 1. Names for the browser.

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
#[serde(rename_all = "camelCase")]
pub struct FormData {
    pub first_name: String,
}

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct TableState {
    #[validate(required, min_length(2))]
    pub table_search: String,
    #[locked]
    pub is_table_loaded: bool,
    #[livewire(name = "data")]
    pub form_data: FormData,
    pub selected_table_records: Vec<String>,
    pub per_page: u32,
    pub changes: u32,
}

#[component(name = "p2.table-state", rename_all = "camelCase")]
impl TableState {
    /// A check written with the browser's names, and one written with Rust's.
    fn authorize(&self, attempt: &Attempt) -> bool {
        let by_wire_names =
            attempt.calls_action("refreshTable") && attempt.updates_property("perPage");
        let by_rust_names =
            attempt.calls_action("force_a_render") && attempt.updates_property("form_data");
        !(by_wire_names || by_rust_names)
    }

    /// Rust code names properties and computed properties as Rust does, or as the browser does.
    #[action]
    async fn tidy(&mut self, how: String) -> laravel::Result<usize> {
        match how.as_str() {
            "reset" => self.reset(&["table_search", "perPage"]),
            "reset-except" => self.reset_except(&["table_search", "data", "changes"]),
            "fill" => {
                self.fill(json!({ "per_page": 50, "tableSearch": "filled" }))
                    .await?;
            }
            "validate" => self.validate_only("table_search").await?,
            "add-error" => {
                self.add_error("table_search", "Added by its Rust name.");
                self.add_error("data.firstName", "Added by its wire name.");
                self.add_error("form_data.first_name", "The rest of a path is the page's.");
            }
            "reset-error" => self.reset_error("table_search"),
            "invalid" => {
                laravel::validation::invalid!(per_page => "Returned by its Rust name.");
            }
            "computed" => {
                let before = self.total_rows();
                self.selected_table_records.push("x".to_owned());
                self.forget_computed("total_rows");
                return Ok(self.total_rows() - before);
            }
            _ => {}
        }
        Ok(0)
    }

    fn updated_table_search(&mut self) {
        self.changes += 1;
    }

    #[action]
    fn mount_action(&mut self, action_name: String) -> String {
        self.is_table_loaded = true;
        format!("mounted {action_name}")
    }

    #[action(name = "forceRender")]
    fn force_a_render(&mut self) {}

    #[on("record-saved")]
    fn refresh_table(&mut self, record_key: String) {
        self.selected_table_records.push(record_key);
    }

    #[computed]
    fn total_rows(&self) -> usize {
        self.selected_table_records.len()
    }
}

#[laravel::test(app = phase2_app)]
async fn the_browser_knows_properties_and_methods_by_their_wire_names(app: Application) {
    let mut table = Livewire::test::<TableState>(&app)
        .with("tableSearch", "start")
        .await;
    table.assert_ok().assert_set("tableSearch", "start");
    let snapshot: Value = serde_json::from_str(table.snapshot().unwrap()).unwrap();
    let mut names: Vec<&str> = snapshot["data"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "changes",
            "data",
            "isTableLoaded",
            "perPage",
            "selectedTableRecords",
            "tableSearch"
        ]
    );
    // A type of one's own spells its fields as its serde attributes say.
    table.set("data.firstName", "Taylor").await.assert_ok();
    table.assert_set("data.firstName", "Taylor");

    // Updates, hooks named after the field, and templates...
    table.set("tableSearch", "shoes").await.assert_ok();
    table.assert_set("changes", 1).assert_see("shoes|rows:0");

    // ...actions, by `rename_all` or by their own name, with what they return...
    table.call("mountAction", "edit").await.assert_ok();
    table
        .assert_returned("mounted edit")
        .assert_set("isTableLoaded", true);
    table.call("forceRender", ()).await.assert_ok();

    // ...and events, whose parameters are spelled the same way.
    table
        .dispatch("record-saved", json!({ "recordKey": "7" }))
        .await
        .assert_ok();
    table
        .assert_set("selectedTableRecords", json!(["7"]))
        .assert_see("rows:1");
}

#[laravel::test(app = phase2_app)]
async fn messages_and_error_keys_speak_the_wire_name(app: Application) {
    let mut table = Livewire::test::<TableState>(&app).await;
    table.set("tableSearch", "a").await.assert_ok();
    table.assert_has_errors(&["tableSearch"]);
    let message = table
        .errors()
        .first("tableSearch")
        .unwrap_or_default()
        .to_owned();
    assert!(
        message.contains("table search") && !message.contains("tableSearch"),
        "{message}"
    );
    table.assert_see(&message);

    table.set("perPage", "many").await.assert_ok();
    table.assert_has_error_message("perPage", "The per page field must be an integer.");
    table
        .set("perPage", 25)
        .await
        .assert_has_no_errors(&["perPage"]);
}

#[laravel::test(app = phase2_app)]
async fn the_rust_names_dont_reach_anything(app: Application) {
    let mut table = Livewire::test::<TableState>(&app).await;
    // The field's and the method's own names are not names the browser can use...
    for (path, expected) in [
        ("table_search", 404),
        ("form_data", 404),
        ("is_table_loaded", 404),
    ] {
        table.set(path, "x").await;
        assert_eq!(status(table.response().unwrap()), expected, "{path}");
    }
    for method in [
        "mount_action",
        "force_a_render",
        "refresh_table",
        "refreshTable",
        "total_rows",
        "totalRows",
    ] {
        table.call(method, json!(["x"])).await;
        assert_eq!(status(table.response().unwrap()), 404, "{method}");
    }
    // ...and what is locked stays locked under its wire name.
    table.set("isTableLoaded", true).await.assert_status(419);
    // `authorize` hears the wire names: the listener's, and the property's.
    table
        .update(
            [("perPage".to_owned(), json!(5))].into_iter().collect(),
            vec![(
                "__dispatch".to_owned(),
                vec![json!("record-saved"), json!({ "recordKey": "1" })],
            )],
        )
        .await
        .assert_status(403);
    table
        .update(
            [("per_page".to_owned(), json!(5))].into_iter().collect(),
            Vec::new(),
        )
        .await
        .assert_status(404);
    // A check that `authorize` wrote with Rust's names holds as well.
    table
        .update(
            [("data.firstName".to_owned(), json!("x"))]
                .into_iter()
                .collect(),
            vec![("forceRender".to_owned(), Vec::new())],
        )
        .await
        .assert_status(403);
    table.set("data.firstName", "x").await.assert_ok();
    table.call("forceRender", ()).await.assert_ok();
}

#[laravel::test(app = phase2_app)]
async fn rust_code_names_things_as_rust_or_as_the_browser_does(app: Application) {
    let mut table = Livewire::test::<TableState>(&app)
        .with("tableSearch", "start")
        .with("perPage", 25)
        .await;

    table.call("tidy", "reset").await.assert_ok();
    table.assert_set("tableSearch", "").assert_set("perPage", 0);

    table.call("tidy", "fill").await.assert_ok();
    table
        .assert_set("tableSearch", "filled")
        .assert_set("perPage", 50);

    table.set("data.firstName", "Taylor").await.assert_ok();
    table.call("tidy", "reset-except").await.assert_ok();
    table
        .assert_set("tableSearch", "filled")
        .assert_set("data.firstName", "Taylor")
        .assert_set("perPage", 0);

    // The error bag's keys are the browser's names, whichever name the code gave.
    table.set("tableSearch", "").await;
    table.call("tidy", "validate").await.assert_ok();
    table.assert_has_errors(&["tableSearch"]);
    table
        .call("tidy", "reset-error")
        .await
        .assert_has_no_errors(&[]);
    table.call("tidy", "add-error").await.assert_ok();
    table
        .assert_has_error_message("tableSearch", "Added by its Rust name.")
        .assert_has_error_message("data.firstName", "Added by its wire name.")
        .assert_has_error_message("data.first_name", "The rest of a path is the page's.")
        .assert_see("Added by its Rust name.");
    table.call("tidy", "invalid").await.assert_ok();
    table.assert_has_error_message("perPage", "Returned by its Rust name.");

    table.call("tidy", "computed").await.assert_returned(1);
}

/// A component whose model property has another name for the browser.
#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct RenamedProject {
    pub shown_project: Option<Project>,
    #[locked]
    pub owner_note: String,
}

#[component(name = "p2.renamed-project")]
impl RenamedProject {}

async fn project_page(request: Request) -> laravel::Result<Response> {
    Page::<RenamedProject>::new()
        .param("owner_note", "from the handler")
        .render(request)
        .await
}

fn with_projects() -> Application {
    base()
        .with_migrations(crate::round2::migrations())
        .with_providers(|providers| {
            providers.add(LivewireServiceProvider::new());
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get(
                    "/p2/projects/{shown_project:name}",
                    laravel_livewire::page::<RenamedProject>,
                );
                route.get(
                    "/p2/by-id/{shownProject}",
                    laravel_livewire::page::<RenamedProject>,
                );
                route.get("/p2/noted/{shown_project}/{owner_note}", project_page);
                route.get("/p2/table/{per_page}", laravel_livewire::page::<TableState>);
                route.get(
                    "/p2/table-of/{perPage}",
                    laravel_livewire::page::<TableState>,
                );
                route.view("/p2/embedded-project", "p2-embedded-project");
            });
        })
        .refresh_database()
        .create()
}

#[laravel::test(app = with_projects)]
async fn the_server_names_a_property_as_the_browser_or_as_rust_does(
    app: Application,
) -> laravel::Result<()> {
    create!(Project {
        team_id: 1,
        name: "Zeta",
        budget: 1
    })
    .await?;
    let apollo = create!(Project {
        team_id: 1,
        name: "Apollo",
        budget: 1200
    })
    .await?;
    let key = |page: &TestResponse| data_of(page)["shownProject"][1]["key"].clone();

    // A route names the property as Rust does, and keeps its own way to find the record...
    let page = app.get("/p2/projects/Apollo").await;
    page.assert_ok().assert_see("Apollo|");
    assert_eq!(key(&page), json!(apollo.id.to_string()));
    // ...or as the browser does, by the key.
    let page = app.get(format!("/p2/by-id/{}", apollo.id)).await;
    page.assert_ok().assert_see("Apollo|");
    app.get("/p2/projects/Nobody").await.assert_status(404);

    // A handler's parameter, a template's and a test's take either name too, and a route's
    // parameter of the other name doesn't replace what the handler gave.
    let page = app
        .get(format!("/p2/noted/{}/from-the-route", apollo.id))
        .await;
    page.assert_ok().assert_see("Apollo|from the handler");
    let page = app.get("/p2/embedded-project").await;
    page.assert_ok().assert_see("none|from a template");
    let project = Livewire::test::<RenamedProject>(&app)
        .with("shown_project", apollo.id)
        .with("ownerNote", "from a test")
        .await;
    project.assert_ok().assert_see("Apollo|from a test");

    // A route's parameter that doesn't fit its property is no page, under either name.
    for path in ["/p2/table", "/p2/table-of"] {
        let page = app.get(format!("{path}/25")).await;
        page.assert_ok().assert_see("per:25");
        app.get(format!("{path}/lots")).await.assert_status(404);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// 2 and 3. A page set up by its handler, behind persistent middleware of another provider.

#[derive(Debug, Clone, Copy)]
struct PanelAccess;

impl Middleware for PanelAccess {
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

/// A package's provider, which makes its middleware persistent while it registers.
struct PanelProvider;

impl ServiceProvider for PanelProvider {
    fn register(&self, app: &mut Registrar) {
        laravel_livewire::persistent_middleware(app, PanelAccess);
    }
}

/// How often `save_in_panel` ran. One test calls that action and reads this, and no other
/// does either, so tests that run beside it can't move the count.
static PANEL_SAVES: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct ResourcePage {
    #[url]
    #[locked]
    pub panel: String,
    #[locked]
    pub resource: String,
    #[url]
    pub search: String,
    pub hits: u32,
}

#[component(name = "p2.resource-page", title = "Resource")]
impl ResourcePage {
    fn mount(&mut self, resource: String) {
        self.resource = resource;
    }

    #[action]
    fn save(&mut self) {
        self.hits += 1;
    }

    #[action]
    fn save_in_panel(&mut self) {
        PANEL_SAVES.fetch_add(1, Ordering::SeqCst);
    }
}

async fn posts_page(request: Request) -> laravel::Result<Response> {
    Page::<ResourcePage>::new()
        .param("panel", "admin")
        .param("resource", "posts")
        .layout("p2-layout", data! { section => "Posts" })
        .render(request)
        .await
}

async fn listed_page(request: Request) -> laravel::Result<Response> {
    // The route has a `{resource}` of its own, which the handler overrules.
    Page::<ResourcePage>::new()
        .param("panel", "admin")
        .param("resource", "users")
        .layout(
            "p2-layout",
            data! { section => "Users", title => "From the layout" },
        )
        .render(request)
        .await
}

async fn typo_page(request: Request) -> laravel::Result<Response> {
    Page::<ResourcePage>::new()
        .param("resorce", "posts")
        .render(request)
        .await
}

async fn panel_page(request: Request) -> laravel::Result<Response> {
    Page::<ResourcePage>::new()
        .param("panel", "admin")
        .param("resource", "orders")
        .layout("p2-layout", data! { section => "Orders" })
        .render(request)
        .await
}

fn data_of(page: &TestResponse) -> Value {
    serde_json::from_str::<Value>(&snapshot_attribute(&page.text())).unwrap()["data"].clone()
}

#[laravel::test(app = phase2_app)]
async fn a_handler_sets_up_a_page_with_its_own_parameters_and_layout(app: Application) {
    let page = app.get("/p2/admin/posts").await;
    page.assert_ok()
        .assert_see_html("<title>Resource</title>")
        .assert_see_html("<body data-section=\"Posts\">")
        .assert_see("admin/posts//0");
    assert_eq!(data_of(&page)["resource"], "posts");

    // The component goes on from there as any page's does, without the handler...
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .json(payload(
            &snapshot_attribute(&page.text()),
            json!({ "search": "rust" }),
            call("save", json!([])),
        ))
        .await;
    response.assert_ok();
    let snapshot: Value = serde_json::from_str(
        response.json()["components"][0]["snapshot"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(snapshot["data"]["resource"], "posts");
    assert_eq!(snapshot["data"]["hits"], 1);
    assert_eq!(snapshot["memo"]["path"], "/p2/admin/posts");
}

#[laravel::test(app = phase2_app)]
async fn what_the_handler_gives_never_comes_from_the_browser(app: Application) {
    // Not from the query string, even for a `#[url]` property, and not from the route...
    let page = app
        .get("/p2/admin/evil/list?panel=evil&resource=evil&search=found&hits=9")
        .await;
    page.assert_ok();
    let data = data_of(&page);
    assert_eq!(data["panel"], "admin");
    assert_eq!(data["resource"], "users");
    assert_eq!(data["search"], "found");
    assert_eq!(data["hits"], 0);
    // ...and the component's title wins over the layout data's.
    page.assert_see_html("<title>Resource</title>");

    // Afterwards the two are locked, and the page's own state is what an update brings back.
    for (path, value) in [("panel", "evil"), ("resource", "evil")] {
        let response = app
            .post("/livewire/update")
            .with_cookies_from(&page)
            .json(payload(
                &snapshot_attribute(&page.text()),
                json!({ path: value }),
                json!([]),
            ))
            .await;
        assert_eq!(status(&response), 419, "{path}");
    }

    // A parameter that goes nowhere is an error, not a page without it.
    app.get("/p2/typo").await.assert_status(500);
}

#[laravel::test(app = phase2_app)]
async fn another_providers_persistent_middleware_runs_again_on_updates(app: Application) {
    let login = app.get("/p2/role/admin").await;
    let page = app.get("/p2/panel").with_cookies_from(&login).await;
    page.assert_ok();
    let snapshot = snapshot_attribute(&page.text());
    let update = |cookies: &TestResponse| {
        app.post("/livewire/update")
            .with_cookies_from(cookies)
            .json(payload(
                &snapshot,
                json!({}),
                call("save_in_panel", json!([])),
            ))
    };
    update(&page).await.assert_ok();
    assert_eq!(PANEL_SAVES.load(Ordering::SeqCst), 1);

    // The same session, no longer an admin: the page's middleware refuses the update, and the
    // action doesn't run.
    let demoted = app.get("/p2/role/none").with_cookies_from(&page).await;
    update(&demoted).await.assert_status(403);
    assert_eq!(PANEL_SAVES.load(Ordering::SeqCst), 1);
    app.get("/p2/panel")
        .with_cookies_from(&demoted)
        .await
        .assert_status(403);
}

#[derive(Debug, Clone, Copy)]
struct RequireRole(&'static str);

impl Middleware for RequireRole {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let _ = self.0;
        Ok(next.run(request).await)
    }
}

struct SettingsProvider;

impl ServiceProvider for SettingsProvider {
    fn register(&self, app: &mut Registrar) {
        laravel_livewire::persistent_middleware(app, RequireRole("editor"));
    }
}

fn panic_message(panic: Box<dyn std::any::Any + Send>) -> String {
    panic
        .downcast::<String>()
        .map(|message| *message)
        .or_else(|panic| {
            panic
                .downcast::<&str>()
                .map(|message| (*message).to_owned())
        })
        .unwrap_or_default()
}

#[test]
fn the_free_function_refuses_what_the_providers_method_refuses() {
    // A middleware with settings, from another provider...
    let refused = std::panic::catch_unwind(|| {
        base()
            .with_providers(|providers| {
                providers.add(LivewireServiceProvider::new());
                providers.add(SettingsProvider);
            })
            .create()
    });
    let Err(panic) = refused else {
        panic!("a middleware with settings was accepted");
    };
    let message = panic_message(panic);
    assert!(
        message.contains("RequireRole") && message.contains("`authorize`"),
        "{message}"
    );

    // ...and an application without Livewire's provider has nowhere to keep one.
    let refused = std::panic::catch_unwind(|| {
        base()
            .with_providers(|providers| {
                providers.add(PanelProvider);
            })
            .create()
    });
    let Err(panic) = refused else {
        panic!("registered without Livewire's provider");
    };
    let message = panic_message(panic);
    assert!(message.contains("LivewireServiceProvider"), "{message}");
}

// ---------------------------------------------------------------------------------------------
// 4. The current component, for code without `&self`.

/// A helper of the application, deep in what an action calls.
fn notify(message: &str) -> bool {
    match laravel_livewire::current() {
        Some(component) => {
            component.dispatch("notify").with("message", message);
            component.js("console.log('notified')");
            true
        }
        None => false,
    }
}

#[derive(Debug, Default, Component)]
pub struct Notifier {
    pub sent: u32,
}

#[component(name = "p2.notifier")]
impl Notifier {
    #[action]
    fn save(&mut self) -> String {
        self.sent += u32::from(notify("Saved."));
        let current = laravel_livewire::current().unwrap();
        format!("{} {}", current.name(), current.id() == self.id())
    }

    /// A task of its own isn't the component's request any more.
    #[action]
    async fn in_a_task(&mut self) -> bool {
        tokio::spawn(async { laravel_livewire::current().is_some() })
            .await
            .unwrap_or(true)
    }

    #[action]
    fn leave(&mut self) {
        let current = laravel_livewire::current().unwrap();
        current.flash("status", "Bye.");
        current.redirect("javascript:alert(1)");
    }
}

async fn current_in_a_handler() -> &'static str {
    if laravel_livewire::current().is_some() {
        "a component"
    } else {
        "none"
    }
}

#[test]
fn there_is_no_current_component_outside_a_request() {
    assert!(laravel_livewire::current().is_none());
    assert!(!notify("nobody hears this"));
    assert!(laravel_livewire::child("p2.widget").html().is_err());
}

#[laravel::test(app = phase2_app)]
async fn code_without_self_reaches_the_current_component(app: Application) {
    app.get("/p2/current").await.assert_ok().assert_see("none");

    let mut notifier = Livewire::test::<Notifier>(&app).await;
    notifier.call("save", ()).await.assert_ok();
    notifier
        .assert_set("sent", 1)
        .assert_returned("p2.notifier true")
        .assert_dispatched_with("notify", json!({ "message": "Saved." }));
    assert_eq!(
        notifier.effects()["xjs"][0]["expression"],
        "console.log('notified')"
    );

    notifier.call("in_a_task", ()).await.assert_returned(false);
    // What it does is held to the same rules as the component's own methods.
    notifier.call("leave", ()).await.assert_status(400);
}

// ---------------------------------------------------------------------------------------------
// 5. Children placed by Rust.

#[derive(Debug, Default, Component)]
pub struct Dashboard {
    pub kinds: Vec<String>,
    pub refreshed: u32,
}

#[component(name = "p2.dashboard")]
impl Dashboard {
    fn mount(&mut self) {
        self.kinds = vec!["sales".to_owned(), "visitors".to_owned()];
    }

    #[action]
    fn refresh(&mut self) {
        self.refreshed += 1;
    }

    #[action]
    fn add(&mut self, kind: String) {
        self.kinds.push(kind);
    }

    /// A child has no place outside what the component renders.
    #[action]
    fn misplaced(&mut self) -> laravel::Result<String> {
        laravel_livewire::child("p2.widget").key("misplaced").html()
    }

    /// A child that the view doesn't show isn't mounted.
    #[computed]
    fn unseen(&self) -> laravel::Result<String> {
        laravel_livewire::child("p2.widget")
            .key("unseen")
            .param("kind", "unseen")
            .html()
    }

    /// A computed property may place a child too.
    #[computed]
    fn footer(&self) -> laravel::Result<String> {
        let child = laravel_livewire::child("p2.widget")
            .key("footer")
            .param("kind", "footer")
            .html()?;
        Ok(format!("<footer>{child}</footer>"))
    }

    fn render(&mut self) -> laravel::Result<View> {
        let mut widgets = String::new();
        for kind in &self.kinds {
            let child = laravel_livewire::child("p2.widget")
                .key(format!("widget-{kind}"))
                .param("kind", kind)
                .html()?;
            widgets.push_str(&format!("<article>{child}</article>"));
        }
        Ok(view("livewire.p2.dashboard", data! { widgets }))
    }
}

#[derive(Debug, Default, Component)]
pub struct Widget {
    #[locked]
    pub kind: String,
    pub clicks: u32,
}

#[component(name = "p2.widget")]
impl Widget {
    #[action]
    fn click(&mut self) {
        self.clicks += 1;
    }
}

/// A page whose layout gets a child that the handler placed, beside one that the layout's own
/// template names.
async fn sidebar_page(request: Request) -> laravel::Result<Response> {
    let sidebar = laravel_livewire::child("p2.widget")
        .param("kind", "sidebar")
        .html()?;
    Page::<ResourcePage>::new()
        .param("panel", "admin")
        .param("resource", "reports")
        .layout("p2-layout-sidebar", data! { sidebar })
        .render(request)
        .await
}

async fn fragment_page() -> laravel::Result<View> {
    // A handler's own HTML, around a child: it mounts as the page's `livewire()` calls do.
    let child = laravel_livewire::child("p2.widget")
        .param("kind", "loose")
        .html()?;
    Ok(view(
        "p2-fragment",
        data! { fragment => format!("<aside>{child}</aside>") },
    ))
}

#[laravel::test(app = phase2_app)]
async fn children_that_rust_places_mount_where_their_html_is(app: Application) {
    let page = app.get("/p2/dashboard").await;
    page.assert_ok();
    let html = page.text();
    for (kind, wrapper) in [
        ("sales", "<article>"),
        ("visitors", "<article>"),
        ("footer", "<footer>"),
    ] {
        let at = html
            .find(&format!("widget {kind} 0"))
            .unwrap_or_else(|| panic!("{kind}"));
        let before = &html[..at];
        let opened = before.rfind(wrapper).expect("the wrapper");
        assert!(
            before[opened..].contains("wire:snapshot="),
            "{kind} isn't a mounted component inside its wrapper"
        );
    }
    assert_eq!(html.matches("wire:snapshot=").count(), 4);
    assert!(
        !html.contains("<!--livewire"),
        "a marker was left in the page"
    );

    // The parent knows its children by their keys, and keeps them when it renders again...
    let snapshot = snapshot_attribute(&html);
    let memo = serde_json::from_str::<Value>(&snapshot).unwrap()["memo"].clone();
    let mut keys: Vec<&str> = memo["children"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["footer", "widget-sales", "widget-visitors"]);
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .json(payload(
            &snapshot,
            json!({}),
            call("add", json!(["orders"])),
        ))
        .await;
    response.assert_ok();
    let html = response.json()["components"][0]["effects"]["html"]
        .as_str()
        .unwrap()
        .to_owned();
    // ...as empty elements with their IDs, beside the new one, which mounts.
    assert_eq!(html.matches("wire:snapshot=").count(), 1);
    assert!(html.contains("widget orders 0"));
    assert_eq!(html.matches("wire:id=").count(), 5);

    // An action has nowhere to put a child.
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .json(payload(&snapshot, json!({}), call("misplaced", json!([]))))
        .await;
    response.assert_status(500);

    // In a handler's own HTML, the child is one of the page's components.
    let page = app.get("/p2/fragment").await;
    page.assert_ok().assert_see("widget loose 0");
    assert!(page.text().contains("<aside><section wire:"));

    // So is one that a handler gives to the layout of a page it sets up.
    let page = app.get("/p2/sidebar").await;
    page.assert_ok()
        .assert_see("widget sidebar 0")
        .assert_see("widget header 0")
        .assert_see("admin/reports//0");
    let html = page.text();
    assert!(html.contains("<aside><section wire:") && !html.contains("<!--livewire"));
    assert_eq!(html.matches("wire:snapshot=").count(), 3);
    assert_eq!(html.matches("livewire.js").count(), 1);
}

// ---------------------------------------------------------------------------------------------
// 6. `#[url]` properties.

#[derive(Debug, Clone, Serialize, Deserialize, Wireable)]
pub struct Filters {
    pub status: String,
    pub min: Option<u32>,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            status: "any".to_owned(),
            min: None,
        }
    }
}

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct Catalog {
    #[url]
    pub search: String,
    #[url(as = "q", history)]
    pub query: String,
    #[url(keep)]
    pub sort: String,
    #[url(except = "all")]
    pub status: String,
    #[url(as = "action")]
    #[locked]
    pub default_action: Option<String>,
    #[url]
    pub filters: Filters,
    #[url]
    pub tags: Vec<String>,
    #[url(except = 10)]
    pub per_page: u32,
    #[url]
    pub archived: bool,
    pub not_url: String,
}

#[component(name = "p2.catalog", rename_all = "camelCase")]
impl Catalog {
    fn mount(&mut self) {
        // `mount` sees what the query string gave, and may still overrule it.
        if self.per_page == 0 {
            self.per_page = 10;
        }
    }

    #[action]
    fn noop(&mut self) {}
}

#[laravel::test(app = phase2_app)]
async fn url_properties_take_their_first_values_from_the_query_string(app: Application) {
    let catalog = Livewire::test::<Catalog>(&app)
        .with_query("search", "red shoes")
        .with_query("q", "boots")
        .with_query("status", "open")
        .with_query("action", "edit")
        .with_query("filters[min]", "5")
        .with_query("tags[]", "a")
        .with_query("tags[]", "b&c")
        .with_query("perPage", "25")
        .with_query("archived", "true")
        .await;
    catalog
        .assert_ok()
        .assert_set("search", "red shoes")
        .assert_set("query", "boots")
        .assert_set("status", "open")
        .assert_set("defaultAction", "edit")
        // A map is laid over the default, and text is read as a form's would be.
        .assert_set("filters", json!({ "status": "any", "min": 5 }))
        .assert_set("tags", json!(["a", "b&c"]))
        .assert_set("perPage", 25)
        .assert_set("archived", true)
        .assert_see("red shoes|boots|25|any|5|a,b&amp;c");

    // livewire.js is told what to keep in the query string, and how.
    assert_eq!(
        catalog.effects()["url"],
        json!({
            "search": { "as": "search", "use": "replace", "alwaysShow": false, "except": null },
            "query": { "as": "q", "use": "push", "alwaysShow": false, "except": null },
            "sort": { "as": "sort", "use": "replace", "alwaysShow": true, "except": null },
            "status": { "as": "status", "use": "replace", "alwaysShow": false, "except": "all" },
            "defaultAction": { "as": "action", "use": "replace", "alwaysShow": false, "except": null },
            "filters": { "as": "filters", "use": "replace", "alwaysShow": false, "except": null },
            "tags": { "as": "tags", "use": "replace", "alwaysShow": false, "except": null },
            "perPage": { "as": "perPage", "use": "replace", "alwaysShow": false, "except": 10 },
            "archived": { "as": "archived", "use": "replace", "alwaysShow": false, "except": null },
        })
    );
}

#[laravel::test(app = phase2_app)]
async fn the_url_effect_is_sent_once_and_locked_values_stay(app: Application) {
    let mut catalog = Livewire::test::<Catalog>(&app)
        .with_query("action", "delete")
        .await;
    catalog.assert_set("defaultAction", "delete");
    // An update sends no `url` effect again...
    catalog.call("noop", ()).await.assert_ok();
    assert!(catalog.effects().get("url").is_none());
    // ...the value the URL gave is signed like any other, and the browser can't change it
    // afterwards, though it chose it.
    catalog
        .set("defaultAction", "purge")
        .await
        .assert_status(419);
    // What livewire.js does when the back button changes a `history` property is an update.
    catalog.set("query", "sandals").await.assert_ok();
    catalog.assert_set("query", "sandals");
}

#[laravel::test(app = phase2_app)]
async fn hostile_query_strings_leave_the_defaults(app: Application) {
    // Names that aren't URL properties, Rust's names, and an alias's own property name...
    let catalog = Livewire::test::<Catalog>(&app)
        .with_query("notUrl", "x")
        .with_query("not_url", "x")
        .with_query("per_page", "30")
        .with_query("query", "by its own name")
        .with_query("defaultAction", "by its own name")
        .await;
    catalog
        .assert_ok()
        .assert_set("notUrl", "")
        .assert_set("perPage", 10)
        .assert_set("query", "")
        .assert_set("defaultAction", Value::Null);

    // ...values that don't fit, each on its own: the others still arrive...
    let catalog = Livewire::test::<Catalog>(&app)
        .with_query("perPage", "lots")
        .with_query("archived", "perhaps")
        .with_query("tags", "not-a-list")
        .with_query("filters[min]", "-1")
        .with_query("search[x]", "a map for text")
        .with_query("sort", "name")
        .await;
    catalog
        .assert_ok()
        .assert_set("perPage", 10)
        .assert_set("archived", false)
        .assert_set("filters", json!({ "status": "any", "min": null }))
        .assert_set("search", "")
        .assert_set("sort", "name");

    // ...a model marker in a name, nesting past any limit, and a query string that is too long.
    let marker = app
        .get("/p2/catalog?filters[%00livewire:model]=note&filters[key]=2&filters[status]=open")
        .await;
    marker.assert_ok();
    let data =
        serde_json::from_str::<Value>(&snapshot_attribute(&marker.text())).unwrap()["data"].clone();
    assert_eq!(data["filters"][0], json!({ "status": "open", "min": null }));
    let deep = format!("/p2/catalog?filters{}=1&search=kept", "[a]".repeat(40));
    let page = app.get(deep).await;
    page.assert_ok().assert_see("kept|");
    let long = format!("/p2/catalog?search=dropped&pad={}", "x".repeat(9000));
    let page = app.get(long).await;
    page.assert_ok();
    assert!(!page.text().contains("dropped|"));

    // A value the server chose itself wins over the query string's.
    let catalog = Livewire::test::<Catalog>(&app)
        .with("search", "from the server")
        .with_query("search", "from the browser")
        .await;
    catalog.assert_set("search", "from the server");
}

/// A parent that shows a component with `#[url]` properties only once it is asked to.
#[derive(Debug, Default, Component)]
pub struct Opener {
    pub open: bool,
}

#[component(name = "p2.opener")]
impl Opener {
    #[action]
    fn open(&mut self) {
        self.open = true;
    }
}

#[laravel::test(app = phase2_app)]
async fn a_component_that_mounts_in_an_update_reads_the_pages_query_string(app: Application) {
    let child_of = |opener: &laravel_livewire::Testable<Opener>| {
        serde_json::from_str::<Value>(&snapshot_attribute(opener.html())).unwrap()["data"].clone()
    };
    let opened = async |referer: String| {
        let mut opener = Livewire::test::<Opener>(&app)
            .with_request(move |request| request.header("referer", referer.as_str()))
            .await;
        opener.call("open", ()).await.assert_ok();
        child_of(&opener)
    };

    // The update's own URL says nothing of the page: its `Referer` does, as in PHP...
    let child = opened("http://localhost/shop?search=from+the+page&q=boots#top".to_owned()).await;
    assert_eq!(child["search"], "from the page");
    assert_eq!(child["query"], "boots");
    // ...and it is input like any other: without a query string, too long, or not a URL at all.
    for referer in [
        "http://localhost/shop".to_owned(),
        format!(
            "http://localhost/shop?search=dropped&pad={}",
            "x".repeat(9000)
        ),
        "?".to_owned(),
        "search=no-question-mark".to_owned(),
        "http://localhost/shop?perPage=lots&search[x]=y&%00=1".to_owned(),
    ] {
        let child = opened(referer.clone()).await;
        assert_eq!(child["search"], "", "{}", &referer[..referer.len().min(60)]);
        assert_eq!(child["perPage"], 10);
    }
}

/// Properties that keep a model by its key, with `#[url]`.
#[derive(Debug, Component)]
pub struct UrlKeys {
    #[url]
    pub form: NoteForm,
    #[url]
    pub kept: Vec<Option<ModelKey<Note>>>,
    #[url]
    pub free: Value,
}

impl Default for UrlKeys {
    fn default() -> Self {
        // The key of note 7, as the server keeps one.
        let kept = || {
            serde_json::from_value::<ModelKey<Note>>(
                json!({ "\u{0}livewire:model": "note", "key": "7" }),
            )
            .ok()
        };
        Self {
            form: NoteForm {
                note: kept(),
                comment: String::new(),
            },
            kept: vec![kept()],
            free: Value::Null,
        }
    }
}

#[component(name = "p2.url-keys")]
impl UrlKeys {
    fn render(&self) -> View {
        view("livewire.p2.effects", data! {})
    }
}

#[laravel::test(app = phase2_app)]
async fn a_query_string_leaves_kept_models_alone(app: Application) {
    let key = |keys: &laravel_livewire::Testable<UrlKeys>, path: &str| {
        keys.get::<Value>(path)
            .and_then(|marker| marker.get("key").cloned())
    };

    // What is beside a kept model is the query string's to fill...
    let keys = Livewire::test::<UrlKeys>(&app)
        .with_query("form[comment]", "hello")
        .with_query("free[a][b]", "1")
        .await;
    keys.assert_ok()
        .assert_set("form.comment", "hello")
        .assert_set("free", json!({ "a": { "b": "1" } }));
    assert_eq!(key(&keys, "form.note"), Some(json!("7")));

    // ...the model isn't: not another record's key, not a field more, not its removal, with or
    // without the rest of the property...
    for (name, value) in [
        ("form[note][key]", "8"),
        ("form[note][extra]", "x"),
        ("form[note]", ""),
        ("form[note][0]", "x"),
        ("form", "gone"),
    ] {
        let keys = Livewire::test::<UrlKeys>(&app)
            .with_query("form[comment]", "with it")
            .with_query(name, value)
            .await;
        keys.assert_ok().assert_set("form.comment", "");
        assert_eq!(key(&keys, "form.note"), Some(json!("7")), "{name}");
    }
    for (name, value) in [
        ("kept", ""),
        ("kept[0]", ""),
        ("kept[]", "x"),
        ("kept[0][key]", "8"),
    ] {
        let keys = Livewire::test::<UrlKeys>(&app)
            .with_query(name, value)
            .await;
        keys.assert_ok().assert_count("kept", 1);
        assert_eq!(key(&keys, "kept.0"), Some(json!("7")), "{name}");
    }

    // ...and a name that spells the marker makes none, however it is written.
    let page = Livewire::test::<UrlKeys>(&app)
        .with_query("free[\u{0}livewire:model]", "note")
        .with_query("free[key]", "8")
        .with_query("free[deep][\u{0}livewire:model]", "note")
        .await;
    page.assert_ok().assert_set("free", json!({ "key": "8" }));
}

// ---------------------------------------------------------------------------------------------
// 7 and 8. Downloads, and effects of one's own.

#[derive(Debug, Default, Component)]
pub struct Exporter {
    pub exports: u32,
}

#[component(name = "p2.exporter")]
impl Exporter {
    #[action]
    fn export(&mut self) -> Download {
        self.exports += 1;
        Download::new("orders.csv", "id,total\n1,20\n").content_type("text/csv; charset=utf-8")
    }

    /// A name and a type that came from somewhere they shouldn't have.
    #[action]
    fn export_as(&self, name: String, kind: String) -> laravel::Result<Download> {
        Ok(Download::new(name, vec![0, 159, 146, 150]).content_type(kind))
    }

    #[action]
    fn export_big(&self, kilobytes: usize) -> Download {
        Download::new("big.bin", vec![b'x'; kilobytes * 1024])
    }

    #[action]
    fn maybe(&mut self, wanted: bool) -> laravel::Result<&'static str> {
        if wanted {
            self.download(Download::new("report.txt", "hello"))?;
            self.skip_render();
        }
        Ok("done")
    }
}

#[derive(Debug, Default, Component)]
pub struct EagerExporter {}

#[component(name = "p2.eager-exporter")]
impl EagerExporter {
    /// A page that loads has nobody to hand a file to.
    fn mount(&mut self) -> laravel::Result<()> {
        self.download(Download::new("early.txt", "too early"))
    }

    fn render(&self) -> View {
        view("livewire.p2.exporter", data! {})
    }
}

fn small_downloads() -> Application {
    configure()
        .with_env("LIVEWIRE_MAX_DOWNLOAD_KILOBYTES", "2")
        .create()
}

#[laravel::test(app = small_downloads)]
async fn an_action_returns_a_file_for_the_browser_to_save(app: Application) {
    let mut exporter = Livewire::test::<Exporter>(&app).await;
    exporter.call("export", ()).await.assert_ok();
    assert_eq!(
        exporter.effects()["download"],
        json!({
            "name": "orders.csv",
            "content": "aWQsdG90YWwKMSwyMAo=",
            "contentType": "text/csv; charset=utf-8",
        })
    );
    // The call itself resolves to nothing, and the component went on as usual.
    assert_eq!(exporter.effects()["returns"], json!([null]));
    exporter.assert_set("exports", 1);

    // From inside an action that returns something else, and without rendering...
    exporter.call("maybe", true).await.assert_returned("done");
    assert_eq!(exporter.effects()["download"]["content"], "aGVsbG8=");
    assert!(exporter.effects().get("html").is_none());
    // ...and no file when there is none.
    exporter.call("maybe", false).await.assert_ok();
    assert!(exporter.effects().get("download").is_none());
}

#[laravel::test(app = small_downloads)]
async fn download_names_types_and_sizes_are_held_in_bounds(app: Application) {
    let mut exporter = Livewire::test::<Exporter>(&app).await;
    for (name, kind, saved_as, sent_as) in [
        ("../../../etc/passwd", "text/plain", "passwd", "text/plain"),
        ("C:\\Windows\\win.ini", "TEXT/HTML", "win.ini", "text/html"),
        (
            "evil\r\nSet-Cookie: a=b.txt",
            "text/csv\r\nX-Injected: 1",
            "evilSet-Cookie a=b.txt",
            "application/octet-stream",
        ),
        (
            "\"><script>alert(1)</script>.html",
            "image/svg+xml",
            "script.html",
            "image/svg+xml",
        ),
        (
            "report\u{202e}fdp.exe",
            "no-slash",
            "reportfdp.exe",
            "application/octet-stream",
        ),
        ("", "", "download", "application/octet-stream"),
        (
            "..",
            "a/b; boundary=x",
            "download",
            "application/octet-stream",
        ),
    ] {
        exporter.call("export_as", (name, kind)).await.assert_ok();
        let download = exporter.effects()["download"].clone();
        assert_eq!(download["name"], saved_as, "{name:?}");
        assert_eq!(download["contentType"], sent_as, "{kind:?}");
        assert_eq!(download["content"], "AJ+Slg==");
    }

    // Two kilobytes may go, and not a byte more: the request fails, and says why in the log.
    exporter.call("export_big", 2).await.assert_ok();
    assert_eq!(
        exporter.effects()["download"]["content"]
            .as_str()
            .unwrap()
            .len(),
        2732
    );
    exporter.call("export_big", 3).await.assert_status(500);

    // A file is the answer to an action, so a component that mounts can't send one.
    let eager = Livewire::test::<EagerExporter>(&app).await;
    eager.assert_status(500);
}

#[derive(Debug, Default, Component)]
pub struct Effects {
    pub count: u32,
}

#[component(name = "p2.effects")]
impl Effects {
    fn mount(&mut self) -> laravel::Result<()> {
        self.effect("booted", json!({ "at": "mount" }))
    }

    #[action]
    fn partial(&mut self) -> laravel::Result<()> {
        self.count += 1;
        self.effect("partials", json!({ "cell-1": "<td>1</td>" }))?;
        laravel_livewire::current()
            .expect("in an action")
            .effect("other.thing-2", self.count)?;
        self.skip_render();
        Ok(())
    }

    #[action]
    fn named(&mut self, name: String) -> laravel::Result<()> {
        self.effect(&name, true)
    }
}

#[laravel::test(app = phase2_app)]
async fn effects_of_ones_own_travel_beside_livewires(app: Application) {
    let mut effects = Livewire::test::<Effects>(&app).await;
    effects.assert_ok();
    assert_eq!(effects.effects()["booted"], json!({ "at": "mount" }));

    effects.call("partial", ()).await.assert_ok();
    let sent = effects.effects().clone();
    assert_eq!(sent["partials"], json!({ "cell-1": "<td>1</td>" }));
    assert_eq!(sent["other.thing-2"], 1);
    // The render was skipped, and the effects came all the same; the one of `mount` didn't.
    assert!(sent.get("html").is_none() && sent.get("booted").is_none());

    // Livewire's own effects can't be replaced, whatever the case, nor can a name be anything.
    for name in [
        "html",
        "returns",
        "redirect",
        "redirectUsingNavigate",
        "dispatches",
        "download",
        "url",
        "xjs",
        "js",
        "scripts",
        "listeners",
        "HTML",
        "Redirect",
        "",
        "with space",
        "quote\"",
        "__proto__/x",
        &"n".repeat(65),
    ] {
        effects.call("named", name).await;
        assert_eq!(status(effects.response().unwrap()), 500, "{name:?}");
    }
    effects.call("named", "mine_2.ok-name").await.assert_ok();
    assert_eq!(effects.effects()["mine_2.ok-name"], true);
}

// ---------------------------------------------------------------------------------------------
// 9. Pagination.

#[derive(Debug, Default, Component)]
pub struct Paged {
    #[url]
    pub paginators: Paginators,
    pub per_page: u64,
}

#[component(name = "p2.paged", pagination)]
impl Paged {
    fn mount(&mut self) {
        self.per_page = 10;
        // A second paginator, which starts where the query string says.
        self.paginators.page("comments");
    }

    /// 95 rows, ten to a page.
    #[computed]
    fn rows(&self) -> Paginator<u64> {
        let page = self.paginators.current("page");
        let first = (page - 1) * self.per_page;
        let items = (first..(first + self.per_page).min(95)).collect();
        Paginator::new(items, 95, self.per_page, page)
    }

    #[action]
    fn search(&mut self) {
        self.paginators.reset_page("page");
    }
}

#[laravel::test(app = phase2_app)]
async fn pages_turn_from_the_links_and_live_in_the_query_string(app: Application) {
    let mut paged = Livewire::test::<Paged>(&app)
        .with_query("page", "3")
        .with_query("comments", "2")
        .await;
    paged
        .assert_ok()
        .assert_set("paginators", json!({ "comments": 2, "page": 3 }))
        .assert_see("page 3");
    // Each paginator has its own place in the query string, and its own history entries.
    assert_eq!(
        paged.effects()["url"],
        json!({
            "paginators.comments": { "as": "comments", "use": "push", "alwaysShow": false, "except": null },
            "paginators.page": { "as": "page", "use": "push", "alwaysShow": false, "except": null },
        })
    );
    // The links call what `pagination` lets the browser call.
    let html = paged.html().to_owned();
    for expected in [
        "wire:click=\"previousPage('page')\"",
        "wire:click=\"nextPage('page')\"",
        "wire:click=\"gotoPage(4, 'page')\"",
        "wire:click=\"gotoPage(10, 'page')\"",
        "aria-current=\"page\"",
    ] {
        assert!(html.contains(expected), "{expected}");
    }

    paged
        .call("nextPage", "page")
        .await
        .assert_set("paginators.page", 4);
    paged
        .call("previousPage", ())
        .await
        .assert_set("paginators.page", 3);
    paged
        .call("gotoPage", (7, "page"))
        .await
        .assert_set("paginators.page", 7);
    paged
        .call("setPage", ("2", "comments"))
        .await
        .assert_set("paginators.comments", 2);
    paged
        .call("search", ())
        .await
        .assert_set("paginators.page", 1);
    // The back button sets the page as any property.
    paged.set("paginators.page", 5).await.assert_ok();
    paged.assert_set("paginators.page", 5).assert_see("page 5");
    paged
        .call("resetPage", ())
        .await
        .assert_set("paginators.page", 1);

    // The first page has nothing before it, and the last nothing after it.
    let previous =
        "rel=\"prev\" wire:click=\"previousPage('page')\" wire:loading.attr=\"disabled\"";
    let next = "rel=\"next\" wire:click=\"nextPage('page')\" wire:loading.attr=\"disabled\"";
    let html = paged.html().to_owned();
    assert!(html.contains(&format!("{previous} disabled>")) && html.contains(&format!("{next}>")));
    paged.call("gotoPage", (10, "page")).await.assert_ok();
    let html = paged.html().to_owned();
    assert!(html.contains(&format!("{previous}>")) && html.contains(&format!("{next} disabled>")));
    assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
    // A page past the last one is the list's to answer: here, no rows.
    paged
        .call("gotoPage", (11, "page"))
        .await
        .assert_set("paginators.page", 11);
}

/// A hundred pages, with the links of another paginator from a view that the template names.
#[derive(Debug, Default, Component)]
pub struct LongList {
    pub paginators: Paginators,
}

#[component(name = "p2.long-list", pagination)]
impl LongList {
    fn mount(&mut self) {
        self.paginators = Paginators::named(["page", "other"]);
        self.paginators.set_page("page", 50);
    }

    #[computed]
    fn rows(&self) -> Paginator<u64> {
        Paginator::new(Vec::new(), 1000, 10, self.paginators.current("page"))
    }
}

/// Pages in the query string without an entry of the history for each turn.
#[derive(Debug, Default, Component)]
pub struct QuietPages {
    #[url(history = false, keep)]
    pub paginators: Paginators,
}

#[component(name = "p2.quiet-pages", pagination)]
impl QuietPages {
    /// Rust code sets pages as it likes, but not through what sets the property from outside.
    #[action]
    async fn refill(&mut self) -> laravel::Result<()> {
        self.paginators.set_page("page", 4);
        self.fill(json!({ "paginators": { "page": 5, "made-up": 2 } }))
            .await
    }

    fn render(&self) -> View {
        view("livewire.p2.effects", data! {})
    }
}

#[laravel::test(app = phase2_app)]
async fn a_paginators_url_options_are_its_own(app: Application) {
    let mut pages = Livewire::test::<QuietPages>(&app)
        .with_query("page", "2")
        .await;
    pages.assert_ok().assert_set("paginators.page", 2);
    assert_eq!(
        pages.effects()["url"],
        json!({
            "paginators.page": { "as": "page", "use": "replace", "alwaysShow": true, "except": null },
        })
    );
    // A map with other names doesn't fit the property, whoever gives it.
    pages.call("refill", ()).await.assert_status(500);
    let given = Livewire::test::<QuietPages>(&app)
        .with("paginators", json!({ "page": 3, "made-up": 2 }))
        .await;
    given.assert_status(500);
    let given = Livewire::test::<QuietPages>(&app)
        .with("paginators", json!({ "page": 3 }))
        .with_query("page", "9")
        .await;
    given.assert_ok().assert_set("paginators.page", 3);
}

#[laravel::test(app = phase2_app)]
async fn long_lists_leave_pages_out(app: Application) {
    let list = Livewire::test::<LongList>(&app).await;
    list.assert_ok();
    let html = list.html();
    // Pages that the list leaves out are no buttons...
    assert_eq!(html.matches("&hellip;").count(), 2);
    for page in [1, 2, 47, 50, 53, 99, 100] {
        assert!(
            html.contains(&format!("gotoPage({page}, 'page')")),
            "{page}"
        );
    }
    assert!(!html.contains("gotoPage(40, 'page')") && !html.contains("gotoPage(60, 'page')"));
    // ...a template may name the view, and the paginator that its buttons turn...
    assert_eq!(
        html.matches("wire:click=\"previousPage('other')\"").count(),
        1
    );
    assert_eq!(html.matches("wire:click=\"nextPage('other')\"").count(), 1);
    assert_eq!(html.matches("<nav ").count(), 2);
    // ...and without `#[url]` the query string holds no page, and gives none.
    assert!(list.effects().get("url").is_none());
    let list = Livewire::test::<LongList>(&app)
        .with_query("page", "3")
        .await;
    list.assert_set("paginators.page", 50);
}

#[laravel::test(app = phase2_app)]
async fn the_browser_turns_pages_and_nothing_else(app: Application) {
    let mut paged = Livewire::test::<Paged>(&app)
        .with_query("page", "0")
        .with_query("comments", "9999999999999")
        .await;
    // Pages that aren't pages start as page 1.
    paged.assert_set("paginators", json!({ "comments": 1, "page": 1 }));

    // A paginator the component doesn't have can't be turned, or made...
    paged.call("gotoPage", (2, "evil")).await.assert_status(404);
    paged.call("nextPage", "evil").await.assert_status(404);
    paged.set("paginators.evil", 2).await.assert_ok();
    paged
        .assert_has_errors(&["paginators.evil"])
        .assert_set("paginators", json!({ "comments": 1, "page": 1 }));
    // ...or dropped, alone or with the whole map...
    paged.set("paginators.comments", "__rm__").await;
    paged.assert_set("paginators", json!({ "comments": 1, "page": 1 }));
    paged
        .set("paginators", json!({ "page": 2 }))
        .await
        .assert_has_errors(&["paginators"]);
    paged
        .set("paginators", json!({ "comments": 1, "page": 2, "more": 3 }))
        .await
        .assert_has_errors(&["paginators"]);
    paged.assert_set("paginators", json!({ "comments": 1, "page": 1 }));
    paged
        .set("paginators", json!({ "comments": 4, "page": 2 }))
        .await
        .assert_has_no_errors(&["paginators"])
        .assert_set("paginators", json!({ "comments": 4, "page": 2 }));
    paged.call("resetPage", "comments").await.assert_ok();
    paged.call("resetPage", ()).await.assert_ok();
    // ...a page is a number from 1, however it is sent...
    paged
        .call("gotoPage", ("<script>", "page"))
        .await
        .assert_status(400);
    paged
        .call("gotoPage", (json!({ "a": 1 }), "page"))
        .await
        .assert_status(400);
    paged
        .call("gotoPage", (-5, "page"))
        .await
        .assert_set("paginators.page", 1);
    paged
        .set("paginators.page", 0)
        .await
        .assert_has_errors(&["paginators.page"]);
    paged
        .set("paginators.page", "x")
        .await
        .assert_has_errors(&["paginators.page"]);
    paged
        .set("paginators", json!({ "page": 1, "a b": 1 }))
        .await
        .assert_has_errors(&["paginators"]);
    paged.assert_set("paginators", json!({ "comments": 1, "page": 1 }));
    // ...and a component without `pagination` has no such actions.
    let mut effects = Livewire::test::<Effects>(&app).await;
    effects.call("gotoPage", 2).await.assert_status(404);

    // A query string that names a page as something else than a number leaves page 1.
    for (name, value) in [
        ("page[x]", "1"),
        ("page[]", "2"),
        ("page", "2.5"),
        ("page", "-1"),
        ("page", "1e3"),
    ] {
        let paged = Livewire::test::<Paged>(&app).with_query(name, value).await;
        paged
            .assert_ok()
            .assert_set("paginators", json!({ "comments": 1, "page": 1 }));
    }
}
