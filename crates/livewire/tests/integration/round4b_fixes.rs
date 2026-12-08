//! What changed after the confirmation of the fourth review, where `round4b.rs` doesn't assert
//! it already: when `Paginators::page` reads the address, a file from a task of tokio's own,
//! and what a persistent middleware reads of the page's address and route on an update.

#![allow(
    dead_code,
    missing_docs,
    clippy::unused_self,
    clippy::needless_pass_by_value
)]

use std::sync::Mutex;

use laravel::Application;
use laravel::http::{Middleware, Next, Request, Response};
use laravel::testing::prelude::*;
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Download, Livewire, LivewireServiceProvider, Paginators};
use serde_json::json;

use crate::{payload, snapshot_attribute};

fn create() -> Application {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env(
            "APP_KEY",
            "base64:bGl2ZXdpcmUtdGVzdHMta2V5LWZvci1zbmFwc2hvdHM=",
        )
        .with_providers(|providers| {
            providers.add(LivewireServiceProvider::new().persistent_middleware(Seen));
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route
                    .get("/f4b/seen/{tenant}", laravel_livewire::page::<F4bPanel>)
                    .middleware(Seen);
            });
        })
        .create()
}

// ---------------------------------------------------------------------------------------------
// `Paginators::page` reads the address in `boot`, `mount` and `booted`, and nowhere after.

#[derive(Debug, Default, Component)]
pub struct F4bPages {
    pub paginators: Paginators,
}

#[component(name = "f4b.pages")]
impl F4bPages {
    fn boot(&mut self) {
        self.paginators.page("in_boot");
    }

    fn mount(&mut self) {
        self.paginators.page("in_mount");
    }

    fn booted(&mut self) {
        self.paginators.page("in_booted");
    }

    /// Nobody opens the paginator of `booted` past page 4.
    fn authorize(&self, _attempt: &Attempt) -> bool {
        self.paginators.current("in_booted") <= 4
    }

    fn rendering(&mut self) {
        self.paginators.page("in_rendering");
    }

    #[action]
    fn ask(&mut self, name: String) -> u64 {
        self.paginators.page(&name)
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

#[laravel::test(app = create)]
async fn a_new_paginator_takes_its_page_from_the_address_until_authorize_runs(app: Application) {
    let mount = |booted: &str| {
        Livewire::test::<F4bPages>(&app)
            .with_query("in_boot", "2")
            .with_query("in_mount", "3")
            .with_query("in_booted", booted)
            .with_query("in_rendering", "5")
            .with_request(|request| {
                request.header("referer", "http://localhost/f4b/pages?in_action=6&page=7")
            })
    };
    let mut pages = mount("4").await;
    pages.assert_ok().assert_set(
        "paginators",
        json!({ "in_boot": 2, "in_booted": 4, "in_mount": 3, "in_rendering": 1, "page": 1 }),
    );

    // An update reads no page from the address that it brings as its `Referer`.
    pages
        .call("ask", ["in_action"])
        .await
        .assert_ok()
        .assert_returned(1);
    pages
        .call("ask", ["in_mount"])
        .await
        .assert_ok()
        .assert_returned(3);

    // `authorize` runs after `booted`, and sees the page that the address gave there.
    mount("9").await.assert_forbidden();
}

// ---------------------------------------------------------------------------------------------
// A file from a task of tokio's own: refused with the same error as from a task of the
// framework's, and no panic for want of the application.

#[derive(Debug, Default, Component)]
pub struct F4bTask {}

#[component(name = "f4b.task")]
impl F4bTask {
    /// Sends a file from a task of tokio's, and answers with what the task was told.
    #[action]
    async fn file_from_tokio(&mut self) -> laravel::Result<String> {
        let me = laravel_livewire::current()
            .ok_or_else(|| laravel::Error::msg("no component is running"))?;
        let sent = tokio::spawn(async move {
            me.download(Download::new("task.bin", "from a task"))
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?;
        Ok(sent.err().unwrap_or_default())
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

#[laravel::test(app = create)]
async fn a_file_from_a_task_of_tokios_own_is_refused(app: Application) {
    let mut task = Livewire::test::<F4bTask>(&app).await;
    task.assert_ok();
    task.call("file_from_tokio", ()).await.assert_ok();
    let told = task.effects()["returns"][0].as_str().unwrap_or_default();
    assert!(
        told.contains("comes from a task that the component started"),
        "{told}"
    );
    assert!(!task.effects().contains_key("download"));
}

// ---------------------------------------------------------------------------------------------
// What a persistent middleware reads on an update, beside the path: the URL without the page's
// query string, and the update endpoint's route.

/// What `Seen` read, one entry for each time it ran. One test reads it.
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[derive(Debug, Clone, Copy)]
pub struct Seen;

impl Middleware for Seen {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        SEEN.lock().unwrap().push(format!(
            "{} {} query={:?} route_is_update={} tenant={:?}",
            request.method(),
            request.full_url(),
            request.uri().query(),
            request.route_is(laravel_livewire::update),
            request.route("tenant"),
        ));
        Ok(next.run(request).await)
    }
}

#[derive(Debug, Default, Component)]
pub struct F4bPanel {
    pub runs: u32,
}

#[component(name = "f4b.panel")]
impl F4bPanel {
    #[action]
    fn run(&mut self) {
        self.runs += 1;
    }

    fn render(&self) -> View {
        view("livewire.f4.plain", data! {})
    }
}

#[laravel::test(app = create)]
async fn a_persistent_middleware_reads_the_pages_path_and_the_update_endpoints_route(
    app: Application,
) {
    SEEN.lock().unwrap().clear();
    let page = app.get("/f4b/seen/acme?x=1").await;
    page.assert_ok();
    let update = app
        .post("/livewire/update")
        .with_cookies_from(&page)
        .json(payload(
            &snapshot_attribute(&page.text()),
            json!({}),
            json!([{ "path": "", "method": "run", "params": [] }]),
        ))
        .await;
    update.assert_ok();
    let seen = SEEN.lock().unwrap().clone();
    assert_eq!(
        seen,
        [
            "GET http://localhost/f4b/seen/acme?x=1 query=Some(\"x=1\") route_is_update=false \
             tenant=Some(\"acme\")",
            "GET http://localhost/f4b/seen/acme query=None route_is_update=true tenant=None",
        ]
    );
}
