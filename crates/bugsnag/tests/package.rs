//! The crate inside a booted application: what is reported, how it is described, and what
//! reaches Bugsnag's API.

use laravel::console::{Console, command};
use laravel::container::Registrar;
use laravel::foundation::{ApplicationBuilder, ServiceProvider};
use laravel::http::client;
use laravel::prelude::*;
use laravel::task;
use laravel::testing::prelude::*;
use laravel_bugsnag::{
    Breadcrumb, BreadcrumbType, Bugsnag, BugsnagConfig, BugsnagServiceProvider, BuildInfo, Event,
    FeatureFlag, NotifyLevel, Severity, User,
};
use serde_json::{Value, json};

const API_KEY: &str = "0123456789abcdef0123456789abcdef";

#[derive(Debug, thiserror::Error)]
enum PaymentError {
    #[error("The card was declined: {reason}")]
    Declined { reason: String },
    #[error("The receipt couldn't be saved")]
    Receipt(#[from] std::io::Error),
}

#[derive(Debug, thiserror::Error)]
#[error("Too many requests")]
struct RateLimited;

fn declined(reason: &str) -> PaymentError {
    PaymentError::Declined {
        reason: reason.to_owned(),
    }
}

const FAILS_AT: u32 = line!() + 2;
async fn fails() -> laravel::Result<&'static str> {
    Err(declined("stolen").into())
}

const PANICS_AT: u32 = line!() + 2;
async fn panics() -> &'static str {
    panic!("the disk is full")
}

async fn reports() -> &'static str {
    laravel::report(declined("soft"));
    "carried on"
}

async fn reports_then_fails() -> laravel::Result<&'static str> {
    laravel::report(declined("first"));
    Err(declined("second").into())
}

async fn receipt() -> laravel::Result<&'static str> {
    std::fs::write("/nonexistent/receipts/1.txt", "paid")
        .map_err(PaymentError::Receipt)
        .context("the order `1042` can't be finished")?;

    Ok("saved")
}

async fn missing() -> laravel::Result<&'static str> {
    laravel::abort!(404);
}

async fn limited() -> laravel::Result<&'static str> {
    Err(RateLimited.into())
}

async fn order() -> laravel::Result<&'static str> {
    Err(declined("for the order").into())
}

async fn trail() -> laravel::Result<&'static str> {
    tracing::info!(cart = 3, "Cart loaded");
    laravel_bugsnag::leave_breadcrumb("Coupon applied");
    laravel_bugsnag::leave_breadcrumb_with(
        Breadcrumb::new("Cart updated", BreadcrumbType::State).with("api_token", "tok_123"),
    );
    client::get("https://rates.example.com/latest?api_key=abc").await?;
    laravel::report(declined("on the way"));

    Err(declined("at the end").into())
}

async fn described() -> laravel::Result<&'static str> {
    laravel_bugsnag::set_user(User::new(42).name("Sara Lee").email("sara@example.com"));
    laravel_bugsnag::set_context("checkout");
    laravel_bugsnag::add_metadata("account", "plan", "pro");
    laravel_bugsnag::add_metadata("account", "password", "hunter2");
    laravel_bugsnag::add_metadata("scratch", "note", "taken back below");
    laravel_bugsnag::clear_metadata("scratch");
    laravel_bugsnag::add_feature_flag("new-checkout", None);
    laravel_bugsnag::add_feature_flag("pricing", Some("a"));
    laravel_bugsnag::add_feature_flag("pricing", Some("b"));
    laravel_bugsnag::add_feature_flag("old", None);
    laravel_bugsnag::clear_feature_flag("old");

    Err(declined("with everything said").into())
}

async fn in_context() -> laravel::Result<&'static str> {
    laravel::context::add("tenant", "acme");
    laravel::context::add("user.id", 7);

    Err(declined("for a tenant").into())
}

const NOTIFIED_AT: u32 = line!() + 10;
async fn by_hand() -> &'static str {
    laravel_bugsnag::notify(declined("and reported by hand"));
    laravel_bugsnag::notify_with(declined("and played down"), |event| {
        event.set_severity(Severity::Info);
        event.add_metadata("order", "id", 1042);
        event.set_grouping_hash("checkout-declines");
    });
    // A status that the error handler doesn't report still goes when you say so.
    laravel_bugsnag::notify(laravel::abort(404));
    laravel_bugsnag::notify_error("StockMismatch", "SKU-1 is sold out in the warehouse");

    "notified"
}

async fn logs() -> &'static str {
    tracing::info!("Asking the warehouse");
    tracing::warn!(attempt = 2, "The warehouse is slow");
    tracing::error!(order = 7, "The warehouse didn't answer");

    "logged"
}

async fn background() -> laravel::Result<&'static str> {
    task::background(async { Err(declined("in the background").into()) })?;

    Ok("started")
}

async fn stage(bugsnag: Inject<Bugsnag>) -> String {
    format!("{} {}", bugsnag.release_stage(), bugsnag.should_notify())
}

async fn session() -> &'static str {
    laravel_bugsnag::start_session();
    laravel_bugsnag::notify_error("First", "one");
    laravel_bugsnag::notify_error("Second", "two");

    "counted"
}

/// Fail on purpose.
#[command("orders:explode")]
pub async fn explode(console: &mut Console) -> laravel::Result<()> {
    console.info("About to fail.");

    Err(declined("in a command").into())
}

/// Report an error and carry on.
#[command("orders:carry-on")]
pub async fn carry_on(console: &mut Console) -> laravel::Result<()> {
    laravel::report(declined("but the command carried on"));
    console.success("Carried on.");

    Ok(())
}

async fn reconcile() -> laravel::Result<()> {
    Err(declined("in a scheduled task").into())
}

/// Registers the commands of this test file.
struct TestProvider;

