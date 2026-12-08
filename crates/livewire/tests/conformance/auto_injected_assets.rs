//! `src/Features/SupportAutoInjectedAssets/UnitTest.php`.
//!
//! PHP's tests call `injectAssets` on bare HTML. Here the same HTML is a page with a component in
//! it, and the tests check where the styles and the script land.

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;

use crate::base;

fn routes(builder: ApplicationBuilder) -> Application {
    builder
        .with_routing(|routing, _| {
            routing.web(|route| {
                for page in [
                    "before-closing",
                    "html-only",
                    "doctype-only",
                    "weird",
                    "header",
                    "without",
                    "with",
                ] {
                    route.view(
                        &format!("/conformance/assets/{page}"),
                        &format!("livewire.conformance.assets.{page}"),
                    );
                }
                route.get("/conformance/assets/view", uses_component);
            });
        })
        .create()
}

fn app() -> Application {
    routes(base())
}

fn without_injection() -> Application {
    routes(base().with_env("LIVEWIRE_INJECT_ASSETS", "false"))
}

async fn uses_component() -> View {
    view(
        "livewire.conformance.assets.uses-component",
        data! { variable => "cheese" },
    )
}

#[derive(Debug, Default, Component)]
pub struct Tiny {}

#[component(name = "conformance.assets.tiny")]
impl Tiny {}

/// The page's HTML.
async fn page(app: &Application, name: &str) -> String {
    let response = app.get(format!("/conformance/assets/{name}")).await;
    response.assert_ok();
    response.text()
}

/// Whether the styles end right where `closing` starts, as PHP puts them before the tag.
fn styles_before(html: &str, closing: &str) -> bool {
    html.find(closing)
        .is_some_and(|end| html[..end].ends_with("</style>"))
}

/// Whether the script ends right where `closing` starts.
fn script_before(html: &str, closing: &str) -> bool {
    html.rfind(closing)
        .is_some_and(|end| html[..end].ends_with("</script>"))
}

fn excerpt(html: &str) -> String {
    html.lines()
        .filter(|line| !line.contains("wire:snapshot"))
        .map(|line| line.chars().take(120).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[laravel::test(app = app)]
async fn test_it_injects_livewire_assets_before_closing_tags(app: Application) {
    let html = page(&app, "before-closing").await;
    assert!(styles_before(&html, "</head>"), "{}", excerpt(&html));
    assert!(script_before(&html, "</body>"), "{}", excerpt(&html));
}

/// Without a head and a body, the styles go right after `<html>` and the script right before
/// `</html>`.
#[laravel::test(app = app)]
#[ignore = "LW-8: without a head and a body, the styles go before <html> and a doctype"]
async fn test_it_injects_livewire_assets_html_only(app: Application) {
    let html = page(&app, "html-only").await;
    assert!(html.starts_with("<html><style"), "{}", excerpt(&html));
    assert!(script_before(&html, "</html>"), "{}", excerpt(&html));

    // With a doctype, which has to stay first: anything before it puts browsers in quirks mode.
    let html = page(&app, "doctype-only").await;
    assert!(
        html.starts_with("<!doctype html>\n<html><style"),
        "{}",
        excerpt(&html)
    );
}

#[laravel::test(app = app)]
#[ignore = "LW-8: </body > with whitespace isn't found"]
async fn test_it_injects_livewire_assets_weirdly_formatted_html(app: Application) {
    let html = page(&app, "weird").await;
    assert!(styles_before(&html, "</head>"), "{}", excerpt(&html));
    assert!(script_before(&html, "</body\n    >"), "{}", excerpt(&html));
}

#[laravel::test(app = app)]
#[ignore = "LW-8: </body > with whitespace isn't found"]
async fn test_it_injects_livewire_assets_html_with_header(app: Application) {
    let html = page(&app, "header").await;
    assert!(styles_before(&html, "</Head>"), "{}", excerpt(&html));
    assert!(script_before(&html, "</bOdY\n    >"), "{}", excerpt(&html));
}

#[laravel::test(app = without_injection)]
async fn test_can_disable_auto_injection_using_config(app: Application) {
    assert!(
        !page(&app, "without")
            .await
            .contains("/vendor/livewire/livewire")
    );
    assert!(
        !page(&app, "with")
            .await
            .contains("/vendor/livewire/livewire")
    );
}

#[laravel::test(app = app)]
async fn test_only_auto_injects_when_a_livewire_component_was_rendered_on_the_page(
    app: Application,
) {
    assert!(
        !page(&app, "without")
            .await
            .contains("/vendor/livewire/livewire")
    );
    assert!(
        page(&app, "with")
            .await
            .contains("/vendor/livewire/livewire")
    );
}

#[laravel::test(app = app)]
async fn test_response_maintains_original_view_after_asset_injection(app: Application) {
    let response = app.get("/conformance/assets/view").await;
    response
        .assert_ok()
        .assert_see("cheese")
        .assert_see("/vendor/livewire/livewire")
        .assert_view_is("livewire.conformance.assets.uses-component")
        .assert_view_has("variable", "cheese");
}
