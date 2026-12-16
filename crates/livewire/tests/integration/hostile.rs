//! What a hostile browser may send, and what it gets: nothing it may not have.

use laravel::Application;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel_livewire::{Component, Livewire, Testable};
use serde_json::{Value, json};

use crate::payload;
use crate::support::{
    self, ContactForm, Counter, Hooks, Kinds, Post, Profile, ShowPost, TodoItem, TodoList, create,
};

/// Posts a payload with the cookies of the component's last response.
async fn post<C: Component>(
    app: &Application,
    component: &Testable<C>,
    body: Value,
) -> TestResponse {
    app.post("/livewire/update")
        .with_cookies_from(component.response().unwrap())
        .json(body)
        .await
}

async fn counter(app: &Application) -> Testable<Counter> {
    Livewire::test::<Counter>(app).await
}

#[laravel::test(app = create)]
async fn a_tampered_snapshot_is_refused(app: Application) {
    let counter = counter(&app).await;
    let snapshot = counter.snapshot().unwrap().to_owned();

    for (from, to) in [
        ("\"count\":0", "\"count\":99"),
        ("\"name\":\"counter\"", "\"name\":\"profile\""),
        ("\"release\":\"a\"", "\"release\":\"b\""),
        ("\"errors\":{}", "\"errors\":{\"count\":[\"forged\"]}"),
        ("\"method\":\"GET\"", "\"method\":\"POST\""),
    ] {
        assert!(snapshot.contains(from), "{from} isn't in {snapshot}");
        let tampered = snapshot.replacen(from, to, 1);
        post(&app, &counter, payload(&tampered, json!({}), json!([])))
            .await
            .assert_status(419);
    }

    // Another checksum, or none, fails too...
    let forged = snapshot.replace(
        &snapshot[snapshot.len() - 66..snapshot.len() - 2],
        &"0".repeat(64),
    );
    post(&app, &counter, payload(&forged, json!({}), json!([])))
        .await
        .assert_status(419);

    // ...while the snapshot as it was still works.
    post(&app, &counter, payload(&snapshot, json!({}), json!([])))
        .await
        .assert_ok();
}

#[laravel::test(app = create)]
async fn a_snapshot_cant_be_moved_to_another_component(app: Application) {
    let counter = counter(&app).await;
    let profile = Livewire::test::<Profile>(&app).with("user_id", 1).await;
    let counter_snapshot: Value = serde_json::from_str(counter.snapshot().unwrap()).unwrap();
    let mut profile_snapshot: Value = serde_json::from_str(profile.snapshot().unwrap()).unwrap();

    // The profile's data under the counter's checksum...
    profile_snapshot["checksum"] = counter_snapshot["checksum"].clone();
    profile_snapshot["memo"]["id"] = counter_snapshot["memo"]["id"].clone();
    post(
        &app,
        &counter,
        payload(&profile_snapshot.to_string(), json!({}), json!([])),
    )
    .await
    .assert_status(419);
}

#[laravel::test(app = create)]
async fn only_declared_actions_can_be_called(app: Application) {
    let mut profile = Livewire::test::<Profile>(&app).with("user_id", 1).await;
    for method in [
        "mount",
        "render",
        "boot",
        "hydrate",
        "dehydrate",
        "full_name",
        "__livewire_computed_full_name",
        "authorize",
        "$refresh",
        "drop_table",
        "",
    ] {
        profile.call(method, ()).await.assert_not_found();
    }

    // A listener's method answers its event, but it isn't an action...
    let mut list = Livewire::test::<TodoList>(&app).await;
    list.call("remove", 1).await.assert_not_found();
    list.dispatch("not-an-event", ()).await.assert_not_found();
    list.update(
        Default::default(),
        vec![("__dispatch".to_owned(), vec![json!("todo-removed")])],
    )
    .await
    .assert_status(400);
    list.assert_count("todos", 3);
}

