//! Components in a booted application, driven through the update endpoint as livewire.js
//! drives them.

#[path = "../support/mod.rs"]
mod support;

mod commands;
mod config;
mod features;
mod hostile;
mod payloads;
mod phase2;
mod readme;
mod readme2;
mod review;
mod round2;
mod round3;
mod round4;
mod round4_fixes;
mod round4b;
mod round4b_fixes;
mod round5;

use laravel::testing::TestResponse;
use serde_json::{Value, json};

/// The JSON livewire.js would send for one component.
pub fn payload(snapshot: &str, updates: Value, calls: Value) -> Value {
    json!({
        "_token": "",
        "components": [{ "snapshot": snapshot, "updates": updates, "calls": calls }],
    })
}

/// The snapshot attribute of a component's root element, decoded.
pub fn snapshot_attribute(html: &str) -> String {
    let start = html
        .find("wire:snapshot=\"")
        .expect("the HTML has a snapshot")
        + "wire:snapshot=\"".len();
    let end = start + html[start..].find('"').expect("the attribute ends");
    html[start..end]
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// The first component's effects in an update response.
pub fn effects(response: &TestResponse) -> Value {
    response.json()["components"][0]["effects"].clone()
}

/// The first component's new snapshot in an update response, parsed.
pub fn new_snapshot(response: &TestResponse) -> Value {
    serde_json::from_str(
        response.json()["components"][0]["snapshot"]
            .as_str()
            .unwrap(),
    )
    .unwrap()
}
