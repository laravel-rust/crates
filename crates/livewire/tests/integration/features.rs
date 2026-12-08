//! What components do: rendering, actions, validation, events, children, redirects, models.

use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel_livewire::Livewire;
use serde_json::{Value, json};

use crate::support::{
    ContactForm, Counter, Fragile, Guarded, Hooks, Inbox, Kinds, Notifier, Post, Profile,
    Redirector, Search, ShowPost, TodoItem, TodoList, create,
};
use crate::{effects, new_snapshot, payload, snapshot_attribute};

#[laravel::test(app = create)]
async fn a_page_component_renders_in_its_layout_with_its_snapshot(app: Application) {
    let response = app.get("/counter").await;
    response
        .assert_ok()
        .assert_see("<title>Counter</title>")
        .assert_see("Count: 0");

    let html = response.text();
    let root = html
        .find("<div wire:snapshot=")
        .expect("the root element carries the snapshot");
    let effects_at = html.find(" wire:effects=").unwrap();
    let id_at = html.find(" wire:id=").unwrap();
    assert!(
        root < effects_at && effects_at < id_at,
        "attributes in Livewire's order"
    );

    let snapshot: Value = serde_json::from_str(&snapshot_attribute(&html)).unwrap();
    assert_eq!(snapshot["data"], json!({"count": 0}));
    assert_eq!(snapshot["memo"]["name"], "counter");
    assert_eq!(snapshot["memo"]["path"], "/counter");
    assert_eq!(snapshot["memo"]["method"], "GET");
    assert_eq!(snapshot["memo"]["children"], json!({}));
    assert_eq!(snapshot["checksum"].as_str().unwrap().len(), 64);
    assert_eq!(snapshot["memo"]["id"].as_str().unwrap().len(), 20);

    // Livewire's assets were added to the page, which didn't ask for them...
    response
        .assert_see_html("/vendor/livewire/livewire.js?id=")
        .assert_see_html("data-update-uri=\"/livewire/update\"")
        .assert_see_html("data-navigate-once=\"true\"")
        .assert_see_html("[wire\\:loading][wire\\:loading]");
}

/// The tests' application, with a page whose route parameter goes to the counter's `mount`.
fn with_a_start() -> Application {
    crate::support::configure()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/counter/from/{start}", laravel_livewire::page::<Counter>);
            });
        })
        .create()
}

#[laravel::test(app = with_a_start)]
async fn a_route_parameter_that_doesnt_fit_its_type_is_no_page(app: Application) {
    // A public property of the parameter's name...
    app.get("/profile/7").await.assert_ok();
    for path in [
        "/profile/abc",
        "/profile/7.5",
        "/profile/99999999999999999999",
    ] {
        app.get(path).await.assert_not_found();
    }

    // ...and a parameter of `mount`.
    app.get("/counter/from/7")
        .await
        .assert_ok()
        .assert_see("Count: 7");
    for path in ["/counter/from/abc", "/counter/from/7.5"] {
        app.get(path).await.assert_not_found();
    }

    // What a view or a test passes is the application's own to get right: there, a parameter
    // that doesn't fit is still an error, not a missing page.
    Livewire::test::<Profile>(&app)
        .with("user_id", "abc")
        .await
        .assert_status(500);
    Livewire::test::<Counter>(&app)
        .with("start", "abc")
        .await
        .assert_status(400);
}

#[laravel::test(app = create)]
async fn a_parameter_that_names_nothing_is_ignored(app: Application) {
    // Neither a parameter of `mount` nor a public field, as `start` isn't for the README's own
    // counter: the component mounts without it.
    Livewire::test::<Profile>(&app)
        .with("user_id", 7)
        .with("nickname", "Tay")
        .await
        .assert_ok()
        .assert_set("user_id", 7)
        .assert_set("first", "Taylor");
}

#[laravel::test(app = create)]
async fn livewire_js_is_served(app: Application) {
    let response = app.get("/vendor/livewire/livewire.js").await;
    response
        .assert_ok()
        .assert_header_contains("content-type", "javascript");
    assert!(response.text().starts_with("(() => {"));
    app.get("/vendor/livewire/livewire.min.js")
        .await
        .assert_ok();
}

