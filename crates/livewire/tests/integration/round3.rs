//! Security review, round 3, as the reviewer wrote it. Each `r3_*` test asserts what a safe
//! implementation does; `ok_*` tests are checks that came out sound; and `obs_*` tests hold
//! behaviour that the documentation describes, so that the two can't part unnoticed.

#![allow(
    dead_code,
    missing_docs,
    clippy::unused_self,
    clippy::needless_pass_by_value,
    clippy::unused_async
)]

use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::{Middleware, Next, Request, Response};
use laravel::model::{create, update};
use laravel::routing::Params;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::validation::{Field, InputValue, RuleError, ValidationRule};
use laravel_livewire::prelude::*;
use laravel_livewire::{Livewire, LivewireServiceProvider, ModelKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::review::Note;
use crate::round2::Secret;
use crate::snapshot_attribute;

fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "sqlite://{}/livewire-round3-{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(crate::round2::migrations())
        .with_env(
            "APP_KEY",
            "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=",
        )
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_providers(|providers| {
            providers
                .add(LivewireServiceProvider::new().persistent_middleware(Gate::<Editor>::new()));
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/r3/role/{role}", set_role);
                route
                    .get("/r3/admin", laravel_livewire::page::<GatedPanel>)
                    .middleware(Gate::<Admin>::new());
                route
                    .get("/r3/editor", laravel_livewire::page::<GatedPanel>)
                    .middleware(Gate::<Editor>::new());
                route.get("/r3/markers/{note}", laravel_livewire::page::<Markers>);
                route.get("/r3/reader/{note}", laravel_livewire::page::<NoteReader>);
                route.get("/r3/renamer/{note}", laravel_livewire::page::<Renamer>);
                route.get("/r3/viewer/{note}", laravel_livewire::page::<Viewer>);
                route.get("/r3/fan", laravel_livewire::page::<Fan>);
            });
        })
        .refresh_database()
}

fn round3_app() -> Application {
    configure().create()
}

/// An application whose update requests read at most five models.
fn frugal_app() -> Application {
    configure()
        .with_env("LIVEWIRE_MAX_MODEL_LOOKUPS", "5")
        .create()
}

/// An application whose update requests read at most eighteen models.
fn chain_app() -> Application {
    configure()
        .with_env("LIVEWIRE_MAX_MODEL_LOOKUPS", "18")
        .create()
}

fn status(response: &TestResponse) -> u16 {
    response.status().as_u16()
}

/// One component of an update request, with its updates as JSON text so that their order and
/// their escapes are exactly what the test wrote.
fn component(snapshot: &str, updates: &str, calls: &Value) -> String {
    format!(
        "{{\"snapshot\":{},\"updates\":{updates},\"calls\":{calls}}}",
        Value::String(snapshot.to_owned())
    )
}

/// Posts components, as JSON text, with the cookies of `cookies`.
async fn post(app: &Application, cookies: &TestResponse, components: &[String]) -> TestResponse {
    app.post("/livewire/update")
        .with_cookies_from(cookies)
        .header("content-type", "application/json")
        .body(format!(
            "{{\"_token\":\"\",\"components\":[{}]}}",
            components.join(",")
        ))
        .await
}

fn call(method: &str, params: Value) -> Value {
    json!({ "path": "", "method": method, "params": params })
}

/// What the `index`th component's `call`th call returned.
fn returned(response: &TestResponse, index: usize, call: usize) -> Value {
    response.json()["components"][index]["effects"]["returns"][call].clone()
}

// ---------------------------------------------------------------------------------------------
// Wireable: `#[wireable(unchecked)]` "is then taken as it is, unless it names a model" (README).
// The check reads the type as it is written, so a model behind an alias or inside a type of
// one's own passes it, travels whole and is the browser's to rewrite. (The shapes that don't
// compile are in ../compile/.)

pub type PinnedSecrets = Option<Vec<Secret>>;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LooseForm {
    pub secret: Option<Secret>,
    pub note: String,
}

#[derive(Debug, Default, Component)]
pub struct Unchecked {
    #[wireable(unchecked)]
    pub pinned: PinnedSecrets,
    #[wireable(unchecked)]
    pub form: LooseForm,
}

#[component(name = "r3.unchecked")]
impl Unchecked {
    fn mount(&mut self, secret: Secret) {
        self.pinned = Some(vec![secret.clone()]);
        self.form.secret = Some(secret);
    }

    #[action]
    fn editing(&self) -> Value {
        json!(self.form.secret)
    }
}

