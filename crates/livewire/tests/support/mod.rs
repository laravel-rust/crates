//! The application and components the integration and browser tests share.

#![allow(
    dead_code,
    missing_docs,
    clippy::unused_self,
    clippy::unused_async,
    clippy::needless_pass_by_value
)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::Request;
use laravel::model::model;
use laravel::numeric::Decimal;
use laravel::time::civil::Date;
use laravel::validation::Validate;
use laravel::view::{View, view};
use laravel_dusk::DuskServiceProvider;
use laravel_livewire::LivewireServiceProvider;
use laravel_livewire::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

/// A database file of its own for each application, so tests don't wait for each other.
fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    format!(
        "sqlite://{}/livewire-{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

pub fn output(kind: &str) -> String {
    format!("{}/livewire-dusk/{kind}", env!("CARGO_TARGET_TMPDIR"))
}

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(migrations())
        .with_env(
            "APP_KEY",
            "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=",
        )
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        // Ports of their own, unless the environment names others...
        .with_env(
            "DUSK_PORT",
            std::env::var("DUSK_PORT").unwrap_or_else(|_| "8880-8889".to_owned()),
        )
        .with_env("DUSK_SCREENSHOTS_PATH", output("screenshots"))
        .with_env("DUSK_CONSOLE_PATH", output("console"))
        .with_env("DUSK_SOURCE_PATH", output("source"))
        .with_providers(|providers| {
            providers.add(LivewireServiceProvider::new());
            providers.add(DuskServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/counter", laravel_livewire::page::<Counter>);
                route.get("/search", laravel_livewire::page::<Search>);
                route.get("/contact", laravel_livewire::page::<ContactForm>);
                route.get("/signup", laravel_livewire::page::<Signup>);
                route.get("/profile/{user_id}", laravel_livewire::page::<Profile>);
                route.get("/todos", laravel_livewire::page::<TodoList>);
                route.get("/redirector", laravel_livewire::page::<Redirector>);
                route.get("/slow", laravel_livewire::page::<Slow>);
                route.get("/one", laravel_livewire::page::<PageOne>);
                route.get("/two", laravel_livewire::page::<PageTwo>);
                route.get("/posts/{post}", laravel_livewire::page::<ShowPost>);
                route.get("/kinds", laravel_livewire::page::<Kinds>);
                route.get("/guarded", laravel_livewire::page::<Guarded>);
                route.view("/events", "events");
                route.view("/status", "status");
                route.view("/embedded", "embedded");
                // A form of the application's own, which Livewire has nothing to do with.
                route.post("/plain-form", async || "posted");
            });
        })
        .refresh_database()
}

pub fn create() -> Application {
    configure().create()
}

/// A counter.
#[derive(Debug, Default, Component)]
pub struct Counter {
    pub count: i64,
}

#[component(title = "Counter")]
impl Counter {
    fn mount(&mut self, start: Option<i64>) {
        self.count = start.unwrap_or(0);
    }

    #[action]
    fn increment(&mut self) {
        self.count += 1;
    }

    #[action]
    fn decrement(&mut self) {
        self.count -= 1;
    }

    #[action]
    fn add(&mut self, amount: i64) -> i64 {
        self.count += amount;
        self.count
    }
}

const FRUITS: [&str; 6] = ["apple", "apricot", "banana", "cherry", "grape", "melon"];

/// A list filtered as the user types.
#[derive(Debug, Default, Component)]
pub struct Search {
    pub query: String,
}

#[component]
impl Search {
    #[computed]
    fn results(&self) -> Vec<&'static str> {
        let query = self.query.to_lowercase();
        FRUITS
            .into_iter()
            .filter(|fruit| fruit.contains(&query))
            .collect()
    }
}

/// A form with validation.
#[derive(Debug, Default, Component)]
pub struct ContactForm {
    #[validate(required, min_length(3))]
    pub name: String,
    #[validate(required, email)]
    pub email: String,
    pub message: String,
    pub sent: u32,
}

#[component]
impl ContactForm {
    #[action]
    async fn send(&mut self) -> laravel::Result<()> {
        self.validate().await?;
        self.sent += 1;
        self.flash("status", format!("Thanks, {}!", self.name));
        self.reset(&["name", "email", "message"]);
        Ok(())
    }

    #[action]
    fn check_name(&mut self) {
        if self.name == "taken" {
            self.add_error("name", "That name is taken.");
        }
    }
}

/// A form with deferred fields, sent with `wire:submit`.
#[derive(Debug, Default, Component)]
pub struct Signup {
    #[validate(required, min_length(3))]
    pub name: String,
    #[validate(required, email)]
    pub email: String,
    pub plan: String,
    pub terms: bool,
    pub saved: Vec<String>,
}

