//! Requests livewire.js sent in Chrome (recorded by `tests/browser/capture.rs` into
//! `tests/fixtures`), replayed against freshly mounted components. Each step sends the browser's
//! own `updates` and `calls`, and must leave the component with the state and effects the
//! browser received.

use std::collections::HashMap;

use laravel::testing::prelude::*;
use laravel_livewire::{Component, Livewire, Testable};
use serde_json::{Map, Value};

use crate::support::{
    ContactForm, Counter, Inbox, Notifier, Search, Signup, TodoItem, TodoList, create,
};

fn fixture(name: &str) -> Vec<Value> {
    let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    fixture["requests"].as_array().unwrap().clone()
}

/// The recorded steps of one component, in order: what was sent and what came back.
fn steps(requests: &[Value], component: &str) -> Vec<(Value, Value)> {
    let mut steps = Vec::new();
    for request in requests {
        let components = request["components"].as_array().unwrap();
        let responses = request["responses"].as_array().unwrap();
        for (sent, received) in components.iter().zip(responses) {
            if sent["name"] == component {
                steps.push((sent.clone(), received.clone()));
            }
        }
    }
    steps
}

/// Sends one recorded step and checks the outcome against the recording.
async fn replay<C: Component>(component: &mut Testable<C>, sent: &Value, received: &Value) {
    let updates: Map<String, Value> = sent["updates"].as_object().cloned().unwrap_or_default();
    let calls: Vec<(String, Vec<Value>)> = sent["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| {
            (
                call["method"].as_str().unwrap().to_owned(),
                call["params"].as_array().unwrap().clone(),
            )
        })
        .collect();
    component.update(updates, calls).await.assert_ok();

    for (key, value) in received["data"].as_object().unwrap() {
        let expected = strip_tuples(value);
        component.assert_set(key, expected);
    }
    let effects = component.effects();
    for key in [
        "returns",
        "dispatches",
        "redirect",
        "redirectUsingNavigate",
        "xjs",
    ] {
        assert_eq!(
            effects.get(key),
            received["effects"].get(key),
            "the `{key}` effect of {sent}"
        );
    }
}

/// The plain value of a snapshot value, as livewire.js unwraps it.
fn strip_tuples(value: &Value) -> Value {
    let inner = match value {
        Value::Array(items) if items.len() == 2 && items[1].get("s").is_some() => &items[0],
        other => other,
    };
    match inner {
        Value::Array(items) => Value::Array(items.iter().map(strip_tuples).collect()),
        Value::Object(entries) => Value::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), strip_tuples(value)))
                .collect(),
        ),
        other => other.clone(),
    }
}

async fn replay_all<C: Component>(component: &mut Testable<C>, requests: &[Value]) -> usize {
    let steps = steps(requests, C::name());
    for (sent, received) in &steps {
        replay(component, sent, received).await;
    }
    steps.len()
}

#[laravel::test(app = create)]
async fn the_counter_requests_replay(app: Application) {
    let requests = fixture("counter");
    let mut counter = Livewire::test::<Counter>(&app).await;
    assert_eq!(replay_all(&mut counter, &requests).await, 4);
    counter.assert_set("count", 40);
}

#[laravel::test(app = create)]
async fn the_search_requests_replay(app: Application) {
    let requests = fixture("search");
    let mut search = Livewire::test::<Search>(&app).await;
    assert!(replay_all(&mut search, &requests).await >= 1);
    search.assert_set("query", "an").assert_see("1 results");
}

#[laravel::test(app = create)]
async fn the_form_requests_replay(app: Application) {
    let mut contact = Livewire::test::<ContactForm>(&app).await;
    assert_eq!(replay_all(&mut contact, &fixture("contact-form")).await, 2);
    contact
        .assert_set("name", "Taylor")
        .assert_has_no_errors(&[]);

    let mut signup = Livewire::test::<Signup>(&app).await;
    assert_eq!(replay_all(&mut signup, &fixture("signup")).await, 2);
    signup
        .assert_set("saved", ["Taylor <taylor@laravel.com> on pro"])
        .assert_see("Welcome, Taylor!");
}

#[laravel::test(app = create)]
async fn the_nested_component_requests_replay(app: Application) {
    let requests = fixture("todos");
    let mut item = Livewire::test::<TodoItem>(&app)
        .with("id", 2)
        .with("title", "Bravo")
        .await;
    let mut list = Livewire::test::<TodoList>(&app).await;

    // Replay in the order the browser sent them, each to its component...
    let mut done: HashMap<&str, usize> = HashMap::new();
    let item_steps = steps(&requests, TodoItem::name());
    let list_steps = steps(&requests, TodoList::name());
    for request in &requests {
        for sent in request["components"].as_array().unwrap() {
            let name = sent["name"].as_str().unwrap();
            let index = done
                .entry(if name == TodoItem::name() {
                    "item"
                } else {
                    "list"
                })
                .or_default();
            if name == TodoItem::name() {
                let (sent, received) = &item_steps[*index];
                replay(&mut item, sent, received).await;
            } else {
                let (sent, received) = &list_steps[*index];
                replay(&mut list, sent, received).await;
            }
            *index += 1;
        }
    }
    assert_eq!(item_steps.len(), 2);
    assert_eq!(list_steps.len(), 4);
    list.assert_count("todos", 2).assert_set("removed", [2]);
}

#[laravel::test(app = create)]
async fn the_event_requests_replay(app: Application) {
    let requests = fixture("events");
    let mut notifier = Livewire::test::<Notifier>(&app).await;
    let mut inbox = Livewire::test::<Inbox>(&app).await;
    assert_eq!(replay_all(&mut notifier, &requests).await, 3);
    assert_eq!(replay_all(&mut inbox, &requests).await, 1);
    inbox.assert_set("last", "Saved 1");
    notifier.assert_set("sent", 101);
}