impl ServiceProvider for TestProvider {
    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
    }
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env("BUGSNAG_API_KEY", API_KEY)
        .with_providers(|providers| {
            providers.add(BugsnagServiceProvider);
            providers.add(TestProvider);
        })
        .with_schedule(|schedule, _| {
            schedule.call(reconcile).every_minute();
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/fails", fails);
                route.get("/panics", panics);
                route.get("/reports", reports);
                route.get("/both", reports_then_fails);
                route.get("/receipt", receipt);
                route.get("/missing", missing);
                route.get("/limited", limited);
                route.get("/orders/{order}", order);
                route.get("/trail", trail);
                route.get("/described", described);
                route.get("/context", in_context);
                route.get("/by-hand", by_hand);
                route.get("/logs", logs);
                route.get("/background", background);
                route.get("/stage", stage);
                route.get("/session", session);
            });
        })
}

fn create() -> Application {
    configure().create()
}

/// The one event a test expects.
#[track_caller]
fn only(events: Vec<Event>) -> Event {
    assert_eq!(events.len(), 1, "expected one event, got {events:#?}");

    events.into_iter().next().unwrap()
}

fn names(event: &Event) -> Vec<&str> {
    event
        .breadcrumbs
        .iter()
        .map(|breadcrumb| breadcrumb.name.as_str())
        .collect()
}

#[laravel::test(app = create)]
async fn an_error_a_handler_returns_is_reported_as_unhandled(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/fails").await.assert_server_error();

    let event = only(bugsnag.events());
    assert_eq!(event.error_class(), "package::PaymentError");
    assert_eq!(event.message(), "The card was declined: stolen");
    assert!(event.unhandled);
    assert_eq!(event.severity, Severity::Error);
    assert_eq!(event.severity_reason.kind, "unhandledExceptionMiddleware");
    assert_eq!(
        event.severity_reason.attributes["framework"],
        "Laravel Rust"
    );
    assert_eq!(event.context.as_deref(), Some("GET /fails"));
    assert_eq!(event.app.kind.as_deref(), Some("HTTP"));
    assert_eq!(event.app.release_stage, "testing");
    assert!(event.device.hostname.is_some());
    assert_eq!(event.device.os_name.as_deref(), Some(std::env::consts::OS));
    assert_eq!(
        event.metadata_value("device", "laravelRustVersion"),
        Some(&json!(laravel::VERSION))
    );

    let frames = &event.exceptions[0].stacktrace;
    assert!(!frames.is_empty());
    let frame = frames
        .iter()
        .find(|frame| frame.in_project)
        .expect("a frame of the application");
    assert!(frame.file.ends_with("tests/package.rs"), "{}", frame.file);
    assert_eq!(frame.line_number, FAILS_AT);

    assert!(
        event
            .original_error()
            .is_some_and(|error| error.is::<PaymentError>())
    );
}

#[laravel::test(app = create)]
async fn a_panic_is_reported_as_unhandled(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/panics").await.assert_server_error();

    let event = only(bugsnag.events());
    assert_eq!(event.error_class(), "Panic");
    assert_eq!(event.message(), "the disk is full");
    assert!(event.unhandled);
    assert_eq!(event.severity, Severity::Error);
    assert_eq!(event.severity_reason.kind, "unhandledPanic");
    assert_eq!(event.context.as_deref(), Some("GET /panics"));

    let frame = &event.exceptions[0].stacktrace[0];
    assert!(frame.file.ends_with("tests/package.rs"));
    assert_eq!(frame.line_number, PANICS_AT);
    assert!(frame.in_project);
}

#[laravel::test(app = create)]
async fn an_error_the_application_reports_and_carries_on_from_is_handled(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/reports")
        .await
        .assert_ok()
        .assert_see("carried on");

    let event = only(bugsnag.events());
    assert_eq!(event.message(), "The card was declined: soft");
    assert!(!event.unhandled);
    assert_eq!(event.severity, Severity::Warning);
    assert_eq!(event.severity_reason.kind, "handledException");
    assert_eq!(event.context.as_deref(), Some("GET /reports"));
}

#[laravel::test(app = create)]
async fn only_the_error_that_failed_the_request_is_unhandled(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/both").await.assert_server_error();

    let events = bugsnag.events();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].message(), "The card was declined: first");
    assert!(!events[0].unhandled);
    assert_eq!(events[1].message(), "The card was declined: second");
    assert!(events[1].unhandled);

    // The second one shows the first on its trail.
    let earlier = events[1]
        .breadcrumbs
        .iter()
        .find(|breadcrumb| breadcrumb.kind == BreadcrumbType::Error)
        .expect("the earlier error");
    assert_eq!(earlier.name, "package::PaymentError");
    assert_eq!(earlier.metadata["message"], "The card was declined: first");
    assert_eq!(earlier.metadata["unhandled"], false);
}

#[laravel::test(app = create)]
async fn expected_outcomes_are_not_reported(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/missing").await.assert_not_found();
    app.get("/no-such-route").await.assert_not_found();

    bugsnag.assert_nothing_notified();
}

#[laravel::test(app = create)]
async fn causes_become_exceptions_of_their_own(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/receipt").await.assert_server_error();

    let event = only(bugsnag.events());
    let exceptions = &event.exceptions;
    assert_eq!(exceptions.len(), 3);

    assert_eq!(exceptions[0].error_class, "package::PaymentError");
    assert_eq!(
        exceptions[0].message,
        "the order `1042` can't be finished: The receipt couldn't be saved"
    );
    assert_eq!(exceptions[1].error_class, "Receipt");
    assert_eq!(exceptions[1].message, "The receipt couldn't be saved");
    assert!(exceptions[1].stacktrace.is_empty());
    assert_eq!(exceptions[2].error_class, "std::io::Error");
    assert!(
        exceptions[2]
            .message
            .starts_with("No such file or directory")
    );
}