#[component]
impl Signup {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await?;
        if !self.terms {
            self.add_error("terms", "Accept the terms first.");
            return Ok(());
        }
        self.saved
            .push(format!("{} <{}> on {}", self.name, self.email, self.plan));
        self.flash("status", format!("Welcome, {}!", self.name));
        self.reset(&["name", "email", "terms"]);
        Ok(())
    }
}

/// Locked and computed properties.
#[derive(Debug, Default, Component)]
pub struct Profile {
    #[locked]
    pub user_id: i64,
    pub first: String,
    pub last: String,
}

#[component]
impl Profile {
    fn mount(&mut self) {
        self.first = "Taylor".to_owned();
        self.last = "Otwell".to_owned();
    }

    #[computed]
    fn full_name(&self) -> String {
        format!("{} {}", self.first, self.last).trim().to_owned()
    }

    #[action]
    fn shout(&self) -> String {
        self.full_name().to_uppercase()
    }
}

/// One to-do of a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Wireable)]
pub struct Todo {
    pub id: i64,
    pub title: String,
}

/// A parent with keyed children.
#[derive(Debug, Default, Component)]
pub struct TodoList {
    pub todos: Vec<Todo>,
    pub draft: String,
    pub next_id: i64,
    pub removed: Vec<i64>,
}

#[component]
impl TodoList {
    fn mount(&mut self) {
        self.todos = ["Alpha", "Bravo", "Charlie"]
            .iter()
            .enumerate()
            .map(|(index, title)| Todo {
                id: index as i64 + 1,
                title: (*title).to_owned(),
            })
            .collect();
        self.next_id = 4;
    }

    #[action]
    fn add(&mut self) {
        let title = std::mem::take(&mut self.draft);
        self.todos.push(Todo {
            id: self.next_id,
            title,
        });
        self.next_id += 1;
    }

    #[action]
    fn reverse(&mut self) {
        self.todos.reverse();
    }

    #[on("todo-removed")]
    fn remove(&mut self, id: i64) {
        self.todos.retain(|todo| todo.id != id);
        self.removed.push(id);
    }
}

/// A child of the list.
#[derive(Debug, Default, Component)]
pub struct TodoItem {
    #[locked]
    pub id: i64,
    pub title: String,
    pub edits: u32,
}

#[component]
impl TodoItem {
    #[action]
    fn rename(&mut self) {
        self.title.push('!');
        self.edits += 1;
    }

    #[action]
    fn remove(&mut self) {
        self.dispatch("todo-removed")
            .with("id", self.id)
            .to::<TodoList>();
    }
}

/// Redirects.
#[derive(Debug, Default, Component)]
pub struct Redirector {}

#[component]
impl Redirector {
    #[action]
    fn go(&self) {
        self.redirect("/counter");
    }

    #[action]
    fn navigate(&self) {
        self.redirect_navigate("/counter");
    }

    #[action]
    fn save(&self) {
        self.flash("status", "Saved, then redirected");
        self.redirect("/status");
    }
}

/// An action that takes a while, for loading states.
#[derive(Debug, Default, Component)]
pub struct Slow {
    pub done: u32,
}

#[component]
impl Slow {
    #[action]
    async fn work(&mut self) {
        laravel::task::sleep(std::time::Duration::from_millis(600)).await;
        self.done += 1;
    }
}

/// Two pages to navigate between.
#[derive(Debug, Default, Component)]
pub struct PageOne {
    pub clicks: u32,
}

#[component(title = "Page one")]
impl PageOne {
    #[action]
    fn click(&mut self) {
        self.clicks += 1;
    }
}

#[derive(Debug, Default, Component)]
pub struct PageTwo {
    pub clicks: u32,
}

#[component(title = "Page two")]
impl PageTwo {
    #[action]
    fn click(&mut self) {
        self.clicks += 1;
    }
}

/// A post, whose secret must never reach the browser.
#[model]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub body: String,
    pub secret: String,
}

/// A model property.
#[derive(Debug, Default, Component)]
pub struct ShowPost {
    pub post: Option<Post>,
    pub likes: i64,
}

#[component]
impl ShowPost {
    fn mount(&mut self, post: Post) {
        self.post = Some(post);
    }

    #[action]
    fn like(&mut self) {
        self.likes += 1;
    }

    #[action]
    fn title_of(&self, post: Post) -> String {
        post.title
    }

    fn title(&self) -> Option<String> {
        self.post.as_ref().map(|post| post.title.clone())
    }
}

/// A choice, stored by its serde name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Wireable)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Draft,
    Published,
}

/// A form object: a struct inside a component, with its own rules.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct PostForm {
    #[validate(required, max_length(20))]
    pub title: String,
    #[validate(min_value(0))]
    pub stock: i64,
}