#[laravel::test(app = round3_app)]
async fn obs_unchecked_takes_a_type_as_it_is_written(app: Application) -> laravel::Result<()> {
    let mine = create!(Secret {
        owner: "me",
        token: "my-api-token"
    })
    .await?;
    let theirs = create!(Secret {
        owner: "them",
        token: "their-api-token"
    })
    .await?;
    let mut holder = Livewire::test::<Unchecked>(&app)
        .with("secret", mine.id)
        .await;
    holder.assert_ok();
    let snapshot: Value = serde_json::from_str(holder.snapshot().unwrap()).unwrap();
    let in_alias = snapshot["data"]["pinned"]
        .to_string()
        .contains("my-api-token");
    let in_form = snapshot["data"]["form"]
        .to_string()
        .contains("my-api-token");
    holder.set("form.secret.id", theirs.id).await;
    let rewritten = status(holder.response().unwrap());
    holder.set("form.secret.token", "forged").await;
    holder.call("editing", ()).await;
    let seen = holder.effects()["returns"][0].clone();
    eprintln!(
        "unchecked: token in alias={in_alias}, in form={in_form}; form.secret.id rewritten: \
         {rewritten}; the action sees {seen}"
    );
    // The review's R3-3, settled in the documentation: `unchecked` means what it says. The check
    // reads the type as it is written, so a model behind an alias or inside a type of one's own
    // that is marked this way travels whole, as the README and the trait's documentation warn.
    assert!(
        in_alias && in_form && rewritten == 200,
        "`#[wireable(unchecked)]` no longer takes these types as they are written (alias \
         {in_alias}, struct {in_form}, setting form.secret.id answered {rewritten}): say what it \
         does now where the README and the documentation of `Wireable` describe it"
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Markers: no update and no argument makes a `ModelKey`; what can still happen to one.

#[derive(Debug, Clone, Serialize, Deserialize, Wireable)]
#[serde(untagged)]
pub enum Attached {
    Kept(ModelKey<Note>),
    Other(Value),
}

#[derive(Debug, Clone, Serialize, Deserialize, Wireable)]
#[serde(tag = "role")]
pub enum Party {
    Buyer { user: ModelKey<Note> },
    Seller { user: ModelKey<Note> },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
#[serde(tag = "kind")]
pub enum Assignee {
    #[default]
    Nobody,
    Person {
        user: ModelKey<Note>,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Wireable)]
pub struct Transfer {
    pub from: Option<ModelKey<Note>>,
    pub to: Option<ModelKey<Note>>,
    pub amount: i64,
}

#[derive(Debug, Default, Component)]
pub struct Markers {
    pub free: Value,
    pub bag: HashMap<String, Value>,
    pub list: Vec<Attached>,
    /// Positions with a meaning: (approver, requester).
    pub pair: (Option<ModelKey<Note>>, Option<ModelKey<Note>>),
    pub fixed: [Option<ModelKey<Note>>; 2],
    pub slots: Vec<Option<ModelKey<Note>>>,
    pub party: Option<Party>,
    pub assignee: Assignee,
    pub transfer: Transfer,
}

fn key_of(key: Option<&ModelKey<Note>>) -> Value {
    key.map_or(Value::Null, |key| json!(key.key()))
}

#[component(name = "r3.markers")]
impl Markers {
    fn mount(&mut self, note: Note) {
        let key = ModelKey::new(&note);
        self.list = vec![
            Attached::Other(json!({ "label": "x" })),
            Attached::Kept(key.clone()),
        ];
        self.pair = (None, Some(key.clone()));
        self.fixed = [None, Some(key.clone())];
        self.slots = vec![None, Some(key.clone())];
        self.party = Some(Party::Buyer { user: key.clone() });
        self.assignee = Assignee::Person { user: key.clone() };
        self.transfer = Transfer {
            from: None,
            to: Some(key),
            amount: 1,
        };
    }

    /// Where the keys sit.
    #[action]
    fn roles(&self) -> Value {
        json!({
            "pair": [key_of(self.pair.0.as_ref()), key_of(self.pair.1.as_ref())],
            "fixed": [key_of(self.fixed[0].as_ref()), key_of(self.fixed[1].as_ref())],
            "slots": self.slots.iter().map(|slot| key_of(slot.as_ref())).collect::<Vec<_>>(),
            "list": self.list.iter().map(|item| match item {
                Attached::Kept(key) => json!({ "kept": key.key() }),
                Attached::Other(other) => json!({ "other": other }),
            }).collect::<Vec<_>>(),
            "party": match &self.party {
                Some(Party::Buyer { user }) => json!({ "buyer": user.key() }),
                Some(Party::Seller { user }) => json!({ "seller": user.key() }),
                None => Value::Null,
            },
            "assignee": match &self.assignee {
                Assignee::Nobody => Value::Null,
                Assignee::Person { user } => json!(user.key()),
            },
            "transfer": [key_of(self.transfer.from.as_ref()), key_of(self.transfer.to.as_ref())],
            "free": self.free,
        })
    }

    #[action]
    fn echo(&self, value: Value) -> Value {
        value
    }

    #[on("picked")]
    fn picked(&mut self, value: Value) {
        self.free = value;
    }
}

async fn markers_page(app: &Application) -> laravel::Result<(TestResponse, String, String)> {
    let note = create!(Note {
        title: "Mine",
        secret: "s"
    })
    .await?;
    create!(Note {
        title: "Theirs",
        secret: "t"
    })
    .await?;
    let page = app.get(format!("/r3/markers/{}", note.id)).await;
    page.assert_ok();
    let snapshot = snapshot_attribute(&page.text());
    Ok((page, snapshot, note.id.to_string()))
}

#[laravel::test(app = round3_app)]
async fn ok_no_update_or_argument_makes_a_marker(app: Application) -> laravel::Result<()> {
    let (page, snapshot, _) = markers_page(&app).await?;
    let roles = json!([call("roles", json!([]))]);
    let marker = r#"{"\u0000livewire:model":"note","key":"2"}"#;
    let mut wrong = Vec::new();
    for (updates, expected) in [
        // The marker as a value, at any depth, in any property...
        (format!(r#"{{"free":{marker}}}"#), 419),
        (format!(r#"{{"free":[[{{"a":{marker}}}]]}}"#), 419),
        (format!(r#"{{"free.a.b":{marker}}}"#), 419),
        (format!(r#"{{"bag.k":{marker}}}"#), 419),
        (format!(r#"{{"list.0":{marker}}}"#), 419),
        (format!(r#"{{"list.2":{marker}}}"#), 419),
        (format!(r#"{{"pair.0":{marker}}}"#), 419),
        (format!(r#"{{"slots.2":{marker}}}"#), 419),
        (format!(r#"{{"transfer.from":{marker}}}"#), 419),
        // ...its key as a path segment, the second step of round 2's two paths...
        (r#"{"free.\u0000livewire:model":"note"}"#.to_owned(), 419),
        (r#"{"free.x.\u0000livewire:model":"note"}"#.to_owned(), 419),
        (
            r#"{"list.0.key":"2","list.0.\u0000livewire:model":"note"}"#.to_owned(),
            419,
        ),
        (
            r#"{"bag.k.key":"2","bag.k.\u0000livewire:model":"note"}"#.to_owned(),
            419,
        ),
        // ...with other escapes of the same key...
        (
            r#"{"free":{"\u0000livewire:model":"note","key":"2"}}"#.to_owned(),
            419,
        ),
        (r#"{"free.\u0000livewire:model":"note"}"#.to_owned(), 419),
        // ...with a key that comes twice, where JSON keeps the last...
        (format!(r#"{{"free":{{"k":1,"k":{marker}}}}}"#), 419),
        (
            r#"{"free":{"\u0000livewire:model":"x","key":"2","\u0000livewire:model":"note"}}"#
                .to_owned(),
            419,
        ),
        // ...and half a marker, or one that isn't well formed.
        (
            r#"{"free":{"\u0000livewire:model":"note"}}"#.to_owned(),
            419,
        ),
        (
            r#"{"free":{"\u0000livewire:model":1,"key":"2","more":true}}"#.to_owned(),
            419,
        ),
        // What only looks like one is data.
        (format!(r#"{{"free":{{"k":{marker},"k":1}}}}"#), 200),
        (
            r#"{"free":{"livewire:model":"note","key":"2"}}"#.to_owned(),
            200,
        ),
    ] {
        let response = post(&app, &page, &[component(&snapshot, &updates, &roles)]).await;
        if status(&response) != expected {
            wrong.push(format!("{updates} answered {}", status(&response)));
        }
    }

    // The snapshot's own form of a model, sent as a value: it stays a list...
    let tuple = r#"[null,{"s":"mdl","class":"note","key":"2"}]"#;
    let response = post(
        &app,
        &page,
        &[component(
            &snapshot,
            &format!(r#"{{"free":{tuple}}}"#),
            &roles,
        )],
    )
    .await;
    response.assert_ok();
    let next = response.json()["components"][0]["snapshot"]
        .as_str()
        .unwrap()
        .to_owned();
    let again = post(&app, &page, &[component(&next, "{}", &roles)]).await;
    again.assert_ok();
    let free = returned(&again, 0, 0)["free"].clone();
    if free != serde_json::from_str::<Value>(tuple).unwrap() {
        wrong.push(format!("a model tuple sent as a value came back as {free}"));
    }
    // ...and doesn't fit a slot that holds a key.
    for path in ["pair.0", "slots.0", "transfer.from"] {
        let response = post(
            &app,
            &page,
            &[component(
                &snapshot,
                &format!(r#"{{"{path}":{tuple}}}"#),
                &roles,
            )],
        )
        .await;
        let roles = returned(&response, 0, 0);
        if roles["pair"] != json!([null, "1"])
            || roles["slots"] != json!([null, "1"])
            || roles["transfer"] != json!([null, "1"])
        {
            wrong.push(format!(
                "{path} = a model tuple answered {} and left {roles}",
                status(&response)
            ));
        }
    }

    // Arguments and event parameters.
    let marker: Value = serde_json::from_str(marker).unwrap();
    for calls in [
        json!([call("echo", json!([marker]))]),
        json!([call("echo", json!([{ "deep": [[marker]] }]))]),
        json!([call("__dispatch", json!(["picked", { "value": marker }]))]),
        json!([call("__dispatch", json!(["picked", [marker]]))]),
    ] {
        let response = post(&app, &page, &[component(&snapshot, "{}", &calls)]).await;
        if status(&response) != 400 {
            wrong.push(format!("{calls} answered {}", status(&response)));
        }
    }
    assert!(wrong.is_empty(), "markers: {wrong:#?}");
    Ok(())
}

#[laravel::test(app = round3_app)]
async fn r3_a_model_key_moves_between_the_slots_of_a_tuple_or_an_array(
    app: Application,
) -> laravel::Result<()> {
    let (page, snapshot, _) = markers_page(&app).await?;
    let roles = json!([call("roles", json!([]))]);
    let before = post(&app, &page, &[component(&snapshot, "{}", &roles)]).await;
    before.assert_ok();
    assert_eq!(returned(&before, 0, 0)["pair"], json!([null, "1"]));
    assert_eq!(returned(&before, 0, 0)["fixed"], json!([null, "1"]));

    // A third item first, which a tuple of two and an array of two read past; then the removal
    // of the empty first slot, which closes the list up: the key the server put second is first.
    let pair = post(
        &app,
        &page,
        &[component(
            &snapshot,
            r#"{"pair.2":null,"pair.0":"__rm__"}"#,
            &roles,
        )],
    )
    .await;
    let fixed = post(
        &app,
        &page,
        &[component(
            &snapshot,
            r#"{"fixed.2":null,"fixed.0":"__rm__"}"#,
            &roles,
        )],
    )
    .await;
    let pair_after = returned(&pair, 0, 0)["pair"].clone();
    let fixed_after = returned(&fixed, 0, 0)["fixed"].clone();
    eprintln!(
        "tuple: {} {pair_after}; array: {} {fixed_after}",
        status(&pair),
        status(&fixed)
    );
    assert!(
        (status(&pair) != 200 || pair_after == json!([null, "1"]))
            && (status(&fixed) != 200 || fixed_after == json!([null, "1"])),
        "the page moved a ModelKey from the second slot to the first: the tuple (approver, \
         requester) is now {pair_after} (status {}), the array {fixed_after} (status {})",
        status(&pair),
        status(&fixed)
    );
    Ok(())
}

#[laravel::test(app = round3_app)]
async fn obs_what_the_page_can_still_do_around_a_model_key(
    app: Application,
) -> laravel::Result<()> {
    let (page, snapshot, _) = markers_page(&app).await?;
    let roles = json!([call("roles", json!([]))]);
    for (what, updates) in [
        (
            "a Vec closes up over an empty slot",
            r#"{"slots.0":"__rm__"}"#,
        ),
        (
            "a Vec loses the item before a kept one",
            r#"{"list.0":"__rm__"}"#,
        ),
        (
            "the tag next to a key changes the variant",
            r#"{"party.role":"Seller"}"#,
        ),
        (
            "the tag next to a key picks a variant without one",
            r#"{"assignee.kind":"Nobody"}"#,
        ),
        (
            "a field next to a key changes",
            r#"{"transfer.amount":1000000}"#,
        ),
        (
            "the other slot of a struct is filled",
            r#"{"transfer.from":"1"}"#,
        ),
        (
            "the kept slot of a struct is emptied",
            r#"{"transfer.to":null}"#,
        ),
        ("a kept list item is removed", r#"{"list.1":"__rm__"}"#),
        (
            "the kept slot of a Vec is removed",
            r#"{"slots.1":"__rm__"}"#,
        ),
    ] {
        let response = post(&app, &page, &[component(&snapshot, updates, &roles)]).await;
        if status(&response) != 200 {
            eprintln!("obs: {what}: {updates} -> {}", status(&response));
            continue;
        }
        let roles = returned(&response, 0, 0);
        eprintln!(
            "obs: {what}: {updates} -> 200 slots={} list={} party={} assignee={} transfer={}",
            roles["slots"], roles["list"], roles["party"], roles["assignee"], roles["transfer"]
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The lookup budget: one for the whole request, whoever reads.

static TOUCHED: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct NoteReader {
    pub note: Option<Note>,
    pub touched: u32,
}

#[component(name = "r3.note-reader")]
impl NoteReader {
    #[action]
    fn touch(&mut self, other: Note) -> i64 {
        TOUCHED.fetch_add(1, Ordering::SeqCst);
        self.touched += 1;
        other.id
    }
}

#[laravel::test(app = frugal_app)]
async fn ok_the_lookup_budget_is_the_requests_not_each_components(
    app: Application,
) -> laravel::Result<()> {
    let note = create!(Note {
        title: "One",
        secret: "s"
    })
    .await?;
    let first = app.get(format!("/r3/reader/{}", note.id)).await;
    first.assert_ok();
    let second = app
        .get(format!("/r3/reader/{}", note.id))
        .with_cookies_from(&first)
        .await;
    second.assert_ok();
    // Each component reads its property and two arguments: three lookups, within five...
    let calls = json!([
        call("touch", json!([note.id])),
        call("touch", json!([note.id]))
    ]);
    let one = component(&snapshot_attribute(&first.text()), "{}", &calls);
    let two = component(&snapshot_attribute(&second.text()), "{}", &calls);
    post(&app, &second, std::slice::from_ref(&one))
        .await
        .assert_ok();
    // ...and two of them in one request are six.
    let before = TOUCHED.load(Ordering::SeqCst);
    let both = post(&app, &second, &[one, two]).await;
    assert_eq!(status(&both), 413, "two components shared no budget");
    eprintln!(
        "budget: the request ran {} actions before it was refused",
        TOUCHED.load(Ordering::SeqCst) - before
    );
    Ok(())
}

#[derive(Debug, Default, Component)]
pub struct KeyRing {
    pub keys: Vec<ModelKey<Note>>,
}

#[component(name = "r3.key-ring")]
impl KeyRing {
    fn mount(&mut self, notes: Vec<Note>) {
        self.keys = notes.iter().map(ModelKey::new).collect();
    }

    #[action]
    async fn load_all(&mut self) -> laravel::Result<usize> {
        let mut loaded = 0;
        for key in &mut self.keys {
            key.load().await?;
            loaded += 1;
        }
        Ok(loaded)
    }
}

#[laravel::test(app = frugal_app)]
async fn ok_loading_model_keys_counts(app: Application) -> laravel::Result<()> {
    let mut ids = Vec::new();
    for index in 0..6 {
        let note = create!(Note {
            title: format!("Note {index}"),
            secret: "s"
        })
        .await?;
        ids.push(note.id);
    }
    let mut five = Livewire::test::<KeyRing>(&app)
        .with("notes", &ids[..5])
        .await;
    five.assert_ok();
    five.call("load_all", ())
        .await
        .assert_ok()
        .assert_returned(5);
    let mut six = Livewire::test::<KeyRing>(&app).with("notes", &ids).await;
    six.assert_ok();
    six.call("load_all", ()).await.assert_status(413);
    Ok(())
}

#[derive(Debug, Default, Component)]
pub struct Cards {
    pub count: u32,
}

#[component(name = "r3.cards")]
impl Cards {}

#[derive(Debug, Default, Component)]
pub struct Card {
    pub note: Option<Note>,
}

#[component(name = "r3.card")]
impl Card {}

#[laravel::test(app = frugal_app)]
async fn ok_children_that_an_update_mounts_count(app: Application) -> laravel::Result<()> {
    create!(Note {
        title: "One",
        secret: "s"
    })
    .await?;
    // A first render isn't an update: the page's templates read what they ask for...
    Livewire::test::<Cards>(&app)
        .with("count", 9)
        .await
        .assert_ok();
    // ...but an update that mounts six children with a model each is over a budget of five.
    let mut cards = Livewire::test::<Cards>(&app).await;
    cards.set("count", 5).await.assert_ok();
    let mut cards = Livewire::test::<Cards>(&app).await;
    cards.set("count", 6).await.assert_status(413);
    Ok(())
}

#[derive(Debug, Default, Component)]
pub struct Starter {
    pub on: bool,
    pub levels: u32,
    pub note: Option<Note>,
}

#[component(name = "r3.starter")]
impl Starter {}

#[derive(Debug, Default, Component)]
pub struct Chain {
    pub depth: u32,
    pub note: Option<Note>,
}

#[component(name = "r3.chain")]
impl Chain {}

#[laravel::test(app = chain_app)]
async fn ok_lookups_on_a_task_of_their_own_count(app: Application) -> laravel::Result<()> {
    let note = create!(Note {
        title: "One",
        secret: "s"
    })
    .await?;
    // Sixteen levels and the starter's own note are seventeen lookups, within eighteen...
    let mut starter = Livewire::test::<Starter>(&app)
        .with("note", note.id)
        .with("levels", 15)
        .await;
    starter.set("on", true).await.assert_ok();
    // ...and twenty levels, of which the sixteenth and those below it mount on a new task,
    // are twenty-one.
    let mut starter = Livewire::test::<Starter>(&app)
        .with("note", note.id)
        .with("levels", 19)
        .await;
    starter.set("on", true).await.assert_status(413);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The request's memory of models: nothing stale after a write.

#[derive(Debug, Default, Component)]
pub struct Renamer {
    pub note: Option<Note>,
}

#[component(name = "r3.renamer")]
impl Renamer {
    #[action]
    async fn rename(&mut self, title: String) -> laravel::Result<()> {
        let Some(mut note) = self.note.clone() else {
            return Err(laravel::abort(404));
        };
        update!(note { title: title }).await?;
        self.note = Some(note);
        Ok(())
    }

    #[action]
    fn title_of(&self, other: Note) -> String {
        other.title
    }
}

#[derive(Debug, Default, Component)]
pub struct Viewer {
    pub note: Option<Note>,
}

#[component(name = "r3.viewer")]
impl Viewer {
    #[action]
    fn shown_title(&self) -> String {
        self.note
            .as_ref()
            .map(|note| note.title.clone())
            .unwrap_or_default()
    }

    #[action]
    fn title_of(&self, other: Note) -> String {
        other.title
    }
}

#[laravel::test(app = round3_app)]
async fn ok_nothing_is_stale_after_a_write_in_the_same_request(
    app: Application,
) -> laravel::Result<()> {
    let note = create!(Note {
        title: "Old",
        secret: "s"
    })
    .await?;
    let viewer_before = app.get(format!("/r3/viewer/{}", note.id)).await;
    viewer_before.assert_ok();
    let renamer = app
        .get(format!("/r3/renamer/{}", note.id))
        .with_cookies_from(&viewer_before)
        .await;
    renamer.assert_ok();
    let viewer_after = app
        .get(format!("/r3/viewer/{}", note.id))
        .with_cookies_from(&renamer)
        .await;
    viewer_after.assert_ok();

    // One request: a viewer reads the note (and the request remembers it), the renamer writes
    // it and reads it again as an argument, and a second viewer comes back from its snapshot.
    let response = post(
        &app,
        &viewer_after,
        &[
            component(
                &snapshot_attribute(&viewer_before.text()),
                "{}",
                &json!([
                    call("title_of", json!([note.id])),
                    call("shown_title", json!([]))
                ]),
            ),
            component(
                &snapshot_attribute(&renamer.text()),
                "{}",
                &json!([
                    call("title_of", json!([note.id])),
                    call("rename", json!(["New"])),
                    call("title_of", json!([note.id])),
                    call("title_of", json!([note.id.to_string()])),
                ]),
            ),
            component(
                &snapshot_attribute(&viewer_after.text()),
                "{}",
                &json!([
                    call("shown_title", json!([])),
                    call("title_of", json!([note.id]))
                ]),
            ),
        ],
    )
    .await;
    response.assert_ok();
    let seen = json!([
        returned(&response, 0, 0),
        returned(&response, 0, 1),
        returned(&response, 1, 0),
        returned(&response, 1, 2),
        returned(&response, 1, 3),
        returned(&response, 2, 0),
        returned(&response, 2, 1),
    ]);
    assert_eq!(
        seen,
        json!(["Old", "Old", "Old", "New", "New", "New", "New"]),
        "a model read before the write was served after it"
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Validation: what the rules see, and what of it reaches the page.

static SPIED: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Spy;

impl ValidationRule for Spy {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        SPIED.lock().unwrap().push(format!("{:?}", field.input));
        if field.value.and_then(InputValue::as_str) == Some("bad") {
            return Err(field.reject("The :attribute field is bad."));
        }
        Ok(())
    }
}

#[derive(Debug, Default, Component)]
pub struct Vault {
    #[validate(required, Spy)]
    pub name: String,
    #[locked]
    pub plan: String,
    pub note: Option<Note>,
    pub kept: Option<ModelKey<Note>>,
    pin: String,
    #[validate(lte(limit))]
    pub amount: i64,
    #[validate(min_value(0))]
    #[locked]
    pub limit: i64,
}

#[component(name = "r3.vault")]
impl Vault {
    fn mount(&mut self, note: Note) {
        self.plan = "enterprise-plan".to_owned();
        self.pin = "4711-private".to_owned();
        self.limit = 5000;
        self.kept = Some(ModelKey::new(&note));
        self.note = Some(note);
    }

    fn hydrate(&mut self) {
        self.pin = "4711-private".to_owned();
    }

    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await
    }
}

#[laravel::test(app = round3_app)]
async fn ok_rules_see_every_public_property_and_the_page_sees_only_messages(
    app: Application,
) -> laravel::Result<()> {
    let note = create!(Note {
        title: "Mine",
        secret: "the-notes-secret"
    })
    .await?;
    let mut vault = Livewire::test::<Vault>(&app).with("note", note.id).await;
    vault.assert_ok();
    SPIED.lock().unwrap().clear();
    vault.set("name", "bad").await.assert_ok();
    vault.set("amount", 9000).await.assert_ok();
    vault.call("save", ()).await.assert_ok();
    let spied = SPIED.lock().unwrap().join("\n");
    let response = vault.response().unwrap().text();
    let errors = format!("{:?}", vault.errors());
    eprintln!("rule input: {}", spied.lines().next().unwrap_or_default());
    eprintln!("errors: {errors}");
    assert!(
        spied.contains("the-notes-secret") && spied.contains("enterprise-plan"),
        "the rules don't see the model's fields or the locked property: {spied}"
    );
    assert!(
        !spied.contains("4711-private"),
        "a private field is rule input: {spied}"
    );
    assert!(
        !response.contains("the-notes-secret") && !response.contains("4711-private"),
        "what only the server and its rules see reached the page: {response}"
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Persistent middleware: a type without fields, told apart by its whole type.

#[derive(Debug, Clone, Copy)]
struct RequireRole3(&'static str);

impl Middleware for RequireRole3 {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let role = request
            .session()
            .ok()
            .and_then(|session| session.get::<String>("role"));
        if role.as_deref() != Some(self.0) {
            return Err(laravel::abort(403));
        }
        Ok(next.run(request).await)
    }
}

pub trait RoleName: Send + Sync + 'static {
    const NAME: &'static str;
}

#[derive(Debug, Clone, Copy)]
pub struct Admin;

impl RoleName for Admin {
    const NAME: &'static str = "admin";
}

#[derive(Debug, Clone, Copy)]
pub struct Editor;

impl RoleName for Editor {
    const NAME: &'static str = "editor";
}

/// A role check whose role is a type parameter: no fields, one type for each role.
#[derive(Debug)]
pub struct Gate<R>(PhantomData<fn() -> R>);

impl<R> Gate<R> {
    const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<R> Clone for Gate<R> {
    fn clone(&self) -> Self {
        Self(PhantomData)
    }
}

static GATE_RUNS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

impl<R: RoleName> Middleware for Gate<R> {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        GATE_RUNS.lock().unwrap().push(R::NAME);
        let role = request
            .session()
            .ok()
            .and_then(|session| session.get::<String>("role"));
        let allowed = match R::NAME {
            "admin" => role.as_deref() == Some("admin"),
            _ => matches!(role.as_deref(), Some("admin" | "editor")),
        };
        if !allowed {
            return Err(laravel::abort(403));
        }
        Ok(next.run(request).await)
    }
}

async fn set_role(Params(role): Params<String>, request: Request) -> laravel::Result<&'static str> {
    let session = request.session()?;
    if role == "none" {
        session.forget("role");
    } else {
        session.put("role", role);
    }
    Ok("role set")
}

static PURGES: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Default, Component)]
pub struct GatedPanel {
    pub purges: u32,
}

#[component(name = "r3.gated-panel")]
impl GatedPanel {
    #[action]
    fn purge(&mut self) {
        PURGES.fetch_add(1, Ordering::SeqCst);
        self.purges += 1;
    }
}

#[test]
fn ok_a_middleware_with_settings_cant_be_persistent() {
    let refused = std::panic::catch_unwind(|| {
        LivewireServiceProvider::new().persistent_middleware(RequireRole3("editor"))
    });
    assert!(
        refused.is_err(),
        "R2-PM1: the provider took `RequireRole3(\"editor\")` as persistent middleware"
    );
    // A group and a tower layer with settings have fields too.
    let group = std::panic::catch_unwind(|| {
        LivewireServiceProvider::new().persistent_middleware(laravel::http::MiddlewareGroup::new())
    });
    assert!(group.is_err(), "a middleware group was taken as persistent");
    // A type without fields, and a tuple of them, pass.
    let _ = LivewireServiceProvider::new()
        .persistent_middleware(Gate::<Admin>::new())
        .persistent_middleware((Gate::<Admin>::new(), Gate::<Editor>::new()));
}

#[laravel::test(app = round3_app)]
async fn ok_generic_persistent_middleware_is_told_apart_by_its_parameter(app: Application) {
    // The provider made `Gate<Editor>` persistent. The editors' page has it: an update runs it.
    let login = app.get("/r3/role/editor").await;
    let page = app.get("/r3/editor").with_cookies_from(&login).await;
    page.assert_ok();
    let snapshot = snapshot_attribute(&page.text());
    let logout = app.get("/r3/role/none").with_cookies_from(&page).await;
    GATE_RUNS.lock().unwrap().clear();
    let purges = PURGES.load(Ordering::SeqCst);
    let response = post(
        &app,
        &logout,
        &[component(
            &snapshot,
            "{}",
            &json!([call("purge", json!([]))]),
        )],
    )
    .await;
    assert_eq!(status(&response), 403);
    assert_eq!(*GATE_RUNS.lock().unwrap(), ["editor"]);
    assert_eq!(PURGES.load(Ordering::SeqCst), purges);

    // The admins' page has `Gate<Admin>`, another type, which nobody made persistent: an update
    // of it runs no gate at all, and above all not the editors'.
    let login = app.get("/r3/role/admin").await;
    let page = app.get("/r3/admin").with_cookies_from(&login).await;
    page.assert_ok();
    let snapshot = snapshot_attribute(&page.text());
    let demoted = app.get("/r3/role/editor").with_cookies_from(&page).await;
    GATE_RUNS.lock().unwrap().clear();
    let response = post(
        &app,
        &demoted,
        &[component(
            &snapshot,
            "{}",
            &json!([call("purge", json!([]))]),
        )],
    )
    .await;
    let runs = GATE_RUNS.lock().unwrap().clone();
    eprintln!(
        "gate: an update of the admins' page by an editor answered {} after running {runs:?}",
        status(&response)
    );
    assert!(
        runs.is_empty(),
        "an update of a page with Gate<Admin> ran {runs:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// LIVEWIRE_MAX_MOUNTS, with its default of 1000.

#[derive(Debug, Default, Component)]
pub struct Fan {
    pub count: u32,
}

#[component(name = "r3.fan")]
impl Fan {}

#[derive(Debug, Default, Component)]
pub struct Leaf3 {}

#[component(name = "r3.leaf")]
impl Leaf3 {}

#[laravel::test(app = round3_app)]
async fn ok_a_request_mounts_a_thousand_components_at_most(app: Application) {
    let started = Instant::now();
    Livewire::test::<Fan>(&app)
        .with("count", 999)
        .await
        .assert_ok();
    let full = started.elapsed();
    let started = Instant::now();
    Livewire::test::<Fan>(&app)
        .with("count", 1000)
        .await
        .assert_status(500);
    eprintln!(
        "mounts: 1000 in {full:?}; the 1001st refused after {:?}",
        started.elapsed()
    );

    // One update request with two components shares the count: 600 and 600 are too many...
    let first = app.get("/r3/fan").await;
    first.assert_ok();
    let second = app.get("/r3/fan").with_cookies_from(&first).await;
    second.assert_ok();
    let grow = |page: &TestResponse, count: u32| {
        component(
            &snapshot_attribute(&page.text()),
            &format!(r#"{{"count":{count}}}"#),
            &json!([]),
        )
    };
    let both = post(&app, &second, &[grow(&first, 600), grow(&second, 600)]).await;
    assert_eq!(status(&both), 500, "two components shared no count");
    // ...and 600 and 400 are a thousand.
    let started = Instant::now();
    let both = post(&app, &second, &[grow(&first, 600), grow(&second, 400)]).await;
    both.assert_ok();
    eprintln!(
        "mounts: an update that mounts 1000 children answered {} bytes in {:?}",
        both.text().len(),
        started.elapsed()
    );
}

// ---------------------------------------------------------------------------------------------
// Observations: a list of models under several spellings of one key, and what many small
// updates of one large property cost.

#[laravel::test(app = round3_app)]
async fn ok_a_list_of_models_takes_one_record_once_under_several_spellings(
    app: Application,
) -> laravel::Result<()> {
    create!(crate::support::Post {
        title: "Hello",
        body: "Body",
        secret: "s"
    })
    .await?;
    let mut gallery = Livewire::test::<crate::review::Gallery>(&app).await;
    gallery
        .call("pick", json!([[1, "1", "01", " 1", "+1", 1.0]]))
        .await;
    // One record, however often and however its key is spelled.
    assert_eq!(status(gallery.response().unwrap()), 200);
    assert_eq!(gallery.effects()["returns"][0], json!(1));
    Ok(())
}

#[derive(Debug, Default, Component)]
pub struct Big {
    pub items: Vec<String>,
}

#[component(name = "r3.big")]
impl Big {}

#[laravel::test(app = round3_app)]
async fn obs_many_small_updates_of_a_large_property(app: Application) {
    let items: Vec<String> = (0..4000).map(|index| format!("{index:0>100}")).collect();
    let mut big = Livewire::test::<Big>(&app).with("items", &items).await;
    big.assert_ok();
    let size = big.snapshot().map_or(0, str::len);
    let started = Instant::now();
    big.set("items.0", "x").await.assert_ok();
    let one = started.elapsed();
    let mut updates = serde_json::Map::new();
    for index in 0..250 {
        updates.insert(format!("items.{index}"), json!("y"));
    }
    let started = Instant::now();
    big.update(updates, Vec::new()).await.assert_ok();
    eprintln!(
        "obs: a {size}-byte snapshot: 1 update in {one:?}, 250 updates of the same property in {:?}",
        started.elapsed()
    );
}

// ---------------------------------------------------------------------------------------------
// What a fresh install found: a model argument of the wrong shape from the page failed the
// request with a 500 and an error in the log, where every other argument that doesn't fit is a
// 400.

#[laravel::test(app = round3_app)]
async fn a_model_argument_of_the_wrong_shape_is_a_400(app: Application) -> laravel::Result<()> {
    create!(Note {
        title: "Mine",
        secret: "s"
    })
    .await?;

    // One model: its key is text or a number.
    let mut reader = Livewire::test::<NoteReader>(&app).await;
    reader.assert_ok();
    for params in [
        json!([null]),
        json!([{ "id": 1 }]),
        json!([[1]]),
        json!([true]),
        json!([]),
    ] {
        reader.call("touch", params.clone()).await;
        assert_eq!(
            status(reader.response().unwrap()),
            400,
            "touch{params} should be refused as an argument that doesn't fit"
        );
    }
    // (A call that fits isn't made here: another test counts the calls of `touch`.)

    // A list of models: a list of keys, or nothing.
    let mut gallery = Livewire::test::<crate::review::Gallery>(&app).await;
    gallery.assert_ok();
    for params in [
        json!([5]),
        json!(["x"]),
        json!([{ "a": 1 }]),
        json!([[[1]]]),
        json!([[{ "id": 1 }]]),
        json!([[null]]),
    ] {
        gallery.call("pick", params.clone()).await;
        assert_eq!(
            status(gallery.response().unwrap()),
            400,
            "pick{params} should be refused as an argument that doesn't fit"
        );
    }
    gallery.call("pick", json!([null])).await.assert_ok();
    gallery.call("pick", json!([[]])).await.assert_ok();
    Ok(())
}
