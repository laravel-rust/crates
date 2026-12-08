//! What changed after the fourth review, where `round4.rs` doesn't assert it already: the
//! files of one request against one limit, state from another version of a component, what
//! `authorize` hears while a component mounts and when an item leaves a list, and the smaller
//! hardening of effect names, file names, pagination links and query strings.

#![allow(
    dead_code,
    missing_docs,
    clippy::unused_self,
    clippy::needless_pass_by_value
)]

use std::collections::BTreeMap;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Download, Livewire, LivewireServiceProvider, Paginators, Testable};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::hostile::sign;
use crate::{payload, snapshot_attribute};

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env(
            "APP_KEY",
            "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=",
        )
        .with_providers(|providers| {
            providers.add(LivewireServiceProvider::new());
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/f4/files", laravel_livewire::page::<F4Files>);
            });
        })
}

fn create() -> Application {
    configure().create()
}

fn two_kilobytes() -> Application {
    configure()
        .with_env("LIVEWIRE_MAX_DOWNLOAD_KILOBYTES", "2")
        .create()
}

fn status(response: &TestResponse) -> u16 {
    response.status().as_u16()
}

// ---------------------------------------------------------------------------------------------
// Downloads: one limit for the files of a request.

#[derive(Debug, Default, Component)]
pub struct F4Files {
    pub refused: u32,
}

#[component(name = "f4.files")]
impl F4Files {
    #[action]
    fn file(&mut self, kilobytes: usize) -> laravel::Result<()> {
        self.download(Download::new("file.bin", vec![b'x'; kilobytes * 1024]))
    }

    /// Two files from one action: the browser gets the second.
    #[action]
    fn two_files(&mut self, first: usize, second: usize) -> laravel::Result<()> {
        self.download(Download::new("first.bin", vec![b'1'; first * 1024]))?;
        self.download(Download::new("second.bin", vec![b'2'; second * 1024]))
    }

    /// A file where there is room for one: the action goes on without it otherwise.
    #[action]
    fn file_if_room(&mut self, kilobytes: usize) {
        let file = Download::new("file.bin", vec![b'x'; kilobytes * 1024]);
        if let Err(error) = self.download(file) {
            assert_eq!(error.status(), 413);
            self.refused += 1;
        }
    }

