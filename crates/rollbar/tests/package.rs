//! The crate inside a booted application: what is reported, how it is described, and what
//! reaches Rollbar's API.

use laravel::auth::Authenticatable;
use laravel::console::{Console, command};
use laravel::container::Registrar;
use laravel::foundation::{ApplicationBuilder, ServiceProvider};
use laravel::hash::PasswordHash;
use laravel::http::client;
use laravel::prelude::*;
use laravel::task;
use laravel::testing::prelude::*;
use laravel_rollbar::{
    Body, Deploy, DeployStatus, Item, Level, Person, Rollbar, RollbarConfig,
    RollbarServiceProvider, TelemetryKind,
};
use serde_json::{Value, json};

const TOKEN: &str = "aaaabbbbccccddddeeeeffff00001111";

#[derive(Debug, thiserror::Error)]
enum PaymentError {
    #[error("The card was declined: {reason}")]
    Declined { reason: String },
    #[error("The receipt couldn't be saved")]
    Receipt(#[from] std::io::Error),
}

fn declined(reason: &str) -> PaymentError {
    PaymentError::Declined {
        reason: reason.to_owned(),
    }
}

/// A signed-in user, as the application defines one.
#[derive(Debug, Clone)]
struct User {
    id: i64,
    name: String,
    email: String,
}

impl Authenticatable for User {
    type Id = i64;

    fn auth_id(&self) -> i64 {
        self.id
    }

    fn auth_password(&self) -> Option<&PasswordHash> {
        None
    }

    fn remember_token(&self) -> Option<&str> {
        None
    }
}

fn sara() -> User {
    User {
        id: 42,
        name: "sara".to_owned(),
        email: "sara@example.com".to_owned(),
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

async fn receipt() -> laravel::Result<&'static str> {
    std::fs::write("/nonexistent/receipts/1.txt", "paid")
        .map_err(PaymentError::Receipt)
        .context("the order `1042` can't be finished")?;

    Ok("saved")
}

async fn missing() -> laravel::Result<&'static str> {
    laravel::abort!(404);
}

async fn order() -> laravel::Result<&'static str> {
    Err(declined("for the order").into())
}

async fn trail() -> laravel::Result<&'static str> {
    tracing::info!(cart = 3, password = "hunter2", "Cart loaded");
    client::get("https://rates.example.com/latest?api_key=abc").await?;
    laravel_rollbar::info("Rates refreshed");

    Err(declined("at the end").into())
}

async fn described() -> laravel::Result<&'static str> {
    laravel_rollbar::set_person(Person::new(7).username("lee").email("lee@example.com"));
    laravel_rollbar::set_context("checkout#pay");
    laravel_rollbar::add_custom("plan", "pro");
    laravel_rollbar::add_custom("password", "hunter2");
    laravel_rollbar::add_custom("scratch", "taken back below");
    laravel_rollbar::remove_custom("scratch");

    Err(declined("with everything said").into())
}

async fn in_context() -> laravel::Result<&'static str> {
    laravel::context::add("tenant", "acme");
    laravel::context::add("user.id", 7);

    Err(declined("for a tenant").into())
}

const LOGGED_AT: u32 = line!() + 15;
async fn by_hand() -> &'static str {
    laravel_rollbar::report(declined("and reported by hand"));
    laravel_rollbar::report_with(declined("and played down"), |item| {
        item.level = Level::Warning;
        item.add_custom("order", 1042);
        item.fingerprint = Some("checkout-declines".to_owned());
        item.title = Some("Declined at checkout".to_owned());
    });
    // A status that the error handler doesn't report still goes when you say so.
    laravel_rollbar::report(laravel::abort(404));
    laravel_rollbar::log_with(Level::Warning, "The import skipped rows", |item| {
        item.add_custom("skipped", 3);
    });
    laravel_rollbar::critical("The ledger doesn't balance");
    laravel_rollbar::info("The nightly export finished");

    "reported"
}

async fn logs() -> &'static str {
    tracing::info!("Asking the warehouse");
    tracing::warn!(attempt = 2, "The warehouse is slow");
    tracing::error!(
        order = 7,
        password = "hunter2",
        "The warehouse didn't answer"
    );

    "logged"
}

async fn background() -> laravel::Result<&'static str> {
    task::background(async { Err(declined("in the background").into()) })?;

    Ok("started")
}

async fn status(rollbar: Inject<Rollbar>) -> String {
    format!("{} {}", rollbar.environment(), rollbar.enabled())
}

