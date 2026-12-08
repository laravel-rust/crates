//! The README's examples, copied as they are, in a booted application: what the README says they
//! do, they do. The README also names the hash of every file in `dist/`.
//!
//! `EditInvoice` and `DeleteProject` leave out their `authorize` hooks, which need logged-in
//! users: the scratch application runs those, and `review.rs` tests the hook itself.

#![allow(
    clippy::unused_self,
    clippy::unused_async,
    clippy::needless_pass_by_value
)]

use laravel::Application;
use laravel::http::Request;
use laravel::testing::prelude::*;
use laravel::validation::invalid;
use laravel::view::{View, data, view};
use laravel_livewire::Livewire;
use laravel_livewire::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::support;

// "Making a component"...

#[derive(Default, Component)]
pub struct CreatePost {
    pub title: String,
    pub content: String,
}

#[component]
impl CreatePost {
    #[action]
    fn save(&mut self) {
        // Store the post...

        self.reset(&[]);
    }
}

#[derive(Default, Component)]
pub struct InvoiceList {
    pub year: i32,
}

#[component]
impl InvoiceList {
    fn render(&self) -> View {
        view(
            "billing.invoices",
            data! { heading => format!("Invoices of {}", self.year) },
        )
    }
}

// "Full-page components"...

#[derive(Default, Component)]
pub struct ShowOrders {
    pub status: String,
}

#[component(title = "Orders")]
impl ShowOrders {}

#[derive(Default, Component)]
pub struct ShowTicket {
    pub number: u32,
}

#[component(layout = "layouts.support")]
impl ShowTicket {
    fn title(&self) -> String {
        format!("Ticket #{}", self.number)
    }
}

// "Properties"...

#[derive(Clone, Default, Serialize, Deserialize, Wireable)]
pub struct Address {
    pub street: String,
    pub city: String,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, Wireable)]
#[serde(rename_all = "lowercase")]
pub enum Plan {
    #[default]
    Free,
    Pro,
}

#[derive(Default, Component)]
pub struct EditCustomer {
    pub name: String,
    pub age: Option<u32>,
    pub plan: Plan,
    pub credit: Option<laravel::numeric::Decimal>,
    pub renews_on: Option<laravel::time::civil::Date>,
    pub tags: Vec<String>,
    pub address: Address,
}

#[component]
impl EditCustomer {}

#[derive(Default, Component)]
pub struct EditInvoice {
    #[locked]
    pub invoice_id: i64,
    pub note: String,
}

#[component]
impl EditInvoice {}

#[derive(Default, Component)]
pub struct NewsletterForm {
    pub email: String,
    pub topics: Vec<String>,
}

#[component]
impl NewsletterForm {
    #[action]
    async fn suggest(&mut self) -> laravel::Result<()> {
        self.fill(json!({ "topics": ["releases", "security"] }))
            .await
    }

    #[action]
    fn clear(&mut self) {
        self.reset(&["email", "topics"]);
    }
}

// "Actions"...

#[derive(Default, Component)]
pub struct ShoppingCart {
    pub lines: Vec<(i64, u32)>,
    pub language: String,
}

#[component]
impl ShoppingCart {
    #[action]
    fn add(&mut self, product_id: i64, quantity: u32) -> usize {
        self.lines.push((product_id, quantity));
        self.lines.len()
    }

    #[action]
    async fn remove(&mut self, index: usize) -> laravel::Result<()> {
        if index >= self.lines.len() {
            return Err(laravel::abort(404));
        }
        self.lines.remove(index);
        Ok(())
    }

    #[action]
    fn detect_language(&mut self, request: &Request) {
        self.language = request.header("accept-language").unwrap_or("en").to_owned();
    }
}

#[derive(Default, Component)]
pub struct ArticleReader {
    pub read_to_end: bool,
}

#[component]
impl ArticleReader {
    #[renderless]
    #[action]
    fn mark_read(&mut self) {
        self.read_to_end = true;
    }
}

// "Computed properties"...

const COLOURS: [&str; 5] = ["amber", "blue", "crimson", "green", "indigo"];

#[derive(Default, Component)]
pub struct ColourPicker {
    pub search: String,
}

#[component]
impl ColourPicker {
    #[computed]
    fn matches(&self) -> Vec<&'static str> {
        COLOURS
            .into_iter()
            .filter(|colour| colour.contains(self.search.as_str()))
            .collect()
    }

    #[action]
    fn pick_first(&mut self) {
        if let Some(first) = self.matches().first() {
            self.search = (*first).to_owned();
            self.forget_computed("matches");
        }
    }
}

