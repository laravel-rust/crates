//! `src/Features/SupportStdClasses/UnitTest.php`.
//!
//! PHP's `(object)[]` is an empty `serde_json::Value` object. A key that isn't in it is not
//! there for `get`, where PHP's `data_get` says `null`.

use laravel::Application;
use laravel_livewire::Livewire;
use laravel_livewire::prelude::*;
use serde_json::{Value, json};

use crate::create;

#[derive(Debug, Default, Component)]
pub struct HasAnObject {
    pub obj: Value,
}

#[component(name = "conformance.std.component")]
impl HasAnObject {
    fn mount(&mut self) {
        self.obj = json!({});
    }
}

#[laravel::test(app = create)]
async fn test_can_use_wire_stdclass_property(app: Application) {
    let mut component = Livewire::test::<HasAnObject>(&app).await;
    component.assert_ok();
    assert_eq!(component.get::<Value>("obj.property"), None);
    component
        .set("obj.property", "foo")
        .await
        .assert_set("obj.property", "foo");
    component
        .set("obj.property", "bar")
        .await
        .assert_set("obj.property", "bar");
}
