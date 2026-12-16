//! `src/Features/SupportFormObjects/UnitTest.php`.
//!
//! PHP's `Form` classes are structs here, a property with a bare `#[validate]` where they have
//! rules (README, "Validation"). Form classes beyond structs with rules aren't carried over
//! (README, "Some things work differently"), so each `$this->form->method()` of PHP is the
//! component's own method on the form's paths:
//!
//! - `$this->form->validate()` is `validate_only("form")`, and `validateOnly('title')` is
//!   `validate_only("form.title")`;
//! - `$this->form->reset('title')` is `reset(&["form.title"])`, `reset()` is `reset(&["form"])`,
//!   and `resetExcept(..)` resets the form's other fields by their paths;
//! - `$this->form->addError('title', ..)` is `add_error("form.title", ..)`, and its
//!   `resetErrorBag()` is `reset_error("form.*")`;
//! - `$this->form->fill($values)` is `fill(json!({"form": values}))`;
//! - a form's `rules()`, `messages()` and `validationAttributes()` are its fields' rules,
//!   `.message(..)` and `label`.
//!
//! PHP's `$rules` and `#[Validate]` in a form are both rules on the struct's fields here, so the
//! PHP stubs that differ only in that are one struct, and so are the stubs with the same fields
//! and no rules. Each PHP test has a component of its own; the ports share a component where
//! PHP's components differ only in their actions.

use std::sync::Mutex;

use laravel::Application;
use laravel::model::create;
use laravel::validation::{Field, RuleError, Validate, ValidationRule};
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Livewire, Testable};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Post, create as create_app};

fn errors_view() -> View {
    view("livewire.conformance.forms.errors", data! {})
}

/// PHP's `assertHasErrors([$field => $rule])`: the field's first message is the rule's, which
/// says `words`.
#[track_caller]
fn assert_fails<C: Component>(component: &Testable<C>, field: &str, words: &str) {
    component.assert_has_errors(&[field]);
    let message = component.errors().first(field).map(str::to_owned);
    assert!(
        message
            .as_deref()
            .is_some_and(|message| message.contains(words)),
        "`{field}` should fail with a message that says `{words}`, its message is {message:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// The forms.

/// PHP's `PostFormStub` and `PostFormWithoutRules`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Wireable)]
pub struct PostFormStub {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Wireable)]
pub struct PostFormStubWithDefaults {
    pub title: String,
    pub content: String,
}

impl Default for PostFormStubWithDefaults {
    fn default() -> Self {
        Self {
            title: "foo".to_owned(),
            content: "bar".to_owned(),
        }
    }
}

/// PHP's `[1 => true, 2 => false, 'foo' => ['bar' => 'baz']]` is a JSON object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Wireable)]
pub struct PostFormStubWithArrayDefaults {
    pub title: String,
    pub content: Value,
}

impl Default for PostFormStubWithArrayDefaults {
    fn default() -> Self {
        Self {
            title: "foo".to_owned(),
            content: array_defaults(),
        }
    }
}

fn array_defaults() -> Value {
    json!({"1": true, "2": false, "foo": {"bar": "baz"}})
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Wireable)]
pub struct PostFormWithTypedProperties {
    pub title: Option<String>,
    pub content: Option<String>,
}

/// What `SeesPost` found beside the field it checks.
static SEEN_POSTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// PHP's form reads `$this->post` in `rules()`; a rule reads the field beside it here. It runs on
/// blank values too, as PHP's `rules()` always runs.
pub struct SeesPost;