#[laravel::test(app = create)]
async fn actions_change_state_and_return_values(app: Application) {
    let mut counter = Livewire::test::<Counter>(&app).with("start", 3).await;
    counter.assert_set("count", 3).assert_see("Count: 3");

    counter
        .call("increment", ())
        .await
        .assert_set("count", 4)
        .assert_see("Count: 4");
    counter
        .call("add", 10)
        .await
        .assert_set("count", 14)
        .assert_returned(14);
    counter.call("add", "6").await.assert_set("count", 20);
    counter
        .set("count", "7")
        .await
        .assert_set("count", 7)
        .assert_see("Count: 7");
}

#[laravel::test(app = create)]
async fn the_endpoint_answers_as_livewire_does(app: Application) {
    let counter = Livewire::test::<Counter>(&app).await;
    let response = app
        .post("/livewire/update")
        .with_cookies_from(counter.response().unwrap())
        .json(payload(
            counter.snapshot().unwrap(),
            json!({}),
            json!([{"path": "", "method": "add", "params": [2]}]),
        ))
        .await;

    response.assert_ok();
    let body = response.json();
    assert_eq!(body["assets"], json!([]));
    let effects = effects(&response);
    assert_eq!(effects["returns"], json!([2]));
    let html = effects["html"].as_str().unwrap();
    assert!(html.starts_with(&format!(
        "<div wire:id=\"{}\" class=\"counter\">",
        counter.id()
    )));
    assert!(!html.contains("wire:snapshot"));
    let snapshot = new_snapshot(&response);
    assert_eq!(snapshot["data"]["count"], 2);
    assert_eq!(snapshot["memo"]["id"], counter.id());
}

#[laravel::test(app = create)]
async fn lifecycle_hooks_run_in_livewires_order(app: Application) {
    let mut hooks = Livewire::test::<Hooks>(&app).with("title", "First").await;
    hooks.assert_set(
        "log",
        [
            "boot()",
            "mount(First)",
            "booted",
            "rendering",
            "rendered(true)",
            "dehydrate",
        ],
    );

    hooks
        .call("clear", ())
        .await
        .assert_set("log", ["rendering", "rendered(true)", "dehydrate"]);

    hooks.set("title", "Second").await;
    let log: Vec<String> = hooks.get("log").unwrap();
    assert_eq!(
        &log[3..],
        [
            "boot()",
            "hydrate",
            "booted",
            "updating(title, \"Second\")",
            "updating_title(\"Second\", now First)",
            "updated(title)",
            "updated_title(now Second)",
            "rendering",
            "rendered(true)",
            "dehydrate"
        ]
    );
}

#[laravel::test(app = create)]
async fn private_fields_start_over_on_every_request(app: Application) {
    let mut hooks = Livewire::test::<Hooks>(&app).await;
    hooks.call("clear", ()).await;
    // `clear` saw what `boot` set in the same request, not anything older...
    let snapshot: Value = serde_json::from_str(hooks.snapshot().unwrap()).unwrap();
    assert!(snapshot["data"].get("private_note").is_none());
}

#[laravel::test(app = create)]
async fn computed_properties_reach_the_template_and_actions(app: Application) {
    let mut search = Livewire::test::<Search>(&app).await;
    search.assert_see("6 results");
    search
        .set("query", "ap")
        .await
        .assert_see("3 results")
        .assert_see("grape")
        .assert_dont_see("melon");

    let mut profile = Livewire::test::<Profile>(&app).with("user_id", 7).await;
    profile.assert_set("user_id", 7).assert_see("Taylor Otwell");
    profile
        .set("first", "Abigail")
        .await
        .assert_see("Abigail Otwell");
    profile
        .call("shout", ())
        .await
        .assert_returned("ABIGAIL OTWELL");

    // Computed properties aren't public: they never reach the snapshot...
    assert!(!profile.snapshot().unwrap().contains("full_name"));
}

