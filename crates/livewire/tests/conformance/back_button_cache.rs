//! `src/Features/SupportDisablingBackButtonCache/UnitTest.php`: the one test that doesn't need
//! `disableBackButtonCache()`, which the crate doesn't have (matrix: GAP).

use laravel::Application;
use laravel::testing::prelude::*;

use crate::base;

fn app() -> Application {
    base()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get(
                    "/conformance/test-route-without-livewire-component",
                    || async { "ok" },
                );
            });
        })
        .create()
}

#[laravel::test(app = app)]
async fn test_ensure_disable_browser_cache_middleware_is_not_applied_to_a_route_that_does_not_contain_a_component(
    app: Application,
) {
    let response = app
        .get("/conformance/test-route-without-livewire-component")
        .await;
    response.assert_ok();
    let cache_control = response
        .headers()
        .get("cache-control")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(
        !cache_control.contains("must-revalidate"),
        "Cache-Control is `{cache_control}`"
    );
}
