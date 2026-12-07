//! How Dusk is set up: the server's address, Chrome, the provider's routes and commands.

use laravel::Application;
use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

use crate::app::{configure, create};

fn https_app() -> Application {
    configure()
        .with_env("APP_URL", "https://shop.test")
        .create()
}

#[laravel::test(app = https_app)]
async fn the_browser_uses_app_urls_host_and_keeps_secure_cookies(app: Application) {
    let browser = app.browser().await;

    assert!(
        browser.base_url().starts_with("http://shop.test:888"),
        "{}",
        browser.base_url()
    );
    browser
        .visit("/counter")
        .visit("/counter")
        .assert_see("Count: 2")
        .assert_host_is("shop.test")
        .await;
}

fn without_chrome() -> Application {
    configure()
        .with_env("DUSK_CHROME_BINARY", "/nonexistent/chrome")
        .create()
}

#[laravel::test(app = without_chrome)]
#[should_panic(expected = "DUSK_CHROME_BINARY is `/nonexistent/chrome`, which doesn't exist")]
async fn a_missing_chrome_is_named(app: Application) {
    app.browser().await;
}

#[laravel::test(app = without_chrome)]
async fn chrome_check_says_when_chrome_is_missing(app: Application) {
    app.command("dusk:chrome-check")
        .await
        .assert_failed()
        .assert_error_output_contains("DUSK_CHROME_BINARY is `/nonexistent/chrome`");
}

#[laravel::test(app = create)]
async fn chrome_check_starts_chrome(app: Application) {
    app.command("dusk:chrome-check")
        .await
        .assert_successful()
        .assert_error_output_contains("Chrome is at")
        .assert_error_output_contains("started with");
}

fn without_dusk() -> Application {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .create()
}

#[laravel::test(app = without_dusk)]
#[should_panic(
    expected = "Dusk isn't registered: add DuskServiceProvider to the application's providers."
)]
async fn browsers_need_the_provider(app: Application) {
    app.browser().await;
}

fn local() -> Application {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env("APP_ENV", "local")
        .with_providers(|providers| {
            providers.add(DuskServiceProvider);
        })
        .create()
}

fn dusk_routes(app: &Application) -> Vec<String> {
    app.routes()
        .iter()
        .map(|route| route.uri.clone())
        .filter(|uri| uri.starts_with("/_dusk"))
        .collect()
}

#[laravel::test(app = local)]
async fn dusks_routes_exist_only_while_testing(app: Application) {
    assert!(dusk_routes(&app).is_empty());
    app.get("/_dusk/login/anything").await.assert_not_found();

    let testing = create();
    assert_eq!(
        dusk_routes(&testing),
        [
            "/_dusk/login/{token}",
            "/_dusk/logout/{token}",
            "/_dusk/user/{token}"
        ]
    );
}

#[laravel::test(app = create)]
async fn tokens_that_dusk_didnt_give_are_not_found(app: Application) {
    app.get("/_dusk/login/made-up").await.assert_not_found();
    app.get("/_dusk/user/made-up").await.assert_not_found();
}

fn purging() -> Application {
    let root = format!(
        "{}/dusk-purge-{}",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id()
    );
    configure()
        .with_env("DUSK_SCREENSHOTS_PATH", format!("{root}/screenshots"))
        .with_env("DUSK_CONSOLE_PATH", format!("{root}/console"))
        .with_env("DUSK_SOURCE_PATH", format!("{root}/source"))
        .create()
}

#[laravel::test(app = purging)]
async fn purge_deletes_what_failures_saved(app: Application) {
    let root = format!(
        "{}/dusk-purge-{}",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id()
    );
    let browser = app.browser().await;
    browser
        .visit("/scripts")
        .click("@log-error")
        .screenshot("one")
        .store_console_log("one")
        .store_source("one")
        .await;
    std::fs::write(format!("{root}/screenshots/.gitignore"), "*\n").unwrap();

    app.command("dusk:purge")
        .await
        .assert_successful()
        .assert_error_output_contains("Deleted 3 files that browser tests saved.");
    assert!(
        std::fs::read_dir(format!("{root}/console"))
            .unwrap()
            .next()
            .is_none()
    );
    assert!(std::path::Path::new(&format!("{root}/screenshots/.gitignore")).exists());
}

fn visible() -> Application {
    configure()
        .with_env("DUSK_HEADLESS_DISABLED", "true")
        .with_env("DUSK_WINDOW_SIZE", "1280x800")
        .create()
}

/// Chrome with a window needs a display, such as one `xvfb-run` gives.
#[laravel::test(app = visible)]
async fn chrome_shows_a_window_when_headless_mode_is_disabled(app: Application) {
    if std::env::var_os("DISPLAY").is_none() {
        eprintln!("skipped: there is no display to show a window on");
        return;
    }
    let browser = app.browser().await;

    browser
        .visit("/")
        .assert_see("Welcome")
        .assert_script("navigator.userAgent.includes('Headless')", false)
        .assert_script("window.outerWidth", 1280)
        .await;
}