// "Lifecycle hooks"...

#[derive(Default, Component)]
pub struct ChooseUsername {
    pub username: String,
    pub changes: u32,
}

#[component]
impl ChooseUsername {
    fn mount(&mut self, username: Option<String>) {
        self.username = username.unwrap_or_default();
    }

    fn updating_username(&mut self, value: &Value) -> laravel::Result<()> {
        if value.as_str().is_some_and(|name| name.contains(' ')) {
            invalid!(username => "A username can't have spaces.");
        }
        Ok(())
    }

    fn updated_username(&mut self) {
        self.username = self.username.to_lowercase();
        self.changes += 1;
    }
}

// "Validation"...

#[derive(Default, Component)]
pub struct ContactUs {
    #[validate(required, min_length(3))]
    pub name: String,
    #[validate(required, email)]
    pub email: String,
    #[validate(required, max_length(1000))]
    pub message: String,
}

#[component]
impl ContactUs {
    #[action]
    async fn send(&mut self) -> laravel::Result<()> {
        self.validate().await?;

        // Send the message...

        self.flash("status", "Thanks, we'll be in touch.");
        self.reset(&[]);
        Ok(())
    }
}

#[derive(Clone, Default, Serialize, Deserialize, laravel::validation::Validate, Wireable)]
pub struct ArticleForm {
    #[validate(required, max_length(120))]
    pub title: String,
    #[validate(required)]
    pub body: String,
}

#[derive(Default, Component)]
pub struct WriteArticle {
    #[validate]
    pub form: ArticleForm,
}

#[component]
impl WriteArticle {
    #[action]
    async fn publish(&mut self) -> laravel::Result<()> {
        self.validate().await?;

        // Store self.form...

        self.reset(&["form"]);
        Ok(())
    }
}

// "Events"...

#[derive(Default, Component)]
pub struct CommentForm {
    pub post_id: i64,
    pub body: String,
}

#[component]
impl CommentForm {
    #[action]
    fn post(&mut self) {
        // Store the comment...

        self.dispatch("comment-posted")
            .with("post_id", self.post_id);
        self.body.clear();
    }
}

#[derive(Default, Component)]
pub struct CommentCounter {
    pub post_id: i64,
    pub count: u32,
}

#[component]
impl CommentCounter {
    #[on("comment-posted")]
    fn count_one(&mut self, post_id: i64) {
        if post_id == self.post_id {
            self.count += 1;
        }
    }
}

// "Nested components"...

#[derive(Clone, Default, Serialize, Deserialize, Wireable)]
pub struct ChecklistEntry {
    pub id: i64,
    pub label: String,
}

#[derive(Default, Component)]
pub struct Checklist {
    pub items: Vec<ChecklistEntry>,
}

#[component]
impl Checklist {
    #[on("item-done")]
    fn remove(&mut self, id: i64) {
        self.items.retain(|item| item.id != id);
    }

    #[action]
    fn sort(&mut self) {
        self.items.sort_by(|a, b| a.label.cmp(&b.label));
    }
}

#[derive(Default, Component)]
pub struct ChecklistItem {
    #[locked]
    pub item_id: i64,
    pub label: String,
}

#[component]
impl ChecklistItem {
    #[action]
    fn done(&self) {
        self.dispatch("item-done")
            .with("id", self.item_id)
            .to::<Checklist>();
    }
}

// "Redirects and flash messages"...

#[derive(Default, Component)]
pub struct DeleteProject {
    #[locked]
    pub project_id: i64,
}

#[component]
impl DeleteProject {
    #[action]
    fn delete(&mut self) {
        // Delete the project...

        self.flash("status", "The project was deleted.");
        self.redirect("/projects");
    }
}

/// Not in the README: a component that redirects from `mount`, as the README says it may.
#[derive(Default, Component)]
pub struct GoneAway {}

#[component]
impl GoneAway {
    fn mount(&self) {
        self.redirect("/status");
    }
}

// "Errors"...

#[derive(Default, Component)]
pub struct ImportContacts {
    pub unavailable: bool,
}

#[component]
impl ImportContacts {
    #[action]
    async fn import(&mut self) -> laravel::Result<()> {
        Err(laravel::abort_with(503, "The address book is unavailable."))
    }

    fn exception(&mut self, error: &laravel::Error) -> bool {
        if error.status() == 503 {
            self.unavailable = true;
            return true;
        }
        false
    }
}

