//! Confirmation of the fixes after the fourth review, at 86eeb83: probes of what the fixes
//! added. Each `rb_*` test asserts what a safe implementation does, so a failing one is a
//! finding; `ok_*` tests are checks that came out sound, and `obs_*` tests print what happens
//! without judging it.
//!
//! Run in a worktree at 86eeb83 with the views of `views-b4/` copied to
//! `tests/app/resources/views/livewire/b4/` and `mod round4b;` added to
//! `tests/integration/main.rs`:
//! `cargo test -p laravel-livewire --test integration round4b:: -- --nocapture --test-threads=1`.

#![allow(
    dead_code,
    missing_docs,
    clippy::unused_self,
    clippy::needless_pass_by_value,
    clippy::unused_async,
    clippy::wrong_self_convention
)]

use std::collections::{BTreeMap, BTreeSet};

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Download, Livewire, LivewireServiceProvider, Paginators};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::hostile::sign;
use crate::round4_fixes::{F4Gate, F4Heard, F4Settings};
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
                route.get("/b4/files", laravel_livewire::page::<B4Files>);
                route.get("/b4/late", laravel_livewire::page::<B4Late>);
                route.get("/b4/gate", laravel_livewire::page::<F4Gate>);
                route.get("/b4/scores", laravel_livewire::page::<B4Scores>);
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
// Downloads: the request's limit, for a file that a task of the action's sends.

#[derive(Debug, Default, Component)]
pub struct B4Files {}

#[component(name = "b4.files")]
impl B4Files {
    #[action]
    fn file(&mut self, kilobytes: usize) -> laravel::Result<()> {
        self.download(Download::new("file.bin", vec![b'x'; kilobytes * 1024]))
    }

    /// A file from a task that the action starts and waits for, through the handle that
    /// `current()` gave the action.
    #[action]
    async fn from_task(&mut self, kilobytes: usize) -> laravel::Result<()> {
        send_from_task(kilobytes).await
    }

