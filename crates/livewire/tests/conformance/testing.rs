//! `src/Features/SupportTesting/UnitTest.php`.
//!
//! `Testable`'s assertions compare JSON strictly, so PHP's loose `assertSet` (where `0 == null`)
//! and the closure forms of PHP's assertions have no port; `assertSeeLivewire` on a response
//! doesn't exist yet.

use std::panic::{AssertUnwindSafe, catch_unwind};

use laravel::Application;
use laravel::http::Request;
use laravel::validation::{Field, InputValue, RuleError, ValidationRule};
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Livewire, Testable};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::base;

fn app() -> Application {
    base()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/{first}/{second}/{third}", user_route);
            });
        })
        .create()
}

/// A route of the application's own, shaped like the route that mounts components for tests.
async fn user_route() -> laravel::Result<&'static str> {
    Err(laravel::Error::msg("I shouldn't get executed!"))
}

/// Whether `assertion` panics, as an assertion that should fail does.
fn fails<C: Component>(component: &Testable<C>, assertion: impl FnOnce(&Testable<C>)) -> bool {
    catch_unwind(AssertUnwindSafe(|| assertion(component))).is_err()
}

#[derive(Debug, Default, Component)]
pub struct Foo {}

#[component(name = "conformance.testing.foo")]
impl Foo {}

/// The component has no `render`: it renders `livewire.<name>`.
#[laravel::test(app = app)]
async fn test_can_test_component_using_magic_render(app: Application) {
    Livewire::test::<Foo>(&app).await.assert_see("Im foo");
}

#[derive(Debug, Default, Component)]
pub struct HasMountArguments {
    pub name: Value,
}

#[component(name = "conformance.testing.has-mount-arguments")]
impl HasMountArguments {
    fn mount(&mut self, name: Value) {
        self.name = name;
    }

    fn render(&self) -> View {
        view("livewire.conformance.testing.show-name", data! {})
    }
}

#[laravel::test(app = app)]
async fn test_livewire_route_works_with_user_route_with_the_same_signature(app: Application) {
    Livewire::test::<HasMountArguments>(&app)
        .with("name", "foo")
        .await
        .assert_ok()
        .assert_see("foo");
}

#[laravel::test(app = app)]
async fn test_method_accepts_arguments_to_pass_to_mount(app: Application) {
    let component = Livewire::test::<HasMountArguments>(&app)
        .with("name", "foo")
        .await;
    assert!(component.html().contains("foo"));
}

/// `set(['name' => 'bar'])` sets several properties in one request: `update` with a map.
#[laravel::test(app = app)]
async fn test_set_multiple_with_array(app: Application) {
    let mut component = Livewire::test::<HasMountArguments>(&app)
        .with("name", "foo")
        .await;
    let mut updates = Map::new();
    updates.insert("name".to_owned(), json!("bar"));
    component
        .update(updates, Vec::new())
        .await
        .assert_set("name", "bar");
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Wireable)]
#[serde(rename_all = "lowercase")]
pub enum BackedFooBarEnum {
    #[default]
    Foo,
    Bar,
}

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct ComponentWithEnums {
    pub backed_foo_bar_enum: BackedFooBarEnum,
}

#[component(name = "conformance.testing.component-with-enums")]
impl ComponentWithEnums {
    fn render(&self) -> View {
        view("livewire.conformance.testing.null-view", data! {})
    }
}

/// The page sends an enum as its value, which serde names.
#[laravel::test(app = app)]
async fn test_set_for_backed_enums(app: Application) {
    let mut component = Livewire::test::<ComponentWithEnums>(&app).await;
    component
        .set("backedFooBarEnum", "bar")
        .await
        .assert_set("backedFooBarEnum", "bar");
    component
        .set("backedFooBarEnum", BackedFooBarEnum::Foo)
        .await
        .assert_set("backedFooBarEnum", "foo");
}