impl ValidationRule for SeesPost {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let post = match field.get("post") {
            Some(value) => match value.as_number() {
                Some(number) => number.as_str().to_owned(),
                None => "something else".to_owned(),
            },
            None => "nothing".to_owned(),
        };
        SEEN_POSTS.lock().unwrap().push(post);
        Ok(())
    }

    fn implicit(&self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct PostFormWithRulesStub {
    pub post: Option<i64>,
    #[validate(SeesPost, required)]
    pub title: String,
    #[validate(required)]
    pub content: String,
}

/// PHP's `PostFormValidateStub` (`$rules`) and `PostFormRuleAttributeStub` (`#[Validate]`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct PostFormValidateStub {
    #[validate(required)]
    pub title: String,
    #[validate(required)]
    pub content: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct PostFormValidateOnUpdateStub {
    #[validate(min_length(5))]
    pub title: String,
}

/// PHP's `PostFormWithoutRules` under a component rule for `form.title`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct PostFormTitleRequired {
    #[validate(required)]
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct PostFormRuleAttributeWithCustomNameStub {
    #[validate(required, min_length(3), max_length(255), label = "my name")]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct PostFormDynamicValidationAttributesStub {
    #[validate(required, label = "Custom Title")]
    pub title: String,
    #[validate(required, label = "Custom Content")]
    pub content: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct PostFormDynamicMessagesStub {
    #[validate(required.message(":attribute is must to fill"))]
    pub title: String,
    #[validate(required, min_length(10).message(":attribute need at least 10 letters"))]
    pub content: String,
}

/// PHP's `messages()` names a field without a rule, for all of its rules: here its one rule.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct PostFormDynamicMessagesAndAttributesStub {
    #[validate(required.message(":attribute is required to fill"), label = "Name")]
    pub title: String,
    #[validate(required.message(":attribute is must to fill"), label = "Body")]
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct FormWithLiveValidation {
    #[validate(required)]
    pub title: String,
    #[validate(required)]
    pub content: String,
}

impl Default for FormWithLiveValidation {
    fn default() -> Self {
        Self {
            title: "title".to_owned(),
            content: "content".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Wireable)]
pub struct ResetPropertiesForm {
    pub foo: String,
    pub bob: String,
}

impl Default for ResetPropertiesForm {
    fn default() -> Self {
        Self {
            foo: "bar".to_owned(),
            bob: "lob".to_owned(),
        }
    }
}

/// PHP's `PostFormStub` filled from a model with `title` and `content`; the test application's
/// posts have a `body`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Wireable)]
pub struct PostFormFromModel {
    pub title: String,
    pub body: String,
}

// ---------------------------------------------------------------------------------------------
// The components.

#[derive(Debug, Default, Component)]
pub struct UsesAForm {
    pub form: PostFormStub,
}

#[component(name = "conformance.forms.uses-a-form")]
impl UsesAForm {
    /// `$this->reset('form.title', 'form.content')`.
    #[action]
    fn reset_form(&mut self) {
        self.reset(&["form.title", "form.content"]);
    }

    /// `$this->form->reset('title')`.
    #[action]
    fn reset_title(&mut self) {
        self.reset(&["form.title"]);
    }

    /// `$this->form->reset()`.
    #[action]
    fn reset_all(&mut self) {
        self.reset(&["form"]);
    }

    /// `$this->form->fill([..])`.
    #[action]
    async fn fill_form(&mut self) -> laravel::Result<()> {
        self.fill(json!({"form": {"title": "Title from array", "content": "Content from array"}}))
            .await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct UsesAFormWithDefaults {
    pub form: PostFormStubWithDefaults,
}

#[component(name = "conformance.forms.with-defaults")]
impl UsesAFormWithDefaults {
    #[action]
    fn reset_form(&mut self) {
        self.reset(&["form.title", "form.content"]);
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct UsesAFormWithArrayDefaults {
    pub form: PostFormStubWithArrayDefaults,
}

#[component(name = "conformance.forms.with-array-defaults")]
impl UsesAFormWithArrayDefaults {
    #[action]
    fn reset_wildcard(&mut self) {
        self.reset(&["form.content.*"]);
    }

    #[action]
    fn reset_nested_foo(&mut self) {
        self.reset(&["form.content.foo"]);
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct UsesATypedForm {
    pub form: PostFormWithTypedProperties,
}

#[component(name = "conformance.forms.typed")]
impl UsesATypedForm {
    fn render(&self) -> View {
        view("livewire.conformance.forms.typed", data! {})
    }
}

#[derive(Debug, Default, Component)]
pub struct ValidatesAForm {
    #[validate]
    pub form: PostFormValidateStub,
}

#[component(name = "conformance.forms.validates-a-form")]
impl ValidatesAForm {
    /// `$this->form->validate()`.
    #[action]
    async fn save_form(&mut self) -> laravel::Result<()> {
        self.validate_only("form").await
    }

    /// `$this->validate()`.
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    /// `$this->form->validateOnly('title')`, and `$this->validateOnly('form.title')`.
    #[action]
    async fn save_title(&mut self) -> laravel::Result<()> {
        self.validate_only("form.title").await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct ValidatesAFormOnUpdate {
    #[validate]
    pub form: PostFormValidateOnUpdateStub,
}

#[component(name = "conformance.forms.on-update")]
impl ValidatesAFormOnUpdate {
    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct ValidatesTwoForms {
    #[validate]
    pub form1: PostFormValidateStub,
    #[validate]
    pub form2: PostFormValidateStub,
}

#[component(name = "conformance.forms.two-forms")]
impl ValidatesTwoForms {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct ValidatesAFormWithCustomName {
    #[validate]
    pub form: PostFormRuleAttributeWithCustomNameStub,
}

#[component(name = "conformance.forms.custom-name")]
impl ValidatesAFormWithCustomName {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate_only("form").await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct ValidatesAFormLive {
    #[validate]
    pub form: FormWithLiveValidation,
}

#[component(name = "conformance.forms.live")]
impl ValidatesAFormLive {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate_only("form").await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct ValidatesAFormWithItsPost {
    #[validate]
    pub form: PostFormWithRulesStub,
}

#[component(name = "conformance.forms.with-post")]
impl ValidatesAFormWithItsPost {
    fn mount(&mut self) {
        self.form.post = Some(42);
    }

    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate_only("form").await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct ValidatesAFormWithAttributes {
    #[validate]
    pub with_dynamic_validation_attributes_form: PostFormDynamicValidationAttributesStub,
}

#[component(name = "conformance.forms.attributes")]
impl ValidatesAFormWithAttributes {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate_only("with_dynamic_validation_attributes_form")
            .await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

/// PHP's `$this->firstForm->validate()` leaves the error bag with that form's errors alone when
/// it fails, so the other form's errors are gone. The crate has no form of its own to validate,
/// so the actions empty the bag before they validate one form.
#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct ValidatesTwoDifferentForms {
    #[validate]
    pub first_form: PostFormDynamicValidationAttributesStub,
    #[validate]
    pub second_form: PostFormDynamicMessagesAndAttributesStub,
}

#[component(name = "conformance.forms.two-different-forms")]
impl ValidatesTwoDifferentForms {
    #[action]
    async fn save_first_form(&mut self) -> laravel::Result<()> {
        self.reset_validation();
        self.validate_only("first_form").await
    }

    #[action]
    async fn save_second_form(&mut self) -> laravel::Result<()> {
        self.reset_validation();
        self.validate_only("second_form").await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct ValidatesAFormWithMessages {
    #[validate]
    pub form: PostFormDynamicMessagesStub,
}

#[component(name = "conformance.forms.messages")]
impl ValidatesAFormWithMessages {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate_only("form").await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct FillsAFormFromAModel {
    pub post: Option<Post>,
    pub form: PostFormFromModel,
}

#[component(name = "conformance.forms.from-model")]
impl FillsAFormFromAModel {
    async fn mount(&mut self) -> laravel::Result<()> {
        self.post = Post::query().order_by(Post::id).first().await?;
        Ok(())
    }

    #[action]
    async fn fill_form(&mut self) -> laravel::Result<()> {
        let post = serde_json::to_value(&self.post)?;
        self.fill(json!({ "form": post })).await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct ValidatesAFormAndAUsername {
    #[validate]
    pub form: PostFormValidateStub,
    #[validate(required)]
    pub username: String,
}

#[component(name = "conformance.forms.with-username")]
impl ValidatesAFormAndAUsername {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    #[action]
    fn reset_val(&mut self) {
        self.reset_validation();
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct HasAFormWithoutRules {
    pub form: PostFormStub,
    #[validate(required)]
    pub username: String,
}

#[component(name = "conformance.forms.without-rules")]
impl HasAFormWithoutRules {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct HasAFormWithATitleRule {
    #[validate]
    pub form: PostFormTitleRequired,
    #[validate(required)]
    pub username: String,
}

#[component(name = "conformance.forms.title-rule")]
impl HasAFormWithATitleRule {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct ResetsAFormExcept {
    pub form: ResetPropertiesForm,
}

#[component(name = "conformance.forms.reset-except")]
impl ResetsAFormExcept {
    /// `$this->form->resetExcept(..)`: the form's other fields, by their paths, and nothing
    /// when every field is kept.
    #[action]
    fn form_reset_except(&mut self, kept: Vec<String>) {
        let paths: Vec<String> = ["foo", "bob"]
            .into_iter()
            .filter(|field| !kept.iter().any(|kept| kept == field))
            .map(|field| format!("form.{field}"))
            .collect();
        if paths.is_empty() {
            return;
        }
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        self.reset(&paths);
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[derive(Debug, Default, Component)]
pub struct ResetsAFormsErrors {
    pub other: String,
    pub form: PostFormStub,
}

#[component(name = "conformance.forms.form-errors")]
impl ResetsAFormsErrors {
    #[action]
    fn add_errors(&mut self) {
        self.add_error("other", "component error");
        self.add_error("form.title", "form error");
    }

    #[action]
    fn clear_form_errors(&mut self) {
        self.reset_error("form.*");
    }

    fn render(&self) -> View {
        errors_view()
    }
}

// ---------------------------------------------------------------------------------------------
// The tests.

#[laravel::test(app = create_app)]
async fn test_can_use_a_form_object(app: Application) {
    let mut component = Livewire::test::<UsesAForm>(&app).await;
    component
        .assert_set("form.title", "")
        .assert_set("form.content", "");
    component.set("form.title", "Some Title").await;
    component
        .set("form.content", "Some content...")
        .await
        .assert_set("form.title", "Some Title")
        .assert_set("form.content", "Some content...");
}

#[laravel::test(app = create_app)]
async fn test_can_reset_form_object_property(app: Application) {
    let mut component = Livewire::test::<UsesAForm>(&app).await;
    component
        .assert_set("form.title", "")
        .assert_set("form.content", "");
    component.set("form.title", "Some Title").await;
    component.set("form.content", "Some content...").await;
    component
        .call("reset_form", ())
        .await
        .assert_ok()
        .assert_set("form.title", "")
        .assert_set("form.content", "");
}

#[laravel::test(app = create_app)]
async fn test_can_reset_form_object_property_to_defaults(app: Application) {
    let mut component = Livewire::test::<UsesAFormWithDefaults>(&app).await;
    component
        .assert_set("form.title", "foo")
        .assert_set("form.content", "bar");
    component.set("form.title", "Some Title").await;
    component.set("form.content", "Some content...").await;
    component
        .call("reset_form", ())
        .await
        .assert_ok()
        .assert_set("form.title", "foo")
        .assert_set("form.content", "bar");
}

#[laravel::test(app = create_app)]
async fn test_can_reset_form_object_handle_dot_notation_with_asterisk_wildcard(app: Application) {
    let mut component = Livewire::test::<UsesAFormWithArrayDefaults>(&app).await;
    component.assert_set("form.content", array_defaults());
    component.call("reset_wildcard", ()).await.assert_ok();
}

#[laravel::test(app = create_app)]
async fn test_can_reset_form_object_handle_nested_dot_notation(app: Application) {
    let mut component = Livewire::test::<UsesAFormWithArrayDefaults>(&app).await;
    component.assert_set("form.content", array_defaults());
    component.call("reset_nested_foo", ()).await.assert_ok();
}

#[laravel::test(app = create_app)]
async fn test_set_form_object_with_typed_nullable_properties(app: Application) {
    let mut component = Livewire::test::<UsesATypedForm>(&app).await;
    component
        .assert_set("form.title", Value::Null)
        .assert_set("form.content", Value::Null)
        .assert_see("Title: \"\"")
        .assert_see("Content: \"\"");
    component.set("form.title", "Some Title").await;
    component
        .set("form.content", "Some content...")
        .await
        .assert_set("form.title", "Some Title")
        .assert_set("form.content", "Some content...")
        .assert_see("Title: \"Some Title\"")
        .assert_see("Content: \"Some content...\"");
    component.set("form.title", Value::Null).await;
    component
        .set("form.content", Value::Null)
        .await
        .assert_set("form.title", Value::Null)
        .assert_set("form.content", Value::Null)
        .assert_see("Title: \"\"")
        .assert_see("Content: \"\"");
}

#[laravel::test(app = create_app)]
async fn test_can_validate_a_form_object(app: Application) {
    let mut component = Livewire::test::<ValidatesAForm>(&app).await;
    component
        .assert_set("form.title", "")
        .assert_set("form.content", "")
        .assert_has_no_errors(&[]);
    component
        .call("save_form", ())
        .await
        .assert_has_errors(&["form.title"])
        .assert_has_errors(&["form.content"]);
}

#[laravel::test(app = create_app)]
async fn test_can_validate_a_form_with_the_general_validate_function(app: Application) {
    let mut component = Livewire::test::<ValidatesAForm>(&app).await;
    component.call("save", ()).await.assert_ok();
    assert_eq!(component.errors().get("form.title").len(), 1);
    assert_eq!(component.errors().get("form.content").len(), 1);
}

#[laravel::test(app = create_app)]
async fn test_can_validate_a_specific_rule_has_errors_in_a_form_object(app: Application) {
    let mut component = Livewire::test::<ValidatesAForm>(&app).await;
    component
        .assert_set("form.title", "")
        .assert_has_no_errors(&[]);
    component.call("save", ()).await.assert_ok();
    assert_fails(&component, "form.title", "required");
}

#[laravel::test(app = create_app)]
async fn test_can_validate_a_form_object_with_validate_only(app: Application) {
    let mut component = Livewire::test::<ValidatesAForm>(&app).await;
    component.assert_has_no_errors(&[]);
    component
        .call("save_title", ())
        .await
        .assert_has_errors(&["form.title"])
        .assert_has_no_errors(&["form.content"]);
}

#[laravel::test(app = create_app)]
async fn test_can_validate_a_specific_rule_for_form_object_with_validate_only(app: Application) {
    let mut component = Livewire::test::<ValidatesAForm>(&app).await;
    component.assert_has_no_errors(&[]);
    component.call("save_title", ()).await.assert_ok();
    assert_fails(&component, "form.title", "required");
}

#[laravel::test(app = create_app)]
async fn test_can_validate_a_specific_rule_has_errors_on_update_in_a_form_object(app: Application) {
    let mut component = Livewire::test::<ValidatesAFormOnUpdate>(&app).await;
    component.assert_has_no_errors(&[]);
    component.set("form.title", "foo").await.assert_ok();
    assert_fails(&component, "form.title", "at least 5");
}

#[laravel::test(app = create_app)]
async fn test_can_validate_a_form_object_with_root_component_validate_only(app: Application) {
    let mut component = Livewire::test::<ValidatesAForm>(&app).await;
    component.assert_has_no_errors(&[]);
    component
        .call("save_title", ())
        .await
        .assert_has_errors(&["form.title"])
        .assert_has_no_errors(&["form.content"]);
}

#[laravel::test(app = create_app)]
async fn test_can_validate_a_form_object_using_rule_attributes(app: Application) {
    let mut component = Livewire::test::<ValidatesAForm>(&app).await;
    component
        .assert_set("form.title", "")
        .assert_set("form.content", "")
        .assert_has_no_errors(&[]);
    component
        .call("save_form", ())
        .await
        .assert_has_errors(&["form.title"])
        .assert_has_errors(&["form.content"]);
    component.set("form.title", "title...").await;
    component
        .set("form.content", "content...")
        .await
        .assert_has_no_errors(&[]);
    component
        .call("save_form", ())
        .await
        .assert_ok()
        .assert_has_no_errors(&[]);
}

#[laravel::test(app = create_app)]
async fn test_multiple_forms_show_all_errors(app: Application) {
    let mut component = Livewire::test::<ValidatesTwoForms>(&app).await;
    component.assert_has_no_errors(&[]);
    component
        .call("save", ())
        .await
        .assert_has_errors(&["form1.title"])
        .assert_has_errors(&["form1.content"])
        .assert_has_errors(&["form2.title"])
        .assert_has_errors(&["form2.content"])
        .assert_see("The title field is required")
        .assert_see("The content field is required");
    component.set("form1.title", "Valid Title 1").await;
    component.set("form1.content", "Valid Content 1").await;
    component.set("form2.title", "Valid Title 2").await;
    component.set("form2.content", "Valid Content 2").await;
    component.call("save", ()).await.assert_has_no_errors(&[]);
}

#[laravel::test(app = create_app)]
async fn test_can_validate_a_form_object_using_rule_attribute_with_custom_name(app: Application) {
    let mut component = Livewire::test::<ValidatesAFormWithCustomName>(&app).await;
    component
        .assert_set("form.name", "")
        .assert_has_no_errors(&[]);
    component
        .call("save", ())
        .await
        .assert_has_errors(&["form.name"]);
    component
        .set("form.name", "Mfawa...")
        .await
        .assert_has_no_errors(&[]);
    component
        .call("save", ())
        .await
        .assert_ok()
        .assert_has_no_errors(&[]);
}

#[laravel::test(app = create_app)]
async fn test_validation_errors_persist_across_validation_errors(app: Application) {
    let mut component = Livewire::test::<ValidatesAFormLive>(&app).await;
    component
        .assert_dont_see("The title field is required")
        .assert_dont_see("The content field is required");
    component
        .set("form.title", "")
        .await
        .assert_see("The title field is required")
        .assert_dont_see("The content field is required");
    component
        .set("form.content", "")
        .await
        .assert_see("The title field is required")
        .assert_see("The content field is required");
}

#[laravel::test(app = create_app)]
async fn test_can_reset_property(app: Application) {
    let mut component = Livewire::test::<UsesAForm>(&app).await;
    component.set("form.title", "Some title...").await;
    component
        .set("form.content", "Some content...")
        .await
        .assert_set("form.title", "Some title...")
        .assert_set("form.content", "Some content...");
    component
        .call("reset_title", ())
        .await
        .assert_has_no_errors(&[])
        .assert_set("form.title", "")
        .assert_set("form.content", "Some content...");
}

#[laravel::test(app = create_app)]
async fn test_can_reset_all_properties(app: Application) {
    let mut component = Livewire::test::<UsesAForm>(&app).await;
    component.set("form.title", "Some title...").await;
    component
        .set("form.content", "Some content...")
        .await
        .assert_set("form.title", "Some title...")
        .assert_set("form.content", "Some content...");
    component
        .call("reset_all", ())
        .await
        .assert_has_no_errors(&[])
        .assert_set("form.title", "")
        .assert_set("form.content", "");
}

#[laravel::test(app = create_app)]
async fn test_all_properties_are_available_in_rules_method(app: Application) {
    let mut component = Livewire::test::<ValidatesAFormWithItsPost>(&app).await;
    component.assert_set("form.post", 42);
    SEEN_POSTS.lock().unwrap().clear();
    component
        .call("save", ())
        .await
        .assert_set("form.post", 42)
        .assert_has_errors(&[]);
    let seen = SEEN_POSTS.lock().unwrap().clone();
    assert!(
        !seen.is_empty() && seen.iter().all(|post| post == "42"),
        "the rule should have seen post 42 beside the title, it saw {seen:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// Not PHP tests: how the crate's form objects are checked on their own (LW-11). A PHP form's
// `rules()` sees the form's properties through `$this`, and its messages name its fields.

/// The names a rule found in its input.
static SEEN_INPUT: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Records the names in the input it is given.
pub struct SeesItsInput;

impl ValidationRule for SeesItsInput {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let mut names: Vec<String> = field.input.keys().cloned().collect();
        names.sort();
        *SEEN_INPUT.lock().unwrap() = names;
        Ok(())
    }

    fn implicit(&self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct FormWithARuleOfItsOwn {
    #[validate(SeesItsInput, required)]
    pub title: String,
    pub content: String,
    #[validate]
    pub items: Vec<FormItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Validate, Wireable)]
pub struct FormItem {
    #[validate(required)]
    pub name: String,
}

#[derive(Debug, Default, Component)]
pub struct ChecksItsForms {
    #[validate]
    pub form: FormWithARuleOfItsOwn,
    #[validate]
    pub maybe: Option<PostFormValidateStub>,
    #[validate(required)]
    pub username: String,
}

#[component(name = "conformance.forms.checks-its-forms")]
impl ChecksItsForms {
    fn mount(&mut self) {
        self.maybe = Some(PostFormValidateStub::default());
    }

    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    #[action]
    async fn save_only(&mut self, field: String) -> laravel::Result<()> {
        self.validate_only(&field).await
    }

    fn render(&self) -> View {
        errors_view()
    }
}

#[laravel::test(app = create_app)]
async fn a_form_objects_rules_see_its_fields_and_its_messages_name_them(app: Application) {
    let mut component = Livewire::test::<ChecksItsForms>(&app).await;
    SEEN_INPUT.lock().unwrap().clear();
    component.call("save", ()).await.assert_ok();

    // The form's rule saw the form, not the component's properties...
    assert_eq!(
        *SEEN_INPUT.lock().unwrap(),
        ["content", "items", "title"],
        "a rule inside the form sees the form's fields"
    );
    // ...its message names the field, under the form's path...
    component
        .assert_has_error_message("form.title", "The title field is required.")
        .assert_has_error_message("username", "The username field is required.");
    // ...and an `Option` of a struct is checked with the component, naming the path, as
    // Livewire's messages do for a nullable object.
    component.assert_has_error_message("maybe.title", "The maybe.title field is required.");
}

#[laravel::test(app = create_app)]
async fn validate_only_reaches_a_missing_item_inside_a_form_object(app: Application) {
    let mut component = Livewire::test::<ChecksItsForms>(&app).await;
    component
        .call("save_only", json!(["form.items.0.name"]))
        .await
        .assert_ok()
        .assert_has_error_message("form.items.0.name", "The items.0.name field is required.")
        .assert_has_no_errors(&["form.title", "username"]);
    component
        .call("save_only", json!(["form"]))
        .await
        .assert_has_errors(&["form.title"])
        .assert_has_no_errors(&["form.items.0.name", "username"]);
}

#[laravel::test(app = create_app)]
async fn test_validation_can_show_a_form_object_dynamic_validation_attributes(app: Application) {
    let mut component = Livewire::test::<ValidatesAFormWithAttributes>(&app).await;
    component
        .set("withDynamicValidationAttributesForm.title", "")
        .await;
    component
        .set("withDynamicValidationAttributesForm.content", "")
        .await;
    component
        .call("save", ())
        .await
        .assert_see("Custom Title")
        .assert_see("Custom Content");
}

#[laravel::test(app = create_app)]
async fn test_multiple_form_objects_in_component_not_interfering_between(app: Application) {
    let mut component = Livewire::test::<ValidatesTwoDifferentForms>(&app).await;
    component.set("firstForm.title", "").await;
    component.set("firstForm.content", "").await;
    component
        .call("save_first_form", ())
        .await
        .assert_see("Custom Title")
        .assert_see("The Custom Title field is required")
        .assert_see("Custom Content")
        .assert_see("The Custom Content field is required")
        .assert_dont_see("Name")
        .assert_dont_see("Body");

    component.set("secondForm.title", "").await;
    component.set("secondForm.content", "").await;
    component
        .call("save_second_form", ())
        .await
        .assert_see("Name")
        .assert_see("Name is required to fill")
        .assert_see("Body")
        .assert_see("Body is must to fill")
        .assert_dont_see("Custom Title")
        .assert_dont_see("Custom Content");
}

#[laravel::test(app = create_app)]
async fn test_validation_showing_a_form_object_dynamic_messages(app: Application) {
    let mut component = Livewire::test::<ValidatesAFormWithMessages>(&app).await;
    component.set("form.title", "").await;
    component.set("form.content", "Livewire").await;
    component
        .call("save", ())
        .await
        .assert_see("title is must to fill")
        .assert_see("content need at least 10 letters");
}

#[laravel::test(app = create_app)]
async fn test_can_fill_a_form_object_from_model(app: Application) -> laravel::Result<()> {
    create!(Post {
        title: "A Title",
        body: "Some content",
        secret: "s3cret"
    })
    .await?;
    let mut component = Livewire::test::<FillsAFormFromAModel>(&app).await;
    component
        .assert_set("form.title", "")
        .assert_set("form.body", "");
    component
        .call("fill_form", ())
        .await
        .assert_ok()
        .assert_set("form.title", "A Title")
        .assert_set("form.body", "Some content");
    Ok(())
}

#[laravel::test(app = create_app)]
async fn test_can_fill_a_form_object_from_array(app: Application) {
    let mut component = Livewire::test::<UsesAForm>(&app).await;
    component
        .assert_set("form.title", "")
        .assert_set("form.content", "");
    component
        .call("fill_form", ())
        .await
        .assert_ok()
        .assert_set("form.title", "Title from array")
        .assert_set("form.content", "Content from array");
}

#[laravel::test(app = create_app)]
async fn test_form_object_validation_runs_alongside_component_validation(app: Application) {
    let mut component = Livewire::test::<ValidatesAFormAndAUsername>(&app).await;
    component.assert_has_no_errors(&[]);
    component
        .call("save", ())
        .await
        .assert_has_errors(&["form.title"])
        .assert_has_errors(&["form.content"])
        .assert_has_errors(&["username"]);
}

#[laravel::test(app = create_app)]
async fn test_allows_form_object_without_rules_without_throwing_an_error(app: Application) {
    let mut component = Livewire::test::<HasAFormWithoutRules>(&app).await;
    component.assert_has_no_errors(&[]);
    component
        .call("save", ())
        .await
        .assert_ok()
        .assert_has_errors(&["username"]);
}

#[laravel::test(app = create_app)]
async fn test_allows_form_object_without_rules_but_can_still_validate_it_with_its_own_rules(
    app: Application,
) {
    let mut component = Livewire::test::<HasAFormWithATitleRule>(&app).await;
    component.assert_has_no_errors(&[]);
    component
        .call("save", ())
        .await
        .assert_has_errors(&["username"])
        .assert_has_errors(&["form.title"]);
}

#[laravel::test(app = create_app)]
async fn test_resetting_validation_errors_resets_form_objects_as_well(app: Application) {
    let mut component = Livewire::test::<ValidatesAFormAndAUsername>(&app).await;
    component.assert_has_no_errors(&[]);
    component
        .call("save", ())
        .await
        .assert_has_errors(&["form.title"])
        .assert_has_errors(&["form.content"]);
    component
        .call("reset_val", ())
        .await
        .assert_has_no_errors(&["form.title"])
        .assert_has_no_errors(&["form.content"]);
}

#[laravel::test(app = create_app)]
async fn test_can_pull_some_properties(app: Application) {
    let mut component = Livewire::test::<ResetsAFormExcept>(&app).await;
    component.assert_set("form.foo", "bar");
    component
        .set("form.foo", "baz")
        .await
        .assert_set("form.foo", "baz")
        .assert_set("form.bob", "lob");
    component
        .set("form.bob", "loc")
        .await
        .assert_set("form.bob", "loc");
    component
        .call("form_reset_except", json!([["foo"]]))
        .await
        .assert_set("form.foo", "baz")
        .assert_set("form.bob", "lob");
    component.set("form.foo", "bar2").await;
    component.set("form.bob", "lob2").await;
    component
        .call("form_reset_except", json!([["foo", "bob"]]))
        .await
        .assert_set("form.foo", "bar2")
        .assert_set("form.bob", "lob2");
}

#[laravel::test(app = create_app)]
async fn test_resetting_a_forms_error_bag_only_clears_that_forms_errors(app: Application) {
    let mut component = Livewire::test::<ResetsAFormsErrors>(&app).await;
    component
        .call("add_errors", ())
        .await
        .assert_has_errors(&["other", "form.title"]);
    component
        .call("clear_form_errors", ())
        .await
        .assert_has_errors(&["other"])
        .assert_has_no_errors(&["form.title"]);
}

#[laravel::test(app = create_app)]
async fn test_can_reset_a_nested_form_property_from_the_component(app: Application) {
    let mut component = Livewire::test::<UsesAFormWithArrayDefaults>(&app).await;
    component
        .set("form.content.foo", json!({"bar": "changed"}))
        .await;
    component.set("form.content.1", false).await;
    component
        .call("reset_nested_foo", ())
        .await
        .assert_set("form.content.foo", json!({"bar": "baz"}))
        .assert_set("form.content.1", false);
}
