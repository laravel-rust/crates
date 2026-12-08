//! `src/Features/SupportValidation/UnitTest.php`.
//!
//! PHP passes rules to `validate()` and `validateOnly()` at runtime, or keeps them in `rules()`;
//! Rust puts them on the fields, so each PHP rule set is a component of its own here. A property
//! with rules is checked whenever the page changes it (README: "Some things work differently"),
//! so where a PHP test sets a property to prepare a `validateOnly`, the port changes it with an
//! action, and the check that runs is the one the test is about.

use laravel::Application;
use laravel::testing::prelude::*;
use laravel::validation::{Field, InputValue, RuleError, Valid, Validate, ValidationRule, invalid};
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Livewire, Testable};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::base;

fn app() -> Application {
    base()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get(
                    "/conformance/validation/full-page",
                    laravel_livewire::page::<SharedErrorsPage>,
                );
                route.post("/conformance/validation/form", submit_bar);
                route.view(
                    "/conformance/validation/plain",
                    "livewire.conformance.validation.page",
                );
            });
        })
        .create()
}

fn dump() -> View {
    view("livewire.conformance.validation.dump", data! {})
}

/// The first message of `field`.
fn first<C: Component>(component: &Testable<C>, field: &str) -> Option<String> {
    component.errors().first(field).map(str::to_owned)
}

// ---------------------------------------------------------------------------------------------
// #[Validate] on properties.

#[derive(Debug, Default, Component)]
pub struct RequiredFooBar {
    #[validate(required)]
    pub foo: String,
    #[validate(required)]
    pub bar: String,
}

#[component(name = "conformance.validation.required-foo-bar")]
impl RequiredFooBar {
    #[action]
    fn clear(&mut self) {
        self.reset_validation();
    }

    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_update_triggers_rule_attribute(app: Application) {
    let mut component = Livewire::test::<RequiredFooBar>(&app).await;
    component
        .set("bar", "testing...")
        .await
        .assert_has_no_errors(&[]);
    component.set("foo", "").await.assert_has_errors(&["foo"]);
    component.call("clear", ()).await.assert_has_no_errors(&[]);
    component.call("save", ()).await.assert_has_errors(&["foo"]);
}

/// PHP's `#[Validate]` without a rule takes the rules of `rules()`; in Rust they sit on the field.
#[laravel::test(app = app)]
async fn test_validate_can_be_used_without_a_rule(app: Application) {
    let mut component = Livewire::test::<RequiredFooBar>(&app).await;
    component
        .set("foo", "testing...")
        .await
        .assert_has_no_errors(&[]);
    component.set("foo", "").await.assert_has_errors(&["foo"]);
}

#[derive(Debug, Default, Component)]
pub struct LabeledFoo {
    #[validate(required, min_length(3), label = "The Foo")]
    pub foo: String,
}

#[component(name = "conformance.validation.labeled-foo")]
impl LabeledFoo {
    fn render(&self) -> View {
        dump()
    }
}

/// Also `test_rule_attribute_supports_custom_attribute_as_alias`: `as:` is PHP's other spelling
/// of `attribute:`, and both are `label` in Rust.
#[laravel::test(app = app)]
async fn test_rule_attribute_supports_custom_attribute(app: Application) {
    let mut component = Livewire::test::<LabeledFoo>(&app).await;
    component.set("foo", "te").await.assert_has_errors(&[]);
    assert_eq!(
        first(&component, "foo").as_deref(),
        Some("The The Foo field must be at least 3 characters.")
    );
}

#[derive(Debug, Default, Component)]
pub struct MessageFoo {
    #[validate(min_length(5).message("Your foo is too short."))]
    pub foo: String,
}

#[component(name = "conformance.validation.message-foo")]
impl MessageFoo {
    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_rule_attribute_supports_custom_messages(app: Application) {
    let mut component = Livewire::test::<MessageFoo>(&app).await;
    component.set("foo", "te").await.assert_has_errors(&[]);
    assert_eq!(
        first(&component, "foo").as_deref(),
        Some("Your foo is too short.")
    );
}

#[derive(Debug, Default, Component)]
pub struct RepeatedMessages {
    #[validate(
        required.message("Please provide a post title"),
        min_length(3).message("This title is too short")
    )]
    pub title: String,
}

