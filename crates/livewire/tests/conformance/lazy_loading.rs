//! `src/Features/SupportLazyLoading/UnitTest.php`: the one test that isn't about lazy components,
//! which the crate doesn't have (matrix: GAP).
//!
//! PHP throws `MethodNotFoundException`; the crate answers a call of something that isn't an
//! action with a `404` (README, "Status codes").

use laravel::Application;
use laravel_livewire::Livewire;
use laravel_livewire::prelude::*;
use serde_json::json;

use crate::create;

#[derive(Debug, Default, Component)]
pub struct NotLazy {}

#[component(name = "conformance.lazy.not-lazy")]
impl NotLazy {}

#[laravel::test(app = create)]
async fn test_a_lazy_load_call_on_a_non_lazy_component_is_not_claimed(app: Application) {
    let mut component = Livewire::test::<NotLazy>(&app).await;
    component.assert_ok();
    component
        .call("__lazyLoad", json!(["invalid"]))
        .await
        .assert_status(404);
}
