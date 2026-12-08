//! `src/Features/SupportComputed/UnitTest.php`.
//!
//! A computed method takes `&self`, so where PHP counts its calls in a public property, these
//! tests count them in a static of their own. `Testable` reads the snapshot, where computed values
//! never go, so a computed value is read in the HTML.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::Application;
use laravel::view::{View, data, view};
use laravel_livewire::Livewire;
use laravel_livewire::prelude::*;

use crate::create;

fn foo_view() -> View {
    view("livewire.conformance.computed.foo", data! {})
}

#[derive(Debug, Default, Component)]
pub struct MakesAComputed {}

#[component(name = "conformance.computed.makes-a-computed")]
impl MakesAComputed {
    #[computed]
    fn foo(&self) -> &'static str {
        "bar"
    }

    fn render(&self) -> View {
        foo_view()
    }
}

#[laravel::test(app = create)]
async fn test_can_make_method_a_computed(app: Application) {
    Livewire::test::<MakesAComputed>(&app)
        .await
        .assert_ok()
        .assert_see("bar");
}

#[laravel::test(app = create)]
async fn test_can_access_computed_properties_inside_views(app: Application) {
    Livewire::test::<MakesAComputed>(&app)
        .await
        .assert_see("foobar");
}

static ONCE: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct OncePerRequest {}

#[component(name = "conformance.computed.once-per-request")]
impl OncePerRequest {
    #[computed]
    fn foo(&self) -> &'static str {
        ONCE.fetch_add(1, Ordering::SeqCst);
        "bar"
    }

    fn render(&self) -> View {
        let _ = self.foo();
        let _ = self.foo();
        let _ = self.foo();
        foo_view()
    }
}

#[laravel::test(app = create)]
async fn test_computed_properties_only_get_accessed_once_per_request(app: Application) {
    let mut component = Livewire::test::<OncePerRequest>(&app).await;
    component.assert_see("foobar");
    assert_eq!(ONCE.load(Ordering::SeqCst), 1);
    component.refresh().await.assert_ok();
    assert_eq!(ONCE.load(Ordering::SeqCst), 2);
}

static BUSTED: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct BustsItsCache {}

#[component(name = "conformance.computed.busts-its-cache")]
impl BustsItsCache {
    #[computed]
    fn foo(&self) -> &'static str {
        BUSTED.fetch_add(1, Ordering::SeqCst);
        "bar"
    }

    /// `unset($this->foo)` is `forget_computed`.
    fn render(&self) -> View {
        let _ = self.foo();
        self.forget_computed("foo");
        let _ = self.foo();
        foo_view()
    }
}

#[laravel::test(app = create)]
async fn test_can_bust_computed_cache_using_unset(app: Application) {
    let mut component = Livewire::test::<BustsItsCache>(&app).await;
    component.assert_see("foobar");
    assert_eq!(BUSTED.load(Ordering::SeqCst), 2);
    component.refresh().await.assert_ok();
    assert_eq!(BUSTED.load(Ordering::SeqCst), 4);
}

/// PHP throws `CannotCallComputedDirectlyException`; the page can't call it here either.
#[laravel::test(app = create)]
async fn test_cant_call_a_computed_directly(app: Application) {
    let mut component = Livewire::test::<MakesAComputed>(&app).await;
    component.assert_see("foobar");
    component.call("foo", ()).await.assert_not_found();
}

static MULTIPLE: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct TwoComputed {}

#[component(name = "conformance.computed.two-computed")]
impl TwoComputed {
    #[computed]
    fn foo(&self) -> &'static str {
        MULTIPLE.fetch_add(1, Ordering::SeqCst);
        "bar"
    }

    #[computed]
    fn bob(&self) -> &'static str {
        MULTIPLE.fetch_add(1, Ordering::SeqCst);
        "lob"
    }

    fn render(&self) -> View {
        let _ = self.foo();
        let _ = self.foo();
        let _ = self.bob();
        let _ = self.bob();
        view("livewire.conformance.computed.two", data! {})
    }
}

#[laravel::test(app = create)]
async fn test_can_use_multiple_computed_properties_for_different_properties(app: Application) {
    let mut component = Livewire::test::<TwoComputed>(&app).await;
    component.assert_see("foobar").assert_see("boblob");
    assert_eq!(MULTIPLE.load(Ordering::SeqCst), 2);
    component.refresh().await.assert_ok();
    assert_eq!(MULTIPLE.load(Ordering::SeqCst), 4);
}

#[derive(Debug, Default, Component)]
pub struct ChangesFoo {
    pub change_foo: bool,
}

#[component(name = "conformance.computed.changes-foo")]
impl ChangesFoo {
    #[computed]
    fn foo(&self) -> &'static str {
        if self.change_foo { "baz" } else { "bar" }
    }

    /// Reads the value, so that it is remembered, then changes what it depends on and forgets it.
    #[action]
    fn save(&mut self) {
        let _ = self.foo();
        self.change_foo = true;
        self.forget_computed("foo");
    }

    #[on("bar")]
    fn on_bar(&mut self) {
        let _ = self.foo();
        self.change_foo = true;
        self.forget_computed("foo");
    }

    fn render(&self) -> View {
        foo_view()
    }
}

/// PHP's legacy `getFooProperty`, as a `#[computed]` method.
#[laravel::test(app = create)]
async fn test_it_supports_unsetting_legacy_computed_properties(app: Application) {
    let mut component = Livewire::test::<ChangesFoo>(&app).await;
    component.assert_see("foobar");
    component.call("save", ()).await.assert_see("foobaz");
}

#[laravel::test(app = create)]
async fn test_it_supports_unsetting_legacy_computed_properties_for_events(app: Application) {
    let mut component = Livewire::test::<ChangesFoo>(&app).await;
    component.assert_see("foobar");
    component
        .dispatch("bar", ["baz"])
        .await
        .assert_see("foobaz");
}
