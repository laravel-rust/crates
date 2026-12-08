//! `src/Features/SupportReactiveProps/UnitTest.php`: the one test that doesn't need `#[Reactive]`,
//! which the crate doesn't have (matrix: GAP).
//!
//! PHP's `<livewire:child :oof="$foo" />` is `livewire("conformance.reactive.child", oof=foo)`.

use laravel::Application;
use laravel_livewire::Livewire;
use laravel_livewire::prelude::*;

use crate::create;

#[derive(Debug, Component)]
pub struct PassesAProp {
    pub foo: String,
}

impl Default for PassesAProp {
    fn default() -> Self {
        Self {
            foo: "bar".to_owned(),
        }
    }
}

#[component(name = "conformance.reactive.parent")]
impl PassesAProp {}

#[derive(Debug, Default, Component)]
pub struct TakesAProp {
    pub oof: Option<String>,
}

#[component(name = "conformance.reactive.child")]
impl TakesAProp {}

#[laravel::test(app = create)]
async fn test_can_pass_prop_to_child_component(app: Application) {
    Livewire::test::<PassesAProp>(&app)
        .await
        .assert_ok()
        .assert_see("bar");
}
