//! Addresses, redirects, routes, cookies, scopes, frames and the window.

use std::time::{Duration, Instant};

use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

use crate::app::{create, output, user_page};

#[laravel::test(app = create)]
async fn redirects_are_followed_and_the_url_is_checked(app: Application) {
    let browser = app.browser().await;
    let port = browser
        .base_url()
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .to_owned();

    browser
        .visit("/redirect")
        .assert_path_is("/landing")
        .assert_path_is("/land*")
        .assert_path_is_not("/redirect")
        .assert_path_begins_with("/land")
        .assert_path_ends_with("ing")
        .assert_path_contains("andi")
        .assert_url_is("http://localhost:*/landing")
        .assert_scheme_is("http")
        .assert_scheme_is_not("https")
        .assert_host_is("localhost")
        .assert_host_is_not("example.com")
        .assert_port_is(&port)
        .assert_port_is_not(80)
        .assert_query_string_has("from")
        .assert_query_string_has_value("from", "redirect")
        .assert_query_string_has_value("tags", "a,b")
        .assert_query_string_missing("missing")
        .assert_fragment_is("top")
        .assert_fragment_begins_with("to")
        .assert_fragment_is_not("bottom")
        .await;

    assert!(
        browser
            .url()
            .await
            .ends_with("/landing?from=redirect&tags[]=a&tags[]=b#top")
    );
}

#[laravel::test(app = create)]
async fn pages_that_change_their_own_address_as_they_load_are_visited(app: Application) {
    let browser = app.browser().await;

    // Chrome reports a page as loading again when the page changes its own address right after
    // it loaded, and a visit used to wait for its request's timeout now and then, about one in
    // ten for some of these. Each of them many times over.
    for when in [
        "dom-content-loaded",
        "load",
        "after-load",
        "fetched-at-start",
        "fetched-after-dom-content-loaded",
    ] {
        for kind in ["replace", "push"] {
            for visit in 0..12 {
                browser
                    .visit(format!("/changing-address/{when}/{kind}?visit={visit}"))
                    .assert_see(format!("Address changed {when}"))
                    .wait_until("location.search === '?changed=1'")
                    .assert_path_is(format!("/changing-address/{when}/{kind}"))
                    .await;
            }
        }
    }
}

#[laravel::test(app = create)]
async fn visits_that_load_no_new_page_leave_the_browser_where_it_was(app: Application) {
    let browser = app.browser().await;

    // A part of the same page, an empty answer and a file used to make a visit wait for its
    // request's timeout, every time.
    browser
        .visit("/")
        .visit("/#items")
        .assert_fragment_is("items")
        .assert_see("Welcome")
        .visit("/no-content")
        .assert_path_is("/")
        .assert_see("Welcome")
        .visit("/download")
        .assert_path_is("/")
        .assert_see("Welcome")
        .visit("/login")
        .assert_path_is("/login")
        .visit("/login")
        .assert_see("Sign in")
        .await;
}

#[laravel::test(app = create)]
async fn a_visit_of_a_part_of_the_same_page_goes_on_once_the_page_has_moved_there(
    app: Application,
) {
    let browser = app.browser().await;

    // Chrome answers the visit as soon as it has asked the page to move, and a busy page
    // moves a moment later, as any page may on a loaded machine. The visit waits for the move,
    // so the steps after it see the new address, and it doesn't wait for a timeout.
    browser.visit("/busy").await;
    for fragment in ["items", "more", "more", "top", "items"] {
        let started = Instant::now();
        browser
            .visit(format!("/busy#{fragment}"))
            .assert_fragment_is(fragment)
            .assert_script("location.hash", format!("#{fragment}"))
            .await;
        let took = started.elapsed();
        assert!(
            took < Duration::from_secs(3),
            "The visit of [#{fragment}] took {took:?}."
        );
    }
}

#[laravel::test(app = create)]
async fn visits_of_an_empty_answer_or_a_file_go_on_at_once(app: Application) {
    let browser = app.browser().await;

    browser.visit("/").await;
    for path in ["/no-content", "/download", "/no-content"] {
        let started = Instant::now();
        browser.visit(path).assert_path_is("/").await;
        let took = started.elapsed();
        assert!(
            took < Duration::from_secs(3),
            "The visit of [{path}] took {took:?}."
        );
    }
}