#[laravel::test(app = app)]
async fn test_assert_set(app: Application) {
    let mut component = Livewire::test::<HasMountArguments>(&app)
        .with("name", "foo")
        .await;
    component.assert_set("name", "foo");
    component
        .set("name", "info")
        .await
        .assert_set("name", "info");
    component
        .set("name", "is_array")
        .await
        .assert_set("name", "is_array");
    component.set("name", 0).await.assert_set("name", 0);
    assert!(fails(&component, |component| {
        component.assert_set("name", Value::Null);
    }));
}

#[laravel::test(app = app)]
async fn test_assert_not_set(app: Application) {
    let mut component = Livewire::test::<HasMountArguments>(&app)
        .with("name", "bar")
        .await;
    component.assert_not_set("name", "foo");
    component
        .set("name", 100)
        .await
        .assert_not_set("name", "1e2");
    component
        .set("name", 0)
        .await
        .assert_not_set("name", false)
        .assert_not_set("name", Value::Null);
}

#[laravel::test(app = app)]
async fn test_assert_set_strict(app: Application) {
    let mut component = Livewire::test::<HasMountArguments>(&app)
        .with("name", "foo")
        .await;
    component.set("name", "").await.assert_set("name", "");
    assert!(fails(&component, |component| {
        component.assert_set("name", Value::Null);
    }));
}

#[laravel::test(app = app)]
async fn test_assert_not_set_strict(app: Application) {
    let mut component = Livewire::test::<HasMountArguments>(&app)
        .with("name", "bar")
        .await;
    component
        .set("name", "")
        .await
        .assert_not_set("name", Value::Null);
    assert!(fails(&component, |component| {
        component.assert_not_set("name", "");
    }));
}

/// `assert_set` reads the snapshot, as `assertSnapshotSetStrict` does.
#[laravel::test(app = app)]
async fn test_assert_snapshot_set_strict(app: Application) {
    let mut component = Livewire::test::<HasMountArguments>(&app)
        .with("name", "foo")
        .await;
    component.set("name", "").await.assert_set("name", "");
    assert!(fails(&component, |component| {
        component.assert_set("name", Value::Null);
    }));
}

#[laravel::test(app = app)]
async fn test_assert_snapshot_not_set_strict(app: Application) {
    let mut component = Livewire::test::<HasMountArguments>(&app)
        .with("name", "foo")
        .await;
    component
        .set("name", "")
        .await
        .assert_not_set("name", Value::Null);
    assert!(fails(&component, |component| {
        component.assert_not_set("name", "");
    }));
}

#[derive(Debug, Default, Component)]
pub struct HasMountArgumentsButDoesntPassThemToBladeView {
    pub name: Value,
}

#[component(name = "conformance.testing.has-mount-arguments-but-doesnt-pass-them")]
impl HasMountArgumentsButDoesntPassThemToBladeView {
    fn mount(&mut self, name: Value) {
        self.name = name;
    }

    fn render(&self) -> View {
        view("livewire.conformance.testing.null-view", data! {})
    }
}

#[laravel::test(app = app)]
async fn test_assert_count(app: Application) {
    let mut component = Livewire::test::<HasMountArgumentsButDoesntPassThemToBladeView>(&app)
        .with("name", ["foo"])
        .await;
    component.assert_count("name", 1);
    component
        .set("name", ["foo", "bar"])
        .await
        .assert_count("name", 2);
    component
        .set("name", ["foo", "bar", "baz"])
        .await
        .assert_count("name", 3);
    component
        .set("name", json!([]))
        .await
        .assert_count("name", 0);
}

#[laravel::test(app = app)]
async fn test_assert_see(app: Application) {
    Livewire::test::<HasMountArguments>(&app)
        .with("name", "should see me")
        .await
        .assert_see("should see me");
}

#[derive(Debug, Default, Component)]
pub struct HasHtml {}

#[component(name = "conformance.testing.has-html")]
impl HasHtml {
    fn render(&self) -> View {
        view("livewire.conformance.testing.has-html", data! {})
    }
}

/// `assertSee('<p style', false)` checks the markup as written.
#[laravel::test(app = app)]
async fn test_assert_see_unescaped(app: Application) {
    Livewire::test::<HasHtml>(&app)
        .await
        .assert_see_html("<p style");
}