#[laravel::test(app = create)]
async fn the_request_comes_with_the_event_without_its_secrets(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/fails?token=abc&page=2")
        .header("authorization", "Bearer secret")
        .header("x-request-id", "req-42")
        .header("user-agent", "Tests/1.0")
        .header("referer", "http://localhost/cart?password=hunter2&step=1")
        .with_ip([203, 0, 113, 9])
        .await
        .assert_server_error();

    let event = only(bugsnag.events());
    let request = event.request.as_ref().expect("the request");

    assert_eq!(request.http_method.as_deref(), Some("GET"));
    assert_eq!(
        request.url.as_deref(),
        Some("http://localhost/fails?token=[FILTERED]&page=2")
    );
    assert_eq!(request.client_ip.as_deref(), Some("203.0.113.9"));
    assert_eq!(
        request.referer.as_deref(),
        Some("http://localhost/cart?password=[FILTERED]&step=1")
    );
    assert_eq!(request.headers["authorization"], "[FILTERED]");
    assert_eq!(request.headers["user-agent"], "Tests/1.0");
    assert_eq!(
        request.headers["referer"],
        "http://localhost/cart?password=[FILTERED]&step=1"
    );

    assert_eq!(
        event.metadata_value("request", "id"),
        Some(&json!("req-42"))
    );
    assert_eq!(
        event.metadata_value("request", "params"),
        Some(&json!({ "token": "[FILTERED]", "page": "2" }))
    );

    // Nobody said who the user is, so the client's address tells users apart.
    assert_eq!(event.user, Some(User::new("203.0.113.9")));

    // The event as it is sent has the same things under Bugsnag's names.
    let sent = event.to_json();
    assert_eq!(sent["request"]["clientIp"], "203.0.113.9");
    assert_eq!(sent["request"]["httpMethod"], "GET");
    assert!(sent["request"].get("params").is_none());
    assert!(sent["request"].get("id").is_none());
}

#[laravel::test(app = create)]
async fn a_request_is_named_by_its_route(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/orders/1042").await.assert_server_error();

    let event = only(bugsnag.events());
    assert_eq!(event.context.as_deref(), Some("GET /orders/{order}"));
    assert_eq!(
        event.metadata_value("request", "route"),
        Some(&json!("/orders/{order}"))
    );
}

#[laravel::test(app = create)]
async fn the_trail_leads_up_to_the_error(app: Application) {
    let _http = client::fake();
    let bugsnag = laravel_bugsnag::fake();

    app.get("/trail").await.assert_server_error();

    let events = bugsnag.events();
    assert_eq!(events.len(), 2);

    let last = &events[1];
    assert_eq!(last.message(), "The card was declined: at the end");
    assert_eq!(
        names(last),
        [
            "Request started",
            "Log info",
            "Coupon applied",
            "Cart updated",
            "HTTP request",
            "package::PaymentError",
        ]
    );

    let crumbs = &last.breadcrumbs;
    assert_eq!(crumbs[0].kind, BreadcrumbType::Navigation);
    assert_eq!(crumbs[0].metadata["method"], "GET");
    assert_eq!(crumbs[0].metadata["path"], "/trail");

    assert_eq!(crumbs[1].kind, BreadcrumbType::Log);
    assert_eq!(crumbs[1].metadata["message"], "Cart loaded");
    assert_eq!(crumbs[1].metadata["cart"], 3);
    assert_eq!(crumbs[1].metadata["target"], "package");

    assert_eq!(crumbs[2].kind, BreadcrumbType::Manual);
    assert_eq!(crumbs[3].kind, BreadcrumbType::State);
    assert_eq!(crumbs[3].metadata["api_token"], "[FILTERED]");

    assert_eq!(crumbs[4].kind, BreadcrumbType::Request);
    assert_eq!(crumbs[4].metadata["method"], "GET");
    assert_eq!(crumbs[4].metadata["status"], 200);
    // The framework takes the values off an outgoing URL's query string itself.
    let url = crumbs[4].metadata["url"].as_str().unwrap();
    assert!(url.starts_with("https://rates.example.com/latest"), "{url}");
    assert!(!url.contains("abc"), "{url}");

    assert_eq!(crumbs[5].kind, BreadcrumbType::Error);

    // The first event was made before the last breadcrumb was left.
    assert_eq!(names(&events[0]).len(), 5);
}

fn create_with_two_breadcrumbs() -> Application {
    configure()
        .with_env("BUGSNAG_MAX_BREADCRUMBS", "2")
        .create()
}

#[laravel::test(app = create_with_two_breadcrumbs)]
async fn an_event_carries_the_newest_breadcrumbs_only(app: Application) {
    let _http = client::fake();
    let bugsnag = laravel_bugsnag::fake();

    app.get("/trail").await.assert_server_error();

    let events = bugsnag.events();
    assert_eq!(names(&events[1]), ["HTTP request", "package::PaymentError"]);
}

#[laravel::test(app = create)]
async fn the_application_says_who_what_and_which_flags(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/described").await.assert_server_error();

    let event = only(bugsnag.events());
    assert_eq!(
        event.user,
        Some(User::new(42).name("Sara Lee").email("sara@example.com"))
    );
    assert_eq!(event.context.as_deref(), Some("checkout"));
    assert_eq!(event.metadata_value("account", "plan"), Some(&json!("pro")));
    assert_eq!(
        event.metadata_value("account", "password"),
        Some(&json!("[FILTERED]"))
    );
    assert!(!event.metadata.contains_key("scratch"));
    assert_eq!(
        event.feature_flags,
        [
            FeatureFlag::new("new-checkout"),
            FeatureFlag::with_variant("pricing", "b"),
        ]
    );

    let sent = event.to_json();
    assert_eq!(
        sent["user"],
        json!({ "id": "42", "name": "Sara Lee", "email": "sara@example.com" })
    );
    assert_eq!(
        sent["featureFlags"],
        json!([{ "featureFlag": "new-checkout" }, { "featureFlag": "pricing", "variant": "b" }])
    );
}

#[laravel::test(app = create)]
async fn the_contexts_values_come_along_and_name_the_user(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/context").await.assert_server_error();

    let event = only(bugsnag.events());
    assert_eq!(
        event.metadata_value("Laravel Context", "tenant"),
        Some(&json!("acme"))
    );
    assert_eq!(
        event.metadata_value("Laravel Context", "user.id"),
        Some(&json!(7))
    );
    assert_eq!(event.user, Some(User::new(7)));
}

