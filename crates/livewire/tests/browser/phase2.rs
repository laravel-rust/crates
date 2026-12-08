//! What 0.2 adds, in Chrome, and the directives of livewire.js that need nothing from the server
//! but a server that speaks its protocol: `wire:poll`, `wire:init`, `x-intersect`,
//! `wire:navigate`, `$wire.$entangle`, `$commit` and `$set` on deep paths, and `wire:model.fill`.

#![allow(
    dead_code,
    missing_docs,
    clippy::unused_self,
    clippy::needless_pass_by_value,
    clippy::unused_async
)]

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::{Request, Response};
use laravel::pagination::Paginator;
use laravel::testing::MakesHttpRequests as _;
use laravel::view::{View, data, view};
use laravel_dusk::DuskServiceProvider;
use laravel_dusk::prelude::*;
use laravel_livewire::prelude::*;
use laravel_livewire::{Download, LivewireServiceProvider, Page, Paginators};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "sqlite://{}/livewire-phase2-browser-{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env(
            "APP_KEY",
            "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=",
        )
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_env(
            "DUSK_PORT",
            std::env::var("DUSK_PORT").unwrap_or_else(|_| "8880-8889".to_owned()),
        )
        .with_env(
            "DUSK_SCREENSHOTS_PATH",
            crate::support::output("screenshots"),
        )
        .with_env("DUSK_CONSOLE_PATH", crate::support::output("console"))
        .with_env("DUSK_SOURCE_PATH", crate::support::output("source"))
        .with_providers(|providers| {
            providers.add(LivewireServiceProvider::new());
            providers.add(DuskServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/b2/poller", laravel_livewire::page::<Poller>);
                route.get("/b2/refresher", laravel_livewire::page::<Refresher>);
                route.get("/b2/initial", laravel_livewire::page::<Initial>);
                route.get("/b2/intersect", laravel_livewire::page::<Intersect>);
                route.get("/b2/form-state", laravel_livewire::page::<FormState>);
                route.get("/b2/filler", laravel_livewire::page::<Filler>);
                route.get("/b2/admin/posts", posts);
                route.get("/b2/admin/users", users);
                route.get("/b2/catalog", laravel_livewire::page::<Catalog>);
                route.get("/b2/table", laravel_livewire::page::<Table>);
                route.get("/b2/blocks", laravel_livewire::page::<Blocks>);
                route.get("/b2/unmarked", laravel_livewire::page::<Unmarked>);
                route.get("/b2/listing", laravel_livewire::page::<Listing>);
                route.get("/b2/exporter", laravel_livewire::page::<Exporter>);
                route.get("/b2/board", laravel_livewire::page::<Board>);
                route.get("/b2/toaster", laravel_livewire::page::<Toaster>);
            });
        })
}

fn phase2_app() -> Application {
    configure().create()
}

// ---------------------------------------------------------------------------------------------
// wire:poll, wire:init and x-intersect.

#[derive(Debug, Default, Component)]
pub struct Poller {
    pub ticks: u32,
}

#[component(name = "b2.poller")]
impl Poller {
    #[action]
    fn tick(&mut self) {
        self.ticks += 1;
    }
}

#[derive(Debug, Default, Component)]
pub struct Refresher {
    pub requests: u32,
}

#[component(name = "b2.refresher")]
impl Refresher {
    fn hydrate(&mut self) {
        self.requests += 1;
    }
}

#[laravel::test(app = phase2_app)]
async fn wire_poll_calls_an_action_or_refreshes(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/poller")
        .assert_see_in("@ticks", "Ticks: 0")
        .wait_for_text_in("@ticks", "Ticks: 1")
        .wait_for_text_in("@ticks", "Ticks: 3")
        // Without a method, a poll is a request that changes nothing.
        .visit("/b2/refresher")
        .assert_see_in("@requests", "Requests: 0")
        .wait_for_text_in("@requests", "Requests: 2")
        .assert_no_console_errors()
        .await;
}

#[derive(Debug, Default, Component)]
pub struct Initial {
    pub loaded: bool,
    pub rows: Vec<String>,
    pub loads: u32,
}

#[component(name = "b2.initial")]
impl Initial {
    #[action]
    fn load(&mut self) {
        self.loaded = true;
        self.loads += 1;
        self.rows = vec!["first".to_owned(), "second".to_owned()];
    }
}