#[laravel::test(app = app)]
async fn test_assert_see_multiple(app: Application) {
    Livewire::test::<HasMountArguments>(&app)
        .with("name", "should see me")
        .await
        .assert_see("should")
        .assert_see("see")
        .assert_see("me");
}

#[laravel::test(app = app)]
async fn test_assert_see_html(app: Application) {
    Livewire::test::<HasHtml>(&app)
        .await
        .assert_see_html(r#"<p style="display: none">Hello HTML</p>"#);
}

#[laravel::test(app = app)]
async fn test_assert_dont_see_html(app: Application) {
    Livewire::test::<HasHtml>(&app)
        .await
        .assert_dont_see_html(r#"<span style="display: none">Hello HTML</span>"#);
}

#[laravel::test(app = app)]
async fn test_assert_dont_see(app: Application) {
    Livewire::test::<HasMountArguments>(&app)
        .with("name", "should see me")
        .await
        .assert_dont_see("no one should see this");
}

#[laravel::test(app = app)]
async fn test_assert_dont_see_unescaped(app: Application) {
    Livewire::test::<HasHtml>(&app)
        .await
        .assert_dont_see_html("<span>");
}

#[laravel::test(app = app)]
async fn test_assert_dont_see_multiple(app: Application) {
    Livewire::test::<HasMountArguments>(&app)
        .with("name", "should see me")
        .await
        .assert_dont_see("nobody")
        .assert_dont_see("really")
        .assert_dont_see("knows");
}

/// The value is in the snapshot, not in what the view shows.
#[laravel::test(app = app)]
async fn test_assert_see_doesnt_include_wire_id_and_wire_data_attribute(app: Application) {
    Livewire::test::<HasMountArgumentsButDoesntPassThemToBladeView>(&app)
        .with("name", "shouldnt see me")
        .await
        .assert_dont_see("shouldnt see me");
}

#[derive(Debug, Default, Component)]
pub struct SomeComponentStub {}

#[component(name = "conformance.testing.some-component")]
impl SomeComponentStub {
    fn render(&self) -> View {
        view("livewire.conformance.testing.null-view", data! {})
    }
}

#[derive(Debug, Default, Component)]
pub struct ComponentWhichReceivesEvent {}

#[component(name = "conformance.testing.component-which-receives-event")]
impl ComponentWhichReceivesEvent {
    fn render(&self) -> View {
        view("livewire.conformance.testing.null-view", data! {})
    }
}

#[derive(Debug, Default, Component)]
pub struct DispatchesEventsComponentStub {}

#[component(name = "conformance.testing.dispatches-events")]
impl DispatchesEventsComponentStub {
    #[action]
    fn dispatch_foo(&self) {
        self.dispatch("foo");
    }

    /// `$this->dispatch('foo', $param)`: a positional parameter.
    #[action]
    fn dispatch_foo_with_param(&self, param: String) {
        self.dispatch("foo").params(json!([param]));
    }

    #[action]
    fn dispatch_foo_to_some_component(&self) {
        self.dispatch("foo")
            .to_component("conformance.testing.some-component");
    }

    #[action]
    fn dispatch_foo_to_some_component_with_param(&self, param: String) {
        self.dispatch("foo")
            .params(json!([param]))
            .to_component("conformance.testing.some-component");
    }

    #[action]
    fn dispatch_foo_to_a_component_as_a_model(&self) {
        self.dispatch("foo").to::<ComponentWhichReceivesEvent>();
    }

    fn render(&self) -> View {
        view("livewire.conformance.testing.null-view", data! {})
    }
}

#[laravel::test(app = app)]
async fn test_assert_dispatched(app: Application) {
    let mut component = Livewire::test::<DispatchesEventsComponentStub>(&app).await;
    component
        .call("dispatch_foo", ())
        .await
        .assert_dispatched("foo");
    for param in ["bar", "info", "last", "retry"] {
        component
            .call("dispatch_foo_with_param", param)
            .await
            .assert_dispatched_with("foo", [param]);
    }
}

#[laravel::test(app = app)]
async fn test_assert_dispatched_to(app: Application) {
    let mut component = Livewire::test::<DispatchesEventsComponentStub>(&app).await;
    component
        .call("dispatch_foo_to_some_component", ())
        .await
        .assert_dispatched_to::<SomeComponentStub>("foo");
    component
        .call("dispatch_foo_to_a_component_as_a_model", ())
        .await
        .assert_dispatched_to::<ComponentWhichReceivesEvent>("foo");
    component
        .call("dispatch_foo_to_some_component_with_param", "bar")
        .await
        .assert_dispatched_to::<SomeComponentStub>("foo")
        .assert_dispatched_with("foo", ["bar"]);
}

/// The forms with parameters have no port: `assert_not_dispatched` takes the name.
#[laravel::test(app = app)]
async fn test_assert_not_dispatched(app: Application) {
    let mut component = Livewire::test::<DispatchesEventsComponentStub>(&app).await;
    component.assert_not_dispatched("foo");
    component
        .call("dispatch_foo", ())
        .await
        .assert_not_dispatched("bar");
    component
        .call("dispatch_foo_with_param", "not-bar")
        .await
        .assert_not_dispatched("bar");
}

#[derive(Debug, Default, Component)]
pub struct ValidatesDataWithSubmitStub {
    #[validate(required)]
    pub foo: Option<String>,
    #[validate(required)]
    pub bar: Option<String>,
}

#[component(name = "conformance.testing.validates-data-with-submit")]
impl ValidatesDataWithSubmitStub {
    #[action]
    async fn submit(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    #[action]
    fn manually_add_error(&mut self) {
        self.add_error("bob", "lob");
    }

    fn render(&self) -> View {
        view("livewire.conformance.testing.errors", data! {})
    }
}

/// By field and by message; by rule is README's "Some things work differently".
#[laravel::test(app = app)]
async fn test_assert_has_errors(app: Application) {
    let mut component = Livewire::test::<ValidatesDataWithSubmitStub>(&app).await;
    component
        .call("submit", ())
        .await
        .assert_has_errors(&[])
        .assert_has_errors(&["foo"])
        .assert_has_errors(&["foo", "bar"])
        .assert_has_error_message("foo", "The foo field is required.")
        .assert_has_error_message("bar", "The bar field is required.");
}

/// A rule of the application's own: fails for `false`.
struct CustomValidationRule;

impl ValidationRule for CustomValidationRule {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        if field.value.and_then(InputValue::as_bool) == Some(false) {
            return Err(field.reject("My custom message"));
        }
        Ok(())
    }
}

#[derive(Debug, Default, Component)]
pub struct ValidatesDataWithCustomRuleStub {
    #[validate(CustomValidationRule)]
    pub foo: bool,
}

#[component(name = "conformance.testing.validates-data-with-custom-rule")]
impl ValidatesDataWithCustomRuleStub {
    #[action]
    async fn submit(&mut self) -> laravel::Result<()> {
        self.validate().await
    }

    fn render(&self) -> View {
        view("livewire.conformance.testing.errors", data! {})
    }
}

#[laravel::test(app = app)]
async fn test_assert_has_errors_with_validation_class(app: Application) {
    let mut component = Livewire::test::<ValidatesDataWithCustomRuleStub>(&app).await;
    component
        .call("submit", ())
        .await
        .assert_has_errors(&[])
        .assert_has_errors(&["foo"])
        .assert_has_error_message("foo", "My custom message");
    component.set("foo", true).await;
    component
        .call("submit", ())
        .await
        .assert_has_no_errors(&[])
        .assert_has_no_errors(&["foo"]);
}

#[laravel::test(app = app)]
async fn test_assert_has_error_with_manually_added_error(app: Application) {
    Livewire::test::<ValidatesDataWithSubmitStub>(&app)
        .await
        .call("manually_add_error", ())
        .await
        .assert_has_errors(&["bob"]);
}

#[laravel::test(app = app)]
async fn test_assert_has_error_with_submit_validation(app: Application) {
    Livewire::test::<ValidatesDataWithSubmitStub>(&app)
        .await
        .call("submit", ())
        .await
        .assert_has_errors(&["foo"])
        .assert_has_errors(&["foo", "bar"]);
}

#[derive(Debug, Default, Component)]
pub struct ValidatesDataWithRealTimeStub {
    #[validate(required, min_length(6))]
    pub foo: Option<String>,
    #[validate(required)]
    pub bar: Option<String>,
}

#[component(name = "conformance.testing.validates-data-with-real-time")]
impl ValidatesDataWithRealTimeStub {
    async fn updated(&mut self, field: &str) -> laravel::Result<()> {
        self.validate_only(field).await
    }

    fn render(&self) -> View {
        view("livewire.conformance.testing.errors", data! {})
    }
}

#[laravel::test(app = app)]
async fn test_assert_has_error_with_real_time_validation(app: Application) {
    let mut component = Livewire::test::<ValidatesDataWithRealTimeStub>(&app).await;
    component
        .set("foo", "bar")
        .await
        .assert_has_errors(&["foo"])
        .assert_has_no_errors(&["bar"]);
    component
        .set("bar", "")
        .await
        .assert_has_errors(&["foo", "bar"]);
}

#[derive(Debug, Default, Component)]
pub struct ComponentWithMethodThatReturnsData {}

#[component(name = "conformance.testing.returns-data")]
impl ComponentWithMethodThatReturnsData {
    #[action]
    fn foo(&self) -> &'static str {
        "bar"
    }

    fn render(&self) -> View {
        view("livewire.conformance.testing.null-view", data! {})
    }
}

#[laravel::test(app = app)]
async fn test_assert_response_of_calling_method(app: Application) {
    Livewire::test::<ComponentWithMethodThatReturnsData>(&app)
        .await
        .call("foo", ())
        .await
        .assert_returned("bar");
}

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct ReadsTheRequest {
    pub colour_cookie: Option<String>,
    pub name_cookie: Option<String>,
    pub colour_header: Option<String>,
    pub name_header: Option<String>,
}

#[component(
    name = "conformance.testing.reads-the-request",
    rename_all = "camelCase"
)]
impl ReadsTheRequest {
    fn mount(&mut self, request: &Request) {
        self.colour_cookie = request.cookie("colour");
        self.name_cookie = request.cookie("name");
        self.colour_header = request.header("colour").map(str::to_owned);
        self.name_header = request.header("name").map(str::to_owned);
    }

