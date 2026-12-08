//! `src/Features/SupportLifecycleHooks/UnitTest.php`.
//!
//! PHP's hooks assert inside themselves; here they write down what they saw in a public log,
//! which the test reads. `render` takes `&self`, so state that PHP copies in `render()` is copied
//! in the `rendering` hook. There are no `hydrateFoo`/`dehydrateFoo` hooks in Rust.

use laravel::Application;
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Livewire, Testable};
use serde_json::{Value, json};

use crate::create;

fn empty() -> View {
    view("livewire.conformance.hooks.empty", data! {})
}

#[derive(Debug, Default, Component)]
pub struct ForProtectedLifecycleHooks {
    pub foo: String,
}

#[component(name = "conformance.hooks.for-protected-lifecycle-hooks")]
impl ForProtectedLifecycleHooks {
    fn mount(&mut self) {}
    fn hydrate(&mut self) {}
    fn dehydrate(&mut self) {}
    fn updating(&mut self) {}
    fn updated(&mut self) {}
    fn updating_foo(&mut self) {}
    fn updated_foo(&mut self) {}

    fn render(&self) -> View {
        empty()
    }
}

#[laravel::test(app = create)]
async fn test_cant_call_protected_lifecycle_hooks(app: Application) {
    let mut component = Livewire::test::<ForProtectedLifecycleHooks>(&app).await;
    for method in [
        "mount",
        "hydrate",
        "hydrateFoo",
        "dehydrate",
        "dehydrateFoo",
        "updating",
        "updatingFoo",
        "updating_foo",
        "updated",
        "updatedFoo",
        "updated_foo",
        "boot",
        "booted",
        "render",
        "rendering",
        "rendered",
    ] {
        component.call(method, ()).await;
        assert_eq!(
            component.response().unwrap().status().as_u16(),
            404,
            "{method}"
        );
    }
}

#[derive(Debug, Default, Component)]
pub struct ComponentWithBootMethod {
    /// Every hook writes here: a private field starts afresh on each request.
    memo_so_far: String,
    pub memo: String,
}

#[component(name = "conformance.hooks.component-with-boot-method")]
impl ComponentWithBootMethod {
    fn boot(&mut self) {
        self.memo_so_far.push_str("boot");
    }

    fn mount(&mut self) {
        self.memo_so_far.push_str("mount");
    }

    fn hydrate(&mut self) {
        self.memo_so_far.push_str("hydrate");
    }

    fn booted(&mut self) {
        self.memo_so_far.push_str("booted");
    }

    fn rendering(&mut self) {
        self.memo = self.memo_so_far.clone();
    }

    fn render(&self) -> View {
        empty()
    }
}

#[laravel::test(app = create)]
async fn test_boot_method_is_called_on_mount_and_on_subsequent_updates(app: Application) {
    let mut component = Livewire::test::<ComponentWithBootMethod>(&app).await;
    component.assert_set("memo", "bootmountbooted");
    component
        .refresh()
        .await
        .assert_set("memo", "boothydratebooted");
}

#[derive(Debug, Default, Component)]
pub struct ComponentWithOptionalParameters {
    pub foo: Option<String>,
    pub bar: Value,
}

#[component(name = "conformance.hooks.component-with-optional-parameters")]
impl ComponentWithOptionalParameters {
    /// `mount($foo = null, $bar = [])`.
    fn mount(&mut self, foo: Option<String>, bar: Option<Value>) {
        self.foo = foo;
        self.bar = bar.unwrap_or_else(|| json!([]));
    }

    fn render(&self) -> View {
        empty()
    }
}