#[laravel::test(app = phase2_app)]
async fn wire_init_runs_an_action_once_the_page_is_there(app: Application) {
    // The page itself comes without the rows...
    let page = app.get("/b2/initial").await;
    page.assert_ok()
        .assert_see("Loading...")
        .assert_dont_see("second");

    // ...and livewire.js asks for them as soon as it starts, once.
    let browser = app.browser().await;
    browser
        .visit("/b2/initial")
        .wait_for("@rows")
        .assert_see_in("@rows", "second")
        .assert_missing("@waiting")
        .pause(500)
        .assert_script("Livewire.first().loads", 1)
        .assert_no_console_errors()
        .await;
}

#[derive(Debug, Default, Component)]
pub struct Intersect {
    pub seen: u32,
}

#[component(name = "b2.intersect")]
impl Intersect {
    #[action]
    fn reveal(&mut self) {
        self.seen += 1;
    }
}

#[laravel::test(app = phase2_app)]
async fn x_intersect_calls_an_action_when_its_element_shows(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/intersect")
        .pause(400)
        .assert_see_in("@seen", "Seen: 0")
        .scroll_into_view("@sentinel")
        .wait_for_text_in("@seen", "Seen: 1")
        // `.once`: leaving and coming back doesn't call it again.
        .run_script("window.scrollTo(0, 0)")
        .pause(300)
        .scroll_into_view("@sentinel")
        .pause(500)
        .assert_see_in("@seen", "Seen: 1")
        .assert_no_console_errors()
        .await;
}

// ---------------------------------------------------------------------------------------------
// $wire.$entangle, $commit and $set on paths deep inside a map, and wire:model.fill.

#[derive(Debug, Default, Component)]
pub struct FormState {
    pub data: Map<String, Value>,
    pub last: String,
}

#[component(name = "b2.form-state")]
impl FormState {
    fn mount(&mut self) {
        let data = json!({
            "title": "Hello",
            "meta": { "tags": ["a", "b"], "seo": { "slug": "hello" } },
        });
        self.data = data.as_object().cloned().unwrap_or_default();
    }

    fn updated(&mut self, path: &str) {
        self.last = path.to_owned();
    }
}

#[laravel::test(app = phase2_app)]
async fn entangle_commit_and_set_reach_deep_into_a_map(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/form-state")
        .assert_see_in("@server", "Hello|hello|a,b|none")
        .assert_input_value("@title", "Hello")
        .assert_input_value("@slug", "hello")
        // An entangled value stays in the page until something commits...
        .type_("@title", "Typed")
        .wait_for_text_in("@alpine-title", "Typed")
        .pause(400)
        .assert_see_in("@server", "Hello|hello|a,b|none")
        .assert_script("Livewire.first().data.title", "Typed")
        .click("@commit")
        .wait_for_text_in("@server", "Typed|hello|a,b|none")
        .assert_see_in("@last", "Last: data.title")
        // ...and a live one goes at once.
        .type_("@slug", "typed-slug")
        .wait_for_text_in("@server", "Typed|typed-slug|a,b|none")
        .assert_see_in("@last", "Last: data.meta.seo.slug")
        // `$set` changes one item of a list inside a map inside the property...
        .click("@set-tag")
        .wait_for_text_in("@server", "Typed|typed-slug|a,z|none")
        .assert_see_in("@last", "Last: data.meta.tags.1")
        // ...makes the maps on the way to a key that wasn't there...
        .click("@set-new")
        .wait_for_text_in("@server", "Typed|typed-slug|a,z|5")
        .assert_see_in("@last", "Last: data.extra")
        // ...and waits for the next commit when told to.
        .click("@set-deferred")
        .pause(400)
        .assert_see_in("@server", "Typed|typed-slug|a,z|5")
        .assert_input_value("@title", "Deferred")
        .click("@commit")
        .wait_for_text_in("@server", "Deferred|typed-slug|a,z|5")
        .assert_no_console_errors()
        .await;
}

#[derive(Debug, Default, Component)]
pub struct Filler {
    pub name: String,
    pub plan: String,
    pub kept: String,
    pub saved: String,
}

#[component(name = "b2.filler")]
impl Filler {
    fn mount(&mut self) {
        self.kept = "From the server".to_owned();
    }

