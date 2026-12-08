//! The examples of the README's sections that 0.2 added, copied as they are, in a booted
//! application: what the README says they do, they do. `ShowPosts` reads the tests' own `Post`
//! model, and `Dashboard` gets a `Widget` to show.

#![allow(
    clippy::unused_self,
    clippy::unused_async,
    clippy::needless_pass_by_value
)]

use laravel::Application;
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel::http::{Next, Request, Response, middleware};
use laravel::model::create;
use laravel::pagination::{Paginator, SimplePaginator};
use laravel::routing::Params;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Download, Livewire, Page, Paginators};
use serde_json::{Value, json};

use crate::support::{self, Post};
use crate::{payload, snapshot_attribute};

// "Pages that a handler sets up"...

#[derive(Default, Component)]
pub struct ListRecords {
    #[locked]
    pub resource: String,
    pub search: String,
}

#[component]
impl ListRecords {
    fn mount(&mut self, resource: String) {
        self.resource = resource;
    }
}

async fn posts(request: Request) -> laravel::Result<Response> {
    Page::<ListRecords>::new()
        .param("resource", "posts")
        .layout("layouts.admin", data! { section => "Posts" })
        .render(request)
        .await
}

async fn users(request: Request) -> laravel::Result<Response> {
    Page::<ListRecords>::new()
        .param("resource", "users")
        .layout("layouts.admin", data! { section => "Users" })
        .render(request)
        .await
}

// "Downloads"...

#[derive(Default, Component)]
pub struct ExportOrders {
    pub year: i32,
}

#[component]
impl ExportOrders {
    #[action]
    fn export(&self) -> Download {
        let csv = format!("year,total\n{},1200\n", self.year);

        Download::new(format!("orders-{}.csv", self.year), csv).content_type("text/csv")
    }
}

// "Names for the browser"...

#[derive(Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct OrdersTable {
    #[validate(max_length(50))]
    pub table_search: String,
    #[locked]
    pub is_table_loaded: bool,
    #[livewire(name = "data")]
    pub selected_records: Vec<String>,
}

#[component(rename_all = "camelCase")]
impl OrdersTable {
    #[action]
    fn load_table(&mut self) {
        self.is_table_loaded = true;
    }

    #[action(name = "forceRender")]
    fn render_again(&mut self) {}

    #[on("record-saved")]
    fn select_record(&mut self, record_key: String) {
        self.selected_records.push(record_key);
    }

    #[computed]
    fn selected_count(&self) -> usize {
        self.selected_records.len()
    }

    fn updated_table_search(&mut self) {
        self.is_table_loaded = false;
    }
}

// "Without the component at hand"...

/// Shows a toast, from wherever an action calls it.
pub fn notify(message: &str) {
    if let Some(component) = laravel_livewire::current() {
        component.dispatch("notify").with("message", message);
    }
}

#[derive(Default, Component)]
pub struct SaveSettings {
    pub saves: u32,
}

#[component]
impl SaveSettings {
    #[action]
    fn save(&mut self) {
        // Store the settings...

        self.saves += 1;
        notify("Saved.");
    }
}

// "Effects of your own"...

#[derive(Default, Component)]
pub struct PriceTable {
    pub discount: u32,
}

#[component]
impl PriceTable {
    #[action]
    fn apply(&mut self, discount: u32) -> laravel::Result<()> {
        // The page may send any number: no discount is larger than the price.
        let discount = discount.min(100);
        self.discount = discount;
        self.effect(
            "totals",
            json!({ "net": 100 - discount, "gross": 120 - discount }),
        )?;
        self.skip_render();
        Ok(())
    }
}

// "Children placed by Rust code"...

#[derive(Default, Component)]
pub struct Dashboard {
    pub widgets: Vec<String>,
}

#[component]
impl Dashboard {
    fn mount(&mut self) {
        self.widgets = vec!["sales".to_owned(), "visitors".to_owned()];
    }

    fn render(&self) -> laravel::Result<View> {
        let mut grid = String::new();
        for widget in &self.widgets {
            let child = laravel_livewire::child("widget")
                .key(format!("widget-{widget}"))
                .param("kind", widget)
                .html()?;
            grid.push_str(&format!("<section>{child}</section>"));
        }
        Ok(view("livewire.dashboard", data! { grid }))
    }
}

#[derive(Default, Component)]
pub struct Widget {
    pub kind: String,
}

#[component]
impl Widget {}

// "The query string"...

#[derive(Default, Component)]
pub struct SearchOrders {
    #[url]
    pub search: String,
    #[url(as = "s", history)]
    pub status: String,
    #[url(keep)]
    pub sort: String,
    #[url(except = 25)]
    pub per_page: u32,
    #[url(as = "action")]
    #[locked]
    pub default_action: Option<String>,
}

