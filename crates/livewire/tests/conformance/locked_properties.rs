//! `src/Features/SupportLockedProperties/UnitTest.php`.
//!
//! PHP throws `CannotUpdateLockedPropertyException` ("Cannot update locked property: [count]"),
//! which an update request answers with a `419`; the crate refuses such an update with a `419`
//! (README: "The browser can't change a `#[locked]` property").

use laravel::Application;
use laravel_livewire::Livewire;
use laravel_livewire::prelude::*;
use serde_json::{Value, json};

use crate::{component, create, update};

#[derive(Debug, Component)]
pub struct LockedCount {
    #[locked]
    pub count: i64,
}

impl Default for LockedCount {
    fn default() -> Self {
        Self { count: 1 }
    }
}

#[component(name = "conformance.locked.count")]
impl LockedCount {
    #[action]
    fn increment(&mut self) {
        self.count += 1;
    }
}

#[derive(Debug, Component)]
pub struct LockedFoo {
    #[locked]
    pub foo: Value,
}

impl Default for LockedFoo {
    fn default() -> Self {
        Self {
            foo: json!({"count": 1}),
        }
    }
}

#[component(name = "conformance.locked.deep")]
impl LockedFoo {
    #[action]
    fn increment(&mut self) {
        let count = self.foo["count"].as_i64().unwrap_or_default();
        self.foo["count"] = json!(count + 1);
    }
}

#[derive(Debug, Component)]
pub struct LockedCountBesideCount2 {
    #[locked]
    pub count: i64,
    pub count2: i64,
}

impl Default for LockedCountBesideCount2 {
    fn default() -> Self {
        Self {
            count: 1,
            count2: 1,
        }
    }
}

#[component(name = "conformance.locked.similar-name")]
impl LockedCountBesideCount2 {}

#[laravel::test(app = create)]
async fn test_cant_update_locked_property(app: Application) {
    let mut component = Livewire::test::<LockedCount>(&app).await;
    component.assert_set("count", 1);
    component.set("count", 2).await.assert_status(419);
}

#[laravel::test(app = create)]
async fn test_cant_deeply_update_locked_property(app: Application) {
    let mut component = Livewire::test::<LockedFoo>(&app).await;
    component.assert_set("foo.count", 1);
    component.set("foo.count", 2).await.assert_status(419);
}

#[laravel::test(app = create)]
async fn test_can_update_locked_property_with_similar_name(app: Application) {
    let mut component = Livewire::test::<LockedCountBesideCount2>(&app).await;
    component.assert_set("count2", 1);
    component
        .set("count2", 2)
        .await
        .assert_ok()
        .assert_set("count2", 2)
        .assert_set("count", 1);
}

#[laravel::test(app = create)]
async fn test_updating_locked_property_returns_419_in_production(app: Application) {
    let testable = Livewire::test::<LockedCount>(&app).await;
    let snapshot = testable.snapshot().unwrap().to_owned();
    let response = update(
        &app,
        testable.response().unwrap(),
        vec![component(&snapshot, json!({"count": 2}), json!([]))],
    )
    .await;
    response.assert_status(419);

    // The same state with no update is fine: the refusal is about the update.
    let response = update(
        &app,
        testable.response().unwrap(),
        vec![component(&snapshot, json!({}), json!([]))],
    )
    .await;
    response.assert_ok();
}