#[component(name = "conformance.validation.repeated-messages")]
impl RepeatedMessages {
    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_rule_attribute_supports_custom_messages_when_using_repeated_attributes(
    app: Application,
) {
    let mut component = Livewire::test::<RepeatedMessages>(&app).await;
    component
        .set("title", "")
        .await
        .assert_has_errors(&["title"]);
    assert_eq!(
        first(&component, "title").as_deref(),
        Some("Please provide a post title")
    );
}

#[derive(Debug, Default, Component)]
pub struct MultipleRules {
    #[validate(required, min_length(2), max_length(3))]
    pub foo: String,
}

#[component(name = "conformance.validation.multiple-rules")]
impl MultipleRules {
    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_rule_attributes_can_contain_multiple_rules(app: Application) {
    let mut component = Livewire::test::<MultipleRules>(&app).await;
    component.set("foo", "").await;
    assert_eq!(
        first(&component, "foo").as_deref(),
        Some("The foo field is required.")
    );
    component.set("foo", "1").await;
    assert_eq!(
        first(&component, "foo").as_deref(),
        Some("The foo field must be at least 2 characters.")
    );
    component.set("foo", "12345").await;
    assert_eq!(
        first(&component, "foo").as_deref(),
        Some("The foo field must not be greater than 3 characters.")
    );
    component.set("foo", "ok").await.assert_has_no_errors(&[]);
}

#[derive(Debug, Default, Component)]
pub struct RepeatedRules {
    #[validate(required)]
    #[validate(min_length(2))]
    #[validate(max_length(3))]
    pub foo: String,
    #[validate(max_length(1))]
    pub bar: String,
}

#[component(name = "conformance.validation.repeated-rules")]
impl RepeatedRules {
    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_rule_attributes_can_contain_multiple_rules_userland(app: Application) {
    let mut component = Livewire::test::<RepeatedRules>(&app).await;
    component.set("foo", "").await;
    assert_eq!(
        first(&component, "foo").as_deref(),
        Some("The foo field is required.")
    );
    component.set("foo", "1").await;
    assert_eq!(
        first(&component, "foo").as_deref(),
        Some("The foo field must be at least 2 characters.")
    );
    component.set("foo", "12345").await;
    assert_eq!(
        first(&component, "foo").as_deref(),
        Some("The foo field must not be greater than 3 characters.")
    );
    component.set("foo", "ok").await.assert_has_no_errors(&[]);
}

#[laravel::test(app = app)]
async fn test_rule_attributes_can_be_repeated(app: Application) {
    let mut component = Livewire::test::<RepeatedRules>(&app).await;
    component.set("foo", "").await.assert_has_errors(&["foo"]);
    component.set("foo", "1").await.assert_has_errors(&["foo"]);
    component
        .set("foo", "12345")
        .await
        .assert_has_errors(&["foo"]);
    component.set("foo", "ok").await.assert_has_no_errors(&[]);
    component.set("bar", "12").await.assert_has_errors(&["bar"]);
    assert_eq!(
        first(&component, "bar").as_deref(),
        Some("The bar field must not be greater than 1 characters.")
    );
    component.set("bar", "1").await.assert_has_no_errors(&[]);
}

// ---------------------------------------------------------------------------------------------
// The rules of `$rules`, here on the fields.

/// PHP's `numeric`, for text: Laravel Rust leaves numbers to the field's type.
struct Numeric;

impl ValidationRule for Numeric {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let numeric = match field.value {
            Some(InputValue::Number(_)) | None | Some(InputValue::Null) => true,
            Some(InputValue::String(text)) => text.trim().parse::<f64>().is_ok(),
            Some(_) => false,
        };
        if numeric {
            Ok(())
        } else {
            Err(field.reject("The :attribute field must be a number."))
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct BazItem {
    #[validate(Numeric)]
    pub foo: String,
}

#[derive(Debug, Component)]
pub struct RulesProperty {
    #[validate(required)]
    pub foo: String,
    #[validate(required)]
    pub bar: String,
    #[validate]
    pub baz: Vec<BazItem>,
}

impl Default for RulesProperty {
    fn default() -> Self {
        Self {
            foo: String::new(),
            bar: "baz".to_owned(),
            baz: Vec::new(),
        }
    }
}

#[component(name = "conformance.validation.rules-property")]
impl RulesProperty {
    fn mount(&mut self) {
        self.baz = ["a", "b"]
            .into_iter()
            .map(|foo| BazItem {
                foo: foo.to_owned(),
            })
            .collect();
    }

    async fn updated_bar(&mut self) -> laravel::Result<()> {
        self.validate_only("bar").await
    }

    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_validate_with_rules_property(app: Application) {
    let mut component = Livewire::test::<RulesProperty>(&app).await;
    component.set("foo", "").await;
    component.call("save", ()).await.assert_has_errors(&["foo"]);
}

#[laravel::test(app = app)]
async fn test_validate_only_with_rules_property(app: Application) {
    let mut component = Livewire::test::<RulesProperty>(&app).await;
    component.set("bar", "").await.assert_has_errors(&["bar"]);
}

#[derive(Debug, Default, Component)]
pub struct WithoutRules {
    pub foo: Option<String>,
}

#[component(name = "conformance.validation.without-rules")]
impl WithoutRules {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    fn render(&self) -> View {
        dump()
    }
}

/// PHP throws `MissingRulesException` when `validate()` finds no rules at all.
#[laravel::test(app = app)]
#[ignore = "LW-3: validate() without any rules succeeds"]
async fn test_validate_without_rules_property_and_no_args_throws_exception(app: Application) {
    let mut component = Livewire::test::<WithoutRules>(&app).await;
    component.call("save", ()).await;
    assert!(
        !component.response().unwrap().status().is_success(),
        "validate() without any rules succeeded"
    );
}

/// `assertHasErrors('baz.*.foo')` reads a wildcard; `assert_has_errors` takes the keys.
#[laravel::test(app = app)]
async fn test_can_validate_collection_properties(app: Application) {
    let mut component = Livewire::test::<RulesProperty>(&app).await;
    component.set("foo", "filled").await;
    component
        .call("save", ())
        .await
        .assert_has_errors(&["baz.0.foo", "baz.1.foo"]);
    component.set("baz.0.foo", 123).await;
    component.set("baz.1.foo", 456).await;
    component
        .call("save", ())
        .await
        .assert_has_no_errors(&["baz.0.foo", "baz.1.foo"]);
}

// ---------------------------------------------------------------------------------------------
// ForValidation: `validate(['foo' => 'required', 'bar' => 'required'])` and friends.

#[derive(Debug, Component)]
pub struct FooBar {
    #[validate(required)]
    pub foo: String,
    #[validate(required)]
    pub bar: String,
}

impl Default for FooBar {
    fn default() -> Self {
        Self {
            foo: "foo".to_owned(),
            bar: String::new(),
        }
    }
}

#[component(name = "conformance.validation.foo-bar")]
impl FooBar {
    #[action]
    async fn run_validation(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    #[action]
    async fn run_validation_only(&mut self, field: String) -> laravel::Result<()> {
        self.validate_only(&field).await
    }

    /// Changes `foo` without the check that an update of it runs.
    #[action]
    fn put_foo(&mut self, value: String) {
        self.foo = value;
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_validate_component_properties(app: Application) {
    let mut component = Livewire::test::<FooBar>(&app).await;
    component.call("run_validation", ()).await;
    component
        .assert_dont_see("The foo field is required")
        .assert_see("The bar field is required");
}

#[laravel::test(app = app)]
async fn test_validation_errors_persist_across_requests(app: Application) {
    let mut component = Livewire::test::<FooBar>(&app).await;
    component
        .call("run_validation", ())
        .await
        .assert_see("The bar field is required");
    component
        .set("foo", "bar")
        .await
        .assert_see("The bar field is required");
}

#[laravel::test(app = app)]
async fn test_old_validation_errors_are_overwritten_if_new_request_has_errors(app: Application) {
    let mut component = Livewire::test::<FooBar>(&app).await;
    component.call("run_validation", ()).await;
    component.set("foo", "").await;
    component.call("run_validation", ()).await;
    component
        .refresh()
        .await
        .assert_see("The foo field is required");
}

#[laravel::test(app = app)]
async fn test_old_validation_is_cleared_if_new_validation_passes(app: Application) {
    let mut component = Livewire::test::<FooBar>(&app).await;
    component.set("foo", "").await;
    component.set("bar", "").await;
    component
        .call("run_validation", ())
        .await
        .assert_see("The foo field is required")
        .assert_see("The bar field is required");
    component.set("foo", "foo").await;
    component.set("bar", "bar").await;
    component
        .call("run_validation", ())
        .await
        .assert_dont_see("The foo field is required")
        .assert_dont_see("The bar field is required");
}

#[laravel::test(app = app)]
async fn test_can_validate_only_a_specific_field_and_preserve_other_validation_messages(
    app: Application,
) {
    let mut component = Livewire::test::<FooBar>(&app).await;
    component.set("foo", "foo").await;
    component.set("bar", "").await;
    component
        .call("run_validation", ())
        .await
        .assert_dont_see("The foo field is required")
        .assert_see("The bar field is required");
    component.call("put_foo", "").await;
    component
        .call("run_validation_only", "foo")
        .await
        .assert_see("The foo field is required")
        .assert_see("The bar field is required");
}

#[laravel::test(app = app)]
async fn test_can_assert_has_no_errors_when_no_validation_has_failed_and_specific_keys_are_supplied(
    app: Application,
) {
    let mut component = Livewire::test::<FooBar>(&app).await;
    component.set("foo", "foo").await;
    component.set("bar", "bar").await;
    component
        .call("run_validation", ())
        .await
        .assert_has_no_errors(&["foo"]);
}

/// A view that the component's view includes sees the component's errors.
#[laravel::test(app = app)]
async fn test_validation_errors_are_shared_for_all_views(app: Application) {
    let mut component = Livewire::test::<FooBar>(&app).await;
    component.set("bar", "").await;
    component
        .call("run_validation", ())
        .await
        .assert_see("sharedError:The bar field is required");
}

#[derive(Debug, Default, Component)]
pub struct MessageBar {
    #[validate(required.message("Custom Message"))]
    pub bar: String,
}

#[component(name = "conformance.validation.message-bar")]
impl MessageBar {
    #[action]
    async fn run_validation(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    fn render(&self) -> View {
        dump()
    }
}

/// Also `test_validate_component_properties_with_custom_message_property`: messages passed to
/// `validate()` and kept in `$messages` are a rule's `.message(..)` in Rust.
#[laravel::test(app = app)]
async fn test_validate_component_properties_with_custom_message(app: Application) {
    let mut component = Livewire::test::<MessageBar>(&app).await;
    component
        .call("run_validation", ())
        .await
        .assert_see("Custom Message");
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct LabeledItem {
    pub foo: String,
    #[validate(required, label = "Items Baz")]
    pub baz: String,
}

#[derive(Debug, Component)]
pub struct LabeledBarItems {
    #[validate(required, label = "foobar")]
    pub bar: String,
    #[validate]
    pub items: Vec<LabeledItem>,
}

impl Default for LabeledBarItems {
    fn default() -> Self {
        Self {
            bar: String::new(),
            items: vec![
                LabeledItem {
                    foo: "bar".to_owned(),
                    baz: "blab".to_owned(),
                },
                LabeledItem {
                    foo: "bar".to_owned(),
                    baz: String::new(),
                },
            ],
        }
    }
}

#[component(name = "conformance.validation.labeled-bar-items")]
impl LabeledBarItems {
    #[action]
    async fn run_validation(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    #[action]
    async fn run_validation_only(&mut self, field: String) -> laravel::Result<()> {
        self.validate_only(&field).await
    }

    fn render(&self) -> View {
        dump()
    }
}

/// Also `test_validate_component_properties_with_custom_attribute`: attributes passed to
/// `validate()` and kept in `$validationAttributes` are a field's `label` in Rust.
#[laravel::test(app = app)]
async fn test_validate_component_properties_with_custom_attribute_property(app: Application) {
    let mut component = Livewire::test::<LabeledBarItems>(&app).await;
    component
        .call("run_validation", ())
        .await
        .assert_see("The foobar field is required.")
        .assert_see("The Items Baz field is required.");
}

#[laravel::test(app = app)]
#[ignore = "LW-1: validate_only with a * path checks nothing"]
async fn test_can_validate_only_a_specific_field_with_custom_attributes_property(app: Application) {
    let mut component = Livewire::test::<LabeledBarItems>(&app).await;
    component
        .call("run_validation_only", "bar")
        .await
        .assert_see("The foobar field is required.");
    // A wildcard...
    component
        .call("run_validation_only", "items.*.baz")
        .await
        .assert_see("The Items Baz field is required.");
    // ...and one item.
    component
        .call("run_validation_only", "items.1.baz")
        .await
        .assert_see("The Items Baz field is required.");
}

#[derive(Debug, Component)]
pub struct EmailList {
    #[validate(each(email))]
    pub emails: Vec<String>,
}

impl Default for EmailList {
    fn default() -> Self {
        Self {
            emails: vec!["foo@bar.com".to_owned(), "invalid-email".to_owned()],
        }
    }
}

#[component(name = "conformance.validation.email-list")]
impl EmailList {
    #[action]
    async fn run_validation(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_validate_nested_component_properties(app: Application) {
    let mut component = Livewire::test::<EmailList>(&app).await;
    component.call("run_validation", ()).await;
    let html = component.effects()["html"].as_str().unwrap_or_default();
    assert!(
        html.contains("The emails.1 field must be a valid email address."),
        "{:?}",
        component.errors()
    );
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct Item {
    #[validate(required, string)]
    pub foo: String,
    #[validate(required, string)]
    pub baz: String,
}

#[derive(Debug, Component)]
pub struct DeepItems {
    #[validate]
    pub items: Vec<Item>,
}

impl Default for DeepItems {
    fn default() -> Self {
        Self {
            items: vec![
                Item {
                    foo: "bar".to_owned(),
                    baz: "blab".to_owned(),
                },
                Item {
                    foo: "bar".to_owned(),
                    baz: String::new(),
                },
            ],
        }
    }
}

#[component(name = "conformance.validation.deep-items")]
impl DeepItems {
    #[action]
    async fn run_deeply_nested_validation(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    #[action]
    async fn run_deeply_nested_validation_only(&mut self, field: String) -> laravel::Result<()> {
        self.validate_only(&field).await
    }

    /// Changes an item's `baz` without the check that an update of it runs.
    #[action]
    fn put_baz(&mut self, index: usize, value: String) {
        self.items[index].baz = value;
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_validate_deeply_nested_component_properties(app: Application) {
    let mut component = Livewire::test::<DeepItems>(&app).await;
    component
        .call("run_deeply_nested_validation", ())
        .await
        .assert_see("items.1.baz field is required")
        .assert_dont_see("items.0.baz field is required");
}

#[laravel::test(app = app)]
#[ignore = "LW-4: validate_only of a field in a missing list item passes"]
async fn test_validating_only_a_specific_field_wont_throw_an_error_if_the_array_key_doesnt_exist(
    app: Application,
) {
    let mut component = Livewire::test::<DeepItems>(&app).await;
    component.set("items", json!([])).await;
    component
        .call("run_deeply_nested_validation_only", "items.0.baz")
        .await
        .assert_ok()
        .assert_see("items.0.baz field is required");
}

#[laravel::test(app = app)]
async fn test_can_validate_only_a_specific_field_with_deeply_nested_array(app: Application) {
    let mut component = Livewire::test::<DeepItems>(&app).await;
    component
        .call("run_deeply_nested_validation_only", "items.0.baz")
        .await
        .assert_dont_see("items.0.baz field is required");
    component
        .call("run_deeply_nested_validation_only", "items.1.baz")
        .await
        .assert_see("items.1.baz field is required");
}

#[laravel::test(app = app)]
#[ignore = "LW-1: validate_only with a * path checks nothing"]
async fn test_old_deeply_nested_wildcard_validation_only_is_cleared_if_new_validation_passes(
    app: Application,
) {
    let mut component = Livewire::test::<DeepItems>(&app).await;
    component
        .call("run_deeply_nested_validation_only", "items.*.baz")
        .await
        .assert_see("items.1.baz field is required");
    component.call("put_baz", (1, "blab")).await;
    component
        .call("run_deeply_nested_validation_only", "items.*.baz")
        .await
        .assert_dont_see("items.1.baz field is required");
}

#[laravel::test(app = app)]
#[ignore = "LW-1: validate_only with a * path checks nothing"]
async fn test_old_deeply_nested_wildcard_validation_only_is_cleared_if_new_validation_fails(
    app: Application,
) {
    let mut component = Livewire::test::<DeepItems>(&app).await;
    component
        .call("run_deeply_nested_validation_only", "items.*.baz")
        .await
        .assert_see("items.1.baz field is required");
    component.call("put_baz", (1, "blab")).await;
    component.call("put_baz", (0, "")).await;
    component
        .call("run_deeply_nested_validation_only", "items.*.baz")
        .await
        .assert_dont_see("items.1.baz field is required")
        .assert_see("items.0.baz field is required");
}

#[laravel::test(app = app)]
async fn test_old_deeply_nested_specific_validation_only_is_cleared_if_new_validation_passes(
    app: Application,
) {
    let mut component = Livewire::test::<DeepItems>(&app).await;
    component
        .call("run_deeply_nested_validation_only", "items.1.baz")
        .await
        .assert_see("items.1.baz field is required");
    component.call("put_baz", (1, "blab")).await;
    component
        .call("run_deeply_nested_validation_only", "items.1.baz")
        .await
        .assert_dont_see("items.1.baz field is required");
}

#[laravel::test(app = app)]
#[ignore = "LW-1: validate_only with a * path checks nothing"]
async fn test_old_deeply_nested_specific_validation_only_is_cleared_if_new_validation_fails(
    app: Application,
) {
    let mut component = Livewire::test::<DeepItems>(&app).await;
    component
        .call("run_deeply_nested_validation_only", "items.1.baz")
        .await
        .assert_see("items.1.baz field is required");
    component.call("put_baz", (1, "blab")).await;
    component.call("put_baz", (0, "")).await;
    component
        .call("run_deeply_nested_validation_only", "items.*.baz")
        .await
        .assert_dont_see("items.1.baz field is required")
        .assert_see("items.0.baz field is required");
}

#[laravel::test(app = app)]
async fn test_validate_only_on_a_nested_field_does_not_clear_errors_on_its_siblings(
    app: Application,
) {
    let mut component = Livewire::test::<DeepItems>(&app).await;
    component
        .set(
            "items",
            json!([{ "foo": "bar", "baz": "" }, { "foo": "bar", "baz": "" }]),
        )
        .await;
    component
        .call("run_deeply_nested_validation", ())
        .await
        .assert_has_errors(&["items.0.baz", "items.1.baz"]);
    component
        .call("run_deeply_nested_validation_only", "items.1.baz")
        .await
        .assert_has_errors(&["items.0.baz", "items.1.baz"]);
    component.set("items.1.baz", "fixed").await;
    component
        .call("run_deeply_nested_validation_only", "items.1.baz")
        .await
        .assert_has_errors(&["items.0.baz"])
        .assert_has_no_errors(&["items.1.baz"]);
}

/// PHP passes `['foo' => 'required']` for a `bar` that has no rule: here `bar` has none.
#[derive(Debug, Component)]
pub struct OnlyFooRules {
    #[validate(required)]
    pub foo: String,
    pub bar: String,
}

impl Default for OnlyFooRules {
    fn default() -> Self {
        Self {
            foo: "foo".to_owned(),
            bar: String::new(),
        }
    }
}

#[component(name = "conformance.validation.only-foo-rules")]
impl OnlyFooRules {
    #[action]
    async fn run_validation_only_with_foo_rules(&mut self, field: String) -> laravel::Result<()> {
        self.validate_only(&field).await
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_validating_only_a_specific_field_wont_throw_an_error_if_the_field_doesnt_exist(
    app: Application,
) {
    let mut component = Livewire::test::<OnlyFooRules>(&app).await;
    component.set("bar", "").await;
    component
        .call("run_validation_only_with_foo_rules", "bar")
        .await
        .assert_ok()
        .assert_dont_see("The foo field is required")
        .assert_dont_see("The bar field is required");
}

#[derive(Debug, Component)]
pub struct MessagesOnly {
    #[validate(required.message("Foo Message"))]
    pub foo: String,
    #[validate(required.message("Bar Message"))]
    pub bar: String,
}

impl Default for MessagesOnly {
    fn default() -> Self {
        Self {
            foo: "foo".to_owned(),
            bar: String::new(),
        }
    }
}

#[component(name = "conformance.validation.messages-only")]
impl MessagesOnly {
    #[action]
    async fn run_validation_only_with_message_property(
        &mut self,
        field: String,
    ) -> laravel::Result<()> {
        self.validate_only(&field).await
    }

    #[action]
    fn put_foo(&mut self, value: String) {
        self.foo = value;
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_can_validate_only_a_specific_field_with_custom_message_property(app: Application) {
    let mut component = Livewire::test::<MessagesOnly>(&app).await;
    // foo is set, and bar isn't validated...
    component
        .call("run_validation_only_with_message_property", "foo")
        .await
        .assert_dont_see("Foo Message")
        .assert_dont_see("Bar Message");
    // ...then foo isn't validated, and bar is empty.
    component.call("put_foo", "").await;
    component
        .call("run_validation_only_with_message_property", "bar")
        .await
        .assert_dont_see("Foo Message")
        .assert_see("Bar Message");
}

#[derive(Debug, Component)]
pub struct CustomValidation {
    #[validate(required)]
    pub foo: String,
    #[validate(required)]
    pub bar: String,
}

impl Default for CustomValidation {
    fn default() -> Self {
        Self {
            foo: "foo".to_owned(),
            bar: String::new(),
        }
    }
}

#[component(name = "conformance.validation.custom-validation")]
impl CustomValidation {
    /// `validateOnly`, then a check of another validator, whose error names no property.
    #[action]
    async fn run_validation_only_with_custom_validation(
        &mut self,
        field: String,
    ) -> laravel::Result<()> {
        self.validate_only(&field).await?;
        if self.foo.len() != self.bar.len() {
            invalid!(foo_length => "Lengths must be the same");
        }
        Ok(())
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_custom_validation_messages_are_cleared_between_validate_only_validations(
    app: Application,
) {
    let mut component = Livewire::test::<CustomValidation>(&app).await;

    // Cleared when the custom validation passes...
    component.set("foo", "foo").await;
    component.set("bar", "b").await;
    component
        .call("run_validation_only_with_custom_validation", "bar")
        .await
        .assert_dont_see("The bar field is required")
        .assert_see("Lengths must be the same");
    component.set("bar", "baz").await;
    component
        .call("run_validation_only_with_custom_validation", "bar")
        .await
        .assert_dont_see("The bar field is required")
        .assert_dont_see("Lengths must be the same");

    // ...and when it doesn't run.
    component.set("foo", "foo").await;
    component.set("bar", "b").await;
    component
        .call("run_validation_only_with_custom_validation", "bar")
        .await
        .assert_dont_see("The bar field is required")
        .assert_see("Lengths must be the same");
    component.set("bar", "").await;
    component
        .call("run_validation_only_with_custom_validation", "bar")
        .await
        .assert_see("The bar field is required")
        .assert_dont_see("Lengths must be the same");
}

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct SamePassword {
    #[validate(same(password_confirmation))]
    pub password: String,
    #[validate(string)]
    pub password_confirmation: String,
}

#[component(name = "conformance.validation.same-password")]
impl SamePassword {
    #[action]
    async fn run_same_validation(&mut self) -> laravel::Result<()> {
        self.validate_only("password").await
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_validation_fails_when_same_rule_is_used_without_matching(app: Application) {
    let mut component = Livewire::test::<SamePassword>(&app).await;
    component.set("password", "supersecret").await;
    component
        .call("run_same_validation", ())
        .await
        .assert_see("The password field must match password confirmation.");
}

#[laravel::test(app = app)]
async fn test_validation_passes_when_same_rule_is_used_and_matches(app: Application) {
    let mut component = Livewire::test::<SamePassword>(&app).await;
    component.set("password", "supersecret").await;
    component.set("passwordConfirmation", "supersecret").await;
    component
        .call("run_same_validation", ())
        .await
        .assert_dont_see("The password field must match password confirmation.");
}

#[derive(Debug, Default, Component)]
pub struct CustomValidator {
    pub foo: String,
}

#[component(name = "conformance.validation.custom-validator")]
impl CustomValidator {
    /// `Validator::make([], ['plop' => 'required'])->validate()`: an error that names no property.
    #[action]
    fn fail_foo_on_custom_validator(&mut self) -> laravel::Result<()> {
        invalid!(plop => "The plop field is required.");
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
#[ignore = "LW-2: Testable can't see errors of keys that aren't properties"]
async fn test_can_assert_validation_errors_on_errors_thrown_from_custom_validator(
    app: Application,
) {
    let mut component = Livewire::test::<CustomValidator>(&app).await;
    component
        .call("fail_foo_on_custom_validator", ())
        .await
        .assert_see("The plop field is required.")
        .assert_has_errors(&["plop"]);
}

#[derive(Debug, Default, Component)]
pub struct ValidatesOnly {
    #[validate(required_without(image_url), string)]
    pub image: String,
    #[validate(required, string)]
    pub image_alt: String,
    #[validate(required_without(image), string)]
    pub image_url: String,
}

#[component(name = "conformance.validation.validates-only")]
impl ValidatesOnly {
    fn mount(&mut self, image: String, image_alt: String, image_url: Option<String>) {
        self.image = image;
        self.image_alt = image_alt;
        self.image_url = image_url.unwrap_or_default();
    }

    #[action]
    async fn run_validate_only(&mut self, property_name: String) -> laravel::Result<()> {
        self.validate_only(&property_name).await
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_a_set_of_items_will_validate_individually(app: Application) {
    let mut component = Livewire::test::<ValidatesOnly>(&app)
        .with("image", "image")
        .with("image_alt", "This is an image")
        .await;
    let all = ["image_alt", "image_url", "image"];
    component
        .call("run_validate_only", "image_alt")
        .await
        .assert_has_no_errors(&all);
    component
        .call("run_validate_only", "image_url")
        .await
        .assert_has_no_errors(&all);
    component
        .call("run_validate_only", "image")
        .await
        .assert_has_no_errors(&all);
}

#[derive(Debug, Default, Component)]
pub struct AddErrorInMount {}

#[component(name = "conformance.validation.add-error-in-mount")]
impl AddErrorInMount {
    fn mount(&mut self) {
        self.add_errors();
    }

    #[action]
    fn add_errors(&mut self) {
        self.add_error("first", "first error");
        self.add_error("second", "second error");
        self.add_error("third", "third error");
    }

    #[action]
    fn add_filter_errors(&mut self) {
        self.reset_validation();
        self.add_error("first", "first error");
        self.add_error("second", "second error");
    }

    fn render(&self) -> View {
        view("livewire.conformance.validation.show-errors", data! {})
    }
}

#[laravel::test(app = app)]
#[ignore = "LW-2: Testable can't see errors of keys that aren't properties"]
async fn test_adding_validation_error_inside_mount_method(app: Application) {
    let mut component = Livewire::test::<AddErrorInMount>(&app).await;
    component
        .call("add_errors", ())
        .await
        .assert_see("first error")
        .assert_see("second error")
        .assert_see("third error")
        .assert_has_errors(&["first", "second", "third"]);
    component
        .call("add_filter_errors", ())
        .await
        .assert_see("first error")
        .assert_see("second error")
        .assert_has_errors(&["first", "second"]);

    let mut component = Livewire::test::<AddErrorInMount>(&app).await;
    component
        .assert_see("first error")
        .assert_see("second error")
        .assert_see("third error")
        .assert_has_errors(&["first", "second", "third"]);
    component
        .call("add_filter_errors", ())
        .await
        .assert_see("first error")
        .assert_see("second error")
        .assert_has_errors(&["first", "second"]);
}

#[derive(Debug, Component)]
pub struct StepAndEmail {
    #[validate(required)]
    pub email: String,
    pub step: i64,
}

impl Default for StepAndEmail {
    fn default() -> Self {
        Self {
            email: String::new(),
            step: 1,
        }
    }
}

#[component(name = "conformance.validation.step-and-email")]
impl StepAndEmail {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    async fn updated(&mut self, path: &str) -> laravel::Result<()> {
        self.validate_only(path).await
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
async fn test_validate_only_on_a_field_without_rules_does_not_clear_other_errors(app: Application) {
    let mut component = Livewire::test::<StepAndEmail>(&app).await;
    component
        .call("save", ())
        .await
        .assert_has_errors(&["email"]);
    component.set("step", 2).await.assert_has_errors(&["email"]);
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct Line {
    #[validate(required)]
    pub product: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct Section {
    #[validate]
    pub lines: Vec<Line>,
}

#[derive(Debug, Component)]
pub struct Sections {
    #[validate]
    pub sections: Vec<Section>,
}

impl Default for Sections {
    fn default() -> Self {
        let line = |product: &str| Line {
            product: product.to_owned(),
        };
        Self {
            sections: vec![
                Section {
                    lines: vec![line("Widget"), line("")],
                },
                Section {
                    lines: vec![line(""), line("")],
                },
            ],
        }
    }
}

#[component(name = "conformance.validation.sections")]
impl Sections {
    #[action]
    async fn validate_first_lines(&mut self) -> laravel::Result<()> {
        self.validate_only("sections.*.lines.0.product").await
    }

    fn render(&self) -> View {
        dump()
    }
}

#[laravel::test(app = app)]
#[ignore = "LW-1: validate_only with a * path checks nothing"]
async fn test_validate_only_with_a_wildcard_field_only_validates_the_targeted_keys_in_each_item(
    app: Application,
) {
    let mut component = Livewire::test::<Sections>(&app).await;
    component
        .call("validate_first_lines", ())
        .await
        .assert_has_errors(&["sections.1.lines.0.product"])
        .assert_has_no_errors(&[
            "sections.0.lines.0.product",
            "sections.0.lines.1.product",
            "sections.1.lines.1.product",
        ]);
}

// ---------------------------------------------------------------------------------------------
// Errors that a form elsewhere left in the session.

#[derive(Debug, Default, Component)]
pub struct SharedErrorsPage {
    pub bar: String,
}

#[component(name = "conformance.validation.shared-errors-page")]
impl SharedErrorsPage {
    fn render(&self) -> View {
        view("livewire.conformance.validation.page", data! {})
    }
}

#[derive(Deserialize, Validate)]
#[validate(anyone)]
struct BarInput {
    #[validate(required)]
    bar: String,
}

async fn submit_bar(Valid(_input): Valid<BarInput>) -> &'static str {
    "saved"
}

/// A form that isn't Livewire's fails validation and goes back to a full-page component, whose
/// view shows the errors the session brought.
#[laravel::test(app = app)]
#[ignore = "LW-5: a component's bag doesn't start from the session's errors"]
async fn test_validation_errors_are_shared_when_redirecting_back_to_full_page_component(
    app: Application,
) {
    // The same view, as a plain page, shows them...
    let response = app
        .post("/conformance/validation/form")
        .from("/conformance/validation/plain")
        .form([("bar", "")])
        .follow_redirects()
        .await;
    response
        .assert_ok()
        .assert_see("sharedError:The bar field is required");

    // ...and so does the component's.
    let response = app
        .post("/conformance/validation/form")
        .from("/conformance/validation/full-page")
        .form([("bar", "")])
        .follow_redirects()
        .await;
    response.assert_ok();
    let text = response.text();
    assert!(
        text.contains("sharedError:The bar field is required"),
        "{}",
        text.lines()
            .filter(|line| line.contains("sharedError"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}
