//! Records what livewire.js sends and receives, and checks its shape. With
//! `LIVEWIRE_CAPTURE_FIXTURES=1`, the recordings are saved in `tests/fixtures`, where the
//! integration tests replay them (`tests/integration/payloads.rs`).

use laravel::Application;
use laravel_dusk::prelude::*;
use serde_json::{Value, json};

use crate::support::create;

/// Keeps each request livewire.js sends, with the component's name and what came back.
pub const RECORD: &str = r"
    window.__captured = [];
    Livewire.hook('request', ({ payload, succeed }) => {
        let sent = JSON.parse(payload);
        let entry = { token: sent._token, components: sent.components.map((component) => ({
            name: JSON.parse(component.snapshot).memo.name,
            snapshot: component.snapshot,
            updates: component.updates,
            calls: component.calls,
        })) };
        window.__captured.push(entry);
        succeed(({ json }) => {
            entry.responses = json.components.map((component) => ({
                data: JSON.parse(component.snapshot).data,
                effects: Object.fromEntries(Object.entries(component.effects).filter(([key]) => key !== 'html')),
            }));
        });
    });
";

/// Checks the recording's shape and saves it as a fixture when asked to.
fn keep(name: &str, captured: &Value) {
    let requests = captured.as_array().expect("requests were recorded");
    assert!(!requests.is_empty(), "{name}: livewire.js sent nothing");
    for request in requests {
        assert_eq!(
            request["token"].as_str().map(str::len),
            Some(40),
            "{name}: the CSRF token"
        );
        for component in request["components"].as_array().unwrap() {
            let snapshot: Value =
                serde_json::from_str(component["snapshot"].as_str().unwrap()).unwrap();
            assert!(snapshot["checksum"].is_string());
            assert!(
                component["updates"].is_object(),
                "{name}: updates are a map"
            );
            assert!(component["calls"].is_array(), "{name}: calls are a list");
            for call in component["calls"].as_array().unwrap() {
                assert_eq!(call["path"], "");
                assert!(call["params"].is_array());
            }
        }
        assert!(
            request["responses"].is_array(),
            "{name}: every request got its answer"
        );
    }
    if std::env::var_os("LIVEWIRE_CAPTURE_FIXTURES").is_some() {
        let mut fixture = captured.clone();
        for request in fixture.as_array_mut().unwrap() {
            request.as_object_mut().unwrap().remove("token");
            for component in request["components"].as_array_mut().unwrap() {
                component.as_object_mut().unwrap().remove("snapshot");
            }
        }
        let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
        std::fs::create_dir_all(format!("{}/tests/fixtures", env!("CARGO_MANIFEST_DIR"))).unwrap();
        std::fs::write(
            path,
            serde_json::to_string_pretty(&json!({ "requests": fixture })).unwrap() + "\n",
        )
        .unwrap();
    }
}

#[laravel::test(app = create)]
async fn counter_requests(app: Application) {
    let browser = app.browser().await;
    browser
        .visit("/counter")
        .run_script(RECORD)
        .click("@increment")
        .wait_for_text("Count: 1")
        .click("@increment")
        .wait_for_text("Count: 2")
        .run_script("Livewire.first().add(5)")
        .wait_for_text("Count: 7")
        .run_script("Livewire.first().$set('count', '40')")
        .wait_for_text("Count: 40")
        .await;
    keep("counter", &browser.script("return window.__captured").await);
}

#[laravel::test(app = create)]
async fn search_requests(app: Application) {
    let browser = app.browser().await;
    browser
        .visit("/search")
        .run_script(RECORD)
        .type_slowly("@query", "an", 250)
        .wait_for_text_in("@count", "1 results")
        .await;
    keep("search", &browser.script("return window.__captured").await);
}

#[laravel::test(app = create)]
async fn contact_form_requests(app: Application) {
    let browser = app.browser().await;
    browser
        .visit("/contact")
        .run_script(RECORD)
        .type_("@name", "Ta")
        .click("@message")
        .wait_for("@name-error")
        .type_("@name", "Taylor")
        .click("@message")
        .wait_until_missing("@name-error")
        .await;
    keep(
        "contact-form",
        &browser.script("return window.__captured").await,
    );
}

#[laravel::test(app = create)]
async fn signup_requests(app: Application) {
    let browser = app.browser().await;
    browser
        .visit("/signup")
        .run_script(RECORD)
        .click("@save")
        .wait_for("@name-error")
        .type_("@name", "Taylor")
        .type_("@email", "taylor@laravel.com")
        .select("@plan", "pro")
        .check("@terms")
        .click("@save")
        .wait_for_text_in("@status", "Welcome, Taylor!")
        .await;
    keep("signup", &browser.script("return window.__captured").await);
}

#[laravel::test(app = create)]
async fn todo_requests(app: Application) {
    let browser = app.browser().await;
    browser
        .visit("/todos")
        .run_script(RECORD)
        .click("@rename-2")
        .wait_for_text_in("@todo-2", "Bravo! (1)")
        .click("@remove-2")
        .wait_for_text_in("@total", "2 todos")
        .type_("@draft", "Delta")
        .click("@add")
        .wait_for_text_in("@total", "3 todos")
        .click("@parent-reverse-1")
        .wait_until("document.querySelector('[dusk=todos]').innerText.indexOf('Delta') < document.querySelector('[dusk=todos]').innerText.indexOf('Alpha')")
        // The page itself removes the last item, as Alpine code might...
        .run_script("let list = Livewire.all().find((c) => c.name === 'todo-list'); list.$wire.todos.pop(); list.$wire.$commit()")
        .wait_for_text_in("@total", "2 todos")
        .await;
    keep("todos", &browser.script("return window.__captured").await);
}

#[laravel::test(app = create)]
async fn event_requests(app: Application) {
    let browser = app.browser().await;
    browser
        .visit("/events")
        .run_script(RECORD)
        .click("@notify")
        .wait_for_text_in("@last", "Last: Saved 1")
        .click("@ping-self")
        .wait_for_text_in("@sent", "Sent: 101")
        .await;
    keep("events", &browser.script("return window.__captured").await);
}
