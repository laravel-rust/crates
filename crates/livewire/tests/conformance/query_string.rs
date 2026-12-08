//! `src/Features/SupportQueryString/UnitTest.php`.
//!
//! PHP's `#[Url]` is `#[url]` (README, "The query string"). The tests of PHP's attribute
//! objects (`getAttributes()`, sub-names, `getFromUrlQueryString`) are N/A; what they say about
//! the properties is ported.

use laravel::Application;
use laravel_livewire::Livewire;
use laravel_livewire::prelude::*;
use serde_json::Value;

use crate::create;

#[derive(Debug, Component)]
pub struct TracksCountInTheUrl {
    #[url]
    pub count: i64,
}

impl Default for TracksCountInTheUrl {
    fn default() -> Self {
        Self { count: 1 }
    }
}

#[component(name = "conformance.query-string.count")]
impl TracksCountInTheUrl {
    #[action]
    fn increment(&mut self) {
        self.count += 1;
    }
}

#[derive(Debug, Default, Component)]
pub struct ExistsAndNoexists {
    #[url]
    pub exists: Option<String>,
    #[url]
    pub noexists: Option<String>,
}

#[component(name = "conformance.query-string.exists")]
impl ExistsAndNoexists {}

#[laravel::test(app = create)]
async fn test_can_track_properties_in_the_url(app: Application) {
    let component = Livewire::test::<TracksCountInTheUrl>(&app).await;
    let url = component.effects().get("url");
    assert!(url.is_some(), "the first render has no `url` effect");
    assert!(url.unwrap().get("count").is_some());
}

/// PHP's `noexist` is its own marker for a missing parameter, so the test makes sure that the
/// word itself is a value like any other. An absent parameter leaves its property as it was:
/// PHP's `null`, which `assertEquals('', ..)` takes for `''`.
#[laravel::test(app = create)]
async fn test_noexist_query_parameter_is_allowed_value(app: Application) {
    Livewire::test::<ExistsAndNoexists>(&app)
        .with_query("exists", "noexist")
        .await
        .assert_ok()
        .assert_set("exists", "noexist")
        .assert_set("noexists", Value::Null);
}