#[laravel::test(app = create)]
async fn validation_fills_the_error_bag_and_the_template(app: Application) {
    let mut form = Livewire::test::<ContactForm>(&app).await;
    form.assert_has_no_errors(&[]);

    form.call("send", ())
        .await
        .assert_ok()
        .assert_has_errors(&["name", "email"]);
    form.assert_has_error_message("name", "The name field is required.")
        .assert_see("The email field is required.")
        .assert_see("2 fields need fixing")
        .assert_set("sent", 0);

    // A validated property is checked when the browser changes it, keeping the other errors...
    form.set("name", "Ta")
        .await
        .assert_has_errors(&["name", "email"]);
    form.assert_has_error_message("name", "The name field must be at least 3 characters.");
    form.set("name", "Taylor")
        .await
        .assert_has_no_errors(&["name"])
        .assert_has_errors(&["email"]);
    form.set("email", "taylor@laravel.com")
        .await
        .assert_has_no_errors(&[]);

    form.call("send", ())
        .await
        .assert_has_no_errors(&[])
        .assert_set("sent", 1)
        .assert_set("name", "");
    form.assert_see("Thanks, Taylor!");

    // The flash showed in that render only...
    form.refresh().await.assert_dont_see("Thanks, Taylor!");
}

#[laravel::test(app = create)]
async fn errors_can_be_added_by_hand(app: Application) {
    let mut form = Livewire::test::<ContactForm>(&app).await;
    form.set("name", "taken").await.call("check_name", ()).await;
    form.assert_has_error_message("name", "That name is taken.");
}

#[laravel::test(app = create)]
async fn values_that_dont_fit_go_in_the_error_bag(app: Application) {
    let mut kinds = Livewire::test::<Kinds>(&app).await;

    kinds
        .set("count", "300")
        .await
        .assert_ok()
        .assert_set("count", 0);
    kinds
        .assert_has_error_message("count", "The count field must be an integer.")
        .assert_see("The count field must be an integer.");
    kinds
        .set("count", "12")
        .await
        .assert_set("count", 12)
        .assert_has_no_errors(&["count"]);

    kinds
        .set("status", "archived")
        .await
        .assert_set("status", "draft")
        .assert_has_errors(&["status"]);
    kinds
        .set("status", "published")
        .await
        .assert_set("status", "published");
}

#[laravel::test(app = create)]
async fn every_kind_of_value_round_trips(app: Application) {
    let mut kinds = Livewire::test::<Kinds>(&app).await;
    kinds
        .set("due", "2026-12-24")
        .await
        .set("price", "19.99")
        .await
        .set("ratio", "0.1")
        .await
        .set("flag", "on")
        .await
        .set("maybe", "")
        .await
        .set("tags", json!({"a": "1", "b": 2}))
        .await
        .set("list", ["x", "y", "z"])
        .await
        .set("any", json!({"free": ["form", 1]}))
        .await;
    kinds
        .assert_has_no_errors(&[])
        .assert_set("due", "2026-12-24")
        .assert_set("price", "19.99")
        .assert_set("ratio", 0.1)
        .assert_set("flag", true)
        .assert_set("maybe", Value::Null)
        .assert_set("tags", json!({"a": 1, "b": 2}))
        .assert_set("any", json!({"free": ["form", 1]}));

    kinds.call("describe", ()).await.assert_returned(
        "Draft Some(\"2026-12-24\") Some(\"19.99\") 0.1 true None [\"x\", \"y\", \"z\"]",
    );

    // Lists change item by item, and lose items as livewire.js marks them...
    kinds
        .update(
            serde_json::from_value(
                json!({"list.0": "first", "list.1": "__rm__", "list.2": "__rm__"}),
            )
            .unwrap(),
            Vec::new(),
        )
        .await;
    kinds.assert_set("list", ["first"]);
    kinds
        .set("nested", json!([[1, 2], [3]]))
        .await
        .set("nested.1.1", 4)
        .await
        .assert_set("nested", json!([[1, 2], [3, 4]]));
}

#[laravel::test(app = create)]
async fn form_objects_validate_with_their_own_rules(app: Application) {
    let mut kinds = Livewire::test::<Kinds>(&app).await;
    kinds
        .set("form.title", "A title much longer than twenty")
        .await;
    kinds
        .assert_has_errors(&["form.title"])
        .assert_set("form.title", "A title much longer than twenty");
    kinds
        .set("form.title", "Short")
        .await
        .assert_has_no_errors(&[])
        .assert_see("Short");
    kinds
        .set("form.stock", "-1")
        .await
        .assert_has_errors(&["form.stock"]);
}