    #[action]
    fn save(&mut self) {
        self.saved = format!("{} on {}, {}", self.name, self.plan, self.kept);
    }
}

#[laravel::test(app = phase2_app)]
async fn wire_model_fill_takes_the_value_the_html_has(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/filler")
        .assert_input_value("@name", "From the page")
        .assert_script("Livewire.first().name", "From the page")
        .assert_script("Livewire.first().plan", "pro")
        // A property that has a value keeps it, and the field shows it.
        .assert_input_value("@kept", "From the server")
        .click("@save")
        .wait_for_text_in("@saved", "Saved: From the page on pro, From the server")
        .assert_no_console_errors()
        .await;
}

// ---------------------------------------------------------------------------------------------
// One component type on two routes, set up by their handlers, as an SPA, with a `#[url]`
// property.

#[derive(Debug, Default, Component)]
pub struct Browse {
    #[locked]
    pub panel: String,
    #[locked]
    pub resource: String,
    #[url(history)]
    pub search: String,
    pub hits: u32,
}

#[component(name = "b2.browse")]
impl Browse {
    #[action]
    fn hit(&mut self) {
        self.hits += 1;
    }
}

async fn posts(request: Request) -> laravel::Result<Response> {
    Page::<Browse>::new()
        .param("panel", "admin")
        .param("resource", "posts")
        .layout("b2-layout", data! { section => "Posts", title => "Posts" })
        .render(request)
        .await
}

async fn users(request: Request) -> laravel::Result<Response> {
    Page::<Browse>::new()
        .param("panel", "admin")
        .param("resource", "users")
        .layout("b2-layout", data! { section => "Users", title => "Users" })
        .render(request)
        .await
}

#[laravel::test(app = phase2_app)]
async fn url_properties_follow_the_query_string_and_the_back_button(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/admin/posts?search=rust")
        .assert_title("Posts")
        .assert_see_in("@resource", "admin/posts")
        .assert_see_in("@found", "Search: rust")
        .assert_input_value("@search", "rust")
        // A change goes to the query string, as a new entry of the history...
        .type_("@search", "ruby")
        .wait_for_text_in("@found", "Search: ruby")
        .assert_query_string_has_value("search", "ruby")
        .click("@hit")
        .wait_for_text_in("@hits", "Hits: 1")
        // ...so the back button undoes it, with a request that sets the property...
        .back()
        .wait_for_text_in("@found", "Search: rust")
        .assert_query_string_has_value("search", "rust")
        .assert_input_value("@search", "rust")
        .assert_see_in("@hits", "Hits: 1")
        .forward()
        .wait_for_text_in("@found", "Search: ruby")
        .assert_query_string_has_value("search", "ruby")
        // ...and what the handler chose is nothing the query string can change.
        .visit("/b2/admin/posts?resource=users&panel=evil&hits=7")
        .assert_see_in("@resource", "admin/posts")
        .assert_see_in("@hits", "Hits: 0")
        .assert_no_console_errors()
        .await;
}

#[laravel::test(app = phase2_app)]
async fn wire_navigate_moves_between_pages_of_one_component_type(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/admin/posts")
        .assert_see_in("@resource", "admin/posts")
        .click("@hit")
        .wait_for_text_in("@hits", "Hits: 1")
        .run_script("window.marker = 'kept'")
        .click("@to-users")
        .wait_for_location("/b2/admin/users")
        .wait_for_text_in("@resource", "admin/users")
        .assert_title("Users")
        .assert_see_in("@section", "Users")
        .assert_see_in("@hits", "Hits: 0")
        // The page was swapped in, not loaded...
        .assert_script("window.marker", "kept")
        .assert_script("Livewire.all().length", 1)
        .assert_script("Livewire.first().resource", "users")
        // ...and its component talks to the server as the one of a loaded page does.
        .click("@hit")
        .wait_for_text_in("@hits", "Hits: 1")
        .click("@hit")
        .wait_for_text_in("@hits", "Hits: 2")
        .type_("@search", "ada")
        .wait_for_text_in("@found", "Search: ada")
        .assert_query_string_has_value("search", "ada")
        .click("@to-posts")
        .wait_for_location("/b2/admin/posts")
        .wait_for_text_in("@resource", "admin/posts")
        .assert_see_in("@hits", "Hits: 0")
        .assert_see_in("@found", "Search:")
        .assert_script("window.marker", "kept")
        .click("@hit")
        .wait_for_text_in("@hits", "Hits: 1")
        // The back button brings the page before back, without a load either.
        .back()
        .wait_for_location("/b2/admin/users")
        .wait_for_text_in("@resource", "admin/users")
        .assert_script("window.marker", "kept")
        .click("@hit")
        .wait_until("document.querySelector('[dusk=hits]').innerText !== 'Hits: 0'")
        .assert_script(
            "document.querySelectorAll('script[data-update-uri]').length",
            1,
        )
        .assert_no_console_errors()
        .await;
}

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