async fn many() -> &'static str {
    for number in 0..15 {
        laravel::report(declined(&format!("number {number}")));
    }

    "many"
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
        .with_env("ROLLBAR_TOKEN", TOKEN)
        .with_providers(|providers| {
            providers.add(RollbarServiceProvider);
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
                route.get("/receipt", receipt);
                route.get("/missing", missing);
                route.get("/orders/{order}", order);
                route.get("/trail", trail);
                route.get("/described", described);
                route.get("/context", in_context);
                route.get("/by-hand", by_hand);
                route.get("/logs", logs);
                route.get("/background", background);
                route.get("/status", status);
                route.get("/many", many);
            });
            // The `api` group puts its routes under `/api`.
            routing.api(|route| {
                route.get("/fails", fails);
            });
        })
}

fn create() -> Application {
    configure().create()
}

/// The one item a test expects.
#[track_caller]
fn only(items: Vec<Item>) -> Item {
    assert_eq!(items.len(), 1, "expected one item, got {items:#?}");

    items.into_iter().next().unwrap()
}

fn messages(item: &Item) -> Vec<String> {
    item.telemetry
        .iter()
        .map(|event| {
            event
                .body
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

#[laravel::test(app = create)]
async fn an_error_a_handler_returns_is_reported_as_an_error(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/fails").await.assert_server_error();

    let item = only(rollbar.items());
    assert_eq!(item.class(), Some("package::PaymentError"));
    assert_eq!(item.message(), "The card was declined: stolen");
    assert_eq!(item.level, Level::Error);
    assert_eq!(item.context.as_deref(), Some("GET /fails"));
    assert_eq!(item.environment, "testing");
    assert!(item.server.host.is_some());
    assert_eq!(item.uuid.len(), 36);

    let trace = &item.traces()[0];
    let frame = trace.frames.last().expect("a frame");
    assert!(
        frame.filename.ends_with("/tests/package.rs") && frame.filename.starts_with('/'),
        "{}",
        frame.filename
    );
    assert!(
        frame
            .filename
            .starts_with(item.server.root.as_deref().unwrap())
    );
    assert_eq!(frame.lineno, Some(FAILS_AT));

    assert!(
        item.original_error()
            .is_some_and(|error| error.is::<PaymentError>())
    );
}

#[laravel::test(app = create)]
async fn a_panic_is_critical(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/panics").await.assert_server_error();

    let item = only(rollbar.items());
    assert_eq!(item.class(), Some("Panic"));
    assert_eq!(item.message(), "the disk is full");
    assert_eq!(item.level, Level::Critical);
    assert_eq!(item.context.as_deref(), Some("GET /panics"));

    let frame = &item.traces()[0].frames[0];
    assert!(frame.filename.ends_with("tests/package.rs"));
    assert_eq!(frame.lineno, Some(PANICS_AT));
}

#[laravel::test(app = create)]
async fn an_error_the_application_reports_and_carries_on_from_is_reported(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/reports")
        .await
        .assert_ok()
        .assert_see("carried on");

    let item = only(rollbar.items());
    assert_eq!(item.message(), "The card was declined: soft");
    assert_eq!(item.level, Level::Error);
    assert_eq!(item.context.as_deref(), Some("GET /reports"));
}

#[laravel::test(app = create)]
async fn expected_outcomes_are_not_reported(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/missing").await.assert_not_found();
    app.get("/no-such-route").await.assert_not_found();

    rollbar.assert_nothing_reported();
}

#[laravel::test(app = create)]
async fn causes_make_a_trace_chain(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/receipt").await.assert_server_error();

    let item = only(rollbar.items());
    let traces = item.traces();
    assert_eq!(traces.len(), 3);

    assert_eq!(traces[0].exception.class, "package::PaymentError");
    assert_eq!(
        traces[0].exception.message,
        "the order `1042` can't be finished: The receipt couldn't be saved"
    );
    assert_eq!(traces[1].exception.class, "Receipt");
    assert!(traces[1].frames.is_empty());
    assert_eq!(traces[2].exception.class, "std::io::Error");

    let sent = item.to_json();
    assert!(sent["body"].get("trace").is_none());
    assert_eq!(sent["body"]["trace_chain"].as_array().unwrap().len(), 3);
}

#[laravel::test(app = create)]
async fn the_request_comes_without_its_query_values_headers_or_body(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/fails?token=abc&page=2")
        .header("authorization", "Bearer secret")
        .header("x-request-id", "req-42")
        .with_ip([203, 0, 113, 9])
        .await
        .assert_server_error();

    let item = only(rollbar.items());
    let request = item.request.as_ref().expect("the request");

    assert_eq!(request.url.as_deref(), Some("http://localhost/fails"));
    assert_eq!(request.method.as_deref(), Some("GET"));
    assert_eq!(request.route.as_deref(), Some("/fails"));
    assert_eq!(request.request_id.as_deref(), Some("req-42"));
    assert_eq!(request.user_ip.as_deref(), Some("203.0.113.9"));
    assert!(request.headers.is_empty());
    assert!(request.query.is_empty());
    assert_eq!(request.query_string, None);

    let sent = item.to_json();
    assert_eq!(
        sent["request"],
        json!({
            "url": "http://localhost/fails",
            "method": "GET",
            "route": "/fails",
            "request_id": "req-42",
            "user_ip": "203.0.113.9",
        })
    );
    assert!(!sent.to_string().contains("secret"));
    assert!(!sent.to_string().contains("abc"));
}

fn create_capturing_the_request() -> Application {
    configure()
        .with_env("ROLLBAR_CAPTURE_HEADERS", "true")
        .with_env("ROLLBAR_CAPTURE_QUERY", "true")
        .with_env("ROLLBAR_CAPTURE_IP", "anonymize")
        .create()
}

#[laravel::test(app = create_capturing_the_request)]
async fn headers_and_query_parameters_come_along_when_asked_for_without_secrets(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/fails?token=abc&page=2")
        .header("authorization", "Bearer secret")
        .header("user-agent", "Tests/1.0")
        .header("referer", "http://localhost/cart?password=hunter2&step=1")
        .with_ip([203, 0, 113, 9])
        .await
        .assert_server_error();

    let item = only(rollbar.items());
    let request = item.request.as_ref().expect("the request");

    assert_eq!(request.headers["authorization"], "********");
    assert_eq!(request.headers["user-agent"], "Tests/1.0");
    assert_eq!(
        request.headers["referer"],
        "http://localhost/cart?password=********&step=1"
    );
    assert_eq!(request.query["token"], "********");
    assert_eq!(request.query["page"], "2");
    assert_eq!(
        request.query_string.as_deref(),
        Some("token=********&page=2")
    );
    assert_eq!(request.user_ip.as_deref(), Some("203.0.113.0"));

    let sent = item.to_json();
    assert_eq!(sent["request"]["headers"]["Authorization"], "********");
    assert_eq!(sent["request"]["headers"]["User-Agent"], "Tests/1.0");
    assert_eq!(
        sent["request"]["GET"],
        json!({ "page": "2", "token": "********" })
    );
    // The frames name this test, so the secret is looked for as it was sent.
    for secret in ["Bearer secret", "hunter2", "token=abc"] {
        assert!(!sent.to_string().contains(secret), "{secret} in {sent:#}");
    }
}

#[laravel::test(app = create)]
async fn a_request_is_named_by_its_route(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/orders/1042").await.assert_server_error();
    app.get("/api/fails").await.assert_server_error();

    let items = rollbar.items();
    assert_eq!(items[0].context.as_deref(), Some("GET /orders/{order}"));
    assert_eq!(
        items[0].request.as_ref().unwrap().route.as_deref(),
        Some("/orders/{order}")
    );
    assert_eq!(
        items[0].request.as_ref().unwrap().url.as_deref(),
        Some("http://localhost/orders/1042")
    );
    // Routes of the `api` group are described too.
    assert_eq!(items[1].context.as_deref(), Some("GET /api/fails"));
}

#[laravel::test(app = create)]
async fn the_trail_leads_up_to_the_error(app: Application) {
    let _http = client::fake();
    let rollbar = laravel_rollbar::fake();

    app.get("/trail").await.assert_server_error();

    let items = rollbar.items();
    assert_eq!(items.len(), 2, "{items:#?}");
    assert_eq!(items[0].message(), "Rates refreshed");
    let item = &items[1];

    assert_eq!(
        messages(item),
        [
            "Request started",
            "Route matched",
            "Cart loaded",
            "",
            "Rates refreshed"
        ]
    );

    let started = &item.telemetry[0];
    assert_eq!(started.kind, TelemetryKind::Manual);
    assert_eq!(started.body["method"], "GET");
    assert_eq!(item.telemetry[1].body["route"], "/trail");

    let log = &item.telemetry[2];
    assert_eq!(log.kind, TelemetryKind::Log);
    assert_eq!(log.level, Level::Info);
    assert_eq!(log.body["cart"], 3);
    assert_eq!(log.body["password"], "********");

    let call = &item.telemetry[3];
    assert_eq!(call.kind, TelemetryKind::Network);
    assert_eq!(call.body["method"], "GET");
    assert_eq!(call.body["status_code"], "200");
    assert!(
        !call.body["url"].as_str().unwrap().contains("abc"),
        "{}",
        call.body["url"]
    );

    // The item reported earlier, by its ID.
    let earlier = &item.telemetry[4];
    assert_eq!(earlier.kind, TelemetryKind::Log);
    assert_eq!(earlier.body["uuid"], items[0].uuid.as_str());

    let sent = item.to_json();
    assert_eq!(sent["body"]["telemetry"][2]["source"], "server");
    assert_eq!(sent["body"]["telemetry"][2]["type"], "log");
    assert!(
        sent["body"]["telemetry"][2]["timestamp_ms"]
            .as_i64()
            .unwrap()
            > 0
    );
}

fn create_with_short_telemetry() -> Application {
    configure()
        .with_env("ROLLBAR_TELEMETRY_MAX_EVENTS", "2")
        .create()
}

#[laravel::test(app = create_with_short_telemetry)]
async fn an_item_carries_the_newest_telemetry_only(app: Application) {
    let _http = client::fake();
    let rollbar = laravel_rollbar::fake();

    app.get("/trail").await.assert_server_error();

    let items = rollbar.items();
    assert_eq!(messages(&items[1]), ["", "Rates refreshed"]);
}

fn create_without_telemetry() -> Application {
    configure().with_env("ROLLBAR_TELEMETRY", "false").create()
}

#[laravel::test(app = create_without_telemetry)]
async fn telemetry_can_be_switched_off(app: Application) {
    let _http = client::fake();
    let rollbar = laravel_rollbar::fake();

    app.get("/trail").await.assert_server_error();

    let items = rollbar.items();
    assert!(items.iter().all(|item| item.telemetry.is_empty()));
    assert!(items[1].to_json()["body"].get("telemetry").is_none());
}

#[laravel::test(app = create)]
async fn the_application_says_who_where_and_what_else(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/described").await.assert_server_error();

    let item = only(rollbar.items());
    assert_eq!(item.context.as_deref(), Some("checkout#pay"));
    assert_eq!(item.custom["plan"], "pro");
    assert_eq!(item.custom["password"], "********");
    assert!(!item.custom.contains_key("scratch"));

    // Without ROLLBAR_CAPTURE_USERNAME and ROLLBAR_CAPTURE_EMAIL, only the ID is sent.
    assert_eq!(item.person, Some(Person::new(7)));
    assert_eq!(item.to_json()["person"], json!({ "id": "7" }));
}

#[laravel::test(app = create)]
async fn laravels_context_comes_along_and_names_the_person(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/context").await.assert_server_error();

    let item = only(rollbar.items());
    assert_eq!(item.custom["tenant"], "acme");
    assert_eq!(item.custom["user.id"], 7);
    assert_eq!(item.person, Some(Person::new(7)));
}

fn create_with_people() -> Application {
    configure()
        .with_env("ROLLBAR_CAPTURE_EMAIL", "true")
        .with_env("ROLLBAR_CAPTURE_USERNAME", "true")
        .with_config(|config, _| {
            config
                .section_mut::<RollbarConfig>()
                .person_from::<User>(|user| {
                    Person::new(user.id).username(&user.name).email(&user.email)
                });
        })
        .create()
}

#[laravel::test(app = create_with_people)]
async fn the_signed_in_user_is_the_person(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/fails")
        .acting_as(&sara())
        .await
        .assert_server_error();
    app.get("/panics")
        .acting_as(&sara())
        .await
        .assert_server_error();
    app.get("/api/fails")
        .acting_as(&sara())
        .await
        .assert_server_error();

    let items = rollbar.items();
    assert_eq!(items.len(), 3);
    for item in &items {
        assert_eq!(
            item.person,
            Some(Person::new(42).username("sara").email("sara@example.com")),
            "{}",
            item.message()
        );
    }
    assert_eq!(
        items[0].to_json()["person"],
        json!({ "id": "42", "username": "sara", "email": "sara@example.com" })
    );
}

#[laravel::test(app = create_with_people)]
async fn a_guest_has_no_person_and_a_person_set_by_hand_wins(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/fails").await.assert_server_error();
    app.get("/described")
        .acting_as(&sara())
        .await
        .assert_server_error();
    app.get("/context")
        .acting_as(&sara())
        .await
        .assert_server_error();
    app.get("/context").await.assert_server_error();

    let items = rollbar.items();
    assert_eq!(items[0].person, None);
    assert_eq!(
        items[1].person,
        Some(Person::new(7).username("lee").email("lee@example.com"))
    );
    // The signed-in user goes before the user Laravel's context names.
    assert_eq!(items[2].person.as_ref().unwrap().id, "42");
    assert_eq!(items[3].person, Some(Person::new(7)));
}

#[laravel::test(app = create)]
async fn errors_and_messages_are_reported_by_hand(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/by-hand").await.assert_ok();

    let items = rollbar.items();
    assert_eq!(items.len(), 6, "{items:#?}");

    assert_eq!(
        items[0].message(),
        "The card was declined: and reported by hand"
    );
    assert_eq!(items[0].level, Level::Error);

    assert_eq!(items[1].level, Level::Warning);
    assert_eq!(items[1].custom["order"], 1042);
    assert_eq!(items[1].fingerprint.as_deref(), Some("checkout-declines"));
    assert_eq!(items[1].title.as_deref(), Some("Declined at checkout"));
    assert_eq!(items[1].to_json()["fingerprint"], "checkout-declines");
    assert_eq!(items[1].to_json()["title"], "Declined at checkout");

    assert_eq!(items[2].class(), Some("laravel::error::HttpError"));

    assert_eq!(items[3].level, Level::Warning);
    assert_eq!(items[3].class(), None);
    assert_eq!(items[3].message(), "The import skipped rows");
    assert_eq!(items[3].custom["skipped"], 3);

    assert_eq!(items[4].level, Level::Critical);
    assert_eq!(items[5].level, Level::Info);
    assert_eq!(items[5].context.as_deref(), Some("GET /by-hand"));

    let Body::Message(message) = &items[5].body else {
        panic!("a message");
    };
    assert!(
        message.extra["location"]
            .as_str()
            .unwrap()
            .ends_with(&format!("tests/package.rs:{LOGGED_AT}")),
        "{}",
        message.extra["location"]
    );
    let sent = items[5].to_json();
    assert_eq!(
        sent["body"]["message"]["body"],
        "The nightly export finished"
    );
    assert!(sent["body"].get("trace").is_none());
}

fn create_with_callbacks() -> Application {
    configure()
        .with_config(|config, _| {
            let rollbar = config.section_mut::<RollbarConfig>();

            rollbar
                .custom
                .insert("region".to_owned(), json!("eu-west-1"));
            rollbar.before_send(|item| {
                item.add_custom("build", "4f9c2e1");
                true
            });
            rollbar.before_send(|item| {
                if item.context.as_deref() == Some("orders:carry-on") {
                    item.level = Level::Info;
                }

                // An item can be dropped by its error's type.
                !item
                    .original_error()
                    .is_some_and(|error| error.to_string().contains("soft"))
            });
            rollbar.before_send(|_| panic!("a callback that breaks"));
        })
        .create()
}

#[laravel::test(app = create_with_callbacks)]
async fn callbacks_change_and_drop_items(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/reports").await.assert_ok();
    app.get("/fails").await.assert_server_error();
    app.command("orders:carry-on").await.assert_successful();

    let items = rollbar.items();
    assert_eq!(items.len(), 2, "{items:#?}");

    assert_eq!(items[0].message(), "The card was declined: stolen");
    assert_eq!(items[0].custom["region"], "eu-west-1");
    assert_eq!(items[0].custom["build"], "4f9c2e1");

    assert_eq!(items[1].level, Level::Info);
}

#[laravel::test(app = create)]
async fn a_logged_error_is_an_item_and_quieter_messages_are_its_trail(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/logs").await.assert_ok();

    let item = only(rollbar.items());
    assert_eq!(item.level, Level::Error);
    assert_eq!(item.message(), "The warehouse didn't answer");
    assert_eq!(item.class(), None);
    assert_eq!(item.context.as_deref(), Some("GET /logs"));

    let Body::Message(message) = &item.body else {
        panic!("a message");
    };
    assert_eq!(message.extra["order"], 7);
    assert_eq!(message.extra["password"], "********");
    assert_eq!(message.extra["target"], "package");

    let trail = messages(&item);
    assert!(
        trail.contains(&"Asking the warehouse".to_owned()),
        "{trail:?}"
    );
    assert!(
        trail.contains(&"The warehouse is slow".to_owned()),
        "{trail:?}"
    );

    let sent = item.to_json();
    assert_eq!(
        sent["body"]["message"]["body"],
        "The warehouse didn't answer"
    );
    assert_eq!(sent["body"]["message"]["order"], 7);
}

fn create_reporting_warnings() -> Application {
    configure().with_env("ROLLBAR_LEVEL", "warning").create()
}

#[laravel::test(app = create_reporting_warnings)]
async fn the_level_logged_messages_are_reported_from_can_be_lowered(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/logs").await.assert_ok();

    let items = rollbar.items();
    assert_eq!(items.len(), 2, "{items:#?}");
    assert_eq!(items[0].level, Level::Warning);
    assert_eq!(items[0].message(), "The warehouse is slow");
    assert_eq!(items[1].level, Level::Error);
}

fn create_reporting_critical() -> Application {
    configure().with_env("ROLLBAR_LEVEL", "critical").create()
}

#[laravel::test(app = create_reporting_critical)]
async fn at_the_critical_level_only_panics_and_your_own_items_are_sent(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/fails").await.assert_server_error();
    app.get("/logs").await.assert_ok();
    app.get("/panics").await.assert_server_error();
    laravel_rollbar::info("Sent whatever the level");

    let items = rollbar.items();
    assert_eq!(items.len(), 2, "{items:#?}");
    assert_eq!(items[0].class(), Some("Panic"));
    assert_eq!(items[1].message(), "Sent whatever the level");
}

fn create_at_level_none() -> Application {
    configure().with_env("ROLLBAR_LEVEL", "none").create()
}

#[laravel::test(app = create_at_level_none)]
async fn the_level_none_reports_nothing_at_all(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/fails").await.assert_server_error();
    app.get("/by-hand").await.assert_ok();

    rollbar.assert_nothing_reported();
    app.get("/status").await.assert_see("testing false");
}

#[laravel::test(app = create)]
async fn a_failed_command_is_reported_with_the_command(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.command("orders:explode")
        .await
        .assert_failed()
        .assert_error_output_contains("The card was declined: in a command");
    app.command("orders:carry-on").await.assert_successful();

    let items = rollbar.items();
    assert_eq!(items.len(), 2);

    assert_eq!(items[0].level, Level::Error);
    assert_eq!(items[0].context.as_deref(), Some("orders:explode"));
    assert_eq!(
        items[0].custom["command"],
        json!({ "name": "orders:explode" })
    );
    assert!(items[0].request.is_none());
    assert_eq!(messages(&items[0])[0], "Command started");

    assert_eq!(items[1].context.as_deref(), Some("orders:carry-on"));
}

#[laravel::test(app = create)]
async fn a_failed_scheduled_task_is_reported_with_the_task(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.command("schedule:run").await;

    let item = only(rollbar.items());
    assert_eq!(item.message(), "The card was declined: in a scheduled task");
    assert_eq!(item.context.as_deref(), Some("package::reconcile"));
    assert_eq!(
        item.custom["scheduled_task"],
        json!({ "description": "package::reconcile" })
    );
}

#[laravel::test(app = create)]
async fn background_work_that_fails_belongs_to_its_request(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/background").await.assert_ok();
    task::sleep(20.milliseconds()).await;

    let item = only(rollbar.items());
    assert_eq!(item.message(), "The card was declined: in the background");
    assert_eq!(item.context.as_deref(), Some("GET /background"));
    assert!(item.request.is_some());
}

#[laravel::test(app = create)]
async fn one_request_sends_ten_items_at_most(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/many").await.assert_ok();
    rollbar.assert_reported_count(10);

    // The next request has its own count.
    app.get("/fails").await.assert_server_error();
    rollbar.assert_reported_count(11);
}

fn create_without_a_limit() -> Application {
    configure().with_env("ROLLBAR_MAX_ITEMS", "0").create()
}

#[laravel::test(app = create_without_a_limit)]
async fn the_limit_of_items_can_be_lifted(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/many").await.assert_ok();

    rollbar.assert_reported_count(15);
}

fn create_without_a_token() -> Application {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_providers(|providers| {
            providers.add(RollbarServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/fails", fails);
                route.get("/status", status);
            });
        })
        .create()
}

#[laravel::test(app = create_without_a_token)]
async fn without_a_token_nothing_is_sent(app: Application) {
    let http = client::fake();

    app.get("/fails").await.assert_server_error();
    laravel_rollbar::report(declined("by hand"));
    laravel_rollbar::flush().await;

    http.assert_nothing_sent();
    app.get("/status").await.assert_see("testing false");
}

#[laravel::test(app = create_without_a_token)]
async fn the_fake_works_without_a_token(app: Application) {
    let rollbar = laravel_rollbar::fake();

    app.get("/fails").await.assert_server_error();

    rollbar.assert_reported(|item| item.message() == "The card was declined: stolen");
    app.get("/status").await.assert_see("testing true");
}

fn create_switched_off() -> Application {
    configure().with_env("ROLLBAR_ENABLED", "false").create()
}

#[laravel::test(app = create_switched_off)]
async fn switched_off_nothing_is_sent(app: Application) {
    let http = client::fake();

    app.get("/fails").await.assert_server_error();
    laravel_rollbar::report(declined("by hand"));
    laravel_rollbar::flush().await;

    http.assert_nothing_sent();
}

/// What was sent to Rollbar, as JSON.
fn sent(http: &client::HttpFake) -> Vec<(client::Request, Value)> {
    http.sent()
        .into_iter()
        .map(|request| {
            let body = request.json::<Value>().expect("a JSON body");
            (request, body)
        })
        .collect()
}

#[laravel::test(app = create)]
async fn items_are_sent_the_way_rollbars_api_asks(app: Application) {
    let http = client::fake().with(
        "api.rollbar.com/*",
        client::response().json(json!({ "err": 0, "result": { "id": null, "uuid": "x" } })),
    );

    app.get("/fails?page=2")
        .header("x-request-id", "req-7")
        .await
        .assert_server_error();
    laravel_rollbar::flush().await;

    http.assert_sent_count(1);
    let (request, body) = sent(&http).remove(0);

    assert_eq!(request.method().as_str(), "POST");
    assert_eq!(request.url(), "https://api.rollbar.com/api/1/item/");
    assert_eq!(request.header("x-rollbar-access-token"), Some(TOKEN));
    assert_eq!(request.header("content-type"), Some("application/json"));

    assert_eq!(body["access_token"], TOKEN);
    let data = &body["data"];

    assert_eq!(data["environment"], "testing");
    assert_eq!(data["level"], "error");
    assert_eq!(data["language"], "rust");
    assert_eq!(data["platform"], std::env::consts::OS);
    assert_eq!(
        data["framework"],
        format!("laravel-rust {}", laravel::VERSION)
    );
    assert_eq!(data["notifier"]["name"], "laravel-rollbar");
    assert_eq!(data["notifier"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(data["context"], "GET /fails");
    assert_eq!(data["uuid"].as_str().unwrap().len(), 36);
    assert!(data["timestamp"].as_i64().unwrap() > 1_700_000_000);
    assert!(data["server"]["host"].is_string());
    assert!(data["server"]["root"].as_str().unwrap().starts_with('/'));

    let trace = &data["body"]["trace"];
    assert_eq!(trace["exception"]["class"], "package::PaymentError");
    assert_eq!(
        trace["exception"]["message"],
        "The card was declined: stolen"
    );
    let frame = trace["frames"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(frame["lineno"], FAILS_AT);
    assert!(
        frame["filename"]
            .as_str()
            .unwrap()
            .ends_with("tests/package.rs")
    );

    assert_eq!(data["request"]["url"], "http://localhost/fails");
    assert_eq!(data["request"]["method"], "GET");
    assert_eq!(data["request"]["request_id"], "req-7");

    // Only what Rollbar's item format describes is sent.
    for key in data.as_object().unwrap().keys() {
        assert!(
            [
                "environment",
                "body",
                "level",
                "timestamp",
                "code_version",
                "platform",
                "language",
                "framework",
                "context",
                "request",
                "person",
                "server",
                "custom",
                "fingerprint",
                "title",
                "uuid",
                "notifier",
            ]
            .contains(&key.as_str()),
            "`{key}` isn't a field of an item"
        );
    }
}

fn create_for_a_self_hosted_rollbar() -> Application {
    configure()
        .with_env("ROLLBAR_ENDPOINT", "https://rollbar.internal/api/1/item/")
        .with_env("ROLLBAR_ENVIRONMENT", "staging")
        .with_env("ROLLBAR_CODE_VERSION", "4f9c2e1")
        .with_env("ROLLBAR_HOST", "web-1")
        .with_env("ROLLBAR_ROOT", "/srv/shop")
        .with_env("ROLLBAR_BRANCH", "main")
        .create()
}

#[laravel::test(app = create_for_a_self_hosted_rollbar)]
async fn the_address_environment_version_and_server_can_be_set(app: Application) {
    let http = client::fake();

    app.get("/fails").await.assert_server_error();
    laravel_rollbar::flush().await;

    let (request, body) = sent(&http).remove(0);
    assert_eq!(request.url(), "https://rollbar.internal/api/1/item/");

    let data = &body["data"];
    assert_eq!(data["environment"], "staging");
    assert_eq!(data["code_version"], "4f9c2e1");
    assert_eq!(
        data["server"],
        json!({ "host": "web-1", "root": "/srv/shop", "branch": "main" })
    );
}

#[laravel::test(app = create)]
async fn a_delivery_that_fails_is_tried_again(app: Application) {
    let http = client::fake().with(
        "api.rollbar.com/*",
        client::sequence()
            .push(503)
            .push(client::failed_connection())
            .push(200),
    );

    app.get("/fails").await.assert_server_error();
    laravel_rollbar::flush().await;

    http.assert_sent_count(3);
}

#[laravel::test(app = create)]
async fn a_delivery_is_given_up_after_its_tries(app: Application) {
    let http = client::fake().with("api.rollbar.com/*", 503);

    app.get("/fails").await.assert_server_error();
    laravel_rollbar::flush().await;
    http.assert_sent_count(3);

    // The item is gone: the next delivery has nothing to send.
    laravel_rollbar::flush().await;
    http.assert_sent_count(3);
}

#[laravel::test(app = create)]
async fn an_item_rollbar_refuses_isnt_sent_again(app: Application) {
    let http = client::fake().with(
        "api.rollbar.com/*",
        client::response()
            .status(422)
            .json(json!({ "err": 1, "message": "Invalid format." })),
    );

    app.get("/fails").await.assert_server_error();
    laravel_rollbar::flush().await;

    http.assert_sent_count(1);
}

#[laravel::test(app = create)]
async fn over_the_rate_limit_what_waits_is_dropped(_app: Application) {
    let http = client::fake().with(
        "api.rollbar.com/*",
        client::response()
            .status(429)
            .json(json!({ "err": 1, "message": "Rate limit exceeded" })),
    );

    // Nothing is sent while this code doesn't wait for anything.
    for number in 0..5 {
        laravel_rollbar::warning(format!("number {number}"));
    }
    laravel_rollbar::flush().await;

    // One try, and the four behind it are dropped.
    http.assert_sent_count(1);
    laravel_rollbar::flush().await;
    http.assert_sent_count(1);
}

#[laravel::test(app = create)]
async fn an_item_that_is_too_large_is_sent_without_its_bulk(_app: Application) {
    let http = client::fake();

    laravel_rollbar::log_with(Level::Info, "An import of many rows", |item| {
        item.add_custom("rows", "x".repeat(300_000));
    });
    laravel_rollbar::flush().await;

    http.assert_sent_count(1);
    let (request, body) = sent(&http).remove(0);

    assert!(request.body().len() <= 128 * 1024);
    assert_eq!(
        body["data"]["body"]["message"]["body"],
        "An import of many rows"
    );
    assert_eq!(body["data"]["custom"]["rows"].as_str().unwrap().len(), 1024);
}

fn create_with_a_short_queue() -> Application {
    configure().with_env("ROLLBAR_QUEUE_SIZE", "2").create()
}

#[laravel::test(app = create_with_a_short_queue)]
async fn items_beyond_the_queue_are_dropped(_app: Application) {
    let http = client::fake();

    for number in 0..5 {
        laravel_rollbar::warning(format!("number {number}"));
    }
    laravel_rollbar::flush().await;

    http.assert_sent_count(2);
}

#[laravel::test(app = create)]
async fn the_tick_sends_what_waits(app: Application) -> laravel::Result<()> {
    let http = client::fake();

    laravel_rollbar::warning("Waiting for the tick");
    app.tick("rollbar").await?;

    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_deploy_is_announced(app: Application) {
    let http = client::fake().with(
        "api.rollbar.com/api/1/deploy/*",
        client::response().json(json!({ "err": 0, "data": { "deploy_id": 12345 } })),
    );

    app.command(
        "rollbar:deploy --revision=4f9c2e1 --comment=Checkout --rollbar-username=sara --local-username=ci --status=succeeded",
    )
    .await
    .assert_successful()
    .assert_error_output_contains("deploy 12345");

    http.assert_sent_count(1);
    let (request, body) = sent(&http).remove(0);

    assert_eq!(request.method().as_str(), "POST");
    assert_eq!(request.url(), "https://api.rollbar.com/api/1/deploy/");
    assert_eq!(request.header("x-rollbar-access-token"), Some(TOKEN));
    assert_eq!(
        body,
        json!({
            "access_token": TOKEN,
            "environment": "testing",
            "revision": "4f9c2e1",
            "comment": "Checkout",
            "rollbar_username": "sara",
            "local_username": "ci",
            "status": "succeeded",
        })
    );
}

#[laravel::test(app = create)]
async fn a_deploy_needs_a_revision_and_says_what_rollbar_refused(app: Application) {
    let http = client::fake().with(
        "api.rollbar.com/*",
        client::response()
            .status(401)
            .json(json!({ "err": 1, "message": "invalid access token" })),
    );

    app.command("rollbar:deploy")
        .await
        .assert_failed()
        .assert_error_output_contains("ROLLBAR_CODE_VERSION");
    http.assert_nothing_sent();

    app.command("rollbar:deploy --revision=4f9c2e1")
        .await
        .assert_failed()
        .assert_error_output_contains("invalid access token");
}

#[laravel::test(app = create)]
async fn the_fake_keeps_deploys(_app: Application) -> laravel::Result<()> {
    let rollbar = laravel_rollbar::fake();

    Rollbar::current()
        .unwrap()
        .deploy(
            Deploy::new()
                .revision("4f9c2e1")
                .status(DeployStatus::Started),
        )
        .await?;

    assert_eq!(rollbar.deploys()[0].revision.as_deref(), Some("4f9c2e1"));
    assert_eq!(rollbar.deploys()[0].status, Some(DeployStatus::Started));

    Ok(())
}

fn create_with_scrubbing() -> Application {
    configure()
        .with_env("ROLLBAR_SCRUB_FIELDS", "password,/^card_/")
        .with_env("ROLLBAR_SCRUB_SAFELIST", "custom.card_brand")
        .create()
}

#[laravel::test(app = create_with_scrubbing)]
async fn the_fields_to_scrub_can_be_named(_app: Application) {
    let rollbar = laravel_rollbar::fake();

    laravel_rollbar::log_with(
        Level::Warning,
        "Retrying https://pay.example.com/charge?card_number=4242&amount=5",
        |item| {
            item.add_custom("card_number", "4242424242424242");
            item.add_custom("card_brand", "visa");
            item.add_custom("token", "kept, since the list was replaced");
        },
    );

    let item = only(rollbar.items());
    assert_eq!(
        item.message(),
        "Retrying https://pay.example.com/charge?card_number=********&amount=5"
    );
    assert_eq!(item.custom["card_number"], "********");
    assert_eq!(item.custom["card_brand"], "visa");
    assert_eq!(item.custom["token"], "kept, since the list was replaced");
}

#[laravel::test(app = create)]
async fn the_client_can_be_injected(app: Application) {
    app.get("/status")
        .await
        .assert_ok()
        .assert_see("testing true");
}