#[component]
impl SearchOrders {
    fn mount(&mut self) {
        if self.per_page == 0 {
            self.per_page = 25;
        }
        if self.sort.is_empty() {
            self.sort = "newest".to_owned();
        }
    }
}

// "Pagination"...

#[derive(Default, Component)]
pub struct ShowPosts {
    #[url]
    pub paginators: Paginators,
    pub search: String,
}

#[component(pagination)]
impl ShowPosts {
    #[computed]
    async fn posts(&self) -> laravel::Result<Paginator<Post>> {
        Post::query()
            .filter(Post::title.contains(&self.search))
            .order_by(Post::id)
            .paginate(10)
            .page(self.paginators.current("page"))
            .await
    }

    fn updated_search(&mut self) {
        self.paginators.reset_page("page");
    }
}

/// Two lists on one page, as the README names them.
#[derive(Component)]
pub struct ShowThreads {
    #[url]
    pub paginators: Paginators,
}

impl Default for ShowThreads {
    fn default() -> Self {
        Self {
            paginators: Paginators::named(["posts", "comments"]),
        }
    }
}

#[component(pagination)]
impl ShowThreads {
    #[computed]
    fn comments(&self) -> Paginator<u64> {
        let page = self.paginators.current("comments");
        Paginator::new(vec![page * 10], 50, 10, page)
    }
}

/// The same list from `simple_paginate`, which only knows whether another page follows.
#[derive(Default, Component)]
pub struct SimplePosts {
    pub paginators: Paginators,
}

#[component(pagination)]
impl SimplePosts {
    #[computed]
    async fn posts(&self) -> laravel::Result<SimplePaginator<Post>> {
        Post::query()
            .order_by(Post::id)
            .simple_paginate(10)
            .page(self.paginators.current("page"))
            .await
    }
}

// "Persistent middleware", from a package's provider...

#[middleware]
pub async fn panel_access(request: Request, next: Next) -> laravel::Result<Response> {
    let role = request.session()?.get::<String>("role");
    laravel::abort_unless(role.as_deref() == Some("admin"), 403)?;
    Ok(next.run(request).await)
}

pub struct PanelServiceProvider;

impl ServiceProvider for PanelServiceProvider {
    fn register(&self, app: &mut Registrar) {
        laravel_livewire::persistent_middleware(app, panel_access);
    }
}

// "Keys in templates", with Blade's marks...

#[derive(Default, Component)]
pub struct EditName {
    #[validate(required)]
    pub name: String,
}

#[component]
impl EditName {}

async fn become_role(
    Params(role): Params<String>,
    request: Request,
) -> laravel::Result<&'static str> {
    request.session()?.put("role", role);
    Ok("ok")
}

fn create() -> Application {
    support::configure()
        .with_providers(|providers| {
            providers.add(PanelServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/admin/posts", posts);
                route.get("/admin/users", users);
                route.get("/panel/role/{role}", become_role);
                route.get("/panel/posts", posts).middleware(panel_access);
                route.get("/orders", laravel_livewire::page::<SearchOrders>);
            });
        })
        .create()
}

fn data_of(page: &TestResponse) -> Value {
    serde_json::from_str::<Value>(&snapshot_attribute(&page.text())).unwrap()["data"].clone()
}

#[laravel::test(app = create)]
async fn one_component_serves_the_routes_its_handlers_set_up(app: Application) {
    let page = app.get("/admin/posts?resource=users&search=typed").await;
    page.assert_ok()
        .assert_see_html("<title>Posts</title>")
        .assert_see_html("<nav>Posts</nav>")
        .assert_see_html("<h1>posts</h1>");
    // The query string names no `#[url]` property here, and can't replace the handler's value.
    assert_eq!(data_of(&page)["resource"], "posts");
    assert_eq!(data_of(&page)["search"], "");

    let page = app.get("/admin/users").await;
    page.assert_ok()
        .assert_see_html("<nav>Users</nav>")
        .assert_see_html("<h1>users</h1>");
    // An update of the page doesn't pass the handler, and can't change what it gave.
    let update = |updates: Value| {
        app.post("/livewire/update")
            .with_cookies_from(&page)
            .json(payload(
                &snapshot_attribute(&page.text()),
                updates,
                json!([]),
            ))
    };
    update(json!({ "search": "taylor" })).await.assert_ok();
    update(json!({ "resource": "posts" }))
        .await
        .assert_status(419);
}