#[derive(Debug, Component)]
#[livewire(rename_all = "camelCase")]
pub struct Catalog {
    #[url(as = "q")]
    pub query: String,
    #[url(keep)]
    pub sort: String,
    #[url(except = "all")]
    pub status: String,
    #[url]
    pub filters: Filters,
    #[url]
    pub tags: Vec<String>,
    #[url]
    pub archived: bool,
    #[url(as = "action")]
    #[locked]
    pub default_action: Option<String>,
    pub mounted: String,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            query: String::new(),
            sort: "name".to_owned(),
            status: "all".to_owned(),
            filters: Filters::default(),
            tags: Vec::new(),
            archived: false,
            default_action: None,
            mounted: String::new(),
        }
    }
}

#[component(name = "b2.catalog", rename_all = "camelCase")]
impl Catalog {
    /// What an admin panel does with `?action=edit`: mounts that action once the page is there,
    /// and forgets it. The test asks for it with a click. A page that asks while it loads, with
    /// `wire:init`, changes its address before the browser has reported the page as loaded,
    /// and the test's `visit` then sometimes waited for that report until it gave up.
    #[action]
    fn mount_default_actions(&mut self) {
        if let Some(action) = self.default_action.take() {
            self.mounted = action;
        }
    }
}

#[laravel::test(app = phase2_app)]
async fn the_query_string_that_livewire_js_writes_is_read_back_the_same(app: Application) {
    let browser = app.browser().await;
    let param = |name: &str| format!("new URL(location.href).searchParams.get('{name}')");

    browser
        .visit("/b2/catalog")
        .assert_see_in("@state", "|name|all|any||")
        // `keep` shows a value that hasn't changed, and nothing else is there yet...
        .wait_until("location.search.includes('sort=name')")
        .assert_query_string_missing("q")
        .assert_query_string_missing("status")
        // ...an alias names the property in the query string...
        .click("@set-query")
        .wait_for_text_in("@state", "boots|name|all|")
        .assert_script(param("q"), "boots")
        .assert_query_string_missing("query")
        // ...the excepted value stays out of it...
        .click("@set-open")
        .wait_for_text_in("@state", "boots|name|open|")
        .assert_script(param("status"), "open")
        .click("@set-all")
        .wait_for_text_in("@state", "boots|name|all|")
        .assert_query_string_missing("status")
        .click("@set-open")
        .wait_for_text_in("@state", "boots|name|open|")
        // ...and maps, lists and booleans are written as PHP reads them.
        .type_("@min", "5")
        .wait_for_text_in("@state", "boots|name|open|any|5|")
        .assert_script(param("filters[min]"), "5")
        .assert_script(param("filters[status]"), "any")
        .click("@set-tags")
        .wait_for_text_in("@state", "boots|name|open|any|5|a,b c|current")
        .assert_script(param("tags[0]"), "a")
        .assert_script(param("tags[1]"), "b c")
        .click("@toggle-archived")
        .wait_for_text_in("@state", "boots|name|open|any|5|a,b c|archived")
        .assert_script(param("archived"), "true")
        // The page comes back from that URL as it was.
        .refresh()
        .wait_for_text_in("@state", "boots|name|open|any|5|a,b c|archived")
        .assert_script("Livewire.first().filters.min", 5)
        .assert_script("Livewire.first().archived", true)
        .assert_input_value("@min", "5")
        .assert_no_console_errors()
        .await;
}