#[laravel::test(app = create)]
async fn only_public_unlocked_properties_can_be_changed(app: Application) {
    let mut hooks = Livewire::test::<Hooks>(&app).await;
    hooks.set("private_note", "forged").await.assert_not_found();
    hooks.set("nonexistent", 1).await.assert_not_found();

    let mut profile = Livewire::test::<Profile>(&app).with("user_id", 1).await;
    profile.set("user_id", 2).await.assert_status(419);
    profile.set("user_id.nested", 2).await.assert_status(419);
    let mut item = Livewire::test::<TodoItem>(&app).with("id", 5).await;
    item.set("id", 6).await.assert_status(419);

    // Nothing changed.
    profile.refresh().await.assert_ok().assert_set("user_id", 1);
}

#[laravel::test(app = create)]
async fn models_cant_be_changed_from_the_browser(app: Application) -> laravel::Result<()> {
    let post = create!(Post {
        title: "Hello",
        body: "Body",
        secret: "s3cret"
    })
    .await?;
    let mut show = Livewire::test::<ShowPost>(&app).with("post", post.id).await;
    show.set(
        "post",
        json!({"id": 1, "title": "Forged", "secret": "leaked"}),
    )
    .await
    .assert_status(419);
    show.set("post.title", "Forged").await.assert_status(419);
    show.set("post", post.id + 1).await.assert_status(419);
    show.refresh().await.assert_ok().assert_see("Hello");
    Ok(())
}

#[laravel::test(app = create)]
async fn values_of_the_wrong_type_change_nothing(app: Application) {
    let mut counter = counter(&app).await;
    for hostile in [
        json!({"$gt": 1}),
        json!([1, 2]),
        json!("1; DROP TABLE"),
        json!(1e40),
        json!(true),
    ] {
        counter
            .set("count", hostile)
            .await
            .assert_ok()
            .assert_set("count", 0)
            .assert_has_errors(&["count"]);
    }
    counter
        .call("add", json!({"$where": "1"}))
        .await
        .assert_status(400);
    counter.call("add", "nine").await.assert_status(400);
    counter.refresh().await.assert_set("count", 0);
}

#[laravel::test(app = create)]
async fn malformed_paths_are_refused(app: Application) {
    let mut kinds = Livewire::test::<Kinds>(&app).await;
    kinds.set("list", ["a", "b"]).await;

    for path in [
        "",
        "list..0",
        ".list",
        "list.",
        &"list.0".repeat(40),
        &"x".repeat(600),
    ] {
        kinds.set(path, 1).await.assert_status(400);
    }
    kinds.set("list", "__rm__").await.assert_status(400);

    // Paths into what can't hold items, or past the end of a list, are errors in the bag...
    kinds
        .set("count.__proto__", 1)
        .await
        .assert_ok()
        .assert_has_errors(&["count.__proto__"]);
    kinds
        .set("list.4000000000", "x")
        .await
        .assert_ok()
        .assert_has_errors(&["list.4000000000"]);
    kinds.set("list.7", "__rm__").await.assert_ok();
    kinds.assert_set("list", ["a", "b"]);
}

#[laravel::test(app = create)]
async fn malformed_requests_are_refused(app: Application) {
    let counter = counter(&app).await;
    let snapshot = counter.snapshot().unwrap().to_owned();
    let cookies = counter.response().unwrap();

    for body in [
        json!([]),
        json!({}),
        json!({"components": []}),
        json!({"components": [{"snapshot": {"data": {}}, "updates": {}, "calls": []}]}),
        json!({"components": [{"snapshot": snapshot, "updates": "count=1", "calls": []}]}),
        json!({"components": [{"snapshot": snapshot, "updates": {}, "calls": [{"method": "add"}]}]}),
        json!({"components": [{"snapshot": snapshot, "updates": {}, "calls": [{"method": 1, "params": []}]}]}),
        json!({"components": [{"snapshot": "{not json", "updates": {}, "calls": []}]}),
        json!({"components": [{"snapshot": snapshot, "updates": {}}]}),
    ] {
        app.post("/livewire/update")
            .with_cookies_from(cookies)
            .json(body)
            .await
            .assert_status(400);
    }

    app.post("/livewire/update")
        .with_cookies_from(cookies)
        .header("content-type", "application/json")
        .body("{\"components\": [")
        .await
        .assert_status(400);

    let deep = format!("{}1{}", "[".repeat(500), "]".repeat(500));
    app.post("/livewire/update")
        .with_cookies_from(cookies)
        .header("content-type", "application/json")
        .body(format!(
            "{{\"components\":[{{\"snapshot\":{},\"updates\":{{\"count\":{deep}}},\"calls\":[]}}]}}",
            Value::String(snapshot)
        ))
        .await
        .assert_client_error();

    app.get("/livewire/update").await.assert_status(405);
}

