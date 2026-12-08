//! `src/Features/SupportEvents/UnitTest.php`.
//!
//! PHP's `$listeners` property and `#[On]` attribute are `#[on(..)]` listeners in Rust; a class
//! `#[On]`, which only refreshes the component, is a listener with an empty body.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::Application;
use laravel::view::{View, data, view};
use laravel_livewire::Livewire;
use laravel_livewire::prelude::*;
use serde_json::{Value, json};

use crate::create;

fn foo_view() -> View {
    view("livewire.conformance.events.foo", data! {})
}

fn empty() -> View {
    view("livewire.conformance.events.empty", data! {})
}

#[derive(Debug, Component)]
pub struct ReceivesWithAttribute {
    pub foo: String,
}

impl Default for ReceivesWithAttribute {
    fn default() -> Self {
        Self {
            foo: "bar".to_owned(),
        }
    }
}

#[component(name = "conformance.events.receives-with-attribute")]
impl ReceivesWithAttribute {
    #[on("bar")]
    fn on_bar(&mut self, param: String) {
        self.foo = param;
    }

    fn render(&self) -> View {
        foo_view()
    }
}

#[laravel::test(app = create)]
async fn test_receive_event_with_attribute(app: Application) {
    let mut component = Livewire::test::<ReceivesWithAttribute>(&app).await;
    component.dispatch("bar", ["baz"]).await;
    assert_eq!(component.get::<String>("foo").as_deref(), Some("baz"));
}

#[derive(Debug, Component)]
pub struct NamedParams {
    pub foo: String,
}

impl Default for NamedParams {
    fn default() -> Self {
        Self {
            foo: "bar".to_owned(),
        }
    }
}

#[component(name = "conformance.events.named-params")]
impl NamedParams {
    #[on("bar")]
    fn on_bar(&mut self, name: String, game: String) {
        self.foo = format!("{name}{game}");
    }

    fn render(&self) -> View {
        foo_view()
    }
}

#[laravel::test(app = create)]
async fn test_listens_for_event_with_named_params(app: Application) {
    let mut component = Livewire::test::<NamedParams>(&app).await;
    component
        .dispatch("bar", json!({ "game": "shmaz", "name": "baz" }))
        .await;
    assert_eq!(component.get::<String>("foo").as_deref(), Some("bazshmaz"));
}

#[derive(Debug, Default, Component)]
pub struct DispatchesNamed {}

#[component(name = "conformance.events.dispatches-named")]
impl DispatchesNamed {
    #[action]
    fn dispatch_foo(&self) {
        self.dispatch("foo").with("name", "bar").with("game", "baz");
    }

    fn render(&self) -> View {
        empty()
    }
}

/// `assertDispatched('foo', name: 'bar')` matches the parameters it names; the others may be
/// anything. (`assertNotDispatched` with parameters has no counterpart.)
#[laravel::test(app = create)]
#[ignore = "LW-6: assert_dispatched_with compares every parameter"]
async fn test_dispatches_event_with_named_params(app: Application) {
    let mut component = Livewire::test::<DispatchesNamed>(&app).await;
    component
        .call("dispatch_foo", ())
        .await
        .assert_dispatched("foo")
        .assert_dispatched_with("foo", json!({ "name": "bar", "game": "baz" }))
        .assert_dispatched_with("foo", json!({ "game": "baz", "name": "bar" }))
        .assert_dispatched_with("foo", json!({ "name": "bar" }));
}

#[derive(Debug, Default, Component)]
pub struct CountsTwoEvents {
    pub counter: u32,
}

#[component(name = "conformance.events.counts-two-events")]
impl CountsTwoEvents {
    #[on("foo", "bar")]
    fn add(&mut self) {
        self.counter += 1;
    }

    fn render(&self) -> View {
        empty()
    }
}

#[laravel::test(app = create)]
async fn test_it_can_register_multiple_listeners_via_attribute(app: Application) {
    let mut component = Livewire::test::<CountsTwoEvents>(&app).await;
    component.dispatch("foo", ()).await.assert_set("counter", 1);
    component.dispatch("bar", ()).await.assert_set("counter", 2);
}

#[derive(Debug, Default, Component)]
pub struct CountsTwoAttributes {
    pub counter: u32,
}