fn create_bare() -> Application {
    configure()
        .with_env("BUGSNAG_USER", "false")
        .with_env("BUGSNAG_CALLBACKS", "false")
        .create()
}

#[laravel::test(app = create_bare)]
async fn the_request_the_context_and_the_user_can_be_left_out(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/context").await.assert_server_error();

    let event = only(bugsnag.events());
    assert_eq!(event.user, None);
    assert!(event.request.is_none());
    assert!(!event.metadata.contains_key("Laravel Context"));
    assert!(!event.metadata.contains_key("request"));
    // What happened still says where.
    assert_eq!(event.context.as_deref(), Some("GET /context"));
}

#[laravel::test(app = create)]
async fn errors_are_reported_by_hand(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/by-hand").await.assert_ok();

    let events = bugsnag.events();
    assert_eq!(events.len(), 4);

    assert_eq!(
        events[0].message(),
        "The card was declined: and reported by hand"
    );
    assert!(!events[0].unhandled);
    assert_eq!(events[0].severity, Severity::Warning);
    assert_eq!(events[0].severity_reason.kind, "handledException");

    assert_eq!(events[1].severity, Severity::Info);
    assert_eq!(events[1].severity_reason.kind, "userSpecifiedSeverity");
    assert_eq!(events[1].metadata_value("order", "id"), Some(&json!(1042)));
    assert_eq!(
        events[1].grouping_hash.as_deref(),
        Some("checkout-declines")
    );
    assert_eq!(events[1].to_json()["groupingHash"], "checkout-declines");
    // What one report adds stays with that report.
    assert!(!events[2].metadata.contains_key("order"));

    assert_eq!(events[2].message(), "Not Found");

    assert_eq!(events[3].error_class(), "StockMismatch");
    assert_eq!(events[3].message(), "SKU-1 is sold out in the warehouse");
    assert_eq!(events[3].severity_reason.kind, "handledError");
    assert!(events[3].original_error().is_none());
    let frame = &events[3].exceptions[0].stacktrace[0];
    assert!(frame.file.ends_with("tests/package.rs"));
    assert_eq!(frame.line_number, NOTIFIED_AT);

    for event in &events {
        assert_eq!(event.context.as_deref(), Some("GET /by-hand"));
    }
}

fn create_with_callbacks() -> Application {
    configure()
        .with_config(|config, _| {
            let bugsnag = config.section_mut::<BugsnagConfig>();

            bugsnag.on_error(|event| {
                event.add_metadata("deploy", "region", "eu-west-1");
                true
            });
            bugsnag.on_error(|event| !event.message().ends_with("soft"));
            bugsnag.on_error(|event| {
                if event
                    .original_error()
                    .is_some_and(|error| error.is::<RateLimited>())
                {
                    event.set_severity(Severity::Info);
                }
                true
            });
            bugsnag.on_error(|event| {
                assert!(event.error_class() != "Panic", "a callback that panics");
                true
            });
        })
        .create()
}

#[laravel::test(app = create_with_callbacks)]
async fn callbacks_change_and_discard_events(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/fails").await.assert_server_error();
    app.get("/reports").await.assert_ok();
    app.get("/limited").await.assert_server_error();
    app.get("/panics").await.assert_server_error();

    let events = bugsnag.events();
    assert_eq!(events.len(), 3, "the `soft` one is discarded");

    assert_eq!(
        events[0].metadata_value("deploy", "region"),
        Some(&json!("eu-west-1"))
    );
    assert_eq!(
        events[0].severity_reason.kind,
        "unhandledExceptionMiddleware"
    );

    assert_eq!(events[1].error_class(), "package::RateLimited");
    assert_eq!(events[1].severity, Severity::Info);
    assert_eq!(events[1].severity_reason.kind, "userCallbackSetSeverity");
    assert!(events[1].unhandled);

    // A callback that panics doesn't cost the event.
    assert_eq!(events[2].error_class(), "Panic");
}

fn create_discarding() -> Application {
    configure()
        .with_env("BUGSNAG_DISCARD_CLASSES", "package::RateLimited,/^Pan/")
        .create()
}

#[laravel::test(app = create_discarding)]
async fn some_error_types_are_never_reported(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/limited").await.assert_server_error();
    app.get("/panics").await.assert_server_error();
    app.get("/fails").await.assert_server_error();

    let event = only(bugsnag.events());
    assert_eq!(event.error_class(), "package::PaymentError");
}

fn create_for_other_stages() -> Application {
    configure()
        .with_env("BUGSNAG_NOTIFY_RELEASE_STAGES", "production,staging")
        .create()
}

#[laravel::test(app = create_for_other_stages)]
async fn a_release_stage_that_doesnt_report_reports_nothing(app: Application) {
    let http = client::fake();

    app.get("/fails").await.assert_server_error();
    app.get("/by-hand").await.assert_ok();
    app.get("/logs").await.assert_ok();
    app.get("/session").await.assert_ok();
    app.get("/stage").await.assert_see("testing false");
    app.command("orders:explode").await.assert_failed();
    laravel_bugsnag::flush().await;

    http.assert_nothing_sent();
}

#[laravel::test(app = create_for_other_stages)]
async fn the_fake_keeps_events_in_a_release_stage_that_doesnt_report(app: Application) {
    // Tests run in the `testing` stage, which an application that names its reporting stages
    // leaves out. A test that fakes Bugsnag still sees what the application reports.
    let http = client::fake();

    {
        let bugsnag = laravel_bugsnag::fake();

        app.get("/fails").await.assert_server_error();
        app.get("/session").await.assert_ok();
        app.get("/stage").await.assert_see("testing true");
        app.command("bugsnag:deploy").await.assert_successful();

        bugsnag
            .assert_notified(|event| event.unhandled && event.app.release_stage == "testing")
            .assert_notified_count(3);
        assert_eq!(bugsnag.sessions_started(), 1);
        assert_eq!(bugsnag.builds().len(), 1);
    }

    // Without the fake the stage is what it was.
    app.get("/stage").await.assert_see("testing false");
    app.get("/fails").await.assert_server_error();
    laravel_bugsnag::flush().await;
    http.assert_nothing_sent();
}

