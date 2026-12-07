//! What a failure says, and what it leaves behind.

use std::panic::AssertUnwindSafe;

use futures::FutureExt as _;
use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

use crate::app::{create, output};

#[laravel::test(app = create)]
#[should_panic(expected = "Did not see expected text [Goodbye] within element [body].")]
async fn a_failed_assertion_says_what_was_expected(app: Application) {
    app.browser().await.visit("/").assert_see("Goodbye").await;
}

#[laravel::test(app = create)]
#[should_panic(expected = "tests/browser/failures.rs:")]
async fn a_failed_step_names_the_line_that_added_it(app: Application) {
    app.browser()
        .await
        .visit("/")
        .assert_title("Another title")
        .await;
}

#[laravel::test(app = create)]
#[should_panic(expected = "Waited 1 seconds for selector [body [dusk=\"never\"]].")]
async fn a_wait_gives_up(app: Application) {
    app.browser()
        .await
        .visit("/")
        .max_wait(1)
        .wait_for("@never")
        .await;
}

#[laravel::test(app = create)]
#[should_panic(expected = "Unable to locate button [Missing].")]
async fn a_missing_button_is_named(app: Application) {
    app.browser().await.visit("/form").press("Missing").await;
}

#[laravel::test(app = create)]
#[should_panic(expected = "can't be clicked, because [div#cover] is in front of it.")]
async fn a_covered_element_isnt_clicked(app: Application) {
    app.browser()
        .await
        .visit("/scripts")
        .click("@covered")
        .await;
}

#[laravel::test(app = create)]
#[should_panic(expected = "A JavaScript alert is open: \"Saved!\". Accept it or dismiss it first.")]
async fn steps_stop_at_an_open_dialog(app: Application) {
    app.browser()
        .await
        .visit("/scripts")
        .click("@alert")
        .assert_see("Scripts")
        .await;
}

#[laravel::test(app = create)]
async fn a_failure_saves_a_screenshot_the_console_and_the_source(app: Application) {
    let name = std::thread::current()
        .name()
        .unwrap_or_default()
        .replace("::", "_");

    let failed = AssertUnwindSafe(async {
        let browser = app.browser().await;
        browser
            .visit("/scripts")
            .click("@log-error")
            .assert_see("Not on the page")
            .await;
    })
    .catch_unwind()
    .await;
    assert!(failed.is_err());

    let screenshot =
        std::fs::read(format!("{}/failure-{name}-0.png", output("screenshots"))).unwrap();
    assert_eq!(&screenshot[1..4], b"PNG");
    let console = std::fs::read_to_string(format!("{}/{name}-0.log", output("console"))).unwrap();
    assert!(console.contains("\"level\": \"SEVERE\""), "{console}");
    assert!(console.contains("Something broke"), "{console}");
    let source = std::fs::read_to_string(format!("{}/{name}-0.txt", output("source"))).unwrap();
    assert!(source.contains("<h1>Scripts</h1>"));
}
