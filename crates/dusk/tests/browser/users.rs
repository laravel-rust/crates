//! Signing in: through the form, with `login_as`, and with two browsers at once.

use laravel::model::create;
use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

use crate::app::{User, create};

async fn taylor() -> laravel::Result<User> {
    create!(User {
        name: "Taylor",
        email: "taylor@laravel.com",
        password: "password",
    })
    .await
}

#[laravel::test(app = create)]
async fn users_sign_in_with_the_form(app: Application) -> laravel::Result<()> {
    let taylor = taylor().await?;
    let browser = app.browser().await;

    browser
        .visit("/login")
        .assert_guest()
        .type_("email", "taylor@laravel.com")
        .type_("password", "password")
        .press("Log in")
        .assert_path_is("/dashboard")
        .assert_see("Hello, Taylor")
        .assert_authenticated()
        .assert_authenticated_as(&taylor)
        .press("Log out")
        .assert_path_is("/")
        .assert_guest()
        .await;

    Ok(())
}

#[laravel::test(app = create)]
async fn wrong_passwords_are_refused(app: Application) -> laravel::Result<()> {
    taylor().await?;
    let browser = app.browser().await;

    browser
        .visit("/login")
        .type_("email", "taylor@laravel.com")
        .type_("password", "wrong")
        .press("@login-button")
        .assert_path_is("/login")
        .assert_see_in("@status", "These credentials do not match our records.")
        .assert_guest()
        .await;

    Ok(())
}

#[laravel::test(app = create)]
async fn login_as_signs_a_user_in_without_the_form(app: Application) -> laravel::Result<()> {
    let taylor = taylor().await?;
    let browser = app.browser().await;

    browser
        .login_as(&taylor)
        .visit("/dashboard")
        .assert_see("Hello, Taylor")
        .assert_authenticated_as(&taylor)
        .logout()
        .visit("/dashboard")
        .assert_see("Hello, guest")
        .assert_guest()
        .await;

    Ok(())
}

#[laravel::test(app = create)]
async fn remembered_users_get_a_cookie_that_logging_out_takes_away(
    app: Application,
) -> laravel::Result<()> {
    taylor().await?;
    let browser = app.browser().await;

    browser
        .visit("/login")
        .type_("email", "taylor@laravel.com")
        .type_("password", "password")
        .check("remember")
        .press("Log in")
        .assert_has_cookie("remember_web")
        .logout()
        .assert_cookie_missing("remember_web")
        .visit("/dashboard")
        .assert_see("Hello, guest")
        .await;

    Ok(())
}

#[laravel::test(app = create)]
async fn the_page_keeps_the_keyboard_after_a_password_is_sent(
    app: Application,
) -> laravel::Result<()> {
    taylor().await?;
    let browser = app.browser().await;

    // Chrome offers to save a password that a form sent, in a bubble that takes the keyboard from
    // the page, unless the profile says not to.
    for _ in 0..2 {
        browser
            .visit("/login")
            .type_("email", "taylor@laravel.com")
            .type_("password", "password")
            .assert_input_value("email", "taylor@laravel.com")
            .press("Log in")
            .assert_path_is("/dashboard")
            .visit("/")
            .click_link("Sign in")
            .assert_path_is("/login")
            .await;
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn two_browsers_are_two_users(app: Application) -> laravel::Result<()> {
    let taylor = taylor().await?;
    let [first, second] = app.browsers().await;

    first
        .login_as(&taylor)
        .visit("/dashboard")
        .assert_see("Hello, Taylor")
        .await;
    second
        .visit("/dashboard")
        .assert_see("Hello, guest")
        .assert_guest()
        .await;
    first
        .visit("/dashboard")
        .assert_authenticated_as(&taylor)
        .await;

    assert_eq!((first.index(), second.index()), (0, 1));
    Ok(())
}