fn create_as_canary() -> Application {
    configure()
        .with_env("BUGSNAG_NOTIFY_RELEASE_STAGES", "production,canary")
        .with_env("BUGSNAG_RELEASE_STAGE", "canary")
        .with_env("BUGSNAG_APP_VERSION", "1.4.0")
        .with_env("BUGSNAG_APP_TYPE", "storefront")
        .with_env("BUGSNAG_HOSTNAME", "web-7")
        .create()
}

#[laravel::test(app = create_as_canary)]
async fn the_stage_version_type_and_hostname_can_be_set(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/stage").await.assert_see("canary true");
    app.get("/fails").await.assert_server_error();

    let sent = only(bugsnag.events()).to_json();
    assert_eq!(sent["app"]["releaseStage"], "canary");
    assert_eq!(sent["app"]["version"], "1.4.0");
    assert_eq!(sent["app"]["type"], "storefront");
    assert_eq!(sent["device"]["hostname"], "web-7");
    assert!(sent["app"]["duration"].is_u64());
}

fn create_without_a_key() -> Application {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_providers(|providers| {
            providers.add(BugsnagServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/fails", fails);
                route.get("/by-hand", by_hand);
                route.get("/stage", stage);
            });
        })
        .create()
}

#[laravel::test(app = create_without_a_key)]
async fn without_an_api_key_nothing_is_sent(app: Application) -> laravel::Result<()> {
    let http = client::fake();

    app.get("/fails").await.assert_server_error();
    app.get("/by-hand").await.assert_ok();
    app.get("/stage").await.assert_see("testing false");
    laravel_bugsnag::flush().await;

    http.assert_nothing_sent();

    // The build command says what is missing.
    app.command("bugsnag:deploy")
        .await
        .assert_failed()
        .assert_error_output_contains("Bugsnag has no API key");

    Ok(())
}

#[laravel::test(app = create_without_a_key)]
async fn the_fake_works_without_an_api_key(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/fails").await.assert_server_error();

    bugsnag
        .assert_notified(|event| event.unhandled && event.context.as_deref() == Some("GET /fails"))
        .assert_not_notified(|event| event.error_class() == "Panic")
        .assert_notified_count(1);
}

#[laravel::test(app = create)]
async fn a_logged_error_is_an_event_and_quieter_messages_are_its_trail(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/logs").await.assert_ok();
    // The event leaves the logging layer in a task of its own.
    task::sleep(20.milliseconds()).await;

    let event = only(bugsnag.events());
    assert_eq!(event.error_class(), "Log error");
    assert_eq!(event.message(), "The warehouse didn't answer");
    assert!(!event.unhandled);
    assert_eq!(event.severity, Severity::Error);
    assert_eq!(event.severity_reason.kind, "log");
    assert_eq!(event.severity_reason.attributes["level"], "error");
    assert_eq!(event.metadata_value("log", "order"), Some(&json!(7)));
    assert_eq!(
        event.metadata_value("log", "target"),
        Some(&json!("package"))
    );
    assert_eq!(event.context.as_deref(), Some("GET /logs"));
    assert_eq!(
        names(&event),
        ["Request started", "Log info", "Log warning"]
    );
    assert_eq!(event.breadcrumbs[2].metadata["attempt"], 2);

    let frame = &event.exceptions[0].stacktrace[0];
    assert!(frame.file.ends_with("tests/package.rs"));
    assert_eq!(frame.method, "package");
}

fn create_reporting_warnings() -> Application {
    configure()
        .with_config(|config, _| {
            config.section_mut::<BugsnagConfig>().logger_notify_level = Some(NotifyLevel::Warn);
        })
        .create()
}

#[laravel::test(app = create_reporting_warnings)]
async fn the_level_logged_messages_are_reported_from_can_be_lowered(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/logs").await.assert_ok();
    task::sleep(20.milliseconds()).await;

    let events = bugsnag.events();
    assert_eq!(events.len(), 2);
    bugsnag
        .assert_notified(|event| {
            event.error_class() == "Log warning" && event.severity == Severity::Warning
        })
        .assert_notified(|event| event.error_class() == "Log error");
}

fn create_without_logged_errors() -> Application {
    configure().with_env("BUGSNAG_LOGGER_LEVEL", "off").create()
}

#[laravel::test(app = create_without_logged_errors)]
async fn logged_messages_can_be_kept_as_trail_only(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/logs").await.assert_ok();
    task::sleep(20.milliseconds()).await;
    bugsnag.assert_nothing_notified();

    laravel_bugsnag::notify_error("After", "the logs");
    bugsnag.assert_notified_count(1);
}

#[laravel::test(app = create)]
async fn a_failed_command_is_unhandled_and_a_reported_error_in_one_is_not(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.command("orders:explode")
        .await
        .assert_failed()
        .assert_error_output_contains("The card was declined: in a command");
    app.command("orders:carry-on").await.assert_successful();

    let events = bugsnag.events();
    assert_eq!(events.len(), 2);

    assert!(events[0].unhandled);
    assert_eq!(events[0].severity_reason.kind, "unhandledException");
    assert_eq!(events[0].context.as_deref(), Some("orders:explode"));
    assert_eq!(events[0].app.kind.as_deref(), Some("Console"));
    assert_eq!(
        events[0].metadata_value("command", "name"),
        Some(&json!("orders:explode"))
    );
    assert_eq!(names(&events[0]), ["Command started"]);
    assert!(events[0].request.is_none());
    assert_eq!(events[0].user, None);

    assert!(!events[1].unhandled);
    assert_eq!(events[1].context.as_deref(), Some("orders:carry-on"));
}

