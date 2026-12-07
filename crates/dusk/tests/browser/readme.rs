//! "Testing your application" in the README: its handlers and its test, as the README shows
//! them, so the README's test is one that passes.

use laravel::http::Redirect;
use laravel::session::Session;
use laravel::view::Html;

/// The newsletter's form, with what the last subscription said.
pub async fn newsletter(session: Session) -> Html {
    let status = session.get::<String>("status").unwrap_or_default();

    Html::raw(format!(
        r#"<!doctype html>
<title>Newsletter</title>
<p dusk="status">{status}</p>
<form method="POST" action="/newsletter">
    <input type="hidden" name="_token" value="{token}">
    <label>Email <input type="email" name="email" required></label>
    <button>Subscribe</button>
</form>"#,
        token = session.token()
    ))
}

/// Subscribes the visitor, and goes back to the form.
pub async fn subscribe(session: Session) -> Redirect {
    session.flash("status", "Thanks for subscribing.");
    Redirect::to("/newsletter")
}

use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

#[laravel::test(app = crate::app::create)]
async fn visitors_subscribe_to_the_newsletter(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/newsletter")
        .press("Subscribe")
        .assert_see_nothing_in("@status")
        .type_("email", "taylor@laravel.com")
        .press("Subscribe")
        .assert_path_is("/newsletter")
        .assert_see_in("@status", "Thanks for subscribing.")
        .assert_no_console_errors()
        .await;
}

const README: &str = include_str!("../../README.md");

/// The code of the first `rust` block after `marker`, in the README's "Testing your application".
fn block_after(marker: &str) -> &'static str {
    let testing = README
        .split("## Testing your application")
        .nth(1)
        .expect("the README has a Testing your application section");
    let section = &testing[testing.find(marker).expect("the marker is in the section")..];
    let start = section.find("```rust").expect("a rust block") + "```rust".len();
    let block = &section[start..];
    let block = &block[block.find('\n').unwrap() + 1..];
    &block[..block.find("\n```").unwrap() + 1]
}

#[test]
fn the_readme_shows_the_handlers_and_the_test_that_this_file_runs() {
    let this = include_str!("readme.rs");

    let handlers = block_after("routes them");
    assert!(
        this.contains(handlers),
        "the README's handlers are not the ones this file has"
    );

    let test = block_after("This test passes");
    let body = &test[test.find("async fn").expect("the test is an async fn")..];
    assert!(
        this.contains(body),
        "the README's test is not the one this file runs"
    );
    for import in [
        "use laravel::testing::prelude::*;",
        "use laravel_dusk::prelude::*;",
    ] {
        assert!(
            test.contains(import),
            "the README's test doesn't import {import}"
        );
    }
}
