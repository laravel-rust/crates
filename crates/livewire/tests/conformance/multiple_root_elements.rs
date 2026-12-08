//! `src/Features/SupportMultipleRootElementDetection/UnitTest.php`.
//!
//! PHP's `app.debug` is `APP_DEBUG`. PHP throws `MultipleRootElementsDetectedException` from the
//! mount ("Livewire only supports one HTML element per component. Multiple root elements detected
//! for component: [..]"); the port expects the mount to fail with an error that says as much.

use laravel::Application;
use laravel_livewire::Livewire;
use laravel_livewire::prelude::*;

use crate::base;

fn debug() -> Application {
    base().with_env("APP_DEBUG", "true").create()
}

fn production() -> Application {
    base().with_env("APP_DEBUG", "false").create()
}

#[derive(Debug, Default, Component)]
pub struct TwoRootElements {}

#[component(name = "conformance.roots.two")]
impl TwoRootElements {}

#[derive(Debug, Default, Component)]
pub struct ARootAndAScript {}

#[component(name = "conformance.roots.script")]
impl ARootAndAScript {}

#[laravel::test(app = debug)]
async fn test_two_or_more_root_elements_throws_an_error(app: Application) {
    let component = Livewire::test::<TwoRootElements>(&app).await;
    let response = component.response().unwrap();
    assert!(
        !response.status().is_success(),
        "a view with two root elements should fail its mount when APP_DEBUG is on, it answered {}",
        response.status()
    );
    // The error says what PHP's says: one root element per component, and which component.
    let body = response.text();
    assert!(
        body.contains("one root element per component") && body.contains("conformance.roots.two"),
        "the error should name the rule and the component"
    );
}

#[laravel::test(app = debug)]
async fn test_allow_script_tags_as_second_element(app: Application) {
    Livewire::test::<ARootAndAScript>(&app).await.assert_ok();
}

#[laravel::test(app = production)]
async fn test_dont_throw_error_in_production_so_that_there_is_no_perf_penalty(app: Application) {
    Livewire::test::<TwoRootElements>(&app).await.assert_ok();
}
