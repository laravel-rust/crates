//! Filling in forms: typing, choosing, checking, uploading and pressing.

use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

use crate::app::create;

#[laravel::test(app = create)]
async fn forms_are_filled_in_and_posted_with_their_csrf_token(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/form")
        .assert_input_value("name", "Old name")
        .type_("name", "Taylor Otwell")
        .assert_input_value("#name", "Taylor Otwell")
        .type_("@email-field", "taylor@laravel.com")
        .append("bio", " And plays music.")
        .assert_input_value("bio", "Writes code. And plays music.")
        .assert_selected("languages[]", "rust")
        .select("country", "pk")
        .assert_selected("country", "pk")
        .assert_not_selected("country", "ae")
        .assert_select_has_options("country", ["ae", "pk"])
        .assert_select_missing_option("country", "us")
        .select_many("languages[]", ["php", "go"])
        .assert_not_selected("languages[]", "rust")
        .check("terms")
        .assert_checked("terms")
        .uncheck("newsletter")
        .assert_not_checked("newsletter")
        .check_value("tags[]", "rust")
        .assert_indeterminate("partial")
        .radio("plan", "pro")
        .assert_radio_selected("plan", "pro")
        .assert_radio_not_selected("plan", "free")
        .assert_disabled("locked")
        .assert_enabled("name")
        .assert_button_enabled("Save profile")
        .attach("document", "fixtures/report.txt")
        .press("Save profile")
        .assert_path_is("/form")
        .assert_title("Profile saved")
        .assert_see_in("@name", "Taylor Otwell")
        .assert_see_in("@email", "taylor@laravel.com")
        .assert_see_in("@bio", "Writes code. And plays music.")
        .assert_see_in("@country", "pk")
        .assert_see_in("@languages", "php,go")
        .assert_see_in("@terms", "true")
        .assert_see_in("@tags", "rust")
        .assert_see_in("@plan", "pro")
        .assert_see_in("@document", "report.txt (34 bytes)")
        .assert_see_nothing_in("@draft")
        .await;
}

#[laravel::test(app = create)]
async fn buttons_are_found_by_name_value_and_text(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/form")
        .press("Save draft")
        .assert_see_in("@draft", "Save draft")
        .visit("/form")
        .press("draft")
        .assert_see_in("@draft", "Save draft")
        .visit("/form")
        .press("@save")
        .assert_title("Profile saved")
        .assert_see_in("@plan", "free")
        .await;
}

#[laravel::test(app = create)]
async fn fields_are_cleared_typed_slowly_and_read(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/form")
        .clear("name")
        .assert_input_value("name", "")
        .type_slowly("name", "Abigail", 20)
        .assert_input_value("name", "Abigail")
        .assert_focused("name")
        .assert_not_focused("bio")
        .set_value("#name", "Set directly")
        .assert_value("#name", "Set directly")
        .assert_value_is_not("#name", "Abigail")
        .select_random("country")
        .await;

    assert_eq!(browser.value("#name").await, "Set directly");
    assert_eq!(browser.input_value("bio").await, "Writes code.");
    assert_eq!(
        browser
            .attribute("[name=locked]", "disabled")
            .await
            .as_deref(),
        Some("true")
    );
    assert_eq!(browser.attribute("[name=terms]", "checked").await, None);
    assert!(!browser.selected("country", "nl").await);
}

#[laravel::test(app = create)]
async fn the_csrf_token_comes_from_the_session(app: Application) {
    let browser = app.browser().await;

    browser.visit("/form").await;
    let token = browser
        .attribute("input[name=_token]", "value")
        .await
        .unwrap_or_default();
    browser
        .visit("/login")
        .assert_attribute("input[name=_token]", "value", token)
        .await;
}
