//! PHP Livewire's own unit tests, ported: each module holds the tests of one of the
//! `src/Features/Support*/UnitTest.php` files of livewire/livewire v3.8.13 that apply to this
//! crate, under the PHP names. A test of PHP Livewire that isn't here tests Blade, PHP itself, or
//! a feature the crate doesn't have yet, such as file uploads.
//!
//! Where an API differs in Rust, a test uses the crate's documented equivalent: rules on the
//! fields where PHP passes them to `validate()`, `Page` where PHP's `render()` picks a layout,
//! and so on. Each test's comment says what it stands for when the shape differs.

// The ports keep PHP's names, `foo` and `bar` among them.
#![allow(
    clippy::disallowed_names,
    dead_code,
    missing_docs,
    clippy::unused_self,
    clippy::unused_async,
    clippy::needless_pass_by_value,
    clippy::wrong_self_convention
)]

mod auto_injected_assets;
mod back_button_cache;
mod computed;
mod events;
mod file_downloads;
mod form_objects;
mod lazy_loading;
mod lifecycle_hooks;
mod locked_properties;
mod models;
mod morph;
mod multiple_root_elements;
mod nesting;
mod page_components;
mod pagination;
mod query_string;
mod reactive_props;
mod redirects;
mod release_tokens;
mod std_classes;
mod testing;
mod validation;
mod wireables;

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel_livewire::LivewireServiceProvider;
use serde_json::{Value, json};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

/// The test application's `posts` table.
#[laravel::model::model]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub body: String,
    pub secret: String,
}

/// A database file of its own for each application, so tests don't wait for each other.
fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    format!(
        "sqlite://{}/livewire-conformance-{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

/// The test application with Livewire, without routes of its own.
pub fn base() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(migrations())
        .with_env(
            "APP_KEY",
            "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=",
        )
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_providers(|providers| {
            providers.add(LivewireServiceProvider::new());
        })
        .refresh_database()
}

pub fn create() -> Application {
    base().create()
}

/// The snapshot attribute of the first component in `html`, decoded.
pub fn snapshot_attribute(html: &str) -> String {
    snapshot_attributes(html)
        .into_iter()
        .next()
        .expect("the HTML has a snapshot")
}

/// The snapshot attributes of every component in `html`, decoded, in the order they appear.
pub fn snapshot_attributes(html: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("wire:snapshot=\"") {
        rest = &rest[start + "wire:snapshot=\"".len()..];
        let end = rest.find('"').expect("the attribute ends");
        found.push(
            rest[..end]
                .replace("&quot;", "\"")
                .replace("&#039;", "'")
                .replace("&#x27;", "'")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&"),
        );
        rest = &rest[end..];
    }
    found
}

/// One component of an update request, as livewire.js sends it.
pub fn component(snapshot: &str, updates: Value, calls: Value) -> Value {
    json!({ "snapshot": snapshot, "updates": updates, "calls": calls })
}

/// Posts `components` to the update endpoint, with the cookies of `cookies`.
pub async fn update(
    app: &Application,
    cookies: &TestResponse,
    components: Vec<Value>,
) -> TestResponse {
    app.post("/livewire/update")
        .with_cookies_from(cookies)
        .header("x-livewire", "")
        .json(json!({ "_token": "", "components": components }))
        .await
}

/// The status of a response, as a number.
pub fn status(response: &TestResponse) -> u16 {
    response.status().as_u16()
}

/// A component's snapshot in an update response, parsed.
pub fn snapshot_of(response: &TestResponse, index: usize) -> Value {
    serde_json::from_str(
        response.json()["components"][index]["snapshot"]
            .as_str()
            .expect("the response has the component's snapshot"),
    )
    .expect("the snapshot is JSON")
}

/// Signs a snapshot as the server does, for a test that rewrites the memo as a server with
/// other settings would have written it: HMAC-SHA256 over the canonical JSON of the data and
/// the memo without its children, with a key derived from `APP_KEY` and `APP_URL`. A copy of
/// the integration tests' `sign` (tests/integration/hostile.rs).
pub fn sign(data: &Value, memo: &Value) -> String {
    use hmac::{Hmac, KeyInit, Mac};

    fn canonical(value: &Value) -> String {
        match value {
            Value::Object(entries) => {
                let mut keys: Vec<&String> = entries.keys().collect();
                keys.sort();
                let parts: Vec<String> = keys
                    .into_iter()
                    .map(|key| {
                        format!(
                            "{}:{}",
                            Value::String(key.clone()),
                            canonical(&entries[key])
                        )
                    })
                    .collect();
                format!("{{{}}}", parts.join(","))
            }
            Value::Array(items) => format!(
                "[{}]",
                items.iter().map(canonical).collect::<Vec<_>>().join(",")
            ),
            other => other.to_string(),
        }
    }

    let mut memo = memo.clone();
    memo.as_object_mut().unwrap().remove("children");
    let text = format!(
        "{{\"data\":{},\"memo\":{}}}",
        canonical(data),
        canonical(&memo)
    );
    let app_key = "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=";
    let mut derive = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(app_key.as_bytes()).unwrap();
    derive.update(b"laravel-livewire snapshot checksum\0");
    derive.update(b"http://localhost");
    let key = derive.finalize().into_bytes();
    let mut mac = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(&key).unwrap();
    mac.update(text.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}
