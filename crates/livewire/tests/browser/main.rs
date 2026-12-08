//! Browser tests: the livewire.js the crate ships, unchanged, in Chrome, against the components
//! of `tests/support`.

#[path = "../support/mod.rs"]
mod support;

mod capture;
mod phase2;
mod review;
mod round2;

use laravel::Application;
use laravel_dusk::prelude::*;

use crate::support::create;

#[laravel::test(app = create)]
async fn the_counter_counts(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/counter")
        .assert_title("Counter")
        .assert_see("Count: 0")
        .click("@increment")
        .wait_for_text("Count: 1")
        .click("@increment")
        .wait_for_text("Count: 2")
        .click("@decrement")
        .wait_for_text("Count: 1")
        .assert_script("Livewire.all().length", 1)
        .assert_script("Livewire.first().count", 1)
        .assert_no_console_errors()
        .await;
}

#[laravel::test(app = create)]
async fn wire_model_live_updates_as_the_user_types(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/search")
        .assert_see_in("@count", "6 results")
        .type_("@query", "ap")
        .wait_for_text_in("@count", "3 results")
        .assert_see_in("@results", "grape")
        .assert_dont_see_in("@results", "melon")
        .append("@query", "r")
        .wait_for_text_in("@count", "1 results")
        .assert_see_in("@results", "apricot")
        .assert_no_console_errors()
        .await;
}

#[laravel::test(app = create)]
async fn wire_model_blur_and_debounce_wait_before_sending(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/contact")
        .type_("@name", "Ta")
        .pause(400)
        // `.blur` sends nothing until the field loses the focus...
        .assert_missing("@name-error")
        .click("@message")
        .wait_for("@name-error")
        .assert_see_in(
            "@name-error",
            "The name field must be at least 3 characters.",
        )
        // `.live.debounce.500ms` sends once the user stops typing for half a second...
        .type_("@email", "not-an-email")
        .pause(200)
        .assert_missing("@email-error")
        .wait_for_text_in(
            "@email-error",
            "The email field must be a valid email address.",
        )
        .type_("@email", "taylor@laravel.com")
        .wait_until_missing("@email-error")
        .assert_no_console_errors()
        .await;
}

#[laravel::test(app = create)]
async fn wire_submit_shows_validation_errors_then_saves(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/signup")
        .click("@save")
        .wait_for("@name-error")
        .assert_see_in("@name-error", "The name field is required.")
        .assert_see_in("@email-error", "The email field is required.")
        .type_("@name", "Taylor")
        .type_("@email", "taylor@laravel.com")
        .select("@plan", "pro")
        .click("@save")
        .wait_for("@terms-error")
        .assert_see_in("@terms-error", "Accept the terms first.")
        .assert_missing("@name-error")
        .check("@terms")
        .click("@save")
        .wait_for_text_in("@status", "Welcome, Taylor!")
        .assert_see_in("@saved", "Taylor <taylor@laravel.com> on pro")
        .assert_input_value("@name", "")
        .assert_not_checked("@terms")
        .assert_selected("@plan", "pro")
        .assert_no_console_errors()
        .await;
}

#[laravel::test(app = create)]
async fn loading_states_show_while_an_action_runs(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/slow")
        .assert_missing("@loading")
        .assert_visible("@idle")
        .click("@work")
        .wait_for("@loading")
        .assert_missing("@idle")
        .wait_until_missing("@loading")
        .assert_visible("@idle")
        .assert_see_in("@done", "Done: 1")
        .assert_no_console_errors()
        .await;
}

#[laravel::test(app = create)]
async fn nested_components_keep_their_state_and_talk_to_their_parent(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/todos")
        .assert_see_in("@total", "3 todos")
        .assert_script("Livewire.all().length", 4)
        // The child's own state changes on its own...
        .click("@rename-2")
        .wait_for_text_in("@todo-2", "Bravo! (1)")
        // ...and survives its parent rendering again, in another order.
        .click("@reverse")
        .wait_until("document.querySelector('[dusk=todos]').innerText.indexOf('Charlie') < document.querySelector('[dusk=todos]').innerText.indexOf('Alpha')")
        .assert_see_in("@todo-2", "Bravo! (1)")
        // A child calls a method of its parent...
        .click("@parent-reverse-1")
        .wait_until("document.querySelector('[dusk=todos]').innerText.indexOf('Alpha') < document.querySelector('[dusk=todos]').innerText.indexOf('Charlie')")
        .assert_see_in("@todo-2", "Bravo! (1)")
        // ...and dispatches an event its parent listens to.
        .click("@remove-2")
        .wait_for_text_in("@total", "2 todos")
        .assert_not_present("@todo-2")
        .assert_script("Livewire.all().length", 3)
        .assert_no_console_errors()
        .await;
}

