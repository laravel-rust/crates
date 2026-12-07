//! Browser tests against a real application: Chrome drives pages that the application serves
//! on a real port, inside the test.

mod app;
mod database;
mod failures;
mod forms;
mod navigation;
mod pages;
mod readme;
mod scripts;
mod setup;
mod users;

use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

use crate::app::create;

#[laravel::test(app = create)]
async fn pages_are_visited_and_read(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/")
        .assert_title("Dusk Test App")
        .assert_see("Welcome")
        .assert_see_in("@greeting", "Hello, visitor")
        .assert_dont_see("Goodbye")
        .assert_see_link("Sign in")
        .assert_dont_see_link("Secret page")
        .assert_count(".items li", 3)
        .click_link("Sign in")
        .assert_path_is("/login")
        .back()
        .assert_path_is("/")
        .forward()
        .assert_path_is("/login")
        .await;

    assert_eq!(browser.text("h1").await, "Sign in");
}

#[laravel::test(app = create)]
async fn sessions_last_from_page_to_page(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/counter")
        .assert_see("Count: 1")
        .visit("/counter")
        .assert_see("Count: 2")
        .refresh()
        .assert_see("Count: 3")
        .await;
}