#[laravel::test(app = create)]
async fn a_failed_scheduled_task_is_unhandled(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.command("schedule:run").await;

    let event = only(bugsnag.events());
    assert_eq!(
        event.message(),
        "The card was declined: in a scheduled task"
    );
    assert!(event.unhandled);
    assert_eq!(event.app.kind.as_deref(), Some("Console"));
    assert_eq!(event.context.as_deref(), Some("package::reconcile"));
    assert_eq!(
        event.metadata_value("task", "description"),
        Some(&json!("package::reconcile"))
    );
}

#[laravel::test(app = create)]
async fn background_work_that_fails_is_unhandled(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/background").await.assert_ok();
    task::sleep(20.milliseconds()).await;

    let event = only(bugsnag.events());
    assert_eq!(event.message(), "The card was declined: in the background");
    assert!(event.unhandled);
    assert_eq!(event.severity_reason.kind, "unhandledException");
    // It belongs to the request that started it.
    assert_eq!(event.context.as_deref(), Some("GET /background"));
    assert!(event.request.is_some());
}

fn create_capturing_sessions() -> Application {
    configure()
        .with_env("BUGSNAG_CAPTURE_SESSIONS", "true")
        .create()
}

#[laravel::test(app = create_capturing_sessions)]
async fn every_request_is_a_session_that_counts_its_events(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/both").await.assert_server_error();
    app.get("/stage").await.assert_ok();

    assert_eq!(bugsnag.sessions_started(), 2);

    let events = bugsnag.events();
    let first = events[0].session.as_ref().expect("a session");
    let second = events[1].session.as_ref().expect("a session");

    assert_eq!(first.id, second.id);
    assert_eq!((first.events.handled, first.events.unhandled), (1, 0));
    assert_eq!((second.events.handled, second.events.unhandled), (1, 1));
    assert!(first.started_at.ends_with(":00Z"), "{}", first.started_at);

    assert_eq!(
        events[1].to_json()["session"]["events"],
        json!({ "handled": 1, "unhandled": 1 })
    );
}

#[laravel::test(app = create)]
async fn a_session_can_be_started_by_hand(app: Application) {
    let bugsnag = laravel_bugsnag::fake();

    app.get("/fails").await.assert_server_error();
    assert_eq!(bugsnag.sessions_started(), 0);
    assert!(bugsnag.events()[0].session.is_none());

    app.get("/session").await.assert_ok();
    assert_eq!(bugsnag.sessions_started(), 1);

    let events = bugsnag.events();
    assert_eq!(events[1].session.as_ref().unwrap().events.handled, 1);
    assert_eq!(events[2].session.as_ref().unwrap().events.handled, 2);
}

/// What was sent to an address, as JSON.
fn sent_to(http: &client::HttpFake, host: &str) -> Vec<(client::Request, Value)> {
    http.sent()
        .into_iter()
        .filter(|request| request.url().contains(host))
        .map(|request| {
            let body = request.json::<Value>().expect("a JSON body");
            (request, body)
        })
        .collect()
}