fn create() -> Application {
    support::configure()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/orders/{status}", laravel_livewire::page::<ShowOrders>);
                route.get("/tickets/{number}", laravel_livewire::page::<ShowTicket>);
                route.get("/gone", laravel_livewire::page::<GoneAway>);
            });
        })
        .create()
}

// "Testing your application", as the README has it, but for the tests' own counter...
#[laravel::test(app = create)]
async fn the_counter_counts(app: Application) {
    let mut counter = Livewire::test::<support::Counter>(&app).await;

    counter.assert_set("count", 0).assert_see("0");

    counter
        .call("increment", ())
        .await
        .assert_set("count", 1)
        .assert_see("1");
}

#[laravel::test(app = create)]
async fn components_render_their_views(app: Application) {
    let mut post = Livewire::test::<CreatePost>(&app).await;
    post.assert_see_html("wire:submit=\"save\"")
        .assert_see_html("<textarea id=\"content\" wire:model=\"content\">");
    post.set("title", "Hello")
        .await
        .assert_set("title", "Hello");
    post.call("save", ())
        .await
        .assert_set("title", "")
        .assert_set("content", "");

    Livewire::test::<InvoiceList>(&app)
        .with("year", 2026)
        .await
        .assert_see("Invoices of 2026");
}

#[laravel::test(app = create)]
async fn full_page_components_take_route_parameters_and_titles(app: Application) {
    app.get("/orders/open")
        .await
        .assert_ok()
        .assert_see("<title>Orders</title>")
        .assert_see("Orders: open")
        .assert_see_html("wire:navigate");
    app.get("/tickets/42")
        .await
        .assert_ok()
        .assert_see("<title>Ticket #42</title>")
        .assert_see_html("<body class=\"support\">")
        .assert_see("Ticket 42");
    // "A route parameter that doesn't fit its type ... is a `404`".
    app.get("/tickets/forty-two").await.assert_not_found();
}

#[laravel::test(app = create)]
async fn form_input_is_read_the_way_a_form_means_it(app: Application) {
    let mut customer = Livewire::test::<EditCustomer>(&app).await;
    customer.set("age", "42").await.assert_set("age", 42);
    customer.set("age", "").await.assert_set("age", Value::Null);
    customer
        .set("age", "forty")
        .await
        .assert_set("age", Value::Null);
    customer.assert_has_error_message("age", "The age field must be an integer.");
    customer.assert_see("The age field must be an integer.");
    customer
        .set("age", "7")
        .await
        .assert_has_no_errors(&["age"])
        .assert_set("age", 7);
    customer.set("plan", "pro").await.assert_set("plan", "pro");
    customer
        .set("address.city", "Lahore")
        .await
        .assert_set("address.city", "Lahore");
    customer
        .set("credit", "12.50")
        .await
        .assert_set("credit", "12.50");
    customer
        .set("renews_on", "2027-01-31")
        .await
        .assert_set("renews_on", "2027-01-31");
    customer
        .set("tags.0", "vip")
        .await
        .assert_set("tags", json!(["vip"]));
}

#[laravel::test(app = create)]
async fn locked_properties_and_fill_and_reset(app: Application) {
    let mut invoice = Livewire::test::<EditInvoice>(&app)
        .with("invoice_id", 9)
        .await;
    invoice.assert_see("Invoice 9");
    invoice.set("invoice_id", 10).await.assert_status(419);

    let mut newsletter = Livewire::test::<NewsletterForm>(&app).await;
    newsletter.set("email", "taylor@example.com").await;
    newsletter
        .call("suggest", ())
        .await
        .assert_set("topics", json!(["releases", "security"]))
        .assert_set("email", "taylor@example.com")
        .assert_see("Topics: releases, security");
    newsletter
        .call("clear", ())
        .await
        .assert_set("topics", json!([]))
        .assert_set("email", "");
}

#[laravel::test(app = create)]
async fn actions_take_parameters_and_the_request(app: Application) {
    let mut cart = Livewire::test::<ShoppingCart>(&app)
        .with_request(|request| request.header("accept-language", "nl"))
        .await;
    cart.call("add", (42, 1)).await.assert_returned(1);
    cart.call("add", (7, 3))
        .await
        .assert_returned(2)
        .assert_count("lines", 2);
    cart.call("remove", 5).await.assert_not_found();
    cart.call("remove", 0)
        .await
        .assert_ok()
        .assert_set("lines", json!([[7, 3]]));
    cart.call("add", ("not a number", 1))
        .await
        .assert_status(400);
    cart.call("detect_language", ())
        .await
        .assert_set("language", "nl");

    let mut reader = Livewire::test::<ArticleReader>(&app).await;
    reader.assert_see("Unread");
    reader
        .call("mark_read", ())
        .await
        .assert_set("read_to_end", true);
    assert!(
        !reader.effects().contains_key("html"),
        "a renderless action leaves the HTML as it is"
    );
}