    /// The same, and then a file of the action's own in its place.
    #[action]
    async fn from_task_then_own(&mut self, first: usize, second: usize) -> laravel::Result<()> {
        send_from_task(first).await?;
        self.download(Download::new("own.bin", vec![b'o'; second * 1024]))
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

/// Sends a file from a task of the framework's, which has the application and the request
/// with it. (A task of tokio's own has neither, and `download` panics there for want of the
/// configuration.)
async fn send_from_task(kilobytes: usize) -> laravel::Result<()> {
    let me = laravel_livewire::current()
        .ok_or_else(|| laravel::Error::msg("no component is running"))?;
    laravel::task::spawn(async move {
        me.download(Download::new("task.bin", vec![b't'; kilobytes * 1024]))
    })
    .await
    .map_err(|error| laravel::Error::msg(error.to_string()))?
}

/// `count` components of one session, each from a page of its own: the last page, for its
/// cookies, and the components' snapshots.
async fn file_components(app: &Application, count: usize) -> (TestResponse, Vec<String>) {
    let mut cookies = app.get("/b4/files").await;
    cookies.assert_ok();
    let mut snapshots = vec![snapshot_attribute(&cookies.text())];
    while snapshots.len() < count {
        let page = app.get("/b4/files").with_cookies_from(&cookies).await;
        page.assert_ok();
        snapshots.push(snapshot_attribute(&page.text()));
        cookies = page;
    }
    (cookies, snapshots)
}

fn asks(snapshot: &str, method: &str, params: Value) -> Value {
    json!({
        "snapshot": snapshot,
        "updates": {},
        "calls": [{ "path": "", "method": method, "params": params }],
    })
}

async fn send(app: &Application, cookies: &TestResponse, components: Vec<Value>) -> TestResponse {
    app.post("/livewire/update")
        .with_cookies_from(cookies)
        .json(json!({ "_token": "", "components": components }))
        .await
}

/// How many bytes of files a response brings, counted from their base64.
fn bytes_of_files(response: &TestResponse) -> usize {
    if status(response) != 200 {
        return 0;
    }
    response.json()["components"]
        .as_array()
        .map(|components| {
            components
                .iter()
                .filter_map(|component| component["effects"]["download"]["content"].as_str())
                .map(|content| {
                    content.len() / 4 * 3 - content.bytes().rev().take_while(|b| *b == b'=').count()
                })
                .sum()
        })
        .unwrap_or_default()
}

#[laravel::test(app = two_kilobytes)]
async fn rb_a_file_that_a_task_sends_counts_against_the_request(app: Application) {
    // Three components, each with a file of the whole limit, sent from a task.
    let (cookies, snapshots) = file_components(&app, 3).await;
    let components = snapshots
        .iter()
        .map(|snapshot| asks(snapshot, "from_task", json!([2])))
        .collect();
    let tasks = send(&app, &cookies, components).await;
    let from_tasks = bytes_of_files(&tasks);
    eprintln!(
        "obs: 3 components, 2 KiB each from a spawned task, limit 2 KiB: {} with {from_tasks} bytes of files",
        status(&tasks)
    );

    // One component fills the limit; the next sends a file from a task and then one of its
    // own in its place, which the count takes for a replacement of bytes it never counted.
    let (cookies, snapshots) = file_components(&app, 2).await;
    let mixed = send(
        &app,
        &cookies,
        vec![
            asks(&snapshots[0], "file", json!([2])),
            asks(&snapshots[1], "from_task_then_own", json!([2, 2])),
        ],
    )
    .await;
    let replaced = bytes_of_files(&mixed);
    eprintln!(
        "obs: a file of 2 KiB, then one from a task replaced by one of the action's own: {} with {replaced} bytes of files",
        status(&mixed)
    );

    // The same sizes from the actions themselves, for comparison.
    let (cookies, snapshots) = file_components(&app, 3).await;
    let components = snapshots
        .iter()
        .map(|snapshot| asks(snapshot, "file", json!([2])))
        .collect();
    let plain = send(&app, &cookies, components).await;
    eprintln!(
        "obs: the same three files from the actions themselves: {}",
        status(&plain)
    );
    assert_eq!(status(&plain), 413);

    assert!(
        from_tasks <= 2048 && replaced <= 2048,
        "one answer carried {from_tasks} and {replaced} bytes of files, with a limit of 2048"
    );
}

// ---------------------------------------------------------------------------------------------
// A check on a place in a list: what else moves the items of a list.

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
pub struct B4Member {
    pub nick: String,
    pub role: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
pub struct B4Team {
    pub title: String,
    pub members: Vec<B4Member>,
}

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct B4Roles {
    pub team_members: Vec<B4Member>,
    pub teams: Vec<B4Team>,
    pub maybe: Vec<Option<B4Member>>,
    pub sorted: BTreeSet<String>,
    pub by_number: BTreeMap<u32, String>,
}

#[component(name = "b4.roles")]
impl B4Roles {
    /// Nobody changes what these places hold.
    fn authorize(&self, attempt: &Attempt) -> bool {
        !(attempt.updates_property("team_members.2.role")
            || attempt.updates_property("teams.0.members.1.role")
            || attempt.updates_property("maybe.1")
            || attempt.updates_property("sorted.1")
            || attempt.updates_property("by_number.2"))
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

async fn roles(app: &Application) -> laravel_livewire::Testable<B4Roles> {
    let member = |nick: &str, role: &str| json!({ "nick": nick, "role": role });
    let roles = Livewire::test::<B4Roles>(app)
        .with(
            "teamMembers",
            json!([member("ann", "guest"), member("bob", "guest"), member("cy", "guest"), member("dee", "admin")]),
        )
        .with(
            "teams",
            json!([
                { "title": "a", "members": [member("e", "guest"), member("f", "guest"), member("g", "admin")] },
                { "title": "b", "members": [member("h", "guest"), member("i", "admin")] },
            ]),
        )
        .with("maybe", json!([member("j", "guest"), member("k", "guest"), member("l", "admin")]))
        .with("sorted", json!(["b", "c", "d"]))
        .with("byNumber", json!({ "1": "one", "2": "two", "3": "three" }))
        .await;
    roles.assert_ok();
    roles
}

/// What the watched places hold: `teamMembers.2.role`, `teams.0.members.1.role`, `maybe.1`,
/// `sorted.1` and `byNumber.2`.
fn watched(roles: &laravel_livewire::Testable<B4Roles>) -> String {
    format!(
        "{:?} {:?} {:?} {:?} {:?}",
        roles.get::<Value>("teamMembers.2.role"),
        roles.get::<Value>("teams.0.members.1.role"),
        roles
            .get::<Value>("maybe.1")
            .map(|member| member["nick"].clone()),
        roles.get::<Value>("sorted.1"),
        roles.get::<Value>("byNumber.2"),
    )
}

#[laravel::test(app = create)]
async fn rb_a_check_on_a_place_hears_of_everything_that_moves_it(app: Application) {
    let before = watched(&roles(&app).await);
    let mut slipped = Vec::new();
    for (path, value) in [
        // An earlier item that leaves a list, also a list inside a list, asked by either name.
        ("teamMembers.0", json!("__rm__")),
        ("teamMembers.1", json!("__rm__")),
        ("teams.0.members.0", json!("__rm__")),
        ("teams.0", json!("__rm__")),
        ("maybe.0", json!("__rm__")),
        // An earlier item that becomes nothing, where the list keeps places for nothing.
        ("maybe.0", Value::Null),
        // An earlier item of a sorted set that leaves it.
        ("sorted.0", json!("__rm__")),
        // A key before another one of a map with numbers for keys.
        ("byNumber.1", json!("__rm__")),
        // Other spellings of a place.
        ("teamMembers.00", json!("__rm__")),
        ("teamMembers.+0", json!("__rm__")),
        ("teams.00.members.0", json!("__rm__")),
        // A later item, and another list: these move nothing that is watched.
        ("teamMembers.3", json!("__rm__")),
        ("teams.1.members.0", json!("__rm__")),
        ("teams.0.members.2", json!("__rm__")),
        ("maybe.2", json!("__rm__")),
        ("byNumber.3", json!("__rm__")),
    ] {
        let mut roles = roles(&app).await;
        roles.set(path, value.clone()).await;
        let answered = status(roles.response().unwrap());
        let after = watched(&roles);
        eprintln!(
            "obs: `{path}` = {value}: {answered}, watched places {}",
            if after == before {
                "as they were".to_owned()
            } else {
                format!("now {after}")
            }
        );
        if answered == 200 && after != before {
            slipped.push(format!("{path} = {value}"));
        }
    }
    assert!(
        slipped.is_empty(),
        "the hook refuses every change of the watched places, and these changed one: {slipped:#?}"
    );
}

#[laravel::test(app = create)]
async fn obs_a_place_in_a_set_that_sorts_itself(app: Application) {
    // A set keeps its values in their order, so a new value in one place moves the others:
    // a path names a place of what the page sent, and not of what the set makes of it.
    for (path, value) in [("sorted.0", json!("z")), ("sorted.2", json!("a"))] {
        let mut roles = roles(&app).await;
        roles.set(path, value.clone()).await;
        eprintln!(
            "obs: a check on `sorted.1` of a BTreeSet [b, c, d], and `{path}` = {value}: {}, the set is {:?}",
            status(roles.response().unwrap()),
            roles.get::<Value>("sorted")
        );
    }
}

// ---------------------------------------------------------------------------------------------
// State that no longer fits, and what the address gives in shapes of its own.

#[laravel::test(app = create)]
async fn ok_state_that_no_longer_fits_a_property_offers_a_reload(app: Application) {
    let settings = Livewire::test::<F4Settings>(&app).await;
    settings.assert_ok();
    let snapshot: Value = serde_json::from_str(settings.snapshot().unwrap()).unwrap();
    let team = json!([{ "path": "", "method": "team", "params": [] }]);
    for (property, value) in [
        ("title", json!({ "was": "a struct" })),
        ("title", json!(["was", "a", "list"])),
        ("team_id", json!("seven")),
        ("team_id", json!({ "id": 7 })),
        ("note", Value::Null),
    ] {
        let mut older = snapshot.clone();
        older["data"][property] = value.clone();
        older["checksum"] = json!(sign(&older["data"], &older["memo"]));
        let response = app
            .post("/livewire/update")
            .with_cookies_from(settings.response().unwrap())
            .json(payload(&older.to_string(), json!({}), team.clone()))
            .await;
        eprintln!(
            "obs: signed state with `{property}` = {value}: {}",
            status(&response)
        );
        // Nothing is text to a field of a form, so it may fit: the others fit nothing.
        if !value.is_null() {
            assert_eq!(status(&response), 419, "`{property}` = {value}");
        }
    }
}

#[laravel::test(app = create)]
async fn ok_a_mount_lists_what_the_address_gave_in_other_shapes(app: Application) {
    // A struct as a list of its fields' values: it is set and listed as a whole, or it
    // doesn't fit and nothing is set. Set and not listed would be the hole.
    let as_a_list = [
        ("filters[0]", "ann"),
        ("filters[1]", "new"),
        ("filters[2][from]", "1"),
        ("filters[2][to]", "2"),
    ];
    let mut outcome = Vec::new();
    for expects in ["filters", ""] {
        let mut pending = Livewire::test::<F4Heard>(&app).with("expects", expects);
        for (name, value) in as_a_list {
            pending = pending.with_query(name, value);
        }
        let heard = pending.await;
        let answered = status(heard.response().unwrap());
        let owner = (answered == 200)
            .then(|| heard.get::<String>("filters.owner"))
            .flatten();
        outcome.push((expects, answered, owner));
    }
    eprintln!("obs: a struct as a list in the address, by what the attempt lists: {outcome:?}");
    assert!(
        matches!(
            outcome.as_slice(),
            [("filters", 200, Some(owner)), ("", 403, _)] if owner == "ann"
        ) || matches!(
            outcome.as_slice(),
            [("filters", 403, _), ("", 200, Some(owner))] if owner.is_empty()
        ),
        "{outcome:?}"
    );

    let cases: &[(&[(&str, &str)], &str)] = &[
        // Incomplete, it fits nothing.
        (&[("filters[]", "ann")], ""),
        (&[("filters[owner][deeper]", "1")], ""),
        // A key with a dot in it is a key.
        (&[("labels[a.b]", "x")], "labels.a.b"),
        // The same name twice: the last value, listed once.
        (&[("status", "a"), ("status", "b")], "status"),
        // An empty value is a value.
        (&[("filters[owner]", "")], "filters.owner"),
    ];
    for (query, expects) in cases {
        let mut pending = Livewire::test::<F4Heard>(&app).with("expects", expects);
        for (name, value) in *query {
            pending = pending.with_query(name, value);
        }
        let heard = pending.await;
        let answered = status(heard.response().unwrap());
        eprintln!("obs: {query:?} expecting {expects:?}: {answered}");
        assert_eq!(answered, 200, "{query:?} should list {expects:?}");
    }

    // A rule on a field of the struct holds for the struct that comes as a list.
    let gate = Livewire::test::<F4Gate>(&app)
        .with_query("filters[0]", "ann")
        .with_query("filters[1]", "new")
        .with_query("filters[2][from]", "1")
        .with_query("filters[2][to]", "2")
        .await;
    let answered = status(gate.response().unwrap());
    eprintln!(
        "obs: a rule on `filters.owner`, and the struct as a list in the address: {answered}"
    );
    // Refused, or mounted with the owner that the server set.
    if answered == 200 {
        gate.assert_set("filters.owner", "");
    } else {
        gate.assert_forbidden();
    }

    // The rule on `status`, for a name that the address spells with an escape, twice, with
    // brackets that hold nothing, and for a page of its own.
    for (query, expected) in [
        ("status=approved", 403),
        ("%73tatus=approved", 403),
        ("%73%74%61%74%75%73=approved", 403),
        ("status=a&status=approved", 403),
        ("note=x&filters%5Bowner%5D=ann", 403),
        ("filters[tag]=new&note=x", 200),
        ("status[]=approved", 200),
        ("status", 403),
        ("Status=approved&STATUS=approved&status%00=approved", 200),
    ] {
        let page = app.get(format!("/b4/gate?{query}")).await;
        eprintln!("obs: GET /b4/gate?{query}: {}", status(&page));
        assert_eq!(status(&page), expected, "{query}");
        if expected == 200 {
            let data = serde_json::from_str::<Value>(&snapshot_attribute(&page.text())).unwrap();
            assert_eq!(data["data"]["status"], "", "{query}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// `Paginators::page`: a paginator that the component's code adds takes its page from the
// address only while the component mounts, before `authorize` runs, which then sees it.
//
// Changed after the review: this was `obs_a_paginator_that_code_adds_takes_its_page_from_the_
// address`, which printed what happened, with a hook that let nobody leave the first page. The
// page is now read from the address only until `authorize` runs, so the test asserts that, and
// the hook lets nobody past page 5: a page that `mount` reads from the address can then be
// seen, or refused.

#[derive(Debug, Default, Component)]
pub struct B4Late {
    pub paginators: Paginators,
    pub shown: u64,
    pub early: bool,
}

#[component(name = "b4.late")]
impl B4Late {
    fn mount(&mut self) {
        if self.early {
            self.paginators.page("comments");
        }
    }

    /// Nobody goes past page 5 of the comments: by what the attempt lists, and by the page
    /// itself, as the documentation of `Paginators::page` suggests.
    fn authorize(&self, attempt: &Attempt) -> bool {
        !attempt.updates_property("paginators") && self.paginators.current("comments") <= 5
    }

    fn rendering(&mut self) {
        self.shown = self.paginators.page("comments");
    }

    #[action]
    fn noop(&mut self) {}

    /// The page of a paginator that an action asks for, after `authorize`.
    #[action]
    fn ask(&mut self, name: String) -> u64 {
        self.paginators.page(&name)
    }
}

/// The page that the HTML of `late` shows.
fn shown(late: &TestResponse) -> String {
    late.text()
        .split("comments page ")
        .nth(1)
        .and_then(|rest| rest.split('<').next())
        .unwrap_or("nothing")
        .to_owned()
}

#[laravel::test(app = create)]
async fn rb_a_paginator_that_code_adds_reads_the_address_only_while_the_component_mounts(
    app: Application,
) {
    // `page("comments")` is first asked while the component renders, after `authorize`: the
    // address isn't read, whatever it says, and the paginator starts on page 1.
    for query in ["comments=5", "comments=9"] {
        let late = app.get(format!("/b4/late?{query}")).await;
        eprintln!(
            "obs: GET /b4/late?{query}, `page` first asked in `rendering`: {}, shows page {}",
            status(&late),
            shown(&late)
        );
        late.assert_ok();
        assert_eq!(shown(&late), "1", "{query}");
        // The update that follows finds page 1 in the state, and goes through. A paginator
        // that its action asks for starts on page 1 too, whatever the page's address, which the
        // update brings as its `Referer`, says.
        let snapshot = snapshot_attribute(&late.text());
        let next = app
            .post("/livewire/update")
            .with_cookies_from(&late)
            .header(
                "referer",
                format!("http://localhost/b4/late?{query}&replies=4"),
            )
            .json(payload(
                &snapshot,
                json!({}),
                json!([{ "path": "", "method": "ask", "params": ["replies"] }]),
            ))
            .await;
        eprintln!("obs: the next update of that page: {}", status(&next));
        next.assert_ok();
        assert_eq!(
            next.json()["components"][0]["effects"]["returns"],
            json!([1])
        );
        let after: Value =
            serde_json::from_str(next.json()["components"][0]["snapshot"].as_str().unwrap())
                .unwrap();
        assert_eq!(
            after["data"]["paginators"][0],
            json!({ "comments": 1, "page": 1, "replies": 1 })
        );
    }

    // Asked in `mount`, the page comes from the address, and `authorize`, which runs next,
    // sees it: page 5 goes through, page 9 is refused.
    let early = Livewire::test::<B4Late>(&app)
        .with("early", true)
        .with_query("comments", "5")
        .await;
    eprintln!(
        "obs: `page` asked in `mount`, ?comments=5: {}",
        status(early.response().unwrap())
    );
    early.assert_ok().assert_set("shown", 5);
    let refused = Livewire::test::<B4Late>(&app)
        .with("early", true)
        .with_query("comments", "9")
        .await;
    eprintln!(
        "obs: `page` asked in `mount`, ?comments=9: {}",
        status(refused.response().unwrap())
    );
    refused.assert_forbidden();

    // Without `#[url]` the paginator a component starts with keeps its page.
    let plain = app.get("/b4/late?page=7").await;
    plain.assert_ok();
    let paginators = serde_json::from_str::<Value>(&snapshot_attribute(&plain.text())).unwrap()
        ["data"]["paginators"][0]
        .clone();
    eprintln!("obs: GET /b4/late?page=7 (no `#[url]`): paginators {paginators}");
    assert_eq!(paginators, json!({ "comments": 1, "page": 1 }));
}

// ---------------------------------------------------------------------------------------------
// `pagination` with a private `paginators`: it compiles, and the page turns pages that the
// next request has forgotten.

#[derive(Debug, Default, Component)]
pub struct B4Private {
    paginators: Paginators,
    pub shown: u64,
}

#[component(name = "b4.private", pagination)]
impl B4Private {
    fn rendering(&mut self) {
        self.shown = self.paginators.current("page");
    }

    #[action]
    fn noop(&mut self) {}
}

#[laravel::test(app = create)]
async fn obs_pagination_with_a_private_field(app: Application) {
    let mut private = Livewire::test::<B4Private>(&app).await;
    private.assert_ok();
    private.call("gotoPage", [3]).await;
    let turned = (
        status(private.response().unwrap()),
        private.get::<u64>("shown"),
    );
    private.call("noop", ()).await;
    let after = (
        status(private.response().unwrap()),
        private.get::<u64>("shown"),
    );
    private.call("gotoPage", (2, "evil")).await;
    eprintln!(
        "obs: a private `paginators` with `pagination`: gotoPage(3) {turned:?}, the next request {after:?}, gotoPage(2, \"evil\") {}",
        status(private.response().unwrap())
    );
}

// ---------------------------------------------------------------------------------------------
// A key of a map with numbers for keys, as the crate's own reader reads it (the unit test
// `a_numbered_key_of_a_map_is_spelled_one_way` asks serde_json, which properties don't use).

#[derive(Debug, Default, Component)]
pub struct B4Scores {
    #[url]
    pub scores: BTreeMap<u32, String>,
}

#[component(name = "b4.scores")]
impl B4Scores {
    /// Nobody changes the score of entry 2.
    fn authorize(&self, attempt: &Attempt) -> bool {
        !attempt.updates_property("scores.2")
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

#[laravel::test(app = create)]
async fn rb_a_numbered_key_of_a_map_has_one_spelling(app: Application) {
    let scores = json!({ "1": "one", "2": "two", "3": "three" });
    let mut slipped = Vec::new();
    // By update: the key as it is written is refused, and so must its other spellings be.
    for path in [
        "scores.2",
        "scores.02",
        "scores.+2",
        "scores. 2",
        "scores.2 ",
        "scores.002",
    ] {
        let mut map = Livewire::test::<B4Scores>(&app)
            .with("scores", scores.clone())
            .await;
        map.assert_ok();
        map.set(path, "changed").await;
        let answered = status(map.response().unwrap());
        let now = map.get::<Value>("scores");
        eprintln!("obs: update of `{path}`: {answered}, scores now {now:?}");
        if answered == 200 && now.as_ref().is_some_and(|now| now["2"] != "two") {
            slipped.push(path.to_owned());
        }
    }
    // By the address, while the component mounts.
    for name in ["scores[2]", "scores[02]", "scores[+2]", "scores[%202]"] {
        let page = app
            .get(format!("/b4/scores?scores[1]=one&{name}=changed"))
            .await;
        let now = (status(&page) == 200).then(|| {
            serde_json::from_str::<Value>(&snapshot_attribute(&page.text())).unwrap()["data"]["scores"]
                .clone()
        });
        eprintln!(
            "obs: GET ?{name}=changed: {}, scores {now:?}",
            status(&page)
        );
        if now.as_ref().is_some_and(|now| now[0]["2"] == "changed") {
            slipped.push(format!("?{name}"));
        }
    }
    assert!(
        slipped.is_empty(),
        "the hook refuses every change of entry 2, and these changed it: {slipped:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// What a persistent middleware sees of the request when it runs again for an update: the
// page's method and path, as `persistent_middleware` says, or the update endpoint's.

/// What the middleware below saw, one entry for each time it ran.
static SEEN_BY_MIDDLEWARE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn saw(entry: String) {
    SEEN_BY_MIDDLEWARE.lock().unwrap().push(entry);
}

/// The admin-panel author's case: a page that only exists under `/admin`.
#[derive(Debug, Clone, Copy)]
pub struct OnlyUnderAdmin;

impl laravel::http::Middleware for OnlyUnderAdmin {
    async fn handle(
        &self,
        request: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        if !request.path().starts_with("/admin") {
            return Err(laravel::abort(404));
        }
        Ok(next.run(request).await)
    }
}

/// The common shape: the admin area is for admins, everything else passes.
#[derive(Debug, Clone, Copy)]
pub struct AdminArea;

impl laravel::http::Middleware for AdminArea {
    async fn handle(
        &self,
        request: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        if request.path().starts_with("/admin") && request.header("x-role") != Some("admin") {
            return Err(laravel::abort(403));
        }
        Ok(next.run(request).await)
    }
}

/// A tenant named by the path, `/t/{tenant}/..`, as tenancy middleware identifies it; a path
/// outside that is the central application's.
#[derive(Debug, Clone, Copy)]
pub struct TenantByPath;

impl laravel::http::Middleware for TenantByPath {
    async fn handle(
        &self,
        request: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        let tenant = request
            .path()
            .strip_prefix("/t/")
            .and_then(|rest| rest.split('/').next())
            .unwrap_or("central")
            .to_owned();
        saw(format!("tenant={tenant}"));
        Ok(next.run(request).await)
    }
}

/// Writes down everything about the request's address and route that a middleware can read.
#[derive(Debug, Clone, Copy)]
pub struct Recorder;

impl laravel::http::Middleware for Recorder {
    async fn handle(
        &self,
        request: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        let matched = request
            .extension::<laravel::axum::extract::MatchedPath>()
            .map(|matched| matched.as_str().to_owned());
        saw(format!(
            "method={} path={} uri={} url={} full_url={} resembles(b4/seen/*)={} query={:?} \
             route={:?} route(tenant)={:?} route_is(update)={} matched_path={matched:?} \
             signed={} referer={:?}",
            request.method(),
            request.path(),
            request.uri(),
            request.url(),
            request.full_url(),
            request.resembles("b4/seen/*"),
            request.uri().query(),
            request.current_route().map(|route| route.uri().to_owned()),
            request.route("tenant"),
            request.route_is(laravel_livewire::update),
            request.has_valid_signature(),
            request.header("referer"),
        ));
        Ok(next.run(request).await)
    }
}

#[derive(Debug, Default, Component)]
pub struct B4Panel {
    pub runs: u32,
}

#[component(name = "b4.panel")]
impl B4Panel {
    #[action]
    fn run(&mut self) {
        self.runs += 1;
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

fn middleware_app() -> Application {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env(
            "APP_KEY",
            "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=",
        )
        .with_providers(|providers| {
            providers.add(
                LivewireServiceProvider::new()
                    .persistent_middleware(OnlyUnderAdmin)
                    .persistent_middleware(AdminArea)
                    .persistent_middleware(TenantByPath)
                    .persistent_middleware(Recorder),
            );
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route
                    .get("/admin/counter", laravel_livewire::page::<B4Panel>)
                    .middleware(OnlyUnderAdmin);
                route
                    .get("/admin/area", laravel_livewire::page::<B4Panel>)
                    .middleware(AdminArea);
                route
                    .get("/t/{tenant}/panel", laravel_livewire::page::<B4Panel>)
                    .middleware(TenantByPath);
                route
                    .get("/b4/seen/{tenant}", laravel_livewire::page::<B4Panel>)
                    .middleware(Recorder);
            });
        })
        .create()
}

/// Opens `path` with the header `x-role: role`, then sends an update of its component with
/// the header `x-role: then`, and returns both statuses.
async fn page_then_update(app: &Application, path: &str, role: &str, then: &str) -> (u16, u16) {
    let page = app.get(path).header("x-role", role).await;
    if status(&page) != 200 {
        return (status(&page), 0);
    }
    let snapshot = snapshot_attribute(&page.text());
    let update = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .header("x-role", then)
        .header("referer", format!("http://localhost{path}?from=the-page"))
        .json(payload(
            &snapshot,
            json!({}),
            json!([{ "path": "", "method": "run", "params": [] }]),
        ))
        .await;
    (status(&page), status(&update))
}

#[laravel::test(app = middleware_app)]
async fn rb_a_persistent_middleware_sees_the_pages_path_on_an_update(app: Application) {
    SEEN_BY_MIDDLEWARE.lock().unwrap().clear();
    let mut wrong = Vec::new();

    // A page that exists only under `/admin`: its updates pass as the page did.
    let only = page_then_update(&app, "/admin/counter", "admin", "admin").await;
    eprintln!("obs: /admin/counter, page then update: {only:?}");
    if only != (200, 200) {
        wrong.push(format!(
            "/admin/counter answered {only:?}, expected (200, 200)"
        ));
    }

    // The admin area: an admin opens the page, and the role is gone by the update.
    let area = page_then_update(&app, "/admin/area", "admin", "none").await;
    eprintln!("obs: /admin/area as an admin, then an update without the role: {area:?}");
    if area != (200, 403) {
        wrong.push(format!(
            "/admin/area answered {area:?}, expected (200, 403)"
        ));
    }

    // The tenant that the path names, for the page and for its update.
    SEEN_BY_MIDDLEWARE.lock().unwrap().clear();
    let tenant = page_then_update(&app, "/t/acme/panel", "admin", "admin").await;
    let tenants = SEEN_BY_MIDDLEWARE.lock().unwrap().clone();
    eprintln!("obs: /t/acme/panel, page then update: {tenant:?}, the middleware saw {tenants:?}");
    if tenants != ["tenant=acme", "tenant=acme"] {
        wrong.push(format!("the tenant middleware saw {tenants:?}"));
    }

    // Everything a middleware reads about the address and the route.
    SEEN_BY_MIDDLEWARE.lock().unwrap().clear();
    let seen = page_then_update(&app, "/b4/seen/acme?x=1", "admin", "admin").await;
    let entries = SEEN_BY_MIDDLEWARE.lock().unwrap().clone();
    eprintln!("obs: /b4/seen/acme?x=1, page then update: {seen:?}");
    for (when, entry) in ["page:  ", "update:"].iter().zip(&entries) {
        eprintln!("obs: {when} {entry}");
    }
    let update = entries.get(1).cloned().unwrap_or_default();
    for expected in [
        "method=GET",
        "path=/b4/seen/acme ",
        "url=http://localhost/b4/seen/acme ",
        "resembles(b4/seen/*)=true",
        "matched_path=None",
    ] {
        if !update.contains(expected) {
            wrong.push(format!(
                "the update's middleware saw no `{expected}`: {update}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