#[laravel::test(app = create)]
async fn keyed_lists_mount_new_children(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/todos")
        .type_("@draft", "Delta")
        .click("@add")
        .wait_for_text_in("@total", "4 todos")
        .assert_see_in("@todo-4", "Delta (0)")
        .click("@rename-4")
        .wait_for_text_in("@todo-4", "Delta! (1)")
        .assert_input_value("@draft", "")
        .assert_script("Livewire.all().length", 5)
        .assert_no_console_errors()
        .await;
}

#[laravel::test(app = create)]
async fn events_reach_listeners_alpine_and_only_their_targets(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/events")
        .click("@notify")
        .wait_for_text_in("@last", "Last: Saved 1")
        .wait_for_text_in("@alpine", "Saved 1")
        .assert_see_in("@sent", "Sent: 1")
        // An event to itself doesn't reach the inbox, which listens to the same event...
        .click("@ping-self")
        .wait_for_text_in("@sent", "Sent: 101")
        .pause(300)
        .assert_see_in("@pings", "Pings: 0")
        // JavaScript the server asks for runs in the page.
        .click("@alert")
        .wait_until("document.body.dataset.alerted === 'yes'")
        .assert_no_console_errors()
        .await;
}

#[laravel::test(app = create)]
async fn renderless_actions_leave_the_html_alone(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/events")
        .click("@track")
        .pause(500)
        .assert_see_in("@pings", "Pings: 0")
        .assert_script("Livewire.all()[1].$wire.pings", 1000)
        .await;
}

#[laravel::test(app = create)]
async fn redirects_go_to_the_next_page(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/redirector")
        .click("@go")
        .wait_for_location("/counter")
        .assert_see("Count: 0")
        .visit("/redirector")
        .run_script("window.marker = 'kept'")
        .click("@navigate")
        .wait_for_location("/counter")
        .wait_for_text("Count: 0")
        // wire:navigate swapped the page in without reloading it...
        .assert_script("window.marker", "kept")
        .click("@increment")
        .wait_for_text("Count: 1")
        .visit("/redirector")
        .click("@save")
        .wait_for_location("/status")
        .assert_see_in("@status", "Saved, then redirected")
        .assert_no_console_errors()
        .await;
}

#[laravel::test(app = create)]
async fn full_page_components_navigate_without_reloading(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/one")
        .assert_title("Page one")
        .click("@click-one")
        .wait_for_text_in("@clicks-one", "One clicks: 1")
        .run_script("window.marker = 'kept'")
        .click("@to-two")
        .wait_for_location("/two")
        .wait_for_text("Page two")
        .assert_title("Page two")
        .assert_script("window.marker", "kept")
        .click("@click-two")
        .wait_for_text_in("@clicks-two", "Two clicks: 1")
        .click("@to-one")
        .wait_for_location("/one")
        .wait_for_text("Page one")
        .assert_script("window.marker", "kept")
        .click("@click-one")
        .wait_for_text_in("@clicks-one", "One clicks: 1")
        .assert_script(
            "document.querySelectorAll('script[data-update-uri]').length",
            1,
        )
        .assert_no_console_errors()
        .await;
}

#[laravel::test(app = create)]
async fn locked_properties_hold_and_computed_ones_follow(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/profile/7")
        .assert_see_in("@user", "User 7")
        .assert_see_in("@full-name", "Taylor Otwell")
        .type_("@first", "Abigail")
        .wait_for_text_in("@full-name", "Abigail Otwell")
        // A page that changes a locked property is refused, and offers a reload...
        .run_script("Livewire.first().user_id = 8; Livewire.first().$commit()")
        .wait_for_dialog()
        .assert_dialog_opened("This page has expired.\nWould you like to refresh the page?")
        .dismiss_dialog()
        .assert_see_in("@user", "User 7")
        .await;
}

#[laravel::test(app = create)]
async fn ordinary_views_hold_independent_components(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/embedded")
        .assert_see("Count: 5")
        .assert_see("Count: 10")
        .click(".counter:nth-of-type(1) [dusk=increment]")
        .wait_for_text("Count: 6")
        .assert_see("Count: 10")
        .click(".counter:nth-of-type(2) [dusk=decrement]")
        .wait_for_text("Count: 9")
        .assert_see("Count: 6")
        .assert_no_console_errors()
        .await;
}
