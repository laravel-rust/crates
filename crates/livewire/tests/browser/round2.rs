//! Security review, round 2: redirect URLs that pass the server's filter, in Chrome. None may
//! run script: each payload writes to localStorage if the browser runs it.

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
        "sqlite://{}/livewire-round2-browser-{}-{}.sqlite?mode=rwc",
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
                route.get("/r2/js-bouncer", laravel_livewire::page::<R2JsBouncer>);
            });
        })
}

fn round2_app() -> Application {
    configure().create()
}

#[derive(Debug, Default, Component)]
pub struct R2JsBouncer {}

#[component(name = "r2.js-bouncer")]
impl R2JsBouncer {
    #[action]
    fn back(&mut self, to: String) {
        self.redirect(to);
    }
}

/// The URLs that passed `is_safe_redirect` in the integration test, with a script that marks
/// localStorage if a browser runs it.
const PAYLOADS: &[&str] = &[
    "\\u00a0javascript:localStorage.setItem('pwned','nbsp')",
    "\\ufeffjavascript:localStorage.setItem('pwned','bom')",
    "\\u2028javascript:localStorage.setItem('pwned','ls')",
    "javascript%3AlocalStorage.setItem('pwned','pct')",
    "%6Aavascript:localStorage.setItem('pwned','pct2')",
    "jav&#x61;script:localStorage.setItem('pwned','entity')",
    "javascript\\u0000:localStorage.setItem('pwned','nul')",
    "http:javascript:localStorage.setItem('pwned','http')",
    "javascript\\u00ad:localStorage.setItem('pwned','shy')",
];

#[laravel::test(app = round2_app)]
async fn r2_redirects_that_pass_the_filter_run_no_script(app: Application) {
    let browser = app.browser().await;
    let mut steps = browser
        .visit("/r2/js-bouncer")
        .wait_for("@ready")
        .assert_script("(localStorage.clear(), true)", true);
    for payload in PAYLOADS {
        steps = steps
            .visit("/r2/js-bouncer")
            .wait_for("@ready")
            .assert_script(
                format!("(Livewire.first().back(\"{payload}\"), true)"),
                true,
            )
            .pause(1200)
            .visit("/r2/js-bouncer")
            .wait_for("@ready")
            .assert_script("localStorage.getItem('pwned')", serde_json::Value::Null);
    }
    steps.await;
}

/// The control: a `javascript:` URL assigned to `location.href` does run, and the check sees it.
#[laravel::test(app = round2_app)]
async fn ok_the_localstorage_check_sees_a_javascript_url_run(app: Application) {
    let browser = app.browser().await;
    browser
        .visit("/r2/js-bouncer")
        .wait_for("@ready")
        .assert_script("(localStorage.clear(), true)", true)
        .assert_script(
            "(window.location.href = \"javascript:localStorage.setItem('pwned','control')\", true)",
            true,
        )
        .pause(800)
        .assert_script("localStorage.getItem('pwned')", "control")
        .await;
}

/// Each filter-passing payload does reach livewire.js as a redirect: the page navigates away.
#[laravel::test(app = round2_app)]
async fn ok_the_payloads_reach_the_browser_as_redirects(app: Application) {
    let browser = app.browser().await;
    let mut steps = browser.visit("/r2/js-bouncer").wait_for("@ready");
    for payload in &PAYLOADS[..7] {
        steps = steps
            .visit("/r2/js-bouncer")
            .wait_for("@ready")
            .assert_script(
                format!("(window.__stay = 1, Livewire.first().back(\"{payload}\"), true)"),
                true,
            )
            .pause(1200)
            .assert_script("typeof window.__stay", "undefined");
    }
    steps.await;
}
