//! Security review, round 4: laravel-livewire 0.2.0 at 2160555. Each `r4_*` test asserts what a
//! safe implementation does, so a failing one is a finding; `ok_*` tests are checks that came
//! out sound, and `obs_*` tests print what happens without judging it.
//!
//! Run in a worktree at 2160555 with the views of `views-r4/` copied to
//! `tests/app/resources/views/livewire/r4/`, `r4-layout.html` copied to
//! `tests/app/resources/views/`, and `mod round4;` added to `tests/integration/main.rs`:
//! `cargo test -p laravel-livewire --test integration round4:: -- --nocapture --test-threads=1`.

#![allow(
    dead_code,
    missing_docs,
    clippy::unused_self,
    clippy::needless_pass_by_value,
    clippy::unused_async,
    clippy::wrong_self_convention
)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::{Middleware, Next, Request, Response};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Download, Livewire, LivewireServiceProvider, ModelKey, Page, Paginators};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::review::Note;
use crate::{payload, snapshot_attribute};

fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "sqlite://{}/livewire-round4-{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

fn base() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(crate::round2::migrations())
        .with_env(
            "APP_KEY",
            "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=",
        )
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
}

fn routes(builder: ApplicationBuilder) -> ApplicationBuilder {
    builder
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get(
                    "/r4/exporter",
                    laravel_livewire::page::<crate::phase2::Exporter>,
                );
                route.get("/r4/url", laravel_livewire::page::<R4Url>);
                route.get("/r4/listing/{resource}", listing_page);
                route.get("/r4/slotted", slotted_page);
                route.get("/r4/gate", laravel_livewire::page::<R4Gate>);
                route.get("/r4/unplaced", unplaced_page);
                route.get("/r4/shelf", laravel_livewire::page::<R4Shelf>);
            });
        })
        .refresh_database()
}

fn configure() -> ApplicationBuilder {
    routes(base().with_providers(|providers| {
        providers.add(LivewireServiceProvider::new());
    }))
}

fn round4_app() -> Application {
    configure().create()
}

fn small_downloads() -> Application {
    configure()
        .with_env("LIVEWIRE_MAX_DOWNLOAD_KILOBYTES", "2")
        .create()
}

fn few_mounts() -> Application {
    configure().with_env("LIVEWIRE_MAX_MOUNTS", "20").create()
}

fn frugal_app() -> Application {
    configure()
        .with_env("LIVEWIRE_MAX_MODEL_LOOKUPS", "5")
        .create()
}

fn status(response: &TestResponse) -> u16 {
    response.status().as_u16()
}

fn call(method: &str, params: Value) -> Value {
    json!({ "path": "", "method": method, "params": params })
}

fn data_of(page: &TestResponse) -> Value {
    serde_json::from_str::<Value>(&snapshot_attribute(&page.text())).unwrap()["data"].clone()
}

/// One component of an update request.
fn component(snapshot: &str, updates: Value, calls: Value) -> Value {
    json!({ "snapshot": snapshot, "updates": updates, "calls": calls })
}

async fn post(app: &Application, cookies: &TestResponse, components: Vec<Value>) -> TestResponse {
    app.post("/livewire/update")
        .with_cookies_from(cookies)
        .json(json!({ "_token": "", "components": components }))
        .await
}

// ---------------------------------------------------------------------------------------------
// Downloads: LIVEWIRE_MAX_DOWNLOAD_KILOBYTES limits one component's file. A request carries up
// to LIVEWIRE_MAX_COMPONENTS components, and each may answer with a file of that size.

#[laravel::test(app = small_downloads)]
async fn r4_downloads_of_one_request_share_no_limit(app: Application) {
    let mut cookies = app.get("/r4/exporter").await;
    cookies.assert_ok();
    let mut components = Vec::new();
    for _ in 0..5 {
        let page = app.get("/r4/exporter").with_cookies_from(&cookies).await;
        page.assert_ok();
        components.push(component(
            &snapshot_attribute(&page.text()),
            json!({}),
            json!([call("export_big", json!([2]))]),
        ));
        cookies = page;
    }
    let response = post(&app, &cookies, components).await;
    let files = response.json()["components"]
        .as_array()
        .map_or(0, |components| {
            components
                .iter()
                .filter(|component| component["effects"]["download"].is_object())
                .count()
        });
    eprintln!(
        "downloads: limit 2 KiB a file; one request answered {} with {files} files, {} bytes",
        response.status(),
        response.text().len()
    );
    assert!(
        status(&response) != 200 || files <= 1,
        "one request brought back {files} files of 2 KiB each under a limit of 2 KiB: the limit \
         is each component's, so a request's answer holds up to LIVEWIRE_MAX_COMPONENTS times it"
    );
}

#[laravel::test(app = round4_app)]
async fn obs_what_a_request_of_many_downloads_costs(app: Application) {
    let mut cookies = app.get("/r4/exporter").await;
    let mut components = Vec::new();
    for _ in 0..6 {
        let page = app.get("/r4/exporter").with_cookies_from(&cookies).await;
        components.push(component(
            &snapshot_attribute(&page.text()),
            json!({}),
            json!([call("export_big", json!([10 * 1024]))]),
        ));
        cookies = page;
    }
    let sent = json!({ "components": components }).to_string().len();
    let started = Instant::now();
    let response = post(&app, &cookies, components).await;
    eprintln!(
        "obs: 6 components x one 10 MiB download: request {sent} bytes, answer {} with {} bytes in {:?}",
        response.status(),
        response.text().len(),
        started.elapsed()
    );
}

// ---------------------------------------------------------------------------------------------
// Persistent middleware: "the same type twice is the same middleware twice" is decided by the
// type's name. Two types of one function share a name, as two closures do.

static TWIN_RUNS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

fn twin_app() -> Application {
    let editors = {
        #[derive(Debug, Clone, Copy)]
        struct Check;
        impl Middleware for Check {
            async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
                TWIN_RUNS.lock().unwrap().push("editors");
                if !matches!(request.header("x-role"), Some("admin" | "editor")) {
                    return Err(laravel::abort(403));
                }
                Ok(next.run(request).await)
            }
        }
        Check
    };
    let admins = {
        #[derive(Debug, Clone, Copy)]
        struct Check;
        impl Middleware for Check {
            async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
                TWIN_RUNS.lock().unwrap().push("admins");
                if request.header("x-role") != Some("admin") {
                    return Err(laravel::abort(403));
                }
                Ok(next.run(request).await)
            }
        }
        Check
    };
    eprintln!(
        "twins: `{}` and `{}`, {} and {} bytes",
        std::any::type_name_of_val(&editors),
        std::any::type_name_of_val(&admins),
        std::mem::size_of_val(&editors),
        std::mem::size_of_val(&admins)
    );
    base()
        .with_providers(move |providers| {
            providers.add(
                LivewireServiceProvider::new()
                    .persistent_middleware(editors)
                    .persistent_middleware(admins),
            );
        })
        .with_routing(move |routing, _| {
            routing.web(move |route| {
                route
                    .get(
                        "/r4/twin-admins",
                        laravel_livewire::page::<crate::phase2::Exporter>,
                    )
                    .middleware(admins);
                route
                    .get(
                        "/r4/twin-editors",
                        laravel_livewire::page::<crate::phase2::Exporter>,
                    )
                    .middleware(editors);
            });
        })
        .refresh_database()
        .create()
}