#[laravel::test(app = phase2_app)]
async fn a_locked_property_starts_from_the_url_and_only_the_server_changes_it(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/catalog?action=edit")
        // The property starts with what the URL named...
        .assert_script("Livewire.first().defaultAction", "edit")
        .assert_see_in("@mounted", "Mounted:")
        .assert_dont_see_in("@mounted", "edit")
        // ...the server mounts that action, once, and forgets it, and the address follows...
        .click("@mount-default")
        .wait_for_text_in("@mounted", "Mounted: edit")
        .assert_script("Livewire.first().defaultAction", Value::Null)
        .wait_until("!location.search.includes('action=')")
        // ...the page can't name another afterwards...
        .run_script("Livewire.first().defaultAction = 'delete'; Livewire.first().$commit()")
        .wait_for_dialog()
        .assert_dialog_opened("This page has expired.\nWould you like to refresh the page?")
        .dismiss_dialog()
        .assert_see_in("@mounted", "Mounted: edit")
        // ...and a reload of what the query string became doesn't mount it again.
        .refresh()
        .wait_for("@mounted")
        .pause(500)
        .assert_see_in("@mounted", "Mounted:")
        .assert_dont_see_in("@mounted", "edit")
        .await;
}

// ---------------------------------------------------------------------------------------------
// Names in camelCase, as JavaScript that was written for PHP's Livewire calls them.

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct Table {
    #[validate(max_length(8))]
    pub table_search: String,
    pub selected_table_records: Vec<String>,
    #[locked]
    pub is_table_loaded: bool,
    pub renders: u32,
}

#[component(name = "b2.table", rename_all = "camelCase")]
impl Table {
    #[action]
    fn mount_action(&mut self, action_name: String) -> String {
        self.is_table_loaded = true;
        format!("mounted {action_name}")
    }

    #[action(name = "forceRender")]
    fn render_again(&mut self) {
        self.renders += 1;
    }

    #[action]
    fn get_all_selectable_table_record_keys(&self) -> Vec<String> {
        vec!["1".to_owned(), "2".to_owned()]
    }

    #[on("record-saved")]
    fn select_record(&mut self, record_key: String) {
        self.selected_table_records.push(record_key);
    }

    #[computed]
    fn total_rows(&self) -> usize {
        self.selected_table_records.len()
    }
}

#[laravel::test(app = phase2_app)]
async fn javascript_calls_a_component_by_its_camel_case_names(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/table")
        .assert_see_in("@state", "||waiting|0")
        .assert_script("Livewire.first().tableSearch", "")
        .assert_script("Livewire.first().isTableLoaded", false)
        // `wire:click`, and `$wire` from a script, with what the action returns...
        .click("@mount")
        .wait_for_text_in("@state", "||loaded|0")
        .run_script(
            "Livewire.first().mountAction('edit').then((returned) => window.returned = returned)",
        )
        .wait_until("window.returned === 'mounted edit'")
        .run_script(
            "Livewire.first().getAllSelectableTableRecordKeys().then((keys) => window.keys = keys.join())",
        )
        .wait_until("window.keys === '1,2'")
        .click("@force")
        .wait_for_text_in("@renders", "Renders: 1")
        // ...`wire:model`, with the field's message under the same name...
        .type_("@search", "shoes")
        .wait_for_text_in("@state", "shoes||loaded|0")
        .type_("@search", "far too long")
        .wait_for("@error")
        .assert_see_in("@error", "table search")
        // ...and an event from the page, whose parameter is spelled the same way.
        .run_script("Livewire.dispatch('record-saved', { recordKey: '7' })")
        .wait_for_text_in("@state", "far too long|7|loaded|1")
        .click("@dispatch")
        .wait_for_text_in("@state", "far too long|7,8|loaded|2")
        .assert_no_console_errors()
        .await;
}

// ---------------------------------------------------------------------------------------------
// The two comments that mark a block, which livewire.js matches by their text.

#[derive(Debug, Default, Component)]
pub struct Blocks {
    pub shown: bool,
    pub items: Vec<u32>,
}

#[component(name = "b2.blocks")]
impl Blocks {
    #[action]
    fn toggle(&mut self) {
        self.shown = !self.shown;
    }

    #[action]
    fn add(&mut self) {
        self.items
            .push(u32::try_from(self.items.len()).unwrap_or_default() + 1);
    }
}

#[derive(Debug, Default, Component)]
pub struct Unmarked {
    pub shown: bool,
}