#[laravel::test(app = create)]
async fn requests_over_the_limits_are_refused(app: Application) {
    let counter = counter(&app).await;
    let snapshot = counter.snapshot().unwrap().to_owned();
    let component = json!({"snapshot": snapshot, "updates": {}, "calls": []});

    let many: Vec<Value> = (0..51).map(|_| component.clone()).collect();
    post(&app, &counter, json!({"components": many}))
        .await
        .assert_status(413);

    let calls: Vec<Value> = (0..51)
        .map(|_| json!({"path": "", "method": "increment", "params": []}))
        .collect();
    post(&app, &counter, payload(&snapshot, json!({}), json!(calls)))
        .await
        .assert_status(413);

    let updates: serde_json::Map<String, Value> = (0..251)
        .map(|index| (format!("count{index}"), json!(1)))
        .collect();
    post(
        &app,
        &counter,
        payload(&snapshot, Value::Object(updates), json!([])),
    )
    .await
    .assert_status(413);

    let huge = "x".repeat(1_100_000);
    post(
        &app,
        &counter,
        payload(&snapshot, json!({"count": huge}), json!([])),
    )
    .await
    .assert_status(413);

    // Within the limits, fifty calls are fine...
    let calls: Vec<Value> = (0..50)
        .map(|_| json!({"path": "", "method": "increment", "params": []}))
        .collect();
    let response = post(&app, &counter, payload(&snapshot, json!({}), json!(calls))).await;
    response.assert_ok();
    assert_eq!(crate::new_snapshot(&response)["data"]["count"], 50);
}

#[laravel::test(app = create)]
async fn updates_need_the_csrf_token_from_other_sites(app: Application) {
    let counter = counter(&app).await;
    let snapshot = counter.snapshot().unwrap().to_owned();
    let cookies = counter.response().unwrap();

    app.post("/livewire/update")
        .with_cookies_from(cookies)
        .header("sec-fetch-site", "cross-site")
        .json(payload(
            &snapshot,
            json!({}),
            json!([{"path": "", "method": "increment", "params": []}]),
        ))
        .await
        .assert_status(419);

    let mut forged = payload(&snapshot, json!({}), json!([]));
    forged["_token"] = json!("not-the-token");
    app.post("/livewire/update")
        .with_cookies_from(cookies)
        .header("sec-fetch-site", "cross-site")
        .json(forged)
        .await
        .assert_status(419)
        .assert_header_contains("x-csrf-error", "token-mismatch");

    // The 419 is for livewire.js, which offers to reload the page. A form of the application's
    // own gets Laravel's answer for a wrong token.
    app.post("/plain-form")
        .with_cookies_from(cookies)
        .header("sec-fetch-site", "cross-site")
        .await
        .assert_status(403)
        .assert_header_contains("x-csrf-error", "token-mismatch");
    app.post("/plain-form")
        .with_cookies_from(cookies)
        .await
        .assert_ok()
        .assert_see("posted");

    // The token the page was given works, as it does for livewire.js over plain HTTP...
    let page = app.get("/counter").await;
    let html = page.text();
    let start = html.find("data-csrf=\"").unwrap() + "data-csrf=\"".len();
    let token = &html[start..start + html[start..].find('"').unwrap()];
    assert_eq!(token.len(), 40);
    let snapshot = crate::snapshot_attribute(&html);
    let mut with_token = payload(
        &snapshot,
        json!({}),
        json!([{"path": "", "method": "increment", "params": []}]),
    );
    with_token["_token"] = json!(token);
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .header("sec-fetch-site", "cross-site")
        .json(with_token)
        .await;
    response.assert_ok();
    assert_eq!(crate::new_snapshot(&response)["data"]["count"], 1);
}