#[component(name = "conformance.events.counts-two-attributes")]
impl CountsTwoAttributes {
    #[on("foo")]
    #[on("bar")]
    fn add(&mut self) {
        self.counter += 1;
    }

    fn render(&self) -> View {
        empty()
    }
}

#[laravel::test(app = create)]
async fn test_it_can_register_multiple_listeners_via_attribute_userland(app: Application) {
    let mut component = Livewire::test::<CountsTwoAttributes>(&app).await;
    component.dispatch("foo", ()).await.assert_set("counter", 1);
    component.dispatch("bar", ()).await.assert_set("counter", 2);
}

#[derive(Debug, Default, Component)]
pub struct ReceivesEvents {
    pub foo: Option<String>,
}

#[component(name = "conformance.events.receives-events")]
impl ReceivesEvents {
    #[on("bar")]
    fn on_bar(&mut self, value: String, other_value: Option<String>) {
        self.foo = Some(format!("{value}{}", other_value.unwrap_or_default()));
    }

    #[action]
    fn dispatch_goo(&self) {
        self.dispatch("goo").params(json!(["car"]));
    }

    #[action]
    fn dispatch_self_goo(&self) {
        self.dispatch("goo").params(json!(["car"])).to_self();
    }

    #[action]
    fn dispatch_to_component_using_classname(&self) {
        self.dispatch("foo")
            .params(json!(["test"]))
            .to::<ItCanReceiveEventUsingClassname>();
    }

    fn render(&self) -> View {
        empty()
    }
}

#[derive(Debug, Default, Component)]
pub struct ItCanReceiveEventUsingClassname {
    pub bar: Option<String>,
}

#[component(name = "conformance.events.it-can-receive-event-using-classname")]
impl ItCanReceiveEventUsingClassname {
    #[on("foo")]
    fn on_bar(&mut self, value: String) {
        self.bar = Some(value);
    }

    fn render(&self) -> View {
        empty()
    }
}

#[laravel::test(app = create)]
async fn test_receive_event(app: Application) {
    let mut component = Livewire::test::<ReceivesEvents>(&app).await;
    component.dispatch("bar", ["baz"]).await;
    assert_eq!(component.get::<String>("foo").as_deref(), Some("baz"));
}

#[derive(Debug, Default, Component)]
pub struct SingleValueListener {
    pub foo: Option<String>,
}

#[component(name = "conformance.events.single-value-listener")]
impl SingleValueListener {
    #[on("bar")]
    fn bar(&mut self, value: String) {
        self.foo = Some(value);
    }

    fn render(&self) -> View {
        empty()
    }
}

/// `$listeners = ['bar']` calls the method named like the event.
#[laravel::test(app = create)]
async fn test_receive_event_with_single_value_listener(app: Application) {
    let mut component = Livewire::test::<SingleValueListener>(&app).await;
    component.dispatch("bar", ["baz"]).await;
    assert_eq!(component.get::<String>("foo").as_deref(), Some("baz"));
}

#[laravel::test(app = create)]
async fn test_receive_event_with_multiple_parameters(app: Application) {
    let mut component = Livewire::test::<ReceivesEvents>(&app).await;
    component.dispatch("bar", ["baz", "blab"]).await;
    assert_eq!(component.get::<String>("foo").as_deref(), Some("bazblab"));
}