/// PHP's last case, `['foo' => null, 'bar' => null]`, sets `bar` to null where `$bar = []` is the
/// default: an `Option` parameter can't tell a missing parameter from a null one.
#[laravel::test(app = create)]
async fn test_it_resolves_the_mount_parameters(app: Application) {
    Livewire::test::<ComponentWithOptionalParameters>(&app)
        .await
        .assert_set("foo", Value::Null)
        .assert_set("bar", json!([]));
    Livewire::test::<ComponentWithOptionalParameters>(&app)
        .with("foo", "caleb")
        .await
        .assert_set("foo", "caleb")
        .assert_set("bar", json!([]));
    Livewire::test::<ComponentWithOptionalParameters>(&app)
        .with("bar", "porzio")
        .await
        .assert_set("foo", Value::Null)
        .assert_set("bar", "porzio");
    Livewire::test::<ComponentWithOptionalParameters>(&app)
        .with("foo", "caleb")
        .with("bar", "porzio")
        .await
        .assert_set("foo", "caleb")
        .assert_set("bar", "porzio");
    Livewire::test::<ComponentWithOptionalParameters>(&app)
        .with("foo", Value::Null)
        .await
        .assert_set("foo", Value::Null);
}

#[derive(Debug, Default, Component)]
pub struct ComponentWithOnlyFooParameter {
    pub foo: Option<i64>,
}

#[component(name = "conformance.hooks.component-with-only-foo-parameter")]
impl ComponentWithOnlyFooParameter {
    fn mount(&mut self, foo: Option<i64>) {
        self.foo = foo;
    }

    fn render(&self) -> View {
        empty()
    }
}

#[laravel::test(app = create)]
async fn test_it_sets_missing_dynamically_passed_in_parameters_to_null(app: Application) {
    let with_foo_bar = Livewire::test::<ComponentWithOptionalParameters>(&app)
        .with("foo", "10")
        .with("bar", 5)
        .await;
    let with_only_foo = Livewire::test::<ComponentWithOnlyFooParameter>(&app)
        .with("foo", 10)
        .with("bar", 5)
        .await;
    with_foo_bar.assert_set("foo", "10").assert_set("bar", 5);
    with_only_foo.assert_ok().assert_set("foo", 10);
    assert_eq!(with_only_foo.get::<Value>("bar"), None);
}

/// Writes down each hook it hears, with what it was given.
#[derive(Debug, Default, Component)]
pub struct ForLifecycleHooks {
    pub foo: Option<String>,
    pub bar: Value,
    pub log: Vec<String>,
}

#[component(name = "conformance.hooks.for-lifecycle-hooks")]
impl ForLifecycleHooks {
    fn mount(&mut self) {
        self.bar = json!({});
        self.log.push("mount".to_owned());
    }

    fn hydrate(&mut self) {
        self.log.push("hydrate".to_owned());
    }

    fn dehydrate(&mut self) {
        self.log.push("dehydrate".to_owned());
    }

    fn updating(&mut self, path: &str, value: &Value) {
        self.log.push(format!("updating {path}={value}"));
    }

    fn updated(&mut self, path: &str, value: &Value) {
        self.log.push(format!("updated {path}={value}"));
    }

    fn updating_foo(&mut self, value: &Value) {
        self.log.push(format!("updatingFoo {value}"));
    }

    fn updated_foo(&mut self, value: &Value) {
        self.log.push(format!("updatedFoo {value}"));
    }

    /// Hears the key after `bar`, and sees the value there before the change.
    fn updating_bar(&mut self, value: &Value, key: Option<&str>) {
        let key = key.unwrap_or_default();
        let before = at(&self.bar, key);
        self.log
            .push(format!("updatingBar {key} {before}->{value}"));
    }

    /// Sees the new value there.
    fn updated_bar(&mut self, value: &Value, key: Option<&str>) {
        let key = key.unwrap_or_default();
        let now = at(&self.bar, key);
        self.log.push(format!("updatedBar {key} {value} now {now}"));
    }

    fn rendering(&mut self) {
        self.log.push("rendering".to_owned());
    }

    fn rendered(&mut self) {
        self.log.push("rendered".to_owned());
    }

    fn render(&self) -> View {
        empty()
    }
}

/// The value at a dotted path, as PHP's `data_get` reads it.
fn at(value: &Value, path: &str) -> Value {
    path.split('.')
        .try_fold(value, |value, key| value.get(key))
        .cloned()
        .unwrap_or(Value::Null)
}

