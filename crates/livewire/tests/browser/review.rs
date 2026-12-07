//! Security review of 2df9465: what the shipped livewire.js does with what the server sends.
//! Each test asserts the safe outcome, so it FAILS on 2df9465.

#![allow(dead_code, missing_docs, clippy::unused_self)]

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_dusk::DuskServiceProvider;
use laravel_dusk::prelude::*;
use laravel_livewire::Component as _;
use laravel_livewire::LivewireServiceProvider;
use laravel_livewire::prelude::*;

fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "sqlite://{}/livewire-review-browser-{}-{}.sqlite?mode=rwc",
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
                route.get("/review/js-bouncer", laravel_livewire::page::<JsBouncer>);
                route.get("/review/keyed-list", laravel_livewire::page::<KeyedList>);
            });
        })
}

fn review_app() -> Application {
    configure().create()
}

/// A "back to where you came from" action, as login and wizard flows have.
#[derive(Debug, Default, Component)]
pub struct JsBouncer {}

#[component(name = "review.js-bouncer")]
impl JsBouncer {
    #[action]
    fn back(&mut self, to: String) {
        self.redirect(to);
    }
}

#[laravel::test(app = review_app)]
async fn f8_a_javascript_redirect_runs_in_the_page(app: Application) {
    let browser = app.browser().await;
    browser
        .visit("/review/js-bouncer")
        .click("@go")
        .pause(1500)
        .assert_script(
            "document.body.dataset.pwned || null",
            serde_json::Value::Null,
        )
        .await;
}

/// A list whose children are keyed by user-chosen names, such as tags or usernames.
#[derive(Debug, Default, Component)]
pub struct KeyedList {
    pub names: Vec<String>,
    pub clicks: u32,
}

#[component(name = "review.keyed-list")]
impl KeyedList {
    fn mount(&mut self) {
        self.names = vec!["alice".to_owned(), "mallory$'".to_owned()];
    }

    #[action]
    fn add(&mut self) {
        self.clicks += 1;
    }
}

#[derive(Debug, Default, Component)]
pub struct KeyedRow {
    pub name: String,
}

#[component(name = "review.keyed-row")]
impl KeyedRow {}

#[laravel::test(app = review_app)]
async fn f12_a_dollar_in_a_child_key_breaks_the_parent(app: Application) {
    let browser = app.browser().await;
    browser
        .visit("/review/keyed-list")
        .assert_see_in("@clicks", "Clicks: 0")
        .click("@click")
        .pause(1500)
        .assert_see_in("@clicks", "Clicks: 1")
        .await;
}