#[laravel::test(app = create)]
async fn events_are_sent_the_way_bugsnags_api_asks(app: Application) {
    let http = client::fake();

    app.get("/fails?page=2").await.assert_server_error();
    laravel_bugsnag::flush().await;

    http.assert_sent_count(1);
    let (request, body) = sent_to(&http, "notify.bugsnag.com").remove(0);

    assert_eq!(request.method().as_str(), "POST");
    assert_eq!(request.url(), "https://notify.bugsnag.com/");
    assert_eq!(request.header("bugsnag-api-key"), Some(API_KEY));
    assert_eq!(request.header("bugsnag-payload-version"), Some("5"));
    assert_eq!(request.header("content-type"), Some("application/json"));

    // 2026-12-06T02:41:07.123Z
    let sent_at = request.header("bugsnag-sent-at").expect("when it was sent");
    assert_eq!(sent_at.len(), 24);
    assert!(sent_at.ends_with('Z'));

    assert_eq!(body["apiKey"], API_KEY);
    assert_eq!(body["payloadVersion"], "5");
    assert_eq!(body["notifier"]["name"], "Laravel Rust Bugsnag");
    assert_eq!(body["notifier"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        body["notifier"]["url"],
        "https://github.com/laravel-rust/crates"
    );

    let events = body["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    let event = &events[0];

    assert_eq!(
        event["exceptions"][0]["errorClass"],
        "package::PaymentError"
    );
    assert_eq!(
        event["exceptions"][0]["message"],
        "The card was declined: stolen"
    );
    assert_eq!(
        event["exceptions"][0]["stacktrace"][0]["lineNumber"],
        FAILS_AT
    );
    assert_eq!(event["exceptions"][0]["stacktrace"][0]["inProject"], true);
    assert_eq!(event["unhandled"], true);
    assert_eq!(event["severity"], "error");
    assert_eq!(
        event["severityReason"],
        json!({ "type": "unhandledExceptionMiddleware", "attributes": { "framework": "Laravel Rust" } })
    );
    assert_eq!(event["context"], "GET /fails");
    assert_eq!(event["app"]["releaseStage"], "testing");
    assert_eq!(event["app"]["type"], "HTTP");
    assert_eq!(event["request"]["url"], "http://localhost/fails?page=2");
    assert_eq!(event["request"]["httpMethod"], "GET");
    assert_eq!(
        event["metaData"]["request"]["params"],
        json!({ "page": "2" })
    );
    assert_eq!(event["device"]["time"].as_str().unwrap().len(), 24);

    // Only what Bugsnag's API describes is sent.
    for key in event.as_object().unwrap().keys() {
        assert!(
            [
                "exceptions",
                "breadcrumbs",
                "request",
                "context",
                "groupingHash",
                "unhandled",
                "severity",
                "severityReason",
                "user",
                "app",
                "device",
                "session",
                "featureFlags",
                "metaData",
            ]
            .contains(&key.as_str()),
            "`{key}` isn't a field of an event"
        );
    }
}

#[laravel::test(app = create)]
async fn events_reported_close_together_travel_together(app: Application) {
    let http = client::fake();

    app.get("/by-hand").await.assert_ok();
    laravel_bugsnag::flush().await;
    // Nothing is left to send.
    laravel_bugsnag::flush().await;

    http.assert_sent_count(1);
    let (_, body) = sent_to(&http, "notify.bugsnag.com").remove(0);
    let classes: Vec<&str> = body["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["exceptions"][0]["errorClass"].as_str().unwrap())
        .collect();

    assert_eq!(
        classes,
        [
            "package::PaymentError",
            "package::PaymentError",
            "laravel::error::HttpError",
            "StockMismatch",
        ]
    );
}

#[laravel::test(app = create)]
async fn a_delivery_that_fails_is_tried_again(app: Application) {
    let http = client::fake().with(
        "notify.bugsnag.com*",
        client::sequence()
            .push(503)
            .push(client::failed_connection())
            .push(200),
    );

    app.get("/fails").await.assert_server_error();
    laravel_bugsnag::flush().await;

    http.assert_sent_count(3);
}

#[laravel::test(app = create)]
async fn a_delivery_is_given_up_after_its_tries(app: Application) {
    let http = client::fake().with("notify.bugsnag.com*", 503);

    app.get("/fails").await.assert_server_error();
    laravel_bugsnag::flush().await;
    http.assert_sent_count(3);

    // The event is gone: the next delivery has nothing to send.
    laravel_bugsnag::flush().await;
    http.assert_sent_count(3);
}

#[laravel::test(app = create)]
async fn a_payload_bugsnag_refuses_isnt_sent_again(app: Application) {
    let http = client::fake().with("notify.bugsnag.com*", 400);

    app.get("/fails").await.assert_server_error();
    laravel_bugsnag::flush().await;

    http.assert_sent_count(1);
}

fn create_with_one_try() -> Application {
    configure().with_env("BUGSNAG_TRIES", "1").create()
}

#[laravel::test(app = create_with_one_try)]
async fn one_try_means_no_second_one(app: Application) {
    let http = client::fake().with("notify.bugsnag.com*", 503);

    app.get("/fails").await.assert_server_error();
    laravel_bugsnag::flush().await;

    http.assert_sent_count(1);
}

#[laravel::test(app = create)]
async fn an_event_that_is_too_large_is_sent_without_its_bulk(_app: Application) {
    let http = client::fake();

    laravel_bugsnag::notify_error_with("TooLarge", "more than a megabyte of metadata", |event| {
        event.add_metadata("import", "rows", "x".repeat(1_100_000));
    });
    laravel_bugsnag::flush().await;

    http.assert_sent_count(1);
    let (request, body) = sent_to(&http, "notify.bugsnag.com").remove(0);

    assert!(request.body().len() < 1_000_000);
    assert_eq!(body["events"][0]["exceptions"][0]["errorClass"], "TooLarge");
    assert!(body["events"][0].get("metaData").is_none());
}

fn create_with_a_short_queue() -> Application {
    configure().with_env("BUGSNAG_QUEUE_SIZE", "2").create()
}

#[laravel::test(app = create_with_a_short_queue)]
async fn events_beyond_the_queue_are_dropped(_app: Application) {
    let http = client::fake();

    // Nothing is sent while this code doesn't wait for anything.
    for number in 0..5 {
        laravel_bugsnag::notify_error("Burst", format!("number {number}"));
    }
    laravel_bugsnag::flush().await;

    http.assert_sent_count(1);
    let (_, body) = sent_to(&http, "notify.bugsnag.com").remove(0);
    let messages: Vec<&str> = body["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["exceptions"][0]["message"].as_str().unwrap())
        .collect();

    assert_eq!(messages, ["number 0", "number 1"]);
}

#[laravel::test(app = create_capturing_sessions)]
async fn session_counts_are_sent_by_the_tick(app: Application) -> laravel::Result<()> {
    let http = client::fake();

    app.get("/stage").await.assert_ok();
    app.get("/stage").await.assert_ok();
    app.get("/reports").await.assert_ok();

    app.tick("bugsnag").await?;

    let (request, body) = sent_to(&http, "sessions.bugsnag.com").remove(0);
    assert_eq!(request.url(), "https://sessions.bugsnag.com/");
    assert_eq!(request.header("bugsnag-api-key"), Some(API_KEY));
    assert_eq!(request.header("bugsnag-payload-version"), Some("1.0"));
    assert!(request.header("bugsnag-sent-at").is_some());

    assert_eq!(body["notifier"]["name"], "Laravel Rust Bugsnag");
    assert_eq!(body["app"]["releaseStage"], "testing");
    // The process says what kind of sessions it counts: `HTTP` for the server, `Queue` for a
    // queue worker. A test is neither, and says what a one-off command would.
    assert_eq!(body["app"]["type"], "Console");
    assert!(body["device"]["hostname"].is_string());

    let counts = body["sessionCounts"].as_array().unwrap();
    let started: u64 = counts
        .iter()
        .map(|count| count["sessionsStarted"].as_u64().unwrap())
        .sum();
    assert_eq!(started, 3);
    for count in counts {
        assert!(count["startedAt"].as_str().unwrap().ends_with(":00Z"));
    }

    // The tick sends the event that was waiting too, with its session.
    let (_, events) = sent_to(&http, "notify.bugsnag.com").remove(0);
    assert_eq!(
        events["events"][0]["session"]["events"],
        json!({ "handled": 1, "unhandled": 0 })
    );

    // Counts are sent once.
    app.tick("bugsnag").await?;
    assert_eq!(sent_to(&http, "sessions.bugsnag.com").len(), 1);

    Ok(())
}

#[laravel::test(app = create_capturing_sessions)]
async fn session_counts_that_couldnt_be_sent_go_with_the_next_ones(
    app: Application,
) -> laravel::Result<()> {
    let http = client::fake().with(
        "sessions.bugsnag.com*",
        client::sequence().push(400).push(202),
    );

    app.get("/stage").await.assert_ok();
    app.tick("bugsnag").await?;
    app.get("/stage").await.assert_ok();
    app.tick("bugsnag").await?;

    let sent = sent_to(&http, "sessions.bugsnag.com");
    assert_eq!(sent.len(), 2);
    let started: u64 = sent[1].1["sessionCounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|count| count["sessionsStarted"].as_u64().unwrap())
        .sum();
    assert_eq!(started, 2);

    Ok(())
}

#[laravel::test(app = create_as_canary)]
async fn a_build_is_announced(app: Application) {
    let http = client::fake();

    app.command("bugsnag:deploy --repository=https://github.com/acme/shop --revision=4f9c2e1 --provider=github --builder=deploy-bot")
        .await
        .assert_successful()
        .assert_error_output_contains("Notified Bugsnag of the build of version 1.4.0 for the canary release stage.");

    http.assert_sent_count(1);
    let (request, body) = sent_to(&http, "build.bugsnag.com").remove(0);

    assert_eq!(request.url(), "https://build.bugsnag.com/");
    assert_eq!(request.header("content-type"), Some("application/json"));
    assert_eq!(
        body,
        json!({
            "apiKey": API_KEY,
            "appVersion": "1.4.0",
            "releaseStage": "canary",
            "builderName": "deploy-bot",
            "sourceControl": {
                "repository": "https://github.com/acme/shop",
                "revision": "4f9c2e1",
                "provider": "github",
            },
        })
    );
}

#[laravel::test(app = create_as_canary)]
async fn a_build_can_say_more_from_code(_app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let bugsnag = Bugsnag::current().expect("the client");

    bugsnag
        .build(
            BuildInfo::new()
                .builder("ci")
                .metadata("pipeline", "1042")
                .auto_assign_release(true),
        )
        .await?;

    let (_, body) = sent_to(&http, "build.bugsnag.com").remove(0);
    assert_eq!(body["builderName"], "ci");
    assert_eq!(body["metadata"], json!({ "pipeline": "1042" }));
    assert_eq!(body["autoAssignRelease"], true);
    assert!(body.get("sourceControl").is_none());

    Ok(())
}

#[laravel::test(app = create)]
async fn a_build_needs_a_version(app: Application) {
    let http = client::fake();

    app.command("bugsnag:deploy")
        .await
        .assert_failed()
        .assert_error_output_contains("Set `BUGSNAG_APP_VERSION`");

    http.assert_nothing_sent();
}

#[laravel::test(app = create_as_canary)]
async fn a_build_bugsnag_refuses_fails_the_command(app: Application) {
    let _http = client::fake().with(
        "build.bugsnag.com*",
        client::response()
            .status(400)
            .json(json!({ "errors": ["bad build"] })),
    );

    app.command("bugsnag:deploy")
        .await
        .assert_failed()
        .assert_error_output_contains("Bugsnag answered 400 at https://build.bugsnag.com");
}

#[laravel::test(app = create_as_canary)]
async fn the_fake_keeps_builds_too(app: Application) {
    let http = client::fake();
    let bugsnag = laravel_bugsnag::fake();

    app.command("bugsnag:deploy --revision=4f9c2e1")
        .await
        .assert_successful()
        .assert_error_output_contains("only when --repository and --revision are both given");

    let builds = bugsnag.builds();
    assert_eq!(builds.len(), 1);
    assert_eq!(builds[0].revision.as_deref(), Some("4f9c2e1"));
    assert_eq!(builds[0].repository, None);
    http.assert_nothing_sent();
}

fn create_on_premise() -> Application {
    configure()
        .with_env(
            "BUGSNAG_ENDPOINT",
            "https://bugsnag.internal.example/notify",
        )
        .with_env(
            "BUGSNAG_SESSION_ENDPOINT",
            "https://bugsnag.internal.example/sessions",
        )
        .with_env("BUGSNAG_CAPTURE_SESSIONS", "true")
        .create()
}

#[laravel::test(app = create_on_premise)]
async fn the_addresses_can_be_changed(app: Application) -> laravel::Result<()> {
    let http = client::fake();

    app.get("/fails").await.assert_server_error();
    app.tick("bugsnag").await?;

    http.assert_sent(|request| request.url() == "https://bugsnag.internal.example/notify");
    http.assert_sent(|request| request.url() == "https://bugsnag.internal.example/sessions");
    http.assert_not_sent(|request| request.url().contains("bugsnag.com"));

    Ok(())
}

fn create_with_a_hub_key() -> Application {
    configure()
        .with_env("BUGSNAG_API_KEY", "00000abcdef0123456789abcdef01234")
        .create()
}

#[laravel::test(app = create_with_a_hub_key)]
async fn a_hub_key_reports_to_the_hub(app: Application) {
    let http = client::fake();

    app.get("/fails").await.assert_server_error();
    laravel_bugsnag::flush().await;

    http.assert_sent(|request| request.url() == "https://notify.bugsnag.smartbear.com/");
}

#[laravel::test(app = create)]
async fn the_fake_puts_things_back_when_it_is_dropped(app: Application) {
    let http = client::fake();

    {
        let bugsnag = laravel_bugsnag::fake();
        app.get("/fails").await.assert_server_error();
        bugsnag.assert_notified_count(1);
    }
    laravel_bugsnag::flush().await;
    http.assert_nothing_sent();

    app.get("/fails").await.assert_server_error();
    laravel_bugsnag::flush().await;
    http.assert_sent_count(1);
}

#[laravel::test(app = create)]
async fn the_trail_can_be_followed_with_a_subscriber_of_your_own(app: Application) {
    use tracing_subscriber::layer::SubscriberExt;

    let subscriber = tracing_subscriber::registry().with(laravel_bugsnag::BugsnagLayer::new());
    let _installed = tracing::subscriber::set_default(subscriber);
    let bugsnag = laravel_bugsnag::fake();

    app.get("/orders/7").await.assert_server_error();

    let event = only(bugsnag.events());
    assert_eq!(event.context.as_deref(), Some("GET /orders/{order}"));
    assert_eq!(names(&event), ["Request started"]);
}
