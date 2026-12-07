//! Pages and components.

use laravel::model::create;
use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

use crate::app::{User, create};

struct Login;

impl Page for Login {
    fn url(&self) -> String {
        "/login".to_owned()
    }

    fn assert<'a>(&self, browser: Steps<'a>) -> Steps<'a> {
        browser.assert_path_is(self.url()).assert_see("Sign in")
    }

    fn elements(&self) -> Elements {
        &[
            ("@email", "input[name=email]"),
            ("@password", "input[name=password]"),
        ]
    }
}

impl Login {
    fn sign_in<'a>(browser: Steps<'a>, email: &str, password: &str) -> Steps<'a> {
        browser
            .type_("@email", email)
            .type_("@password", password)
            .press("@login-button")
    }
}

struct Items;

impl Component for Items {
    fn selector(&self) -> String {
        ".items".to_owned()
    }

    fn assert<'a>(&self, browser: Steps<'a>) -> Steps<'a> {
        browser.assert_visible(self.selector())
    }

    fn elements(&self) -> Elements {
        &[("@second", "li:nth-child(2)")]
    }
}

#[laravel::test(app = create)]
async fn pages_bring_their_url_assertions_and_shortcuts(app: Application) -> laravel::Result<()> {
    create!(User {
        name: "Taylor",
        email: "taylor@laravel.com",
        password: "password",
    })
    .await?;
    let browser = app.browser().await;

    browser
        .visit_page(Login)
        .tap(|page| Login::sign_in(page, "taylor@laravel.com", "password"))
        .assert_path_is("/dashboard")
        .await;

    browser
        .visit("/login")
        .on(Login)
        .assert_input_value("@email", "")
        .await;

    Ok(())
}

#[laravel::test(app = create)]
async fn components_scope_their_steps(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/")
        .within_component(Items, |items| {
            items
                .assert_see_in("@second", "Two")
                .assert_dont_see("Welcome")
        })
        .assert_see("Welcome")
        .await;
}

#[laravel::test(app = create)]
#[should_panic(expected = "Unable to locate element [body .items].")]
async fn a_components_assertions_run_first(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/login")
        .within_component(Items, |items| items.assert_see("never reached"))
        .await;
}