#[laravel::test(app = create)]
async fn an_action_returns_a_download(app: Application) {
    let mut export = Livewire::test::<ExportOrders>(&app)
        .with("year", 2026)
        .await;
    export.call("export", ()).await.assert_ok();
    assert_eq!(
        export.effects()["download"],
        json!({
            "name": "orders-2026.csv",
            "content": "eWVhcix0b3RhbAoyMDI2LDEyMDAK",
            "contentType": "text/csv",
        })
    );
}

#[laravel::test(app = create)]
async fn names_are_spelled_for_the_browser(app: Application) {
    let mut table = Livewire::test::<OrdersTable>(&app).await;
    table
        .assert_see("0 selected, not loaded")
        .assert_set("tableSearch", "")
        .assert_set("isTableLoaded", false);

    table
        .call("loadTable", ())
        .await
        .assert_see("0 selected, loaded");
    table.call("forceRender", ()).await.assert_ok();
    table
        .dispatch("record-saved", json!({ "recordKey": "41" }))
        .await
        .assert_set("data", json!(["41"]))
        .assert_see("1 selected, loaded");
    // The hook named after the field runs, and a message calls the field by its words.
    table
        .set("tableSearch", "x".repeat(51))
        .await
        .assert_see("not loaded")
        .assert_has_error_message(
            "tableSearch",
            "The table search field must not be greater than 50 characters.",
        );

    // The names in Rust don't exist for the page.
    table.set("table_search", "shoes").await.assert_status(404);
    table.call("load_table", ()).await.assert_status(404);
}

#[laravel::test(app = create)]
async fn a_helper_dispatches_from_the_component_that_runs(app: Application) {
    notify("Nobody is listening.");

    let mut settings = Livewire::test::<SaveSettings>(&app).await;
    settings
        .call("save", ())
        .await
        .assert_see("Saved 1 times")
        .assert_dispatched_with("notify", json!({ "message": "Saved." }));
}

#[laravel::test(app = create)]
async fn an_effect_of_ones_own_is_sent_without_a_render(app: Application) {
    let mut prices = Livewire::test::<PriceTable>(&app).await;
    prices.call("apply", 10).await.assert_ok();
    assert_eq!(
        prices.effects()["totals"],
        json!({ "net": 90, "gross": 110 })
    );
    assert!(prices.effects().get("html").is_none());

    // The page chooses the number: one larger than the price is the whole price, where the
    // README's subtraction used to overflow and fail the request.
    prices
        .call("apply", 200)
        .await
        .assert_ok()
        .assert_set("discount", 100);
    assert_eq!(prices.effects()["totals"], json!({ "net": 0, "gross": 20 }));
}

#[laravel::test(app = create)]
async fn rust_places_children_in_the_html_it_builds(app: Application) {
    let dashboard = Livewire::test::<Dashboard>(&app).await;
    dashboard
        .assert_see("Dashboard")
        .assert_see("The sales widget")
        .assert_see("The visitors widget");
    let html = dashboard.html();
    assert_eq!(html.matches("<section><p wire:").count(), 2);
    let snapshot: Value = serde_json::from_str(dashboard.snapshot().unwrap()).unwrap();
    let children = snapshot["memo"]["children"].as_object().unwrap();
    assert!(children.contains_key("widget-sales") && children.contains_key("widget-visitors"));
}

#[laravel::test(app = create)]
async fn url_properties_start_from_the_address(app: Application) {
    let page = app.get("/orders?search=shoes&s=open").await;
    page.assert_ok()
        .assert_see("shoes, open, newest, 25 a page");

    let orders = Livewire::test::<SearchOrders>(&app)
        .with_query("per_page", "50")
        .with_query("action", "edit")
        .with_query("sort", "oldest")
        .await;
    orders
        .assert_set("per_page", 50)
        .assert_set("default_action", "edit")
        .assert_set("sort", "oldest");
    assert_eq!(
        orders.effects()["url"],
        json!({
            "search": { "as": "search", "use": "replace", "alwaysShow": false, "except": null },
            "status": { "as": "s", "use": "push", "alwaysShow": false, "except": null },
            "sort": { "as": "sort", "use": "replace", "alwaysShow": true, "except": null },
            "per_page": { "as": "per_page", "use": "replace", "alwaysShow": false, "except": 25 },
            "default_action": { "as": "action", "use": "replace", "alwaysShow": false, "except": null },
        })
    );

    // A value that doesn't fit is left out, and a locked one stays as the address set it.
    let mut orders = Livewire::test::<SearchOrders>(&app)
        .with_query("per_page", "many")
        .with_query("action", "edit")
        .await;
    orders.assert_set("per_page", 25);
    orders
        .set("default_action", "delete")
        .await
        .assert_status(419);
}