#[laravel::test(app = create)]
async fn computed_properties_can_be_forgotten(app: Application) {
    let mut picker = Livewire::test::<ColourPicker>(&app).await;
    picker
        .set("search", "r")
        .await
        .assert_see("amber")
        .assert_see("crimson")
        .assert_see("green")
        .assert_dont_see("blue");
    picker
        .call("pick_first", ())
        .await
        .assert_set("search", "amber")
        .assert_see("amber")
        .assert_dont_see("crimson");
    let snapshot: Value = serde_json::from_str(picker.snapshot().unwrap()).unwrap();
    assert!(
        snapshot["data"].get("matches").is_none(),
        "computed values never reach the browser"
    );
}

#[laravel::test(app = create)]
async fn property_hooks_can_refuse_a_change(app: Application) {
    let mut username = Livewire::test::<ChooseUsername>(&app)
        .with("username", "taylor")
        .await;
    username
        .set("username", "Taylor Otwell")
        .await
        .assert_ok()
        .assert_set("username", "taylor")
        .assert_set("changes", 0)
        .assert_has_error_message("username", "A username can't have spaces.")
        .assert_see("A username can");
    username
        .set("username", "TaylorOtwell")
        .await
        .assert_set("username", "taylorotwell")
        .assert_set("changes", 1)
        .assert_has_no_errors(&[]);
}

#[laravel::test(app = create)]
async fn validation_fills_the_error_bag_and_flashes_on_success(app: Application) {
    let mut contact = Livewire::test::<ContactUs>(&app).await;
    contact
        .call("send", ())
        .await
        .assert_ok()
        .assert_has_errors(&["name", "email", "message"])
        .assert_see("The name field is required.");

    // A property with rules is checked when it changes, alone...
    contact
        .set("email", "nope")
        .await
        .assert_has_errors(&["email", "name", "message"]);
    contact
        .set("email", "taylor@example.com")
        .await
        .assert_has_no_errors(&["email"])
        .assert_has_errors(&["name"]);

    contact.set("name", "Taylor").await;
    contact.set("message", "Hello").await;
    contact
        .call("send", ())
        .await
        .assert_has_no_errors(&[])
        .assert_see("be in touch.")
        .assert_set("name", "");

    let mut article = Livewire::test::<WriteArticle>(&app).await;
    article
        .call("publish", ())
        .await
        .assert_has_errors(&["form.title", "form.body"]);
    article.assert_see("required");
    article.set("form.title", "Livewire in Rust").await;
    article.set("form.body", "It works.").await;
    article
        .call("publish", ())
        .await
        .assert_has_no_errors(&[])
        .assert_set("form.title", "");
}

#[laravel::test(app = create)]
async fn events_reach_their_listeners(app: Application) {
    let mut form = Livewire::test::<CommentForm>(&app).with("post_id", 7).await;
    form.set("body", "Nice").await;
    form.call("post", ())
        .await
        .assert_dispatched_with("comment-posted", json!({ "post_id": 7 }))
        .assert_set("body", "");

    let mut counter = Livewire::test::<CommentCounter>(&app)
        .with("post_id", 7)
        .await;
    counter
        .dispatch("comment-posted", json!({ "post_id": 7 }))
        .await
        .assert_set("count", 1);
    counter
        .dispatch("comment-posted", json!({ "post_id": 8 }))
        .await
        .assert_set("count", 1);
    counter.assert_see("1 comments");
}

#[laravel::test(app = create)]
async fn children_tell_their_parent(app: Application) {
    let items = json!([{ "id": 1, "label": "Milk" }, { "id": 2, "label": "Bread" }]);
    let mut checklist = Livewire::test::<Checklist>(&app).with("items", items).await;
    checklist.assert_see("Milk").assert_see("Bread");
    assert_eq!(
        checklist.html().matches("wire:snapshot=").count(),
        3,
        "the list and its two items"
    );

    let mut item = Livewire::test::<ChecklistItem>(&app)
        .with("item_id", 2)
        .with("label", "Bread")
        .await;
    item.call("done", ())
        .await
        .assert_dispatched_to::<Checklist>("item-done");
    item.assert_dispatched_with("item-done", json!({ "id": 2 }));

    checklist
        .call("sort", ())
        .await
        .assert_set("items.0.label", "Bread");
    checklist
        .dispatch("item-done", json!({ "id": 2 }))
        .await
        .assert_count("items", 1)
        .assert_dont_see("Bread");
}