#[component(name = "b2.unmarked")]
impl Unmarked {
    #[action]
    fn toggle(&mut self) {
        self.shown = !self.shown;
    }
}

#[laravel::test(app = phase2_app)]
async fn block_comments_keep_what_follows_a_block_in_place(app: Application) {
    let browser = app.browser().await;
    let same_field = "document.querySelector('[dusk=field]').mark";
    let same_second = "document.querySelector('[dusk=second]').mark";

    browser
        .visit("/b2/blocks")
        .type_("@field", "typed")
        .type_("@second", "also typed")
        .run_script("document.querySelector('[dusk=field]').mark = 'first'")
        .run_script("document.querySelector('[dusk=second]').mark = 'second'")
        // An element that appears before the field leaves the field alone...
        .click("@toggle")
        .wait_for("@notice")
        .assert_script(same_field, "first")
        .assert_input_value("@field", "typed")
        // ...so do the items of a list that grows...
        .click("@add")
        .wait_for("@item-1")
        .click("@add")
        .wait_for("@item-2")
        .assert_script(same_second, "second")
        .assert_input_value("@second", "also typed")
        // ...and the element going away again.
        .click("@toggle")
        .wait_until_missing("@notice")
        .assert_script(same_field, "first")
        .assert_script(same_second, "second")
        .assert_input_value("@field", "typed")
        .assert_present("@item-2")
        .assert_no_console_errors()
        .await;
}

/// Why the README asks for the comments or a key: without either, livewire.js puts the new
/// element in the field's place and makes the field anew.
#[laravel::test(app = phase2_app)]
async fn without_marks_or_keys_the_field_is_made_anew(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/unmarked")
        .type_("@field", "typed")
        .run_script("document.querySelector('[dusk=field]').mark = 'first'")
        .click("@toggle")
        .wait_for("@notice")
        .assert_script(
            "document.querySelector('[dusk=field]').mark === undefined",
            true,
        )
        .assert_input_value("@field", "")
        .await;
}

// ---------------------------------------------------------------------------------------------
// Pagination, a download, children that Rust places, and an effect of one's own.

#[derive(Debug, Default, Component)]
pub struct Listing {
    #[url]
    pub paginators: Paginators,
}

#[component(name = "b2.listing", pagination)]
impl Listing {
    /// 95 rows, ten to a page.
    #[computed]
    fn rows(&self) -> Paginator<u64> {
        let page = self.paginators.current("page");
        let first = (page - 1) * 10;
        let items = (first + 1..=(first + 10).min(95)).collect();
        Paginator::new(items, 95, 10, page)
    }
}

#[laravel::test(app = phase2_app)]
async fn pagination_links_turn_pages_and_keep_them_in_the_url(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/listing")
        .assert_see_in("@rows", "Row 1")
        .assert_dont_see_in("@rows", "Row 11")
        .assert_query_string_missing("page")
        .click("button[rel=next]")
        .wait_for_text_in("@rows", "Row 11")
        .assert_query_string_has_value("page", "2")
        .click("button[wire\\:click=\"gotoPage(4, 'page')\"]")
        .wait_for_text_in("@rows", "Row 31")
        .assert_query_string_has_value("page", "4")
        .click("button[rel=prev]")
        .wait_for_text_in("@rows", "Row 21")
        .assert_query_string_has_value("page", "3")
        // Each turn is an entry of the history...
        .back()
        .wait_for_text_in("@rows", "Row 31")
        .back()
        .wait_for_text_in("@rows", "Row 11")
        .assert_query_string_has_value("page", "2")
        // ...and a page loads on the page its URL names.
        .visit("/b2/listing?page=10")
        .assert_see_in("@rows", "Row 95")
        .assert_dont_see_in("@rows", "Row 90")
        .assert_script("Livewire.first().paginators.page", 10)
        .visit("/b2/listing?page=nonsense")
        .assert_see_in("@rows", "Row 10")
        .assert_no_console_errors()
        .await;
}

#[derive(Debug, Default, Component)]
pub struct Exporter {
    pub exports: u32,
}

#[component(name = "b2.exporter")]
impl Exporter {
    #[action]
    fn export(&mut self) -> Download {
        self.exports += 1;
        Download::new("../orders<1>.csv", "id,total\n1,20\n").content_type("text/csv")
    }
}

