//! Security review, round 5: laravel-livewire 0.3.0 at 2293df0. Each `r5_*` test asserts what a
//! safe implementation does, so a failing one is a finding; `ok_*` tests are checks that came
//! out sound, and `obs_*` tests print what happens without judging it.
//!
//! Run in a worktree at 2293df0 with `mod round5;` added to `tests/integration/main.rs`:
//! `cargo test -p laravel-livewire --test integration round5:: -- --nocapture --test-threads=1`.

#![allow(
    dead_code,
    missing_docs,
    clippy::unused_self,
    clippy::needless_pass_by_value,
    clippy::unused_async
)]

use laravel::Application;
use laravel::routing::RouteModel;
use laravel::url::RouteParam;
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Livewire, LivewireServiceProvider, Paginators};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

fn create() -> Application {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env(
            "APP_KEY",
            "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=",
        )
        .with_providers(|providers| {
            providers.add(LivewireServiceProvider::new());
        })
        .create()
}

// ---------------------------------------------------------------------------------------------
// LW-9: a model whose route key is empty or "of zeros" is taken for one that isn't saved. A route
// key can be any column (`#[model(route_key = "code")]`): a bank's head office is branch 000.

/// Branches by their code, as a bank numbers them.
#[derive(Debug, Clone, Serialize)]
pub struct B5Branch {
    pub code: String,
}

impl RouteModel for B5Branch {
    const PARAMETER: &'static str = "branch";

    type Key = String;

    async fn find(key: String) -> laravel::Result<Option<Self>> {
        Ok(["000", "101", "-", "00"]
            .contains(&key.as_str())
            .then_some(Self { code: key }))
    }
}

impl RouteParam for B5Branch {
    fn to_route_param(&self) -> String {
        self.code.clone()
    }
}

/// Rows by their number, where row 0 is in the table.
#[derive(Debug, Clone, Serialize)]
pub struct B5Row {
    pub id: i64,
}

impl RouteModel for B5Row {
    const PARAMETER: &'static str = "row";

    type Key = i64;

    async fn find(key: i64) -> laravel::Result<Option<Self>> {
        Ok((0..10).contains(&key).then_some(Self { id: key }))
    }
}

impl RouteParam for B5Row {
    fn to_route_param(&self) -> String {
        self.id.to_string()
    }
}

#[derive(Debug, Default, Component)]
pub struct B5Branches {
    pub head_office: Option<B5Branch>,
    pub all: Vec<B5Branch>,
    pub row: Option<B5Row>,
}

#[component(name = "b5.branches")]
impl B5Branches {
    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

fn status_of(testable: &laravel_livewire::Testable<B5Branches>) -> u16 {
    testable
        .response()
        .map_or(0, |response| response.status().as_u16())
}

#[laravel::test(app = create)]
async fn r5_a_record_whose_key_is_zeros_or_dashes_is_a_record(app: Application) {
    let mut wrong = Vec::new();

    // A list of branches with the head office, or a branch whose code is a dash: every page
    // that shows the list fails, for everyone who opens it.
    for codes in [
        json!(["101"]),
        json!(["101", "000"]),
        json!(["-"]),
        json!(["00"]),
    ] {
        let list = Livewire::test::<B5Branches>(&app)
            .with("all", codes.clone())
            .await;
        eprintln!("obs: branches {codes}: {}", status_of(&list));
        if status_of(&list) != 200 {
            wrong.push(format!(
                "a list of the stored branches {codes} answered {}",
                status_of(&list)
            ));
        }
    }

    // One branch in an `Option`: after a request it is gone.
    for code in ["101", "000", "-"] {
        let mut one = Livewire::test::<B5Branches>(&app)
            .with("head_office", code)
            .await;
        let mounted = status_of(&one);
        one.refresh().await;
        let after = one.get::<Value>("head_office");
        eprintln!(
            "obs: head office {code}: {mounted}, then {} with {after:?}",
            status_of(&one)
        );
        if after.as_ref().is_none_or(Value::is_null) {
            wrong.push(format!(
                "the stored branch {code} became nothing after one request"
            ));
        }
    }

    // Row 0 of a table with integer keys: what a new record has, so it travels as none
    // (documented: printed only).
    let mut zero = Livewire::test::<B5Branches>(&app).with("row", 0).await;
    let mounted = status_of(&zero);
    zero.refresh().await;
    eprintln!(
        "obs: the stored row 0: {mounted}, then {} with {:?}",
        status_of(&zero),
        zero.get::<Value>("row")
    );

    assert!(wrong.is_empty(), "{wrong:#?}");
}

// ---------------------------------------------------------------------------------------------
// LW-11: form objects checked on their own, beside a list of forms, an optional form and a
// plain property, under names for the browser.

#[derive(
    Debug, Clone, Default, Serialize, Deserialize, laravel::validation::Validate, Wireable,
)]
pub struct B5Post {
    #[validate(required, max_length(5))]
    pub title: String,
    #[validate(required)]
    pub body: String,
}

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct B5Editor {
    #[validate]
    pub post_form: B5Post,
    #[validate]
    pub drafts: Vec<B5Post>,
    #[validate]
    pub maybe: Option<B5Post>,
    #[validate(required)]
    pub author_name: String,
    pub saved: u32,
}