#[laravel::test(app = create)]
async fn redirects_take_flash_messages_along(app: Application) {
    let mut project = Livewire::test::<DeleteProject>(&app)
        .with("project_id", 3)
        .await;
    project
        .call("delete", ())
        .await
        .assert_redirect("/projects");
    assert!(
        !project.effects().contains_key("html"),
        "a component that redirects doesn't render"
    );
    let status = project.response().unwrap();
    app.get("/status")
        .with_cookies_from(status)
        .await
        .assert_see("The project was deleted.");

    app.get("/gone").await.assert_redirect_to("/status");
}

#[laravel::test(app = create)]
async fn the_exception_hook_handles_what_it_knows(app: Application) {
    let mut import = Livewire::test::<ImportContacts>(&app).await;
    import
        .call("import", ())
        .await
        .assert_ok()
        .assert_set("unavailable", true)
        .assert_see("The address book is unavailable.");
}

/// The README names the release of the shipped livewire.js, and the hash of every file in
/// `dist/`, so that a changed file can't go unnoticed.
#[test]
fn the_readme_names_the_shipped_files_and_their_hashes() {
    let readme = include_str!("../../README.md");
    for (name, contents) in [
        (
            "livewire.js",
            include_bytes!("../../dist/livewire.js").as_slice(),
        ),
        (
            "livewire.min.js",
            include_bytes!("../../dist/livewire.min.js").as_slice(),
        ),
        (
            "LICENSE.md",
            include_bytes!("../../dist/LICENSE.md").as_slice(),
        ),
    ] {
        let hash = hex::encode(Sha256::digest(contents));
        assert!(
            readme.contains(&format!("| `dist/{name}` | `{hash}` |")),
            "the README's table doesn't name dist/{name} with its SHA-256, {hash}"
        );
    }
    let version = laravel_livewire::LIVEWIRE_JS_VERSION;
    assert!(readme.contains(&format!(
        "release [v{version}](https://github.com/livewire/livewire/releases/tag/v{version})"
    )));
    let js = include_str!("../../dist/livewire.js");
    assert!(
        js.contains("livewire") && js.len() > 100_000,
        "dist/livewire.js is Livewire's full build"
    );
}

/// An example compiles as printed in an application: the lines that rustdoc hides only stand in
/// for what an application has elsewhere, in modules that the example imports from, such as
/// `crate::models`, or for an example the README showed before. A type that they declare beside
/// the example, which the example then uses without an import, would be missing in an application.
#[test]
fn the_readme_examples_import_what_they_use() {
    let readme = include_str!("../../README.md");
    let mut shown: Vec<String> = Vec::new();
    let mut lines = readme.lines();
    while let Some(line) = lines.next() {
        let Some(info) = line.strip_prefix("```rust") else {
            continue;
        };
        let block: Vec<&str> = lines.by_ref().take_while(|line| *line != "```").collect();
        let checked = !info.contains("ignore") && !info.contains("compile_fail");
        let mut depth = 0;
        for line in &block {
            let hidden = line
                .strip_prefix("# ")
                .or_else(|| (*line == "#").then_some(""));
            let declared = top_level_items(hidden.unwrap_or(line), &mut depth);
            match hidden {
                Some(_) if checked => {
                    for name in declared {
                        assert!(
                            name == "main" || shown.contains(&name),
                            "a README example uses `{name}`, which only its hidden lines declare: \
                             declare it in a hidden module and import it, as \
                             `use crate::models::{name};`\n{}",
                            block.join("\n")
                        );
                    }
                }
                Some(_) => {}
                None => shown.extend(declared),
            }
        }
    }

    /// The types and functions that `code` declares outside any braces, starting `depth` braces
    /// deep, which it leaves as deep as the line ends.
    fn top_level_items(code: &str, depth: &mut usize) -> Vec<String> {
        let mut names = Vec::new();
        let mut keyword = false;
        let mut word = String::new();
        for character in code.chars().chain(std::iter::once(' ')) {
            if character.is_alphanumeric() || character == '_' {
                word.push(character);
                continue;
            }
            if !word.is_empty() {
                if keyword && *depth == 0 {
                    names.push(std::mem::take(&mut word));
                }
                keyword = matches!(word.as_str(), "struct" | "enum" | "fn" | "type" | "trait");
                word.clear();
            }
            match character {
                '{' => *depth += 1,
                '}' => *depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        names
    }
}