#[laravel::test(app = create)]
async fn a_snapshot_only_works_on_the_site_that_made_it(app: Application) {
    let counter = counter(&app).await;
    app.post("/livewire/update")
        .with_cookies_from(counter.response().unwrap())
        .header("host", "evil.example")
        .json(payload(counter.snapshot().unwrap(), json!({}), json!([])))
        .await
        .assert_status(404);
}

fn next_release() -> Application {
    support::configure()
        .with_env("LIVEWIRE_RELEASE_TOKEN", "b")
        .create()
}

#[laravel::test(app = create)]
async fn a_new_release_expires_old_pages(app: Application) {
    let counter = counter(&app).await;
    let snapshot = counter.snapshot().unwrap().to_owned();

    let next = next_release();
    let page = next.get("/counter").await;
    next.post("/livewire/update")
        .with_cookies_from(&page)
        .json(payload(&snapshot, json!({}), json!([])))
        .await
        .assert_status(419);
}

#[laravel::test(app = create)]
async fn children_claimed_by_the_browser_are_checked(app: Application) {
    let list = Livewire::test::<TodoList>(&app).await;
    let mut snapshot: Value = serde_json::from_str(list.snapshot().unwrap()).unwrap();

    // The browser may drop children (memo.children isn't signed), but not inject markup...
    for child in [
        json!(["div onclick=alert(1)", "abc"]),
        json!(["span", "\"><script>"]),
        json!("span"),
    ] {
        snapshot["memo"]["children"]["1"] = child;
        post(
            &app,
            &list,
            payload(&snapshot.to_string(), json!({}), json!([])),
        )
        .await
        .assert_status(400);
    }

    // A parent can only keep a child it mounted: claiming another component as its child, in the
    // same request as that component, is refused.
    let counter = counter(&app).await;
    let counter_snapshot: Value = serde_json::from_str(counter.snapshot().unwrap()).unwrap();
    snapshot["memo"]["children"]["1"] = json!(["div", counter_snapshot["memo"]["id"]]);
    let body = json!({"components": [
        {"snapshot": snapshot.to_string(), "updates": {}, "calls": [{"path": "", "method": "reverse", "params": []}]},
        {"snapshot": counter.snapshot().unwrap(), "updates": {}, "calls": []},
    ]});
    post(&app, &list, body).await.assert_status(419);
}

#[laravel::test(app = create)]
async fn several_components_update_in_one_request(app: Application) {
    // Two components of one page, in one session, as livewire.js bundles them...
    let page = app.get("/events").await;
    page.assert_ok();
    let html = page.text();
    let snapshots: Vec<String> = html
        .split("wire:snapshot=\"")
        .skip(1)
        .map(|rest| crate::snapshot_attribute(&format!("wire:snapshot=\"{rest}")))
        .collect();
    assert_eq!(snapshots.len(), 2);
    let body = json!({"_token": "", "components": [
        {"snapshot": snapshots[0], "updates": {}, "calls": [{"path": "", "method": "notify", "params": []}]},
        {"snapshot": snapshots[1], "updates": {"last": "Abigail"}, "calls": []},
    ]});
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .json(body)
        .await;
    response.assert_ok();
    let components = response.json()["components"].clone();
    assert_eq!(components.as_array().unwrap().len(), 2);
    let first: Value = serde_json::from_str(components[0]["snapshot"].as_str().unwrap()).unwrap();
    let second: Value = serde_json::from_str(components[1]["snapshot"].as_str().unwrap()).unwrap();
    assert_eq!(first["data"]["sent"], 1);
    assert_eq!(second["data"]["last"], "Abigail");

    // ...but the same component twice is refused before either runs.
    let body = json!({"_token": "", "components": [
        {"snapshot": snapshots[0], "updates": {}, "calls": [{"path": "", "method": "notify", "params": []}]},
        {"snapshot": snapshots[0], "updates": {}, "calls": [{"path": "", "method": "notify", "params": []}]},
    ]});
    app.post("/livewire/update")
        .with_cookies_from(&page)
        .json(body)
        .await
        .assert_status(400);

    // A component of another session is refused too.
    let other = Livewire::test::<ContactForm>(&app).await;
    let body = json!({"_token": "", "components": [
        {"snapshot": snapshots[0], "updates": {}, "calls": []},
        {"snapshot": other.snapshot().unwrap(), "updates": {"name": "Abigail"}, "calls": []},
    ]});
    app.post("/livewire/update")
        .with_cookies_from(&page)
        .json(body)
        .await
        .assert_status(419);
}