#[component(name = "b5.editor", rename_all = "camelCase")]
impl B5Editor {
    #[action]
    async fn save(&mut self) -> laravel::Result<()> {
        self.validate().await?;
        self.saved += 1;
        Ok(())
    }

    #[action]
    async fn save_title(&mut self) -> laravel::Result<()> {
        self.validate_only("post_form.title").await?;
        self.saved += 1;
        Ok(())
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

fn fields(editor: &laravel_livewire::Testable<B5Editor>) -> Vec<String> {
    editor.errors().fields().map(str::to_owned).collect()
}

#[laravel::test(app = create)]
async fn ok_form_objects_are_checked_with_everything_else(app: Application) {
    let mut editor = Livewire::test::<B5Editor>(&app)
        .with("postForm", json!({ "title": "far too long", "body": "" }))
        .with("drafts", json!([{ "title": "", "body": "" }]))
        .with("maybe", json!({ "title": "", "body": "x" }))
        .await;
    editor.assert_ok();

    editor.call("save", ()).await.assert_ok();
    let all = fields(&editor);
    eprintln!(
        "obs: validate(): {all:?}, saved {:?}",
        editor.get::<u32>("saved")
    );
    for field in [
        "postForm.title",
        "postForm.body",
        "drafts.0.title",
        "drafts.0.body",
        "maybe.title",
        "authorName",
    ] {
        assert!(
            all.iter().any(|key| key == field),
            "no error for {field}: {all:?}"
        );
    }
    assert_eq!(editor.get::<u32>("saved"), Some(0));

    // One field of the form, by its Rust path: only its messages change.
    editor.call("saveTitle", ()).await.assert_ok();
    eprintln!(
        "obs: validate_only(post_form.title): {:?}, saved {:?}",
        fields(&editor),
        editor.get::<u32>("saved")
    );
    assert_eq!(editor.get::<u32>("saved"), Some(0));

    // An update of a form's field is checked as it comes, under the browser's name.
    editor.set("postForm.title", "short").await.assert_ok();
    eprintln!("obs: after postForm.title = short: {:?}", fields(&editor));
    assert!(!fields(&editor).iter().any(|key| key == "postForm.title"));

    // With every field right, both save.
    editor
        .set("postForm.body", "text")
        .await
        .set("drafts", json!([{ "title": "a", "body": "b" }]))
        .await
        .set("maybe", Value::Null)
        .await
        .set("authorName", "ann")
        .await;
    editor.call("save", ()).await.assert_ok();
    eprintln!(
        "obs: everything right: {:?}, saved {:?}",
        fields(&editor),
        editor.get::<u32>("saved")
    );
    assert_eq!(editor.get::<u32>("saved"), Some(1));
}

// ---------------------------------------------------------------------------------------------
// LW-7: what `gotoPage` takes now.

#[derive(Debug, Default, Component)]
pub struct B5Pages {
    pub paginators: Paginators,
}

#[component(name = "b5.pages", pagination)]
impl B5Pages {
    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

#[laravel::test(app = create)]
async fn ok_a_page_is_a_number_from_one_to_the_largest_page(app: Application) {
    let mut seen = Vec::new();
    for sent in [
        json!(2.5),
        json!("2.5"),
        json!(" 7 "),
        json!("1e9"),
        json!("1e10"),
        json!("-3"),
        json!(-1e300),
        json!(1e300),
        json!(u64::MAX),
        json!("18446744073709551616"),
        json!("99999999999999999999999999999999999999999"),
        json!("abc"),
        json!("1e400"),
        json!("NaN"),
        json!("inf"),
        json!("infinity"),
        json!("0x10"),
        json!(""),
        json!(true),
        json!(null),
        json!([3]),
        json!({ "a": 1 }),
    ] {
        let mut pages = Livewire::test::<B5Pages>(&app).await;
        pages.call("gotoPage", [sent.clone()]).await;
        let status = pages
            .response()
            .map_or(0, |response| response.status().as_u16());
        let page = pages.get::<u64>("paginators.page");
        eprintln!("obs: gotoPage({sent}): {status}, page {page:?}");
        seen.push((sent, status, page));
    }
    for (sent, status, page) in &seen {
        assert!(
            (*status == 200 && page.is_some_and(|page| (1..=u64::from(u32::MAX)).contains(&page)))
                || *status == 400,
            "gotoPage({sent}) answered {status} with page {page:?}"
        );
    }
}