#[laravel::test(app = create)]
async fn children_mount_once_and_are_kept_by_key(app: Application) {
    let response = app.get("/todos").await;
    response
        .assert_ok()
        .assert_see("3 todos")
        .assert_see("Alpha")
        .assert_see("Charlie");
    let html = response.text();
    assert_eq!(
        html.matches("wire:snapshot=").count(),
        4,
        "the list and its three children"
    );

    let mut list = Livewire::test::<TodoList>(&app).await;
    let first: Value = serde_json::from_str(list.snapshot().unwrap()).unwrap();
    let children = first["memo"]["children"].as_object().unwrap().clone();
    assert_eq!(children.keys().collect::<Vec<_>>(), ["1", "2", "3"]);
    assert_eq!(children["1"][0], "span");

    // On the parent's next render, children it already has stay as they are in the browser...
    list.call("reverse", ()).await;
    let html = list.html().to_owned();
    for key in ["1", "2", "3"] {
        let id = children[key][1].as_str().unwrap();
        assert!(
            html.contains(&format!("<span wire:id=\"{id}\"></span>")),
            "{key} is kept"
        );
    }
    assert!(
        html.find(children["3"][1].as_str().unwrap())
            < html.find(children["1"][1].as_str().unwrap())
    );

    // A new key mounts a new child...
    list.set("draft", "Delta").await.call("add", ()).await;
    assert_eq!(list.html().matches("wire:snapshot=").count(), 1);
    list.assert_see("Delta").assert_see("4 todos");
    let children: Value = serde_json::from_str(list.snapshot().unwrap()).unwrap();
    assert_eq!(children["memo"]["children"].as_object().unwrap().len(), 4);
}

#[laravel::test(app = create)]
async fn children_tell_their_parent_with_events(app: Application) {
    let mut item = Livewire::test::<TodoItem>(&app)
        .with("id", 2)
        .with("title", "Bravo")
        .await;
    item.call("rename", ())
        .await
        .assert_set("title", "Bravo!")
        .assert_set("edits", 1);
    item.call("remove", ())
        .await
        .assert_dispatched_to::<TodoList>("todo-removed");
    item.assert_dispatched_with("todo-removed", json!({"id": 2}));

    let mut list = Livewire::test::<TodoList>(&app).await;
    list.dispatch("todo-removed", json!({"id": 2})).await;
    list.assert_set("removed", [2])
        .assert_count("todos", 2)
        .assert_dont_see("Bravo");
}

#[laravel::test(app = create)]
async fn events_go_where_they_are_sent(app: Application) {
    let mut notifier = Livewire::test::<Notifier>(&app).await;
    notifier
        .call("notify", ())
        .await
        .assert_dispatched_with("saved", json!({"message": "Saved 1"}));
    notifier.call("ping_self", ()).await;
    let dispatches = notifier.effects()["dispatches"].clone();
    assert_eq!(
        dispatches,
        json!([{"name": "ping", "params": {}, "self": true}])
    );
    notifier.call("alert", ()).await;
    assert_eq!(
        notifier.effects()["xjs"],
        json!([{"expression": "document.body.dataset.alerted = 'yes'", "params": []}])
    );

    let mut inbox = Livewire::test::<Inbox>(&app).await;
    // Listeners are registered on mount...
    assert_eq!(
        serde_json::from_str::<Value>(&crate::snapshot_attribute(&app.get("/events").await.text()))
            .unwrap()["memo"]["name"],
        "notifier"
    );
    inbox
        .dispatch("saved", json!({"message": "Hello"}))
        .await
        .assert_set("last", "Hello")
        .assert_see("Last: Hello");
    inbox
        .dispatch("saved", ["Positional"])
        .await
        .assert_set("last", "Positional");

    // A renderless action changes state without sending HTML...
    inbox.call("track", ()).await.assert_set("pings", 1000);
    assert!(inbox.effects().get("html").is_none());
}