    #[action]
    fn set_the_cookies(&mut self, request: &Request) {
        self.colour_cookie = request.cookie("colour");
        self.name_cookie = request.cookie("name");
    }

    fn render(&self) -> View {
        view("livewire.conformance.testing.null-view", data! {})
    }
}

#[laravel::test(app = app)]
async fn test_can_set_cookies_for_use_with_testing(app: Application) {
    Livewire::test::<ReadsTheRequest>(&app)
        .with_request(|request| request.cookie("colour", "blue").cookie("name", "Taylor"))
        .await
        .assert_set("colourCookie", "blue")
        .assert_set("nameCookie", "Taylor");
}

#[laravel::test(app = app)]
async fn test_can_set_headers_for_use_with_testing(app: Application) {
    Livewire::test::<ReadsTheRequest>(&app)
        .with_request(|request| request.header("colour", "blue").header("name", "Taylor"))
        .await
        .assert_set("colourHeader", "blue")
        .assert_set("nameHeader", "Taylor");
}

#[laravel::test(app = app)]
async fn test_can_set_cookies_and_use_it_for_testing_subsequent_request(app: Application) {
    let mut component = Livewire::test::<ReadsTheRequest>(&app)
        .with_request(|request| request.cookie("colour", "blue").cookie("name", "Taylor"))
        .await;
    component
        .call("setTheCookies", ())
        .await
        .assert_set("colourCookie", "blue")
        .assert_set("nameCookie", "Taylor");
}