#[laravel::test(app = twin_app)]
async fn r4_two_middleware_types_of_one_name_are_told_apart(app: Application) {
    let page = app.get("/r4/twin-admins").header("x-role", "admin").await;
    page.assert_ok();
    app.get("/r4/twin-admins")
        .header("x-role", "editor")
        .await
        .assert_status(403);
    // The admin was made an editor. The page's route has the admins' check, and both checks
    // were made persistent: an update must pass the admins' again.
    TWIN_RUNS.lock().unwrap().clear();
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .header("x-role", "editor")
        .json(payload(
            &snapshot_attribute(&page.text()),
            json!({}),
            json!([call("export", json!([]))]),
        ))
        .await;
    let ran = TWIN_RUNS.lock().unwrap().clone();
    eprintln!(
        "twins: an editor's update of the admins' page answered {} after running {ran:?}",
        response.status()
    );
    assert!(
        status(&response) == 403 && ran.contains(&"admins"),
        "an editor updated the admins' page: status {}, checks run {ran:?}. Two middleware types \
         with one type name were taken for one, and the first one registered ran for both routes",
        response.status()
    );
}

// ---------------------------------------------------------------------------------------------
// Names for the browser: what each name reaches, and what `Attempt` answers, where one
// property's name for the browser is another's field in Rust.
//
// Changed after the review: B's field was `data`, A's name for the browser. Two names that
// cross like that no longer compile (the `compile_fail` examples in src/component.rs show it),
// so B's field is `old_data` here. Every request and every expected status is as it was.

static CROSSED: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[derive(Debug, Default, Component)]
pub struct R4Crossed {
    /// A: `data` to the browser.
    #[livewire(name = "data")]
    #[locked]
    pub form_data: String,
    /// B: `oldData` to the browser.
    #[livewire(name = "oldData")]
    pub old_data: String,
    #[livewire(name = "isAdmin")]
    #[locked]
    pub is_admin: bool,
    pub plain: String,
}

#[component(name = "r4.crossed", rename_all = "camelCase")]
impl R4Crossed {
    fn authorize(&self, attempt: &Attempt) -> bool {
        if !attempt.is_mounting() {
            let updates: Vec<String> = [
                "data",
                "form_data",
                "oldData",
                "isAdmin",
                "is_admin",
                "plain",
            ]
            .into_iter()
            .filter(|name| attempt.updates_property(name))
            .map(str::to_owned)
            .collect();
            let calls: Vec<String> = ["saveDraft", "save_draft", "publish", "save_now", "picked"]
                .into_iter()
                .filter(|name| attempt.calls_action(name))
                .map(str::to_owned)
                .collect();
            CROSSED.lock().unwrap().push(format!(
                "sent {:?} {:?}: updates_property {updates:?}, calls_action {calls:?}",
                attempt.updates(),
                attempt.calls()
            ));
        }
        true
    }

    #[action]
    fn save_draft(&mut self) -> &'static str {
        "draft"
    }

    #[action(name = "publish")]
    fn save_now(&mut self) -> &'static str {
        "published"
    }

    #[on("picked")]
    fn picked(&mut self, record_key: String) {
        self.plain = record_key;
    }
}