#[laravel::test(app = create)]
async fn listeners_are_announced_on_mount(app: Application) {
    let html = app.get("/events").await.assert_ok().text();
    assert!(
        html.contains("&quot;listeners&quot;:[&quot;ping&quot;]"),
        "the notifier listens to ping"
    );
    assert!(
        html.contains("&quot;listeners&quot;:[&quot;saved&quot;,&quot;ping&quot;]"),
        "the inbox listens to both"
    );
}

#[laravel::test(app = create)]
async fn redirects_end_the_request(app: Application) {
    let mut redirector = Livewire::test::<Redirector>(&app).await;
    redirector.call("go", ()).await.assert_redirect("/counter");
    assert!(
        redirector.effects().get("html").is_none(),
        "a redirecting component doesn't render"
    );
    redirector
        .call("navigate", ())
        .await
        .assert_redirect_navigate("/counter");

    redirector.call("save", ()).await.assert_redirect("/status");
    // A redirect keeps the flash for the next page...
    app.get("/status")
        .with_cookies_from(redirector.response().unwrap())
        .await
        .assert_see("Saved, then redirected");
}

#[laravel::test(app = create)]
async fn models_travel_as_keys_and_are_found_again(app: Application) -> laravel::Result<()> {
    let post = create!(Post {
        title: "Hello",
        body: "The body",
        secret: "s3cret"
    })
    .await?;

    let page = app.get(format!("/posts/{}", post.id)).await;
    page.assert_ok()
        .assert_see("<title>Hello</title>")
        .assert_see("The body");
    let html = page.text();
    let snapshot: Value = serde_json::from_str(&snapshot_attribute(&html)).unwrap();
    assert_eq!(
        snapshot["data"]["post"],
        json!([null, {"s": "mdl", "class": "post", "key": post.id.to_string()}])
    );
    assert!(!snapshot_attribute(&html).contains("s3cret"));
    assert!(!snapshot_attribute(&html).contains("The body"));

    app.get("/posts/999").await.assert_not_found();

    let mut show = Livewire::test::<ShowPost>(&app).with("post", post.id).await;
    show.call("like", ())
        .await
        .assert_set("likes", 1)
        .assert_see("Hello");

    // The model is read again on every request...
    let mut post = post;
    update!(post { title: "Renamed" }).await?;
    show.call("like", ())
        .await
        .assert_see("Renamed")
        .assert_set("likes", 2);

    // ...and a model argument is found by its key.
    show.call("title_of", post.id)
        .await
        .assert_returned("Renamed");
    show.call("title_of", 999).await.assert_not_found();

    // Once the post is gone, the component is too.
    laravel::db::table("posts").delete().await?;
    show.call("like", ()).await.assert_not_found();
    Ok(())
}

#[laravel::test(app = create)]
async fn the_authorize_hook_guards_every_update(app: Application) {
    let mut guarded = Livewire::test::<Guarded>(&app)
        .with_request(|request| request.header("x-user", "taylor"))
        .await;
    guarded
        .set("note", "mine")
        .await
        .assert_ok()
        .assert_set("note", "mine");
    guarded.set("secret", "x").await.assert_forbidden();

    let mut guest = Livewire::test::<Guarded>(&app).await;
    guest.call("save", ()).await.assert_forbidden();

    let mut admin = Livewire::test::<Guarded>(&app)
        .with_request(|request| request.header("x-user", "admin"))
        .await;
    admin.set("secret", "x").await.assert_ok();
    admin.call("save", ()).await.assert_returned("saved");
}

#[laravel::test(app = create)]
async fn the_exception_hook_may_handle_errors(app: Application) {
    let mut fragile = Livewire::test::<Fragile>(&app).await;
    fragile
        .call("explode", ())
        .await
        .assert_ok()
        .assert_set("handled", 1);
    fragile.call("break_hard", ()).await.assert_status(500);
}

#[laravel::test(app = create)]
async fn ordinary_views_mount_components(app: Application) {
    let response = app.get("/embedded").await;
    response
        .assert_ok()
        .assert_see("Count: 5")
        .assert_see("Count: 10");
    let html = response.text();
    assert_eq!(html.matches("wire:snapshot=").count(), 2);
    // The view loads the assets itself, so they aren't added twice...
    assert_eq!(html.matches("data-update-uri").count(), 1);
    assert_eq!(html.matches("<style").count(), 1);
    assert!(!html.contains("<!--livewire:"));
}