#[laravel::test(app = create)]
async fn pages_of_a_query_turn(app: Application) -> laravel::Result<()> {
    for number in 1..=25 {
        let title = if number % 5 == 0 {
            format!("Fifth {number:02}")
        } else {
            format!("Post {number:02}")
        };
        create!(Post {
            title: title,
            body: "A body",
            secret: "s3cret"
        })
        .await?;
    }

    let mut posts = Livewire::test::<ShowPosts>(&app)
        .with_query("page", "2")
        .await;
    posts
        .assert_ok()
        .assert_see("Post 11")
        .assert_see("Fifth 20")
        .assert_dont_see("Fifth 10")
        .assert_dont_see("Post 21")
        .assert_see_html("wire:click=\"gotoPage(3, 'page')\"");
    assert_eq!(
        posts.effects()["url"]["paginators.page"],
        json!({ "as": "page", "use": "push", "alwaysShow": false, "except": null })
    );

    posts
        .call("nextPage", "page")
        .await
        .assert_see("Post 21")
        .assert_dont_see("Fifth 20");
    posts
        .call("previousPage", "page")
        .await
        .assert_see("Post 11");
    posts
        .call("gotoPage", (1, "page"))
        .await
        .assert_see("Post 01");
    // A search starts again from the first page.
    posts.call("gotoPage", (2, "page")).await.assert_ok();
    posts
        .set("search", "Fifth")
        .await
        .assert_set("paginators.page", 1)
        .assert_see("Fifth 05")
        .assert_see("Fifth 25")
        .assert_dont_see("Post 01");

    // Two lists, each with its own name in the links.
    let mut threads = Livewire::test::<ShowThreads>(&app)
        .with_query("comments", "3")
        .await;
    threads
        .assert_see("1 and 3")
        .assert_see_html("wire:click=\"nextPage('comments')\"");
    threads
        .call("nextPage", "comments")
        .await
        .assert_see("1 and 4");
    let mut paginators = Paginators::named(["posts", "comments"]);
    paginators.set_page("comments", 3);
    assert_eq!(paginators.current("posts"), 1);
    assert_eq!(paginators.current("comments"), 3);

    // A paginator without a count gets two buttons, and the last page nothing after it.
    let previous =
        "rel=\"prev\" wire:click=\"previousPage('page')\" wire:loading.attr=\"disabled\"";
    let next = "rel=\"next\" wire:click=\"nextPage('page')\" wire:loading.attr=\"disabled\"";
    let mut simple = Livewire::test::<SimplePosts>(&app).await;
    simple
        .assert_see("Post 01")
        .assert_dont_see("Post 11")
        .assert_see_html(&format!("{previous} disabled>"))
        .assert_see_html(&format!("{next}>"))
        .assert_dont_see_html("gotoPage");
    simple.call("nextPage", "page").await.assert_see("Post 11");
    simple
        .call("nextPage", "page")
        .await
        .assert_see("Post 21")
        .assert_see_html(&format!("{previous}>"))
        .assert_see_html(&format!("{next} disabled>"));
    Ok(())
}

#[laravel::test(app = create)]
async fn a_packages_provider_makes_its_middleware_persistent(app: Application) {
    app.get("/panel/posts").await.assert_status(403);

    let login = app.get("/panel/role/admin").await;
    let page = app.get("/panel/posts").with_cookies_from(&login).await;
    page.assert_ok();
    let update = |cookies: &TestResponse| {
        app.post("/livewire/update")
            .with_cookies_from(cookies)
            .json(payload(
                &snapshot_attribute(&page.text()),
                json!({ "search": "x" }),
                json!([]),
            ))
    };
    update(&page).await.assert_ok();
    let demoted = app.get("/panel/role/guest").with_cookies_from(&page).await;
    update(&demoted).await.assert_status(403);
}

#[laravel::test(app = create)]
async fn blades_marks_surround_a_block(app: Application) {
    // Both marks are there while the block renders nothing...
    let mut name = Livewire::test::<EditName>(&app).await;
    name.assert_see_html("<!--[if BLOCK]><![endif]--><!--[if ENDBLOCK]><![endif]-->");
    // ...and around what it renders.
    name.set("name", "")
        .await
        .assert_see_html("<span class=\"error\">");
    let html = name.html();
    let block = html.find("<!--[if BLOCK]><![endif]-->").unwrap();
    let message = html.find("<span class=\"error\">").unwrap();
    let end = html.find("<!--[if ENDBLOCK]><![endif]-->").unwrap();
    let field = html.find("<input").unwrap();
    assert!(block < message && message < end && end < field);
}