/// Every kind of value a property may hold.
#[derive(Debug, Default, Component)]
pub struct Kinds {
    pub status: Status,
    pub due: Option<Date>,
    pub price: Option<Decimal>,
    pub tags: BTreeMap<String, i64>,
    pub ratio: f64,
    pub flag: bool,
    pub maybe: Option<i64>,
    pub list: Vec<String>,
    pub nested: Vec<Vec<i64>>,
    pub any: Value,
    #[validate]
    pub form: PostForm,
    pub count: u8,
}

#[component]
impl Kinds {
    #[action]
    fn describe(&self) -> String {
        format!(
            "{:?} {:?} {:?} {} {} {:?} {:?}",
            self.status,
            self.due.map(|due| due.to_string()),
            self.price.as_ref().map(ToString::to_string),
            self.ratio,
            self.flag,
            self.maybe,
            self.list
        )
    }
}

/// A component with an authorization hook.
#[derive(Debug, Default, Component)]
pub struct Guarded {
    #[locked]
    pub owner: String,
    pub note: String,
    pub secret: String,
}

#[component]
impl Guarded {
    fn mount(&mut self) {
        self.owner = "taylor".to_owned();
    }

    async fn authorize(&self, request: &Request, attempt: &Attempt) -> bool {
        if attempt.is_mounting() {
            return true;
        }
        let user = request.header("x-user").unwrap_or("guest");
        if attempt.updates_property("secret") && user != "admin" {
            return false;
        }
        user == self.owner || user == "admin"
    }

    #[action]
    fn save(&mut self) -> &'static str {
        "saved"
    }
}

/// Lifecycle hooks, logged in the order they run.
#[derive(Debug, Default, Component)]
pub struct Hooks {
    pub log: Vec<String>,
    pub title: String,
    private_note: String,
}

#[component]
impl Hooks {
    fn boot(&mut self) {
        self.log.push(format!("boot({})", self.private_note));
        self.private_note = "set in boot".to_owned();
    }

    fn mount(&mut self, title: Option<String>) {
        self.log
            .push(format!("mount({})", title.unwrap_or_default()));
    }

    fn booted(&mut self) {
        self.log.push("booted".to_owned());
    }

    fn hydrate(&mut self) {
        self.log.push("hydrate".to_owned());
    }

    fn updating(&mut self, path: &str, value: &Value) {
        self.log.push(format!("updating({path}, {value})"));
    }

    fn updating_title(&mut self, value: &Value) {
        self.log
            .push(format!("updating_title({value}, now {})", self.title));
    }

    fn updated_title(&mut self) {
        self.log.push(format!("updated_title(now {})", self.title));
    }

    fn updated(&mut self, path: &str) {
        self.log.push(format!("updated({path})"));
    }

    fn rendering(&mut self) {
        self.log.push("rendering".to_owned());
    }

    fn rendered(&mut self, html: &str) {
        self.log
            .push(format!("rendered({})", html.contains("Hooks")));
    }

    fn dehydrate(&mut self) {
        self.log.push("dehydrate".to_owned());
    }

    #[action]
    fn clear(&mut self) {
        self.log.push(format!("clear({})", self.private_note));
        self.log.clear();
    }

    fn render(&self) -> View {
        view(
            "livewire.hooks",
            laravel::view::data! { heading => "Hooks" },
        )
    }
}

/// Events: a sender, a listener, and a listener that only hears its own.
#[derive(Debug, Default, Component)]
pub struct Notifier {
    pub sent: u32,
}

#[component]
impl Notifier {
    #[action]
    fn notify(&mut self) {
        self.sent += 1;
        self.dispatch("saved")
            .with("message", format!("Saved {}", self.sent));
    }

    #[action]
    fn ping_self(&mut self) {
        self.dispatch("ping").to_self();
    }

    #[on("ping")]
    fn ping(&mut self) {
        self.sent += 100;
    }

    #[action]
    fn alert(&self) {
        self.js("document.body.dataset.alerted = 'yes'");
    }
}

#[derive(Debug, Default, Component)]
pub struct Inbox {
    pub last: String,
    pub pings: u32,
}

#[component]
impl Inbox {
    #[on("saved")]
    fn saved(&mut self, message: String) {
        self.last = message;
    }

    #[on("ping")]
    fn ping(&mut self) {
        self.pings += 1;
    }

    #[renderless]
    #[action]
    fn track(&mut self) {
        self.pings += 1000;
    }
}

/// A component that fails in a way its `exception` hook handles.
#[derive(Debug, Default, Component)]
pub struct Fragile {
    pub handled: u32,
}

#[component]
impl Fragile {
    #[action]
    fn explode(&mut self) -> laravel::Result<()> {
        Err(laravel::abort_with(409, "conflict"))
    }

    #[action]
    fn break_hard(&mut self) -> laravel::Result<()> {
        Err(laravel::abort(500))
    }

    fn exception(&mut self, error: &laravel::Error) -> bool {
        if error.status() == 409 {
            self.handled += 1;
            return true;
        }
        false
    }
}