    /// Would let the request go on after a refusal for the size of its files. The refusal is
    /// the request's, so the hook isn't asked.
    fn exception(&mut self, error: &laravel::Error) -> bool {
        error.status() == 413
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

/// `count` components of one session, each from a page of its own: the last page, for its
/// cookies, and the components' snapshots.
async fn file_components(app: &Application, count: usize) -> (TestResponse, Vec<String>) {
    let mut cookies = app.get("/f4/files").await;
    cookies.assert_ok();
    let mut snapshots = vec![snapshot_attribute(&cookies.text())];
    while snapshots.len() < count {
        let page = app.get("/f4/files").with_cookies_from(&cookies).await;
        page.assert_ok();
        snapshots.push(snapshot_attribute(&page.text()));
        cookies = page;
    }
    (cookies, snapshots)
}

/// One component of a request, with one call.
fn asks(snapshot: &str, updates: Value, method: &str, params: Value) -> Value {
    json!({
        "snapshot": snapshot,
        "updates": updates,
        "calls": [{ "path": "", "method": method, "params": params }],
    })
}

async fn send(app: &Application, cookies: &TestResponse, components: Vec<Value>) -> TestResponse {
    app.post("/livewire/update")
        .with_cookies_from(cookies)
        .json(json!({ "_token": "", "components": components }))
        .await
}

/// The names of the files a response brings, component by component.
fn files(response: &TestResponse) -> Vec<Option<String>> {
    response.json()["components"]
        .as_array()
        .map(|components| {
            components
                .iter()
                .map(|component| {
                    component["effects"]["download"]["name"]
                        .as_str()
                        .map(str::to_owned)
                })
                .collect()
        })
        .unwrap_or_default()
}

#[laravel::test(app = two_kilobytes)]
async fn the_files_of_one_request_share_one_limit(app: Application) {
    let file = Some("file.bin".to_owned());

    // Two files that fill the limit together go out.
    let (cookies, snapshots) = file_components(&app, 2).await;
    let components = snapshots
        .iter()
        .map(|snapshot| asks(snapshot, json!({}), "file", json!([1])))
        .collect();
    let response = send(&app, &cookies, components).await;
    response.assert_ok();
    assert_eq!(files(&response), [file.clone(), file.clone()]);

    // One byte more than the limit, in files that are each within it, is refused: the
    // request asked for more than one answer may carry. The component's `exception` hook,
    // which would handle any error, isn't asked.
    for sizes in [vec![2, 2], vec![1, 1, 1], vec![2, 1]] {
        let (cookies, snapshots) = file_components(&app, sizes.len()).await;
        let components = snapshots
            .iter()
            .zip(&sizes)
            .map(|(snapshot, size)| asks(snapshot, json!({}), "file", json!([size])))
            .collect();
        let response = send(&app, &cookies, components).await;
        assert_eq!(status(&response), 413, "{sizes:?}");
        assert!(!response.text().contains("xxxxxxxx"), "{sizes:?}");
    }

    // A file that is over the limit on its own is the action's mistake, as before.
    let (cookies, snapshots) = file_components(&app, 1).await;
    let response = send(
        &app,
        &cookies,
        vec![asks(&snapshots[0], json!({}), "file", json!([3]))],
    )
    .await;
    assert_eq!(status(&response), 500);

    // The same component in a request of its own gets its file.
    let response = send(
        &app,
        &cookies,
        vec![asks(&snapshots[0], json!({}), "file", json!([2]))],
    )
    .await;
    response.assert_ok();
    assert_eq!(files(&response), [file]);
}

#[laravel::test(app = two_kilobytes)]
async fn a_file_that_is_refused_takes_no_room_from_the_others(app: Application) {
    let (cookies, snapshots) = file_components(&app, 3).await;
    // The second component asks for more than is left, and its action goes on without the
    // file. The third still has the room that the first left.
    let response = send(
        &app,
        &cookies,
        vec![
            asks(&snapshots[0], json!({}), "file", json!([1])),
            asks(&snapshots[1], json!({}), "file_if_room", json!([2])),
            asks(&snapshots[2], json!({}), "file", json!([1])),
        ],
    )
    .await;
    response.assert_ok();
    let file = Some("file.bin".to_owned());
    assert_eq!(files(&response), [file.clone(), None, file]);
    let second: Value = serde_json::from_str(
        response.json()["components"][1]["snapshot"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(second["data"]["refused"], 1);
}

#[laravel::test(app = two_kilobytes)]
async fn a_second_file_of_one_component_takes_the_place_of_its_first(app: Application) {
    // Two kilobytes, then one in their place: the other component's kilobyte still fits.
    let (cookies, snapshots) = file_components(&app, 2).await;
    let response = send(
        &app,
        &cookies,
        vec![
            asks(&snapshots[0], json!({}), "two_files", json!([2, 1])),
            asks(&snapshots[1], json!({}), "file", json!([1])),
        ],
    )
    .await;
    response.assert_ok();
    assert_eq!(
        files(&response),
        [Some("second.bin".to_owned()), Some("file.bin".to_owned())]
    );
    // 1024 bytes in base64.
    let content = response.json()["components"][0]["effects"]["download"]["content"]
        .as_str()
        .unwrap()
        .len();
    assert_eq!(content, 1368);

    // The other way round, the second one is what counts, and it is too large on its own.
    let (cookies, snapshots) = file_components(&app, 1).await;
    let response = send(
        &app,
        &cookies,
        vec![asks(&snapshots[0], json!({}), "two_files", json!([1, 3]))],
    )
    .await;
    assert_eq!(status(&response), 500);
}

// ---------------------------------------------------------------------------------------------
// State from another version of the component.

#[derive(Debug, Default, Component)]
pub struct F4Settings {
    #[locked]
    pub team_id: i64,
    pub title: String,
    pub note: String,
}

#[component(name = "f4.settings")]
impl F4Settings {
    fn mount(&mut self) {
        self.team_id = 7;
    }

    #[action]
    fn team(&self) -> i64 {
        self.team_id
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

#[laravel::test(app = create)]
async fn state_without_one_of_the_properties_offers_a_reload(app: Application) {
    let settings = Livewire::test::<F4Settings>(&app).await;
    settings.assert_ok();
    let snapshot: Value = serde_json::from_str(settings.snapshot().unwrap()).unwrap();
    assert_eq!(
        sign(&snapshot["data"], &snapshot["memo"]),
        snapshot["checksum"],
        "the test signs as the server does"
    );
    let team = json!([{ "path": "", "method": "team", "params": [] }]);
    let ask = |snapshot: &Value| {
        app.post("/livewire/update")
            .with_cookies_from(settings.response().unwrap())
            .json(payload(&snapshot.to_string(), json!({}), team.clone()))
    };

    // What the application signed before a deploy added `note`, or before it gave `team_id`
    // its name: the page is offered a reload, and no property takes its default.
    for missing in ["note", "title", "team_id"] {
        let mut before = snapshot.clone();
        before["data"].as_object_mut().unwrap().remove(missing);
        before["checksum"] = json!(sign(&before["data"], &before["memo"]));
        let response = ask(&before).await;
        assert_eq!(status(&response), 419, "without `{missing}`");
    }
    let mut renamed = snapshot.clone();
    let data = renamed["data"].as_object_mut().unwrap();
    let team_id = data.remove("team_id").unwrap();
    data.insert("teamId".to_owned(), team_id);
    renamed["checksum"] = json!(sign(&renamed["data"], &renamed["memo"]));
    assert_eq!(status(&ask(&renamed).await), 419);

    // State with a property that the component no longer has goes on, as it did: nothing
    // reads what is left over.
    let mut wider = snapshot.clone();
    wider["data"]["legacy"] = json!("from an older release");
    wider["checksum"] = json!(sign(&wider["data"], &wider["memo"]));
    let response = ask(&wider).await;
    response.assert_ok();
    assert_eq!(response.json()["components"][0]["effects"]["returns"][0], 7);

    // And the state as it was signed.
    ask(&snapshot).await.assert_ok();
}

// ---------------------------------------------------------------------------------------------
// What `authorize` hears while a component mounts: the paths that the address gave a value.

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
pub struct F4Range {
    pub from: u32,
    pub to: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
pub struct F4Filters {
    pub owner: String,
    pub tag: String,
    pub range: F4Range,
}

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct F4Heard {
    /// What the test expects the attempt to list, from the server's side.
    #[locked]
    pub expects: String,
    #[url]
    pub status: String,
    #[url(as = "q")]
    pub search_text: String,
    #[url]
    pub filters: F4Filters,
    #[url]
    pub tags: Vec<String>,
    #[url]
    pub labels: BTreeMap<String, String>,
    #[url]
    pub paginators: Paginators,
}

#[component(name = "f4.heard")]
impl F4Heard {
    /// Lets the component mount when the attempt lists exactly what the test expects, and
    /// answers for every listed path under the field's name in Rust too.
    fn authorize(&self, attempt: &Attempt) -> bool {
        if !attempt.is_mounting() {
            return true;
        }
        let by_either_name = attempt.updates().iter().all(|path| {
            attempt.updates_property(path)
                && attempt.updates_property(&path.replace("searchText", "search_text"))
        });
        by_either_name && attempt.updates().join(" ") == self.expects
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

#[laravel::test(app = create)]
async fn a_mount_lists_what_the_address_gave_a_value(app: Application) {
    let cases: &[(&[(&str, &str)], &str)] = &[
        (&[], ""),
        (&[("status", "open"), ("q", "shoes")], "status searchText"),
        // A key of a struct that the address names, and not the struct around it.
        (&[("filters[tag]", "new")], "filters.tag"),
        (
            &[("filters[range][to]", "5"), ("filters[owner]", "ann")],
            "filters.range.to filters.owner",
        ),
        // A list comes as a whole.
        (&[("tags[]", "a"), ("tags[]", "b")], "tags"),
        (
            &[("labels[1]", "x"), ("labels[]", "y")],
            "labels.1 labels.2",
        ),
        (&[("page", "3")], "paginators.page"),
        // What changed nothing isn't an attempt: a value that doesn't fit, the word that
        // removes an item in an update, and a name that no property has.
        (&[("filters", "text")], ""),
        (&[("filters[range]", "wide")], ""),
        (&[("page", "many")], ""),
        (&[("status", "__rm__")], ""),
        (&[("expects", ""), ("searchText", "x"), ("other", "1")], ""),
    ];
    for (query, expects) in cases {
        let mut pending = Livewire::test::<F4Heard>(&app).with("expects", expects);
        for (name, value) in *query {
            pending = pending.with_query(name, value);
        }
        let heard = pending.await;
        assert_eq!(
            status(heard.response().unwrap()),
            200,
            "{query:?} should list {expects:?}"
        );
    }

    // The same addresses with another expectation are refused, so the cases above say what
    // the attempt lists and not only that the component mounts.
    for (query, expects) in [
        (("status", "open"), ""),
        (("filters[tag]", "new"), "filters"),
        (("page", "3"), "paginators"),
        (("page", "many"), "paginators.page"),
    ] {
        Livewire::test::<F4Heard>(&app)
            .with("expects", expects)
            .with_query(query.0, query.1)
            .await
            .assert_forbidden();
    }

    // What the address set is in the state, and what the server set stays.
    let heard = Livewire::test::<F4Heard>(&app)
        .with("expects", "filters.tag labels.1 labels.2")
        .with("status", "from the server")
        .with_query("status", "from the address")
        .with_query("labels[1]", "x")
        .with_query("labels[]", "y")
        .with_query("filters[tag]", "new")
        .await;
    heard
        .assert_ok()
        .assert_set("status", "from the server")
        .assert_set("labels", json!({ "1": "x", "2": "y" }))
        .assert_set("filters.tag", "new")
        .assert_set("filters.owner", "");
}

#[derive(Debug, Default, Component)]
pub struct F4Gate {
    #[url]
    pub status: String,
    #[url]
    pub filters: F4Filters,
    #[url]
    pub paginators: Paginators,
    pub note: String,
}

#[component(name = "f4.gate", pagination)]
impl F4Gate {
    /// Nobody chooses a status, an owner to filter by, or a page.
    fn authorize(&self, attempt: &Attempt) -> bool {
        !(attempt.updates_property("status")
            || attempt.updates_property("filters.owner")
            || attempt.updates_property("paginators"))
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

#[laravel::test(app = create)]
async fn a_rule_about_a_property_holds_for_what_a_link_brings(app: Application) {
    for (name, value) in [
        ("status", "approved"),
        ("filters[owner]", "ann"),
        ("page", "2"),
    ] {
        Livewire::test::<F4Gate>(&app)
            .with_query(name, value)
            .await
            .assert_forbidden();
    }
    // What the rule doesn't name gets in, and so does a value that changes nothing.
    let gate = Livewire::test::<F4Gate>(&app)
        .with_query("filters[tag]", "new")
        .with_query("page", "0")
        .with_query("note", "not kept in the address")
        .await;
    gate.assert_ok()
        .assert_set("filters.tag", "new")
        .assert_set("paginators.page", 1)
        .assert_set("note", "");

    // The same rule, for the same values as updates.
    let mut gate = Livewire::test::<F4Gate>(&app).await;
    gate.set("status", "approved").await.assert_forbidden();
    gate.set("filters.owner", "ann").await.assert_forbidden();
    gate.set(
        "filters",
        json!({ "owner": "ann", "tag": "", "range": { "from": 0, "to": 0 } }),
    )
    .await
    .assert_forbidden();
    gate.call("gotoPage", [2]).await.assert_ok();
    gate.set("paginators.page", 3).await.assert_forbidden();
    gate.set("filters.tag", "new").await.assert_ok();
}

#[derive(Debug, Default, Component)]
pub struct F4Opener {
    pub open: bool,
}

#[component(name = "f4.opener")]
impl F4Opener {}

#[derive(Debug, Default, Component)]
pub struct F4Tenant {
    #[url(as = "tenant")]
    #[locked]
    pub tenant_id: i64,
}

#[component(name = "f4.tenant")]
impl F4Tenant {
    /// A link doesn't choose the tenant.
    fn authorize(&self, attempt: &Attempt) -> bool {
        !attempt.updates_property("tenant_id")
    }
}

#[laravel::test(app = create)]
async fn a_child_that_mounts_in_an_update_is_asked_about_the_referer(app: Application) {
    // On a page of its own, the address is the page's.
    Livewire::test::<F4Tenant>(&app)
        .with_query("tenant", 5)
        .await
        .assert_forbidden();
    Livewire::test::<F4Tenant>(&app).await.assert_ok();

    // A child that its parent starts to show reads the address of the page that sent the
    // update, which is a header of the visitor's: `authorize` hears of that value too.
    let mut opener = Livewire::test::<F4Opener>(&app)
        .with_request(|request| request.header("referer", "http://localhost/page?tenant=9"))
        .await;
    opener.assert_ok();
    opener.set("open", true).await.assert_forbidden();

    let mut opener = Livewire::test::<F4Opener>(&app)
        .with_request(|request| request.header("referer", "http://localhost/page?other=9"))
        .await;
    opener.set("open", true).await.assert_ok();
    opener.assert_see("tenant 0");
}

// ---------------------------------------------------------------------------------------------
// A check on a place in a list, and an item that leaves the list before it.

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
pub struct F4Member {
    pub nick: String,
    pub role: String,
}

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct F4Team {
    pub team_members: Vec<F4Member>,
}

#[component(name = "f4.team")]
impl F4Team {
    /// Nobody changes the role of the second member, asked by the field's name in Rust.
    fn authorize(&self, attempt: &Attempt) -> bool {
        !attempt.updates_property("team_members.1.role")
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

async fn team(app: &Application) -> Testable<F4Team> {
    let team = Livewire::test::<F4Team>(app)
        .with(
            "teamMembers",
            json!([
                { "nick": "ann", "role": "guest" },
                { "nick": "bob", "role": "guest" },
                { "nick": "cy", "role": "admin" },
            ]),
        )
        .await;
    team.assert_ok().assert_count("teamMembers", 3);
    team
}

#[laravel::test(app = create)]
async fn an_item_that_leaves_a_list_changes_the_places_after_it(app: Application) {
    // Without the first member, the second one is `cy`, an admin: the check hears of it.
    let mut members = team(&app).await;
    members
        .set("teamMembers.0", "__rm__")
        .await
        .assert_forbidden();
    // The place itself, and the list as a whole.
    let mut members = team(&app).await;
    members
        .set("teamMembers.1", "__rm__")
        .await
        .assert_forbidden();
    members
        .set("teamMembers", json!([{ "nick": "eve", "role": "admin" }]))
        .await
        .assert_forbidden();

    // What comes after the place, or beside the role, changes neither.
    let mut members = team(&app).await;
    members.set("teamMembers.2", "__rm__").await.assert_ok();
    members.assert_count("teamMembers", 2);
    members.set("teamMembers.1.nick", "rob").await.assert_ok();
    members.set("teamMembers.0.role", "admin").await.assert_ok();
    members
        .assert_set("teamMembers.1.nick", "rob")
        .assert_set("teamMembers.1.role", "guest");

    // A place has one spelling, for the page and for a test: another one names nothing, so
    // nothing leaves the list, and the error bag says that the path doesn't exist.
    let mut members = team(&app).await;
    members.set("teamMembers.00", "__rm__").await.assert_ok();
    members
        .assert_count("teamMembers", 3)
        .assert_has_errors(&["teamMembers.00"]);
    members.set("teamMembers.+1.nick", "eve").await.assert_ok();
    members
        .assert_set("teamMembers.1.nick", "bob")
        .assert_has_errors(&["teamMembers.+1.nick"]);
    assert_eq!(
        members.get::<String>("teamMembers.0.nick").as_deref(),
        Some("ann")
    );
    assert_eq!(members.get::<String>("teamMembers.00.nick"), None);
    assert_eq!(members.get::<String>("teamMembers.+0.nick"), None);
}

// ---------------------------------------------------------------------------------------------
// A computed property's name isn't an action's.

#[derive(Debug, Default, Component)]
pub struct F4Totals {
    pub count: u32,
}

#[component(name = "f4.totals", rename_all = "camelCase")]
impl F4Totals {
    #[computed]
    fn order_total(&self) -> u32 {
        self.count * 2
    }

    #[action]
    fn add_one(&mut self) {
        self.count += 1;
        self.forget_computed("order_total");
    }

    /// No action has this name, in Rust or for the browser: nothing the page calls is one.
    fn authorize(&self, attempt: &Attempt) -> bool {
        !attempt.calls_action("order_total")
    }
}

#[laravel::test(app = create)]
async fn a_call_is_looked_up_among_the_methods_the_browser_runs(app: Application) {
    let mut totals = Livewire::test::<F4Totals>(&app).await;
    totals.assert_ok().assert_see("total 0");
    // The template's name of the computed property is no action: a 404, and not the 403
    // of a check that took the call for one of the method `order_total`.
    totals.call("orderTotal", ()).await.assert_not_found();
    totals.call("order_total", ()).await.assert_forbidden();
    totals.call("addOne", ()).await.assert_ok();
    totals.assert_see("total 2");
}

// ---------------------------------------------------------------------------------------------
// Smaller hardening.

#[derive(Debug, Default, Component)]
pub struct F4Effects {}

#[component(name = "f4.effects")]
impl F4Effects {
    /// An effect whose name came from somewhere it shouldn't have.
    #[action]
    fn named(&mut self, name: String) -> laravel::Result<()> {
        self.effect(&name, true)
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

#[laravel::test(app = create)]
async fn an_effect_takes_no_name_that_javascript_objects_keep(app: Application) {
    let mut effects = Livewire::test::<F4Effects>(&app).await;
    for name in ["__proto__", "constructor", "prototype"] {
        effects.call("named", [name]).await.assert_status(500);
    }
    effects.call("named", ["toast"]).await.assert_ok();
    assert_eq!(effects.effects()["toast"], true);
    assert!(
        ["__proto__", "constructor", "prototype"]
            .iter()
            .all(|name| !effects.effects().contains_key(*name))
    );
}

#[laravel::test(app = create)]
async fn a_download_is_named_after_no_device_and_holds_no_line_break(app: Application) {
    let mut exporter = Livewire::test::<crate::phase2::Exporter>(&app).await;
    exporter.assert_ok();
    for (name, saved_as) in [
        ("CON", "_CON"),
        ("nul.txt", "_nul.txt"),
        ("Com1.log", "_Com1.log"),
        ("reports/LPT9", "_LPT9"),
        ("aux.tar.gz", "_aux.tar.gz"),
        ("console.txt", "console.txt"),
        ("line\u{2028}para\u{2029}.txt", "linepara.txt"),
    ] {
        exporter
            .call("export_as", (name, "text/plain"))
            .await
            .assert_ok();
        assert_eq!(exporter.effects()["download"]["name"], saved_as, "{name:?}");
    }
}

#[derive(Debug, Default, Component)]
pub struct F4Links {
    pub free: Value,
}

#[component(name = "f4.links")]
impl F4Links {}

#[derive(Debug, Default, Component)]
pub struct F4RawLinks {
    pub free: Value,
}

#[component(name = "f4.raw-links")]
impl F4RawLinks {
    /// The crate's view with whatever the component has, and not through `livewire_links()`.
    fn render(&self) -> View {
        view(
            "livewire::pagination",
            data! { paginator => self.free.clone(), page_name => "page" },
        )
    }
}

/// What stands between `gotoPage(` and the comma, for each link of `html`.
fn pages_linked(html: &str) -> Vec<String> {
    html.split("gotoPage(")
        .skip(1)
        .map(|rest| rest.split(',').next().unwrap_or_default().to_owned())
        .collect()
}

/// What the browser runs on a click, for each `wire:click` of `html`.
fn clicks(html: &str) -> Vec<String> {
    html.split("wire:click=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap_or_default().to_owned())
        .collect()
}

#[laravel::test(app = create)]
async fn a_pagination_link_turns_to_a_whole_number_or_to_nothing(app: Application) {
    // Something that isn't the framework's paginator, with pages that are code.
    let hostile = json!({
        "last_page": 9,
        "links": [
            { "page": null, "active": false },
            { "page": 1, "active": true },
            { "page": "2", "active": false },
            { "page": "alert(document.domain)", "active": false },
            { "page": "1); alert('x'); (", "active": false },
            { "page": 4.5, "active": false },
            { "page": { "toString": "x" }, "active": false },
            { "page": 9, "active": false },
            { "page": 2, "active": false },
        ],
    });
    let links = Livewire::test::<F4Links>(&app)
        .with("free", hostile.clone())
        .await;
    links.assert_ok();
    assert_eq!(pages_linked(links.html()), ["1", "2", "9"]);
    // Nine links: two that go back and forward, three that turn to a page, and four whose
    // page was no number, which turn to nothing.
    assert_eq!(
        clicks(links.html()),
        [
            "previousPage('page')",
            "gotoPage(1, 'page')",
            "gotoPage(2, 'page')",
            "gotoPage(9, 'page')",
            "nextPage('page')",
        ]
    );
    assert_eq!(links.html().matches("&hellip;").count(), 4);

    // The view itself prints a page as a whole number: text that is one, and a number.
    let plain = json!({
        "last_page": 9,
        "links": [
            { "page": null }, { "page": "2" }, { "page": 3 }, { "page": 4.9 }, { "page": 5 },
        ],
    });
    let raw = Livewire::test::<F4RawLinks>(&app).with("free", plain).await;
    raw.assert_ok();
    assert_eq!(pages_linked(raw.html()), ["2", "3", "4"]);
    // Anything else is an error where the view renders, and never code in the page.
    for page in [
        json!("alert(document.domain)"),
        json!("1); alert('x'); ("),
        json!({ "toString": "x" }),
    ] {
        let raw = Livewire::test::<F4RawLinks>(&app)
            .with(
                "free",
                json!({ "last_page": 9, "links": [{ "page": null }, { "page": page }, { "page": 2 }] }),
            )
            .await;
        raw.assert_status(500);
    }
}