fn production() -> Application {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env("APP_ENV", "production")
        .with_providers(|providers| {
            providers.add(laravel_livewire::LivewireServiceProvider::new());
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/counter", laravel_livewire::page::<Counter>);
            });
        })
        .create()
}

#[laravel::test(app = production)]
async fn the_test_mount_route_exists_only_in_tests(app: Application) {
    app.get("/_livewire/test/anything").await.assert_not_found();
    app.get("/counter").await.assert_ok();
}

#[laravel::test(app = create)]
async fn unknown_test_tokens_mount_nothing(app: Application) {
    app.get("/_livewire/test/not-a-token")
        .await
        .assert_not_found();
}

/// Signs a snapshot the way the server does: HMAC-SHA256 over the canonical JSON of the data and
/// the memo without its children, with a key derived from `APP_KEY`. Only someone who has the
/// application's key can do this.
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
    // The key also depends on the application's URL, `APP_URL`, here the default...
    derive.update(b"http://localhost");
    let key = derive.finalize().into_bytes();
    let mut mac = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(&key).unwrap();
    mac.update(text.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

#[laravel::test(app = create)]
async fn even_a_signed_snapshot_only_names_registered_components(app: Application) {
    let counter = counter(&app).await;
    let mut snapshot: Value = serde_json::from_str(counter.snapshot().unwrap()).unwrap();

    // The test's own signature is the server's: the untouched snapshot verifies...
    assert_eq!(
        sign(&snapshot["data"], &snapshot["memo"]),
        snapshot["checksum"]
    );

    // ...so a snapshot signed with the key can name anything, and still reaches only components.
    for name in [
        "std::process::Command",
        "laravel_livewire::LivewireServiceProvider",
        "../counter",
        "admin",
    ] {
        snapshot["memo"]["name"] = json!(name);
        snapshot["checksum"] = json!(sign(&snapshot["data"], &snapshot["memo"]));
        post(
            &app,
            &counter,
            payload(&snapshot.to_string(), json!({}), json!([])),
        )
        .await
        .assert_status(419);
    }

    // A signed snapshot whose data doesn't fit the component's types expires the page instead of
    // reaching the component...
    snapshot["memo"]["name"] = json!("counter");
    snapshot["data"]["count"] = json!("not a number");
    snapshot["checksum"] = json!(sign(&snapshot["data"], &snapshot["memo"]));
    post(
        &app,
        &counter,
        payload(&snapshot.to_string(), json!({}), json!([])),
    )
    .await
    .assert_status(419);

    // ...while unknown data is ignored.
    snapshot["data"] = json!({"count": 3, "is_admin": true});
    snapshot["checksum"] = json!(sign(&snapshot["data"], &snapshot["memo"]));
    let response = post(
        &app,
        &counter,
        payload(&snapshot.to_string(), json!({}), json!([])),
    )
    .await;
    response.assert_ok();
    assert_eq!(crate::new_snapshot(&response)["data"], json!({"count": 3}));
}