#[laravel::test(app = create)]
async fn test_listeners_are_provided_to_frontend(app: Application) {
    let component = Livewire::test::<ReceivesEvents>(&app).await;
    let listeners = component.effects()["listeners"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(listeners.contains(&json!("bar")), "{listeners:?}");
}

fn dispatches<C: Component>(component: &laravel_livewire::Testable<C>) -> Vec<Value> {
    component.effects()["dispatches"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[laravel::test(app = create)]
async fn test_server_dispatched_events_are_provided_to_frontend(app: Application) {
    let mut component = Livewire::test::<ReceivesEvents>(&app).await;
    component.call("dispatch_goo", ()).await;
    let dispatches = dispatches(&component);
    assert!(
        dispatches.contains(&json!({ "name": "goo", "params": ["car"] })),
        "{dispatches:?}"
    );
}

#[laravel::test(app = create)]
async fn test_server_dispatched_self_events_are_provided_to_frontend(app: Application) {
    let mut component = Livewire::test::<ReceivesEvents>(&app).await;
    component.call("dispatch_self_goo", ()).await;
    let dispatches = dispatches(&component);
    assert!(
        dispatches.contains(&json!({ "self": true, "name": "goo", "params": ["car"] })),
        "{dispatches:?}"
    );
}

#[laravel::test(app = create)]
async fn test_component_receives_events_dispatched_using_classname(app: Application) {
    let mut component = Livewire::test::<ReceivesEvents>(&app).await;
    component
        .call("dispatch_to_component_using_classname", ())
        .await;
    let dispatches = dispatches(&component);
    assert!(
        dispatches.contains(&json!({
            "to": "conformance.events.it-can-receive-event-using-classname",
            "name": "foo",
            "params": ["test"],
        })),
        "{dispatches:?}"
    );
}

static REFRESHED: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct RefreshesOnEvent {}

/// A class `#[On('bar')]` refreshes the component: here a listener that does nothing else.
#[component(name = "conformance.events.refreshes-on-event")]
impl RefreshesOnEvent {
    #[on("bar")]
    fn refresh(&mut self) {}

    fn render(&self) -> View {
        REFRESHED.fetch_add(1, Ordering::SeqCst);
        empty()
    }
}

#[laravel::test(app = create)]
async fn test_receive_event_with_refresh_attribute(app: Application) {
    let mut component = Livewire::test::<RefreshesOnEvent>(&app).await;
    assert_eq!(REFRESHED.load(Ordering::SeqCst), 1);
    component.dispatch("bar", ()).await.assert_ok();
    assert_eq!(REFRESHED.load(Ordering::SeqCst), 2);
}

static REFRESHED_BY_TWO_ATTRIBUTES: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct RefreshesOnTwoAttributes {}

#[component(name = "conformance.events.refreshes-on-two-attributes")]
impl RefreshesOnTwoAttributes {
    #[on("foo")]
    #[on("bar")]
    fn refresh(&mut self) {}

    fn render(&self) -> View {
        REFRESHED_BY_TWO_ATTRIBUTES.fetch_add(1, Ordering::SeqCst);
        empty()
    }
}

/// Also `test_it_can_register_multiple_listeners_via_refresh_attribute_userland`: PHP's two
/// spellings of the attribute are one here.
#[laravel::test(app = create)]
async fn test_it_can_register_multiple_listeners_via_refresh_attribute(app: Application) {
    let mut component = Livewire::test::<RefreshesOnTwoAttributes>(&app).await;
    assert_eq!(REFRESHED_BY_TWO_ATTRIBUTES.load(Ordering::SeqCst), 1);
    component.dispatch("foo", ()).await.assert_ok();
    assert_eq!(REFRESHED_BY_TWO_ATTRIBUTES.load(Ordering::SeqCst), 2);
    component.dispatch("bar", ()).await.assert_ok();
    assert_eq!(REFRESHED_BY_TWO_ATTRIBUTES.load(Ordering::SeqCst), 3);
}

static REFRESHED_BY_ONE_ATTRIBUTE: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct RefreshesOnOneAttribute {}

#[component(name = "conformance.events.refreshes-on-one-attribute")]
impl RefreshesOnOneAttribute {
    #[on("foo", "bar")]
    fn refresh(&mut self) {}

    fn render(&self) -> View {
        REFRESHED_BY_ONE_ATTRIBUTE.fetch_add(1, Ordering::SeqCst);
        empty()
    }
}

#[laravel::test(app = create)]
async fn test_it_can_register_multiple_listeners_via_single_refresh_attribute(app: Application) {
    let mut component = Livewire::test::<RefreshesOnOneAttribute>(&app).await;
    assert_eq!(REFRESHED_BY_ONE_ATTRIBUTE.load(Ordering::SeqCst), 1);
    component.dispatch("foo", ()).await.assert_ok();
    assert_eq!(REFRESHED_BY_ONE_ATTRIBUTE.load(Ordering::SeqCst), 2);
    component.dispatch("bar", ()).await.assert_ok();
    assert_eq!(REFRESHED_BY_ONE_ATTRIBUTE.load(Ordering::SeqCst), 3);
}
