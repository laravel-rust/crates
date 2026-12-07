//! Pages that change with JavaScript: waiting, dialogs, keys, the mouse and the console.

use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;
use laravel_dusk::{DuskConfig, Level};

use crate::app::create;

#[laravel::test(app = create)]
async fn waits_follow_the_page(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/scripts")
        .assert_missing("@later")
        .assert_present("@later")
        .click("@reveal")
        .wait_for("@later")
        .assert_visible("@later")
        .wait_for_text("Shown later")
        .wait_for_text_in("@later", "later")
        .click("@remove")
        .wait_until_missing("@doomed")
        .assert_not_present("@doomed")
        .wait_until_missing_text("This goes away")
        .wait_until("window.ready === true")
        .wait_until_enabled("@later-enabled")
        .click_when_enabled("@later-enabled")
        .assert_see("Enabled and clicked")
        .assert_script("window.ready", true)
        .assert_script("1 + 1", 2)
        .await;

    assert_eq!(
        browser.script("return document.title").await,
        json!("Scripts")
    );
    assert_eq!(
        browser.script("return Promise.resolve(42)").await,
        json!(42)
    );
}

#[laravel::test(app = create)]
async fn events_are_waited_for(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/scripts")
        .wait_for_event_on("document", "app:ready")
        .await;
}

#[laravel::test(app = create)]
async fn navigation_by_scripts_is_waited_for(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/scripts")
        .click("@navigate")
        .wait_for_location("/landing")
        .assert_query_string_has_value("from", "script")
        .visit("/scripts")
        .wait_for_reload(|page| page.click("@reload"))
        .assert_path_is("/scripts")
        .click_and_wait_for_reload("@reload")
        .assert_see("Scripts")
        .await;
}

#[laravel::test(app = create)]
async fn dialogs_are_accepted_dismissed_and_answered(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/scripts")
        .click("@alert")
        .assert_dialog_opened("Saved!")
        .accept_dialog()
        .assert_see_in("@answer", "alerted")
        .click("@confirm")
        .wait_for_dialog()
        .assert_dialog_opened("Delete it?")
        .dismiss_dialog()
        .assert_see_in("@answer", "cancelled")
        .click("@confirm")
        .accept_dialog()
        .assert_see_in("@answer", "confirmed")
        .click("@prompt")
        .type_in_dialog("Taylor")
        .accept_dialog()
        .assert_see_in("@answer", "Hello, Taylor")
        .await;

    assert_eq!(browser.dialog_message(), None);
}

#[laravel::test(app = create)]
async fn keys_are_sent_to_fields_and_the_page(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/scripts")
        .keys("@search", ["taylor", "{enter}"])
        .assert_see_in("@searched", "Searched: taylor")
        .keys("@search", ["{shift}otwell", "{enter}"])
        .assert_see_in("@searched", "Searched: taylorOTWELL")
        .keys("@search", ["{control}k"])
        .assert_see_in("@shortcut", "Shortcut pressed")
        .await;

    browser
        .visit("/scripts")
        .click("@search")
        .with_keyboard(|keyboard| keyboard.press("{control}").type_("k").release("{control}"))
        .assert_see_in("@shortcut", "Shortcut pressed")
        .await;
}

#[laravel::test(app = create)]
async fn the_mouse_hovers_clicks_and_drags(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/scripts")
        .mouseover("@hover-target")
        .assert_visible("@tooltip")
        .double_click("@double")
        .assert_see_in("@double", "Double clicked")
        .right_click("@context")
        .assert_see_in("@context", "Right clicked")
        .drag_right("@handle", 100)
        .assert_see_in("@position", "100")
        .drag_left("@handle", 40)
        .assert_see_in("@position", "60")
        .await;
}

#[laravel::test(app = create)]
async fn dragging_runs_html5_drag_and_drop_without_a_window(app: Application) {
    // With a window, Chrome runs its own drag loop, which a test's mouse seldom finishes.
    if app
        .config()
        .get::<DuskConfig>()
        .is_some_and(|config| !config.headless)
    {
        return;
    }
    let browser = app.browser().await;

    browser
        .visit("/scripts")
        .drag("@card", "@column")
        .assert_see_in("@column", "Dropped card")
        .await;
}

#[laravel::test(app = create)]
async fn the_console_is_kept(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/scripts")
        .assert_console_logged("Scripts loaded")
        .assert_no_console_errors()
        .click("@log-error")
        .click("@throw")
        .pause(200)
        .await;

    let errors: Vec<String> = browser
        .console_log()
        .into_iter()
        .filter(|message| message.level == Level::Severe)
        .map(|message| message.message)
        .collect();
    assert!(
        errors.iter().any(|error| error == "Something broke"),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|error| error.contains("Uncaught Error: Uncaught trouble")),
        "{errors:?}"
    );
}

#[laravel::test(app = create)]
#[should_panic(expected = "The browser's console has errors:\n  Something broke")]
async fn console_errors_fail_the_assertion(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/scripts")
        .click("@log-error")
        .assert_no_console_errors()
        .await;
}