#[laravel::test(app = round4_app)]
async fn ok_only_the_browsers_names_reach_a_component_and_locks_hold(app: Application) {
    let crossed = Livewire::test::<R4Crossed>(&app).await;
    crossed.assert_ok();
    let snapshot = crossed.snapshot().unwrap().to_owned();
    CROSSED.lock().unwrap().clear();
    let mut wrong = Vec::new();
    for (updates, calls, expected) in [
        // B by its name for the browser; A's is locked; Rust's names are nobody's.
        (json!({ "oldData": "x" }), json!([]), 200),
        (json!({ "data": "x" }), json!([]), 419),
        (json!({ "form_data": "x" }), json!([]), 404),
        (json!({ "formData": "x" }), json!([]), 404),
        (json!({ "isAdmin": true }), json!([]), 419),
        (json!({ "is_admin": true }), json!([]), 404),
        (json!({ "plain": "x" }), json!([]), 200),
        (json!({}), json!([call("saveDraft", json!([]))]), 200),
        (json!({}), json!([call("save_draft", json!([]))]), 404),
        (json!({}), json!([call("publish", json!([]))]), 200),
        (json!({}), json!([call("save_now", json!([]))]), 404),
        (json!({}), json!([call("saveNow", json!([]))]), 404),
        (json!({}), json!([call("picked", json!(["x"]))]), 404),
        (json!({}), json!([call("authorize", json!([]))]), 404),
        (json!({}), json!([call("$refresh", json!([]))]), 404),
        (
            json!({}),
            json!([call("$set", json!(["isAdmin", true]))]),
            404,
        ),
        (json!({}), json!([call("__lazyLoad", json!([]))]), 404),
        (
            json!({}),
            json!([call("__dispatch", json!(["picked", { "recordKey": "k" }]))]),
            200,
        ),
        (
            json!({}),
            json!([call("__dispatch", json!(["picked", { "record_key": "k" }]))]),
            400,
        ),
    ] {
        let response = app
            .post("/livewire/update")
            .with_cookies_from(crossed.response().unwrap())
            .json(payload(&snapshot, updates.clone(), calls.clone()))
            .await;
        if status(&response) != expected {
            wrong.push(format!(
                "{updates} {calls} answered {}, expected {expected}",
                status(&response)
            ));
        }
    }
    for line in CROSSED.lock().unwrap().iter() {
        eprintln!("attempt: {line}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    // What the server names, it may name either way.
    let named = Livewire::test::<R4Crossed>(&app)
        .with("data", "to A")
        .with("oldData", "to B")
        .with("is_admin", true)
        .await;
    named
        .assert_ok()
        .assert_set("data", "to A")
        .assert_set("oldData", "to B")
        .assert_set("isAdmin", true);
}

// ---------------------------------------------------------------------------------------------
// Rules that name another field, on a component whose names for the browser aren't Rust's.

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct R4Signup {
    #[validate(required)]
    pub account_type: String,
    #[validate(required_if(account_type, "business"))]
    pub company_name: String,
    #[validate(different(account_type))]
    pub nick_name: String,
    #[validate(confirmed)]
    pub password: String,
    pub password_confirmation: String,
}

#[component(name = "r4.signup", rename_all = "camelCase")]
impl R4Signup {
    #[action]
    async fn save(&mut self) -> laravel::Result<&'static str> {
        self.validate().await?;
        Ok("saved")
    }
}

#[laravel::test(app = round4_app)]
async fn r4_rules_that_name_another_field_hold_under_other_names(app: Application) {
    let mut signup = Livewire::test::<R4Signup>(&app).await;
    signup.assert_ok();
    // A business needs a company name, and a nickname can't be the account's type.
    signup.set("accountType", "business").await.assert_ok();
    signup.set("nickName", "business").await.assert_ok();
    signup.set("password", "secret-1").await.assert_ok();
    signup
        .set("passwordConfirmation", "another")
        .await
        .assert_ok();
    signup.call("save", ()).await.assert_ok();
    let refused = format!("{:?}", signup.errors());
    let saved = signup.effects()["returns"][0].clone();
    eprintln!("rules: with everything wrong, save returned {saved} and the errors are {refused}");
    signup.set("companyName", "Acme").await.assert_ok();
    signup.set("nickName", "ace").await.assert_ok();
    signup
        .set("passwordConfirmation", "secret-1")
        .await
        .assert_ok();
    signup.call("save", ()).await.assert_ok();
    let accepted = format!("{:?}", signup.errors());
    let saved_right = signup.effects()["returns"][0].clone();
    eprintln!(
        "rules: with everything right, save returned {saved_right} and the errors are {accepted}"
    );
    assert!(
        refused.contains("companyName")
            && refused.contains("nickName")
            && refused.contains("password"),
        "a rule that names another field let a wrong value through: {refused}"
    );
    assert!(
        saved_right == json!("saved"),
        "`confirmed` refuses a password that its confirmation repeats: the rule looks for \
         `password_confirmation`, and the browser's name for it is `passwordConfirmation`: {accepted}"
    );
}

// ---------------------------------------------------------------------------------------------
// `#[url]`: at and past the limits, positions around a kept model, and a locked property.

#[derive(Debug, Clone, Serialize, Deserialize, Wireable)]
#[serde(tag = "role")]
pub enum R4Party {
    Buyer { user: ModelKey<Note> },
    Seller { user: ModelKey<Note> },
}

#[derive(Debug, Component)]
pub struct R4Url {
    #[url]
    pub search: String,
    #[url]
    pub tags: Vec<String>,
    #[url]
    pub free: Value,
    #[url(as = "tenant")]
    #[locked]
    pub tenant_id: i64,
    #[url]
    pub pair: (Option<ModelKey<Note>>, Option<ModelKey<Note>>),
    #[url]
    pub fixed: [Option<ModelKey<Note>>; 2],
    #[url]
    pub slots: Vec<Option<ModelKey<Note>>>,
    #[url]
    pub party: R4Party,
    #[url]
    #[locked]
    pub paginators: Paginators,
    pub plain: String,
}

fn kept() -> ModelKey<Note> {
    serde_json::from_value(json!({ "\u{0}livewire:model": "note", "key": "7" })).unwrap()
}

impl Default for R4Url {
    fn default() -> Self {
        Self {
            search: String::new(),
            tags: Vec::new(),
            free: Value::Null,
            tenant_id: 1,
            pair: (None, Some(kept())),
            fixed: [None, Some(kept())],
            slots: vec![None, Some(kept())],
            party: R4Party::Buyer { user: kept() },
            paginators: Paginators::new(),
            plain: String::new(),
        }
    }
}

#[component(name = "r4.url", pagination)]
impl R4Url {
    #[action]
    fn noop(&mut self) {}
}

#[laravel::test(app = round4_app)]
async fn ok_a_query_string_at_and_past_its_limits(app: Application) {
    let read = async |query: String| data_of(&app.get(format!("/r4/url?{query}")).await);
    let untouched = read(String::new()).await;
    let mut wrong = Vec::new();
    let mut check = |what: &str, got: &Value, expected: Value| {
        if *got != expected {
            wrong.push(format!("{what}: {got}, expected {expected}"));
        }
    };

    // 8 KiB are read, and not a byte more.
    let pad = |length: usize| {
        format!(
            "search=in&pad={}",
            "x".repeat(length - "search=in&pad=".len())
        )
    };
    check("8192 bytes", &read(pad(8192)).await["search"], json!("in"));
    check("8193 bytes", &read(pad(8193)).await["search"], json!(""));
    // 256 pairs are read: the 256th is, the 257th isn't.
    let pairs = |before: usize| {
        let mut query: String = (0..before).map(|index| format!("k{index}=1&")).collect();
        query.push_str("search=in");
        query
    };
    check("256th pair", &read(pairs(255)).await["search"], json!("in"));
    check("257th pair", &read(pairs(256)).await["search"], json!(""));
    // 8 brackets are read, 9 aren't.
    let deep = |levels: usize| format!("free{}=1", "[a]".repeat(levels));
    check(
        "8 brackets",
        &Value::Bool(read(deep(8)).await["free"] != untouched["free"]),
        json!(true),
    );
    check(
        "9 brackets",
        &read(deep(9)).await["free"],
        untouched["free"].clone(),
    );

    // The last of a name wins, names are decoded, a NUL is text, what isn't UTF-8 is left out.
    check(
        "twice",
        &read("search=a&search=b".to_owned()).await["search"],
        json!("b"),
    );
    check(
        "encoded name",
        &read("%73earch=enc".to_owned()).await["search"],
        json!("enc"),
    );
    check(
        "nul",
        &read("search=a%00b".to_owned()).await["search"],
        json!("a\u{0}b"),
    );
    let data = read("search=%ff&tags[]=ok".to_owned()).await;
    check("not utf-8", &data["search"], json!(""));
    check("beside not utf-8", &data["tags"][0], json!(["ok"]));
    // A list of twelve arrives whole and in order; an index far away makes no list.
    let twelve: String = (0..12).map(|index| format!("tags[]=t{index}&")).collect();
    let tags = read(twelve).await["tags"][0].clone();
    check(
        "twelve",
        &tags,
        json!((0..12).map(|index| format!("t{index}")).collect::<Vec<_>>()),
    );
    check(
        "sparse",
        &read("tags[999999999]=x".to_owned()).await["tags"],
        untouched["tags"].clone(),
    );
    check(
        "numbered",
        &read("tags[0]=a&tags[1]=b".to_owned()).await["tags"][0],
        json!(["a", "b"]),
    );
    check(
        "unordered",
        &read("tags[1]=a&tags[0]=b".to_owned()).await["tags"],
        untouched["tags"].clone(),
    );

    // Kept models in the places of a tuple, an array and a list stay where they are...
    for query in [
        "pair[0]=x",
        "pair[]=x",
        "pair[0][key]=9",
        "pair[1][key]=9",
        "pair[1]=",
        "pair=",
        "pair[2]=",
        "fixed[0]=x",
        "fixed[]=",
        "fixed[1][key]=9",
        "slots[]=",
        "slots[0]=",
        "slots[1]=",
        "slots[1][key]=9",
        "slots=",
        "party[user][key]=9",
        "party[user]=",
        "party=",
    ] {
        let data = read(query.to_owned()).await;
        for property in ["pair", "fixed", "slots", "party"] {
            check(query, &data[property], untouched[property].clone());
        }
    }
    // ...a locked paginators takes its page from the address, and only a page.
    check(
        "page",
        &read("page=3".to_owned()).await["paginators"][0],
        json!({ "page": 3 }),
    );
    for query in [
        "page=0",
        "page=x",
        "page[a]=1",
        "paginators[page]=5",
        "paginators[evil]=2",
        "evil=2",
        "page=__rm__",
    ] {
        check(
            query,
            &read(query.to_owned()).await["paginators"],
            untouched["paginators"].clone(),
        );
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    // The worst that 8 KiB can ask for.
    let worst: String = (0..256)
        .map(|index| format!("free[a{index}][b][c][d][e][f][g][h]=&"))
        .collect();
    let started = Instant::now();
    app.get(format!("/r4/url?{}", &worst[..worst.len().min(8192)]))
        .await
        .assert_ok();
    let with = started.elapsed();
    let started = Instant::now();
    app.get("/r4/url").await.assert_ok();
    eprintln!(
        "url: a page with the deepest 8 KiB query string took {with:?}, without one {:?}",
        started.elapsed()
    );
}

#[laravel::test(app = round4_app)]
async fn obs_the_tag_beside_a_kept_model_in_a_url_property(app: Application) {
    let untouched = data_of(&app.get("/r4/url").await)["party"].clone();
    let changed = data_of(&app.get("/r4/url?party[role]=Seller").await)["party"].clone();
    eprintln!("obs: party without a query string {untouched}; with ?party[role]=Seller {changed}");
}

#[laravel::test(app = round4_app)]
async fn ok_a_locked_url_property_is_the_addresss_once(app: Application) {
    let page = app.get("/r4/url?tenant=5&page=4").await;
    page.assert_ok();
    let data = data_of(&page);
    assert_eq!(data["tenant_id"], 5);
    assert_eq!(data["paginators"][0], json!({ "page": 4 }));
    let snapshot = snapshot_attribute(&page.text());
    // An update can't change either, under any name, whatever its `Referer` says...
    for updates in [
        json!({ "tenant_id": 9 }),
        json!({ "paginators.page": 9 }),
        json!({ "paginators": { "page": 9 } }),
    ] {
        let response = app
            .post("/livewire/update")
            .with_cookies_from(&page)
            .header("referer", "http://localhost/r4/url?tenant=9&page=9")
            .json(payload(&snapshot, updates.clone(), json!([])))
            .await;
        assert_eq!(status(&response), 419, "{updates}");
    }
    for name in ["tenant", "tenantId"] {
        let response = app
            .post("/livewire/update")
            .with_cookies_from(&page)
            .json(payload(&snapshot, json!({ name: 9 }), json!([])))
            .await;
        assert_eq!(status(&response), 404, "{name}");
    }
    // ...and a later request keeps what the first one read, with another address behind it.
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .header(
            "referer",
            "http://localhost/r4/url?tenant=9&page=9&search=later",
        )
        .json(payload(
            &snapshot,
            json!({}),
            json!([call("noop", json!([]))]),
        ))
        .await;
    response.assert_ok();
    let after: Value = serde_json::from_str(
        response.json()["components"][0]["snapshot"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(after["data"]["tenant_id"], 5);
    assert_eq!(after["data"]["search"], "");
    assert_eq!(after["data"]["paginators"][0], json!({ "page": 4 }));
    // The pages still turn, through the actions.
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .json(payload(
            &snapshot,
            json!({}),
            json!([call("gotoPage", json!([2]))]),
        ))
        .await;
    response.assert_ok();
}

// ---------------------------------------------------------------------------------------------
// A page's handler gives `mount` a parameter, and `mount` puts it in a `#[url]` property.

#[derive(Debug, Default, Component)]
pub struct R4Listing {
    #[url]
    #[locked]
    pub resource: String,
    #[url]
    pub scope: String,
}

#[component(name = "r4.listing")]
impl R4Listing {
    fn mount(&mut self, kind: String) {
        self.resource = kind;
    }
}

async fn listing_page(request: Request) -> laravel::Result<Response> {
    Page::<R4Listing>::new()
        .param("kind", "posts")
        .render(request)
        .await
}

#[laravel::test(app = round4_app)]
async fn ok_what_mount_sets_from_a_handlers_parameter_is_the_handlers(app: Application) {
    let page = app
        .get("/r4/listing/users?resource=evil&kind=evil&scope=mine")
        .await;
    page.assert_ok().assert_see("listing posts|mine");
}

// ---------------------------------------------------------------------------------------------
// Children that Rust places: the limits count them, their parameters are bound, and `child()`
// refuses where there is nothing to place a child in.

#[derive(Debug, Default, Component)]
pub struct R4Shelf {
    pub count: u32,
    pub item: i64,
    pub note: Option<i64>,
    pub misplaced: bool,
}

#[component(name = "r4.shelf")]
impl R4Shelf {
    fn mount(&mut self) {
        self.count = 1;
        self.item = 1;
    }

    fn render(&self) -> laravel::Result<View> {
        let mut grid = String::new();
        for index in 0..self.count {
            let mut child = laravel_livewire::child("r4.item")
                .key(format!("item-{index}"))
                .param("item", self.item);
            if let Some(note) = self.note {
                child = child.param("note", note);
            }
            grid.push_str(&child.html()?);
        }
        Ok(view("livewire.r4.shelf", data! { grid }))
    }

    #[action]
    fn place_in_an_action(&mut self) -> laravel::Result<String> {
        laravel_livewire::child("r4.item").key("late").html()
    }

    fn updated_misplaced(&mut self) -> laravel::Result<()> {
        laravel_livewire::child("r4.item").key("hook").html()?;
        Ok(())
    }
}

#[derive(Debug, Default, Component)]
pub struct R4Item {
    #[locked]
    pub item: i64,
    pub note: Option<Note>,
}

#[component(name = "r4.item")]
impl R4Item {}

#[derive(Debug, Default, Component)]
pub struct R4Nest {
    pub depth: u32,
}

#[component(name = "r4.nest")]
impl R4Nest {
    fn render(&self) -> laravel::Result<View> {
        let inner = if self.depth > 0 {
            laravel_livewire::child("r4.nest")
                .key("next")
                .param("depth", self.depth - 1)
                .html()?
        } else {
            String::new()
        };
        Ok(view("livewire.r4.nest", data! { inner }))
    }
}

#[laravel::test(app = round4_app)]
async fn ok_children_that_rust_places_keep_their_parameters(app: Application) {
    let page = app.get("/r4/shelf").await;
    page.assert_ok().assert_see("item 1");
    let snapshot = snapshot_attribute(&page.text());
    // The parent goes on rendering the child under its key: the page can't have it mount
    // again with another parameter by dropping it from what it sends back...
    let mut forged: Value = serde_json::from_str(&snapshot).unwrap();
    assert!(forged["memo"]["children"]["item-0"].is_array());
    forged["memo"]["children"] = json!({});
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .json(payload(
            &forged.to_string(),
            json!({ "item": 777 }),
            json!([]),
        ))
        .await;
    assert_eq!(
        status(&response),
        419,
        "a dropped child mounted with item 777"
    );
    // ...while the same parameters mount it again...
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .json(payload(&forged.to_string(), json!({}), json!([])))
        .await;
    response.assert_ok();
    // ...and a child it keeps stays as it was mounted.
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .json(payload(&snapshot, json!({ "item": 777 }), json!([])))
        .await;
    response.assert_ok();
    assert!(!response.text().contains("item 777"));

    // Outside a render there is nothing to place a child in.
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .json(payload(
            &snapshot,
            json!({}),
            json!([call("place_in_an_action", json!([]))]),
        ))
        .await;
    assert_eq!(status(&response), 500);
    let response = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .json(payload(&snapshot, json!({ "misplaced": true }), json!([])))
        .await;
    assert_eq!(status(&response), 500);
}

#[laravel::test(app = few_mounts)]
async fn ok_the_mount_and_nesting_limits_count_children_that_rust_places(app: Application) {
    let mut shelf = Livewire::test::<R4Shelf>(&app).await;
    shelf.set("count", 19).await.assert_ok();
    let mut shelf = Livewire::test::<R4Shelf>(&app).await;
    shelf.set("count", 22).await.assert_status(500);
    Livewire::test::<R4Nest>(&app)
        .with("depth", 15)
        .await
        .assert_ok();
}

#[laravel::test(app = round4_app)]
async fn ok_children_that_rust_places_nest_sixty_four_deep(app: Application) {
    Livewire::test::<R4Nest>(&app)
        .with("depth", 63)
        .await
        .assert_ok();
    Livewire::test::<R4Nest>(&app)
        .with("depth", 80)
        .await
        .assert_status(500);
}

#[laravel::test(app = frugal_app)]
async fn ok_the_lookup_budget_counts_children_that_rust_places(
    app: Application,
) -> laravel::Result<()> {
    let note = create!(Note {
        title: "One",
        secret: "s"
    })
    .await?;
    let mut shelf = Livewire::test::<R4Shelf>(&app).await;
    shelf.assert_ok();
    // Four more children with a model each are within five lookups; six are not.
    let mut updates = serde_json::Map::new();
    updates.insert("note".to_owned(), json!(note.id));
    updates.insert("count".to_owned(), json!(5));
    shelf.update(updates.clone(), Vec::new()).await.assert_ok();
    let mut shelf = Livewire::test::<R4Shelf>(&app).await;
    updates.insert("count".to_owned(), json!(7));
    shelf.update(updates, Vec::new()).await.assert_status(413);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// `current()`: whose it is, from where.

static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn seen(label: &str) {
    let current = laravel_livewire::current();
    SEEN.lock().unwrap().push(format!(
        "{label}={}",
        current
            .as_ref()
            .map_or("none", laravel_livewire::Current::name)
    ));
}

#[derive(Debug, Default, Component)]
pub struct R4Outer {
    pub runs: u32,
}

#[component(name = "r4.outer")]
impl R4Outer {
    fn rendering(&mut self) {
        seen("outer.rendering");
    }

    fn dehydrate(&mut self) {
        seen("outer.dehydrate");
    }

    #[action]
    async fn from_tasks(&mut self) -> laravel::Result<Vec<String>> {
        let spawned = tokio::spawn(async {
            laravel_livewire::current().map(|current| current.name().to_owned())
        })
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?;
        let framework = laravel::task::spawn(async {
            laravel_livewire::current().map(|current| current.name().to_owned())
        })
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?;
        let here = laravel_livewire::current().map(|current| current.name().to_owned());
        Ok([spawned, framework, here]
            .into_iter()
            .map(|name| name.unwrap_or_else(|| "none".to_owned()))
            .collect())
    }
}

#[derive(Debug, Default, Component)]
pub struct R4Inner {}

#[component(name = "r4.inner")]
impl R4Inner {
    fn mount(&mut self) {
        seen("inner.mount");
    }

    fn dehydrate(&mut self) {
        seen("inner.dehydrate");
    }
}

#[laravel::test(app = round4_app)]
async fn ok_the_current_component_is_the_one_that_runs(app: Application) {
    SEEN.lock().unwrap().clear();
    let mut outer = Livewire::test::<R4Outer>(&app).await;
    outer.assert_ok();
    assert_eq!(
        *SEEN.lock().unwrap(),
        [
            "outer.rendering=r4.outer",
            "inner.mount=r4.inner",
            "inner.dehydrate=r4.inner",
            "outer.dehydrate=r4.outer",
        ]
    );
    outer.call("from_tasks", ()).await.assert_ok();
    assert_eq!(
        outer.effects()["returns"][0],
        json!(["none", "none", "r4.outer"])
    );
}

// ---------------------------------------------------------------------------------------------
// Effects of one's own: names that JavaScript objects give a meaning, and markup in a value.

#[derive(Debug, Default, Component)]
pub struct R4Fx {}

#[component(name = "r4.fx")]
impl R4Fx {
    fn mount(&mut self) -> laravel::Result<()> {
        self.effect("note", "</div><script>alert(1)</script>\"'&")
    }

    #[action]
    fn named(&mut self, name: String) -> laravel::Result<()> {
        self.effect(&name, json!({ "html": "<b>x</b>" }))
    }
}

#[laravel::test(app = round4_app)]
async fn obs_effect_names_that_javascript_gives_a_meaning(app: Application) {
    let mut fx = Livewire::test::<R4Fx>(&app).await;
    fx.assert_ok();
    assert!(
        !fx.html().contains("<script>alert(1)</script>"),
        "an effect's value reached the page as markup: {}",
        fx.html()
    );
    for name in [
        "__proto__",
        "constructor",
        "prototype",
        "toString",
        "snapshot",
        "effects",
    ] {
        fx.call("named", name).await;
        eprintln!(
            "obs: an effect named {name} answered {}",
            status(fx.response().unwrap())
        );
    }
}

// ---------------------------------------------------------------------------------------------
// State from before a deploy that gave a component names for the browser. The page's snapshot
// has the properties under their old names, and the release token is the same.

/// Signs a snapshot the way the server does, with the tests' `APP_KEY`: what the application
/// itself signed before the deploy.
fn sign_like_the_server(data: &Value, memo: &Value) -> String {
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

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct R4Renamed {
    #[locked]
    pub read_only: bool,
    #[locked]
    pub team_id: i64,
    pub title: String,
}

#[component(name = "r4.renamed", rename_all = "camelCase")]
impl R4Renamed {
    fn mount(&mut self) {
        self.read_only = true;
        self.team_id = 7;
    }

    #[action]
    fn state(&self) -> Value {
        json!({ "read_only": self.read_only, "team_id": self.team_id })
    }

    fn render(&self) -> View {
        view("livewire.r4.fx", data! {})
    }
}

#[laravel::test(app = round4_app)]
async fn r4_state_from_before_a_rename_keeps_what_the_server_locked(app: Application) {
    let renamed = Livewire::test::<R4Renamed>(&app).await;
    renamed.assert_ok();
    let mut snapshot: Value = serde_json::from_str(renamed.snapshot().unwrap()).unwrap();
    assert_eq!(
        sign_like_the_server(&snapshot["data"], &snapshot["memo"]),
        snapshot["checksum"],
        "the test signs as the server does"
    );
    // What the same application signed before `rename_all`: the same state under Rust's names.
    let data = snapshot["data"].as_object_mut().unwrap();
    for (now, before) in [("readOnly", "read_only"), ("teamId", "team_id")] {
        let value = data.remove(now).unwrap();
        data.insert(before.to_owned(), value);
    }
    snapshot["checksum"] = json!(sign_like_the_server(&snapshot["data"], &snapshot["memo"]));
    let response = app
        .post("/livewire/update")
        .with_cookies_from(renamed.response().unwrap())
        .json(payload(
            &snapshot.to_string(),
            json!({}),
            json!([call("state", json!([]))]),
        ))
        .await;
    let state = if status(&response) == 200 {
        response.json()["components"][0]["effects"]["returns"][0].clone()
    } else {
        Value::Null
    };
    eprintln!(
        "rename: a snapshot from before the rename answered {} with {state}",
        response.status()
    );
    assert!(
        status(&response) != 200 || state == json!({ "read_only": true, "team_id": 7 }),
        "state that the server signed with `read_only: true, team_id: 7` under the old names came \
         back as {state}: the renamed properties, locked ones too, took their defaults"
    );
}

// ---------------------------------------------------------------------------------------------
// `pagination` with a `paginators` that isn't a `Paginators` itself.
//
// Changed after the review: this component had `#[component(name = "r4.boxed", pagination)]`,
// which no longer compiles with a `Box<Paginators>` (a `compile_fail` example in
// src/component.rs shows it). Without `pagination` the box is data like any other, and the
// page has no pages to turn: the observation is now a check.

#[derive(Debug, Default, Component)]
pub struct R4Boxed {
    pub paginators: Box<Paginators>,
}

#[component(name = "r4.boxed")]
impl R4Boxed {
    fn render(&self) -> View {
        view("livewire.r4.fx", data! {})
    }
}

#[laravel::test(app = round4_app)]
async fn obs_paginators_behind_a_box_take_names_from_the_page(app: Application) {
    let mut boxed = Livewire::test::<R4Boxed>(&app).await;
    boxed.assert_ok();
    boxed.set("paginators.evil", 2).await;
    let added = boxed.get::<Value>("paginators");
    boxed.call("gotoPage", (5, "evil")).await;
    eprintln!(
        "obs: Box<Paginators>: after paginators.evil = 2 the state is {added:?}; gotoPage(5, \"evil\") answered {}",
        status(boxed.response().unwrap())
    );
    assert_eq!(
        status(boxed.response().unwrap()),
        404,
        "a component without `pagination` has no pages for the page to turn"
    );
}

// ---------------------------------------------------------------------------------------------
// The pagination view, given something that isn't the framework's paginator.

#[derive(Debug, Default, Component)]
pub struct R4Links {
    pub free: Value,
}

#[component(name = "r4.links")]
impl R4Links {}

#[laravel::test(app = round4_app)]
async fn obs_the_pagination_view_trusts_the_page_numbers_it_is_given(app: Application) {
    let links = Livewire::test::<R4Links>(&app)
        .with(
            "free",
            json!({
                "last_page": 3,
                "links": [
                    { "page": null, "active": false },
                    { "page": "alert(document.domain)", "active": false },
                    { "page": "1); alert('x'); (", "active": false },
                    { "page": null, "active": false },
                ],
            }),
        )
        .await;
    links.assert_ok();
    for line in links
        .html()
        .lines()
        .filter(|line| line.contains("gotoPage"))
    {
        eprintln!("obs: {}", line.trim());
    }
}

// ---------------------------------------------------------------------------------------------
// What `authorize` hears of a `#[url]` value, and what a child that mounts again reads.

#[derive(Debug, Default, Component)]
pub struct R4Gate {
    #[url]
    pub status: String,
}

#[component(name = "r4.gate")]
impl R4Gate {
    /// Nobody may change the status.
    fn authorize(&self, attempt: &Attempt) -> bool {
        !attempt.updates_property("status")
    }
}

#[laravel::test(app = round4_app)]
async fn obs_authorize_hears_nothing_of_what_the_address_set(app: Application) {
    let page = app.get("/r4/gate?status=approved").await;
    eprintln!(
        "obs: authorize refuses every change of `status`; GET /r4/gate?status=approved: {}, the page shows {:?}",
        status(&page),
        page.text()
            .split("gate ")
            .nth(1)
            .and_then(|rest| rest.split('<').next())
            .unwrap_or("no component")
    );
    let mut gate = Livewire::test::<R4Gate>(&app).await;
    gate.assert_ok();
    gate.set("status", "approved").await;
    eprintln!(
        "obs: the same value as an update: {}",
        status(gate.response().unwrap())
    );
}

#[derive(Debug, Default, Component)]
pub struct R4Opener {
    pub open: bool,
}

#[component(name = "r4.opener")]
impl R4Opener {}

#[derive(Debug, Default, Component)]
pub struct R4Tenant {
    #[url(as = "tenant")]
    #[locked]
    pub tenant_id: i64,
}

#[component(name = "r4.tenant")]
impl R4Tenant {}

#[laravel::test(app = round4_app)]
async fn obs_a_child_that_mounts_again_reads_the_referer_again(app: Application) {
    let opener = Livewire::test::<R4Opener>(&app).await;
    opener.assert_ok();
    let mut snapshot = opener.snapshot().unwrap().to_owned();
    let mut seen = Vec::new();
    for (open, referer) in [
        (true, "http://localhost/page?tenant=5"),
        (false, "http://localhost/page?tenant=5"),
        (true, "https://elsewhere.example/other?tenant=9"),
    ] {
        let response = app
            .post("/livewire/update")
            .with_cookies_from(opener.response().unwrap())
            .header("referer", referer)
            .json(payload(&snapshot, json!({ "open": open }), json!([])))
            .await;
        response.assert_ok();
        let html = response.json()["components"][0]["effects"]["html"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if let Some(start) = html.find("tenant ") {
            seen.push(html[start..].chars().take(9).collect::<String>());
        }
        snapshot = response.json()["components"][0]["snapshot"]
            .as_str()
            .unwrap()
            .to_owned();
    }
    eprintln!("obs: a locked `#[url]` child shown, hidden and shown again: {seen:?}");
}

// ---------------------------------------------------------------------------------------------
// `Attempt::updates_property` with a path inside a property: the page can also change what is
// at that path by sending the property around it as a whole.

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
pub struct R4Member {
    pub nick: String,
    pub role: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
pub struct R4Team {
    pub title: String,
    pub owner: R4Member,
}

#[derive(Debug, Default, Component)]
pub struct R4Roles {
    pub member: R4Member,
    pub team: R4Team,
    pub members: Vec<R4Member>,
}

#[component(name = "r4.roles")]
impl R4Roles {
    /// Nobody may change a role.
    fn authorize(&self, attempt: &Attempt) -> bool {
        !(attempt.updates_property("member.role")
            || attempt.updates_property("team.owner.role")
            || attempt.updates_property("members.0.role"))
    }
}

/// The component with its three roles set, an update of `path`, and afterwards: the status, and
/// whether a role is `admin` now.
async fn role_after(app: &Application, path: &str, value: Value) -> (u16, bool) {
    let mut roles = Livewire::test::<R4Roles>(app)
        .with("member", json!({ "nick": "ann", "role": "guest" }))
        .with(
            "team",
            json!({ "title": "t", "owner": { "nick": "bob", "role": "guest" } }),
        )
        .with("members", json!([{ "nick": "cy", "role": "guest" }]))
        .await;
    roles.assert_ok();
    roles.set(path, value).await;
    let state = format!(
        "{:?}",
        (
            roles
                .get::<Value>("member")
                .map(|member| member["role"].clone()),
            roles
                .get::<Value>("team")
                .map(|team| team["owner"]["role"].clone()),
            roles
                .get::<Value>("members")
                .map(|members| members[0]["role"].clone()),
        )
    );
    let outcome = (status(roles.response().unwrap()), state.contains("admin"));
    eprintln!(
        "obs: update of `{path}`: {}, a role is admin now: {}",
        outcome.0, outcome.1
    );
    outcome
}

#[laravel::test(app = round4_app)]
async fn r4_a_check_on_a_path_hears_of_changes_to_what_is_around_it(app: Application) {
    // The paths the check names are refused...
    for path in ["member.role", "team.owner.role", "members.0.role"] {
        assert_eq!(role_after(&app, path, json!("admin")).await, (403, false));
    }
    // ...their neighbours aren't...
    for path in ["member.nick", "team.title", "members.0.nick"] {
        assert_eq!(role_after(&app, path, json!("x")).await, (200, false));
    }
    // ...and the values around a path hold what is at the path.
    let mut changed = Vec::new();
    for (path, value) in [
        ("member", json!({ "nick": "ann", "role": "admin" })),
        ("team.owner", json!({ "nick": "bob", "role": "admin" })),
        (
            "team",
            json!({ "title": "t", "owner": { "nick": "bob", "role": "admin" } }),
        ),
        ("members.0", json!({ "nick": "cy", "role": "admin" })),
        ("members", json!([{ "nick": "cy", "role": "admin" }])),
    ] {
        if role_after(&app, path, value).await.1 {
            changed.push(path);
        }
    }
    assert!(
        changed.is_empty(),
        "the hook refuses every change of a role, and these changed one: {changed:?}"
    );
}

#[laravel::test(app = round4_app)]
async fn r4_a_place_in_a_list_has_one_path(app: Application) {
    // `00` and `+0` read as numbers are 0 too: a check of `members.0.role` doesn't know them.
    let mut changed = Vec::new();
    for (path, value) in [
        ("members.00.role", json!("admin")),
        ("members.+0.role", json!("admin")),
        ("members.000", json!({ "nick": "cy", "role": "admin" })),
    ] {
        if role_after(&app, path, value).await.1 {
            changed.push(path);
        }
    }
    assert!(
        changed.is_empty(),
        "the hook refuses every change of a role, and these changed one: {changed:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// A child that a route's handler places, in the layout of the page it renders.

#[derive(Debug, Default, Component)]
pub struct R4Aside {
    pub note: String,
}

#[component(name = "r4.aside")]
impl R4Aside {}

async fn slotted_page(request: Request) -> laravel::Result<Response> {
    let aside = laravel_livewire::child("r4.aside")
        .param("note", "<b>from the handler</b>")
        .html()?;
    Page::<R4Listing>::new()
        .param("kind", "posts")
        .layout("r4-layout", data! { aside })
        .render(request)
        .await
}

async fn unplaced_page(request: Request) -> laravel::Result<Response> {
    // The handler asks for a child, and gives its place to nobody.
    let _nowhere = laravel_livewire::child("r4.aside").html()?;
    Page::<R4Listing>::new()
        .param("kind", "posts")
        .render(request)
        .await
}

#[laravel::test(app = round4_app)]
async fn ok_a_child_from_a_handler_takes_its_place_in_the_pages_layout(app: Application) {
    let page = app.get("/r4/slotted?note=evil").await;
    page.assert_ok();
    let html = page.text();
    let aside = html
        .split("<aside>")
        .nth(1)
        .and_then(|rest| rest.split("</aside>").next())
        .unwrap_or_default();
    eprintln!("obs: the layout's aside: {}", aside.trim());
    assert!(
        aside.contains("wire:snapshot=") && aside.contains("&lt;b&gt;from the handler"),
        "the child is in its place, with the handler's parameter: {aside}"
    );
    assert_eq!(html.matches("wire:snapshot=").count(), 2, "{html}");
    // The place printed as text is text: it holds no component, and nothing takes it for one.
    assert!(html.contains("&lt;!--livewire:"), "{html}");

    let unplaced = app.get("/r4/unplaced").await;
    unplaced.assert_ok();
    assert_eq!(unplaced.text().matches("wire:snapshot=").count(), 1);
}

// ---------------------------------------------------------------------------------------------
// Downloads: what the browser gets of a name and a type, and a file beside a redirect.

#[derive(Debug, Default, Component)]
pub struct R4Leaver {}

#[component(name = "r4.leaver")]
impl R4Leaver {
    #[action]
    fn leave_with_a_file(&mut self) -> laravel::Result<()> {
        self.download(Download::new("receipt.txt", "paid"))?;
        self.redirect("/elsewhere");
        Ok(())
    }

    #[action]
    fn two_files(&mut self) -> laravel::Result<Download> {
        self.download(Download::new("first.txt", "1"))?;
        Ok(Download::new("second.txt", "22"))
    }
}

#[laravel::test(app = round4_app)]
async fn ok_names_and_types_of_downloads_reach_the_browser_harmless(app: Application) {
    let long = "n".repeat(5000);
    let names = [
        "report.csv",
        "",
        ".",
        "..",
        "...",
        ".env",
        "../../etc/passwd",
        "..\\..\\boot.ini",
        "a/b\\c/d.txt",
        "dir/",
        "line\r\nbreak\0.txt",
        "tab\there.txt",
        "quote\"s'and`ticks.txt",
        "<img src=x onerror=alert(1)>.html",
        "a&amp;b;c|d?e*f:g$h.txt",
        "invoice\u{202e}fdp.exe",
        "invoice\u{2066}x\u{2069}\u{200f}\u{200b}\u{feff}.txt",
        "line\u{2028}para\u{2029}.txt",
        "  spaced out .txt  ",
        "trailing.dots...",
        "CON",
        "%2e%2e%2fup.txt",
        long.as_str(),
    ];
    let mut exporter = Livewire::test::<crate::phase2::Exporter>(&app).await;
    exporter.assert_ok();
    for name in names {
        exporter
            .call("export_as", (name, "text/plain"))
            .await
            .assert_ok();
        let sent = exporter.effects()["download"]["name"]
            .as_str()
            .unwrap()
            .to_owned();
        let shown: String = name.chars().take(40).collect();
        eprintln!("obs: name {shown:?} -> {sent:?}");
        assert!(!sent.is_empty() && sent.chars().count() <= 150, "{sent:?}");
        assert!(sent.chars().any(|character| character != '.'), "{sent:?}");
        assert!(
            !sent.starts_with('.') && !sent.ends_with('.') && sent.trim() == sent,
            "{sent:?}"
        );
        assert!(
            !sent.chars().any(|character| character.is_control()
                || "/\\\"'<>:|?*&;`$".contains(character)
                || ('\u{202a}'..='\u{202e}').contains(&character)
                || ('\u{2066}'..='\u{2069}').contains(&character)),
            "{sent:?}"
        );
    }
    let types = [
        "text/csv",
        "TEXT/HTML",
        "text/html; charset=utf-8",
        "text/html;charset=UTF-8",
        "text/html; charset=utf-8; boundary=x",
        "text/html\r\nX-Injected: 1",
        "text/html, application/json",
        "text/html\"><script>alert(1)</script>",
        "image/svg+xml",
        "application/x-msdownload",
        "text/plain; name=\"x\"",
        "text",
        "/",
        "",
        "text/pl ain",
        "text/plain; charset=\"utf-8\"",
        "text/plain; charset=utf-8\u{202e}",
    ];
    for kind in types {
        exporter
            .call("export_as", ("a.bin", kind))
            .await
            .assert_ok();
        let sent = exporter.effects()["download"]["contentType"]
            .as_str()
            .unwrap()
            .to_owned();
        eprintln!("obs: type {kind:?} -> {sent:?}");
        let (essence, charset) = match sent.split_once("; charset=") {
            Some((essence, charset)) => (essence, Some(charset)),
            None => (sent.as_str(), None),
        };
        let token = |text: &str| {
            !text.is_empty()
                && text.chars().all(|character| {
                    character.is_ascii_alphanumeric() || "!#$&^_.+-".contains(character)
                })
        };
        assert!(
            essence
                .split_once('/')
                .is_some_and(|(kind, subtype)| token(kind) && token(subtype))
                && charset.is_none_or(token)
                && sent == sent.to_ascii_lowercase(),
            "{sent:?}"
        );
    }
}

#[laravel::test(app = round4_app)]
async fn obs_a_file_beside_a_redirect_and_two_files_from_one_action(app: Application) {
    let mut leaver = Livewire::test::<R4Leaver>(&app).await;
    leaver.assert_ok();
    leaver.call("leave_with_a_file", ()).await;
    let effects = leaver.effects().clone();
    eprintln!(
        "obs: a download and a redirect from one action: {}, effects {:?}, download {:?}, redirect {:?}",
        status(leaver.response().unwrap()),
        effects.keys().collect::<Vec<_>>(),
        effects
            .get("download")
            .map(|download| download["name"].clone()),
        effects.get("redirect"),
    );
    let mut leaver = Livewire::test::<R4Leaver>(&app).await;
    leaver.call("two_files", ()).await;
    eprintln!(
        "obs: `self.download` and a returned `Download` in one action: {}, the browser gets {:?}",
        status(leaver.response().unwrap()),
        leaver
            .effects()
            .get("download")
            .map(|download| download["name"].clone()),
    );
}
