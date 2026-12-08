//! `src/Features/SupportMorphAwareBladeCompilation/UnitTest.php`.
//!
//! Blade wraps `@if` and `@foreach` in `<!--[if BLOCK]><![endif]-->` and
//! `<!--[if ENDBLOCK]><![endif]-->`; MiniJinja doesn't, and the README has authors write the marks
//! themselves where they need them. These tests check what the crate does with that HTML.

use laravel::Application;
use laravel::testing::prelude::*;
use laravel_livewire::prelude::*;

use crate::base;

fn app() -> Application {
    base()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.view(
                    "/conformance/morph/plain",
                    "livewire.conformance.morph.plain",
                );
                route.view("/conformance/morph/page", "livewire.conformance.morph.page");
            });
        })
        .create()
}

const BLOCK: &str = "<!--[if BLOCK]><![endif]-->";
const ENDBLOCK: &str = "<!--[if ENDBLOCK]><![endif]-->";

#[laravel::test(app = app)]
async fn test_morph_markers_are_not_output_when_not_used_within_a_livewire_context(
    app: Application,
) {
    let response = app.get("/conformance/morph/plain").await;
    response.assert_ok().assert_see("Test");
    let html = response.text();
    assert_eq!(html.matches(BLOCK).count(), 0);
    assert_eq!(html.matches(ENDBLOCK).count(), 0);
}

#[derive(Debug, Default, Component)]
pub struct Marked {}

#[component(name = "conformance.morph.marked")]
impl Marked {}

/// The marks the component's view has come out once each, as Blade's would.
#[laravel::test(app = app)]
async fn test_morph_markers_are_output_when_used_within_a_livewire_context(app: Application) {
    let response = app.get("/conformance/morph/page").await;
    response.assert_ok().assert_see("Test");
    let html = response.text();
    assert_eq!(html.matches(BLOCK).count(), 1);
    assert_eq!(html.matches(ENDBLOCK).count(), 1);
}