#[laravel::test(app = create)]
async fn routes_are_visited_by_their_handler(app: Application) {
    let browser = app.browser().await;

    browser
        .visit_route(user_page, 7)
        .assert_see("User 7")
        .assert_route_is(user_page, 7)
        .wait_for_route(user_page, 7)
        .visit("/")
        .back()
        .assert_route_is(user_page, 7)
        .forward()
        .assert_path_is("/")
        .refresh()
        .assert_path_is("/")
        .blank()
        .assert_url_is("about:blank")
        .await;
}

#[laravel::test(app = create)]
async fn cookies_are_read_written_and_deleted(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/cookies")
        .assert_has_cookie("flavor")
        .assert_cookie_value("flavor", "oatmeal")
        .assert_cookie_missing("missing")
        .add_cookie("theme", "dark")
        .visit("/theme")
        .assert_see("Theme: dark")
        .add_plain_cookie("plain", "as it is")
        .assert_has_plain_cookie("plain")
        .assert_plain_cookie_value("plain", "as it is")
        .delete_cookie("theme")
        .assert_cookie_missing("theme")
        .visit("/theme")
        .assert_see("Theme: none")
        .await;

    assert_eq!(browser.cookie("flavor").await.as_deref(), Some("oatmeal"));
    assert_eq!(
        browser.plain_cookie("plain").await.as_deref(),
        Some("as it is")
    );
    assert_eq!(browser.cookie("missing").await, None);
}

#[laravel::test(app = create)]
async fn scopes_narrow_where_steps_look(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/")
        .within(".items", |items| {
            items
                .assert_see("Two")
                .assert_dont_see("Welcome")
                .assert_count("li", 3)
                .elsewhere("h1", |heading| heading.assert_see("Welcome"))
        })
        .when_available("nav", |nav| nav.assert_see_link("Scripts"))
        .assert_see_anything_in(".greeting")
        .assert_see_nothing_in(".empty")
        .assert_attribute("@docs", "title", "Read the docs")
        .assert_attribute_contains("@docs", "class", "primary")
        .assert_attribute_doesnt_contain("@docs", "class", "secondary")
        .assert_attribute_missing("@docs", "data-missing")
        .assert_data_attribute("@docs", "section", "intro")
        .assert_aria_attribute("@docs", "label", "Documentation")
        .await;

    assert_eq!(browser.count(".items li").await, 3);
    assert!(browser.see_link("Profile form").await);
    assert_eq!(
        browser.attribute("@docs", "href").await.unwrap_or_default(),
        format!("{}/docs", browser.base_url())
    );
}

#[laravel::test(app = create)]
async fn frames_are_worked_in(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/frame")
        .assert_dont_see("Inside the frame")
        .within_frame("@inner", |frame| {
            frame
                .assert_see("Inside the frame")
                .click("@inner-button")
                .assert_see_in("@inner-button", "Clicked inside")
        })
        .assert_see("Outer page")
        .await;
}

/// The width of a PNG image, from its header.
fn png_width(png: &[u8]) -> u32 {
    assert_eq!(&png[1..4], b"PNG", "not a PNG");
    u32::from_be_bytes([png[16], png[17], png[18], png[19]])
}

#[laravel::test(app = create)]
async fn the_window_is_resized_and_saved(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/")
        .resize(1024, 700)
        .assert_script("window.outerWidth", 1024)
        .screenshot("window/home")
        .screenshot_element("@greeting", "window/greeting")
        .store_source("window/home")
        .fit_content()
        .assert_script(
            "window.innerWidth >= document.documentElement.scrollWidth",
            true,
        )
        .await;

    let home = std::fs::read(format!("{}/window/home.png", output("screenshots"))).unwrap();
    assert_eq!(png_width(&home), 1024);
    let greeting = std::fs::read(format!("{}/window/greeting.png", output("screenshots"))).unwrap();
    assert!(png_width(&greeting) < 1024);
    let source = std::fs::read_to_string(format!("{}/window/home.txt", output("source"))).unwrap();
    assert!(source.contains("Hello, visitor"));
}