fn count(component: &Testable<ForLifecycleHooks>, hook: &str) -> usize {
    component
        .get::<Vec<String>>("log")
        .unwrap_or_default()
        .iter()
        .filter(|entry| entry.split(' ').next() == Some(hook))
        .count()
}

fn heard(component: &Testable<ForLifecycleHooks>, prefix: &str) -> Vec<String> {
    component
        .get::<Vec<String>>("log")
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| entry.starts_with(prefix))
        .collect()
}

#[laravel::test(app = create)]
async fn test_mount_hook(app: Application) {
    let component = Livewire::test::<ForLifecycleHooks>(&app).await;
    assert_eq!(count(&component, "mount"), 1);
    assert_eq!(count(&component, "hydrate"), 0);
    assert_eq!(count(&component, "rendering"), 1);
    assert_eq!(count(&component, "rendered"), 1);
    assert_eq!(count(&component, "dehydrate"), 1);
    for hook in [
        "updating",
        "updated",
        "updatingFoo",
        "updatedFoo",
        "updatingBar",
        "updatedBar",
    ] {
        assert_eq!(count(&component, hook), 0, "{hook}");
    }
}

#[laravel::test(app = create)]
async fn test_update_property(app: Application) {
    let mut component = Livewire::test::<ForLifecycleHooks>(&app).await;
    component.set("foo", "bar").await.assert_ok();
    assert_eq!(heard(&component, "updating "), ["updating foo=\"bar\""]);
    assert_eq!(heard(&component, "updated "), ["updated foo=\"bar\""]);
    assert_eq!(heard(&component, "updatingFoo"), ["updatingFoo \"bar\""]);
    assert_eq!(heard(&component, "updatedFoo"), ["updatedFoo \"bar\""]);
    assert_eq!(count(&component, "mount"), 1);
    assert_eq!(count(&component, "hydrate"), 1);
    assert_eq!(count(&component, "rendering"), 2);
    assert_eq!(count(&component, "rendered"), 2);
    assert_eq!(count(&component, "dehydrate"), 2);
    assert_eq!(count(&component, "updatingBar"), 0);
    assert_eq!(count(&component, "updatedBar"), 0);
}

#[laravel::test(app = create)]
async fn test_update_nested_properties(app: Application) {
    let mut component = Livewire::test::<ForLifecycleHooks>(&app).await;
    component.set("bar.foo", "baz").await.assert_ok();
    component
        .set("bar.cocktail.soft", "Shirley Ginger")
        .await
        .assert_ok();
    component
        .set("bar.cocktail.soft", "Shirley Cumin")
        .await
        .assert_ok();

    assert_eq!(
        heard(&component, "updating "),
        [
            "updating bar.foo=\"baz\"",
            "updating bar.cocktail.soft=\"Shirley Ginger\"",
            "updating bar.cocktail.soft=\"Shirley Cumin\"",
        ]
    );
    assert_eq!(
        heard(&component, "updated "),
        [
            "updated bar.foo=\"baz\"",
            "updated bar.cocktail.soft=\"Shirley Ginger\"",
            "updated bar.cocktail.soft=\"Shirley Cumin\"",
        ]
    );
    assert_eq!(
        heard(&component, "updatingBar"),
        [
            "updatingBar foo null->\"baz\"",
            "updatingBar cocktail.soft null->\"Shirley Ginger\"",
            "updatingBar cocktail.soft \"Shirley Ginger\"->\"Shirley Cumin\"",
        ]
    );
    assert_eq!(
        heard(&component, "updatedBar"),
        [
            "updatedBar foo \"baz\" now \"baz\"",
            "updatedBar cocktail.soft \"Shirley Ginger\" now \"Shirley Ginger\"",
            "updatedBar cocktail.soft \"Shirley Cumin\" now \"Shirley Cumin\"",
        ]
    );
    assert_eq!(count(&component, "hydrate"), 3);
    assert_eq!(count(&component, "rendering"), 4);
    assert_eq!(count(&component, "dehydrate"), 4);
    assert_eq!(count(&component, "updatingFoo"), 0);
}
