//! `src/Features/SupportWireables/UnitTest.php`.
//!
//! PHP's `Wireable` classes, with `toLivewire` and `fromLivewire`, are structs that derive
//! `Serialize`, `Deserialize` and `Wireable` here, with `serde(rename_all = "camelCase")` for the
//! `embeddedWireable` key. PHP's `$rules` are on the structs' fields, reached through a bare
//! `#[validate]` on the property. PHP's random strings are fixed ones.

use laravel::Application;
use laravel::validation::Validate;
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Livewire, Testable};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::create;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
#[serde(rename_all = "camelCase")]
pub struct WireableClass {
    #[validate(required, string)]
    pub message: String,
    #[validate]
    pub embedded_wireable: EmbeddedWireableClass,
}

impl WireableClass {
    fn new(message: &str, embedded_message: &str) -> Self {
        Self {
            message: message.to_owned(),
            embedded_wireable: EmbeddedWireableClass {
                message: embedded_message.to_owned(),
            },
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct EmbeddedWireableClass {
    #[validate(required, string)]
    pub message: String,
}

#[derive(Debug, Default, Component)]
pub struct ComponentWithWireablePublicProperty {
    #[validate]
    pub wireable: Option<WireableClass>,
}

#[component(name = "conformance.wireables.component")]
impl ComponentWithWireablePublicProperty {
    fn mount(&mut self, wireable: WireableClass) {
        self.wireable = Some(wireable);
    }

    #[action]
    async fn run_validation(&mut self) -> laravel::Result<()> {
        self.validate().await?;
        Ok(())
    }

    #[action]
    async fn run_validate_only(&mut self, property_name: String) -> laravel::Result<()> {
        self.validate_only(&property_name).await?;
        Ok(())
    }

    #[action]
    fn remove_wireable(&mut self) {
        self.reset_validation();
        self.wireable = None;
    }

    fn render(&self) -> View {
        view("livewire.conformance.wireables.component", data! {})
    }
}

const MESSAGE: &str = "wireable-message-q8Xr2";
const EMBEDDED_MESSAGE: &str = "embedded-message-Lm4Tz";

async fn mounted(
    app: &Application,
    wireable: WireableClass,
) -> Testable<ComponentWithWireablePublicProperty> {
    Livewire::test::<ComponentWithWireablePublicProperty>(app)
        .with("wireable", wireable)
        .await
}

/// PHP's `assertSee($text)` passes for an empty text: only a text that isn't empty is looked for.
fn assert_sees(component: &Testable<ComponentWithWireablePublicProperty>, texts: &[&str]) {
    component.assert_ok();
    for text in texts.iter().filter(|text| !text.is_empty()) {
        component.assert_see(text);
    }
}

/// PHP's `assertHasErrors([$field => 'required'])`: the field's message is the `required` one.
fn assert_required(component: &Testable<ComponentWithWireablePublicProperty>, field: &str) {
    component.assert_has_errors(&[field]);
    let message = component.errors().first(field).map(str::to_owned);
    assert!(
        message
            .as_deref()
            .is_some_and(|message| message.contains("required")),
        "`{field}` should fail `required`, its message is {message:?}"
    );
}

#[laravel::test(app = create)]
async fn test_a_wireable_can_be_set_as_a_public_property_and_validates(app: Application) {
    let mut component = mounted(&app, WireableClass::new(MESSAGE, EMBEDDED_MESSAGE)).await;
    assert_sees(&component, &[MESSAGE, EMBEDDED_MESSAGE]);
    component.refresh().await;
    assert_sees(&component, &[MESSAGE, EMBEDDED_MESSAGE]);
    component
        .call("run_validation", json!([]))
        .await
        .assert_ok()
        .assert_has_no_errors(&["wireable.message", "wireable.embeddedWireable.message"]);
    component
        .call("remove_wireable", json!([]))
        .await
        .assert_ok()
        .assert_dont_see(MESSAGE)
        .assert_dont_see(EMBEDDED_MESSAGE);
}

#[laravel::test(app = create)]
async fn test_a_wireable_can_be_updated(app: Application) {
    let mut component = mounted(&app, WireableClass::new("foo", "42")).await;
    component.assert_see("foo");
    component
        .set(
            "wireable",
            json!({"message": "bar", "embeddedWireable": {"message": "42"}}),
        )
        .await
        .assert_ok();
    component
        .set("wireable.message", "bar")
        .await
        .assert_ok()
        .assert_see("bar");
}

#[laravel::test(app = create)]
async fn test_a_wireable_can_be_set_as_a_public_property_and_validates_only(app: Application) {
    let mut component = mounted(&app, WireableClass::new(MESSAGE, EMBEDDED_MESSAGE)).await;
    assert_sees(&component, &[MESSAGE, EMBEDDED_MESSAGE]);
    component.refresh().await;
    assert_sees(&component, &[MESSAGE, EMBEDDED_MESSAGE]);
    component
        .call("run_validate_only", json!(["wireable.message"]))
        .await
        .assert_ok()
        .assert_has_no_errors(&["wireable.message"]);
    component
        .call(
            "run_validate_only",
            json!(["wireable.embeddedWireable.message"]),
        )
        .await
        .assert_ok()
        .assert_has_no_errors(&["wireable.embeddedWireable.message"]);
    component
        .call("remove_wireable", json!([]))
        .await
        .assert_ok()
        .assert_dont_see(MESSAGE)
        .assert_dont_see(EMBEDDED_MESSAGE);
}

#[laravel::test(app = create)]
async fn test_a_wireable_can_be_set_as_a_public_property_and_has_single_validation_error(
    app: Application,
) {
    let mut component = mounted(&app, WireableClass::new("", EMBEDDED_MESSAGE)).await;
    assert_sees(&component, &["", EMBEDDED_MESSAGE]);
    component.refresh().await;
    assert_sees(&component, &["", EMBEDDED_MESSAGE]);
    component
        .call("run_validation", json!([]))
        .await
        .assert_ok();
    assert_required(&component, "wireable.message");
    component.assert_has_no_errors(&["wireable.embeddedWireable.message"]);
    component
        .call("remove_wireable", json!([]))
        .await
        .assert_ok()
        .assert_dont_see(EMBEDDED_MESSAGE);
}

#[laravel::test(app = create)]
async fn test_a_wireable_can_be_set_as_a_public_property_and_has_single_validation_error_on_validates_only(
    app: Application,
) {
    let mut component = mounted(&app, WireableClass::new("", EMBEDDED_MESSAGE)).await;
    assert_sees(&component, &["", EMBEDDED_MESSAGE]);
    component.refresh().await;
    assert_sees(&component, &["", EMBEDDED_MESSAGE]);
    component
        .call("run_validate_only", json!(["wireable.message"]))
        .await
        .assert_ok();
    assert_required(&component, "wireable.message");
    component.assert_has_no_errors(&["wireable.embeddedWireable.message"]);
    component
        .call("remove_wireable", json!([]))
        .await
        .assert_ok()
        .assert_dont_see(EMBEDDED_MESSAGE);
}

#[laravel::test(app = create)]
async fn test_a_wireable_can_be_set_as_a_public_property_and_has_embedded_validation_error(
    app: Application,
) {
    let mut component = mounted(&app, WireableClass::new(MESSAGE, "")).await;
    assert_sees(&component, &[MESSAGE, ""]);
    component.refresh().await;
    assert_sees(&component, &[MESSAGE, ""]);
    component
        .call("run_validation", json!([]))
        .await
        .assert_ok();
    assert_required(&component, "wireable.embeddedWireable.message");
    component.assert_has_no_errors(&["wireable.message"]);
    component
        .call("remove_wireable", json!([]))
        .await
        .assert_ok()
        .assert_dont_see(MESSAGE);
}

#[laravel::test(app = create)]
async fn test_a_wireable_can_be_set_as_a_public_property_and_has_embedded_validation_error_on_validate_only(
    app: Application,
) {
    let mut component = mounted(&app, WireableClass::new(MESSAGE, "")).await;
    assert_sees(&component, &[MESSAGE, ""]);
    component.refresh().await;
    assert_sees(&component, &[MESSAGE, ""]);
    component
        .call(
            "run_validate_only",
            json!(["wireable.embeddedWireable.message"]),
        )
        .await
        .assert_ok();
    assert_required(&component, "wireable.embeddedWireable.message");
    component.assert_has_no_errors(&["wireable.message"]);
    component
        .call("remove_wireable", json!([]))
        .await
        .assert_ok()
        .assert_dont_see(MESSAGE);
}

#[laravel::test(app = create)]
async fn test_a_wireable_can_be_set_as_a_public_property_and_has_single_and_embedded_validation_errors(
    app: Application,
) {
    let mut component = mounted(&app, WireableClass::new("", "")).await;
    assert_sees(&component, &["", ""]);
    component.refresh().await;
    assert_sees(&component, &["", ""]);
    component
        .call("run_validation", json!([]))
        .await
        .assert_ok();
    assert_required(&component, "wireable.message");
    assert_required(&component, "wireable.embeddedWireable.message");
    component
        .call("remove_wireable", json!([]))
        .await
        .assert_ok();
}

#[laravel::test(app = create)]
async fn test_a_wireable_can_be_set_as_a_public_property_and_has_single_and_embedded_validation_errors_on_validate_only(
    app: Application,
) {
    let mut component = mounted(&app, WireableClass::new("", "")).await;
    assert_sees(&component, &["", ""]);
    component.refresh().await;
    assert_sees(&component, &["", ""]);
    component
        .call("run_validate_only", json!(["wireable.message"]))
        .await
        .assert_ok();
    assert_required(&component, "wireable.message");
    component.refresh().await;
    assert_sees(&component, &["", ""]);
    component
        .call(
            "run_validate_only",
            json!(["wireable.embeddedWireable.message"]),
        )
        .await
        .assert_ok();
    assert_required(&component, "wireable.embeddedWireable.message");
    component
        .call("remove_wireable", json!([]))
        .await
        .assert_ok();
}