/// Catches what livewire.js would save: the blob it makes, and the link it clicks.
const CATCH_DOWNLOADS: &str = "
    window.saved = [];
    const createObjectURL = URL.createObjectURL;
    URL.createObjectURL = function (blob) {
        blob.text().then((text) => window.saved.push({ type: blob.type, text }));
        return createObjectURL.call(URL, blob);
    };
    const click = HTMLAnchorElement.prototype.click;
    HTMLAnchorElement.prototype.click = function () {
        if (this.hasAttribute('download')) {
            window.savedAs = this.download;
            return;
        }
        return click.call(this);
    };
";

#[laravel::test(app = phase2_app)]
async fn an_action_that_returns_a_file_has_the_browser_save_it(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/exporter")
        .run_script(CATCH_DOWNLOADS)
        .click("@export")
        .wait_for_text_in("@exports", "Exports: 1")
        .wait_until("window.saved.length === 1")
        .assert_script("window.savedAs", "orders1.csv")
        .assert_script("window.saved[0].type", "text/csv")
        .assert_script("window.saved[0].text", "id,total\n1,20\n")
        .assert_no_console_errors()
        .await;
}

#[derive(Debug, Default, Component)]
pub struct Board {
    pub kinds: Vec<String>,
    pub refreshed: u32,
}

#[component(name = "b2.board")]
impl Board {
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

    fn render(&mut self) -> laravel::Result<View> {
        let mut widgets = String::new();
        for kind in &self.kinds {
            let child = laravel_livewire::child("b2.gauge")
                .key(format!("gauge-{kind}"))
                .param("kind", kind)
                .html()?;
            widgets.push_str(&format!("<article>{child}</article>"));
        }
        Ok(view("livewire.b2.board", data! { widgets }))
    }
}

#[derive(Debug, Default, Component)]
pub struct Gauge {
    #[locked]
    pub kind: String,
    pub clicks: u32,
}

#[component(name = "b2.gauge")]
impl Gauge {
    #[action]
    fn click(&mut self) {
        self.clicks += 1;
    }
}

#[laravel::test(app = phase2_app)]
async fn children_that_rust_places_live_inside_their_parent(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/board")
        .assert_script("Livewire.all().length", 3)
        .assert_see_in("@gauge-sales-clicks", "sales: 0")
        .click("@gauge-sales-click")
        .wait_for_text_in("@gauge-sales-clicks", "sales: 1")
        // The parent renders again, and its children stay as they are...
        .click("@refresh")
        .wait_for_text_in("@refreshed", "Refreshed: 1")
        .assert_see_in("@gauge-sales-clicks", "sales: 1")
        .assert_see_in("@gauge-visitors-clicks", "visitors: 0")
        // ...a new one mounts beside them...
        .click("@add")
        .wait_for("@gauge-orders")
        .assert_script("Livewire.all().length", 4)
        .assert_see_in("@gauge-sales-clicks", "sales: 1")
        .click("@gauge-orders-click")
        .wait_for_text_in("@gauge-orders-clicks", "orders: 1")
        // ...and each knows its parent.
        .assert_script(
            "Livewire.all().filter((component) => component.name === 'b2.gauge').every((gauge) => gauge.parent && gauge.parent.name === 'b2.board')",
            true,
        )
        .assert_no_console_errors()
        .await;
}

/// A helper that has no component at hand.
fn toast(message: &str) -> laravel::Result<()> {
    if let Some(component) = laravel_livewire::current() {
        component.dispatch("toast").with("message", message);
        component.effect("partials", json!({ "cell-1": "<td>1</td>" }))?;
    }
    Ok(())
}

#[derive(Debug, Default, Component)]
pub struct Toaster {
    pub saves: u32,
}

#[component(name = "b2.toaster")]
impl Toaster {
    #[action]
    fn save(&mut self) -> laravel::Result<()> {
        self.saves += 1;
        toast("Saved.")
    }
}

#[laravel::test(app = phase2_app)]
async fn the_current_component_dispatches_and_sends_effects_of_its_own(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/b2/toaster")
        .click("@save")
        .wait_for_text_in("@saves", "Saves: 1")
        .wait_for_text_in("@toast", "Saved.")
        .assert_script("window.partials['cell-1']", "<td>1</td>")
        .assert_no_console_errors()
        .await;
}
