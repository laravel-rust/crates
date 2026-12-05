//! The channel inside a booted application: routing, the request OneSignal receives, its
//! answers, fakes, and boot checks.

use laravel::foundation::ApplicationBuilder;
use laravel::http::Method;
use laravel::http::client;
use laravel::notification;
use laravel::notification::Receives;
use laravel::testing::prelude::*;
use laravel_onesignal_channel::{
    Button, Error, OneSignal, OneSignalConfig, OneSignalMessage, OneSignalServiceProvider, Target,
    WebButton, send,
};
use serde_json::json;

const APP_ID: &str = "3beb3078-e0f1-4629-af17-fde833b9f716";
const API_KEY: &str = "os_v2_app_test_key";
const ENDPOINT: &str = "https://api.onesignal.com/notifications?c=push";
const NOTIFICATION_ID: &str = "b6b326a8-40aa-13e5-b91b-bf8bc3fa26f7";

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(OneSignalServiceProvider);
        })
        .with_env("ONESIGNAL_APP_ID", APP_ID)
        .with_env("ONESIGNAL_REST_API_KEY", API_KEY)
}

fn create() -> Application {
    configure().create()
}

/// OneSignal's answer to a request it accepted and created a notification for.
fn accepted() -> client::FakeResponse {
    client::response().json(json!({ "id": NOTIFICATION_ID, "external_id": null }))
}

/// A notifiable, as an application's `User` model would be.
struct User {
    id: u64,
    name: &'static str,
    target: Option<Target>,
}

impl Receives<OneSignal> for User {
    fn route(&self) -> Option<Target> {
        self.target.clone()
    }
}

fn user(target: Option<Target>) -> User {
    User {
        id: 42,
        name: "Taylor",
        target,
    }
}

/// A user routed the usual way: by their own ID, as the external ID.
fn taylor() -> User {
    user(Some(Target::external_id(42)))
}

struct AccountApproved;

#[notification]
impl AccountApproved {
    #[via(OneSignal)]
    fn onesignal(&self, user: &User) -> OneSignalMessage {
        OneSignalMessage::new()
            .subject("Your account was approved!")
            .body(format!("Welcome aboard, {}.", user.name))
            .url("https://example.com/account")
            .web_button(
                WebButton::new("link-1")
                    .text("Click here")
                    .icon("https://example.com/icon.png")
                    .url("https://example.com/account"),
            )
            .button(Button::new("open").text("Open"))
            .data("user_id", user.id)
    }
}

/// A notification whose OneSignal method returns plain text.
struct OrderShipped;

#[notification]
impl OrderShipped {
    #[via(OneSignal)]
    fn onesignal(&self, _user: &User) -> String {
        "Your order is on its way.".to_owned()
    }
}

/// A notification that builds a message OneSignal would refuse.
struct Broken;

#[notification]
impl Broken {
    #[via(OneSignal)]
    fn onesignal(&self, _user: &User) -> OneSignalMessage {
        OneSignalMessage::new().subject("A title and nothing else")
    }
}

#[laravel::test(app = create)]
async fn a_notification_is_posted_to_onesignal_with_the_key(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(ENDPOINT, accepted());

    notification::to(&taylor()).send(AccountApproved).await?;

    http.assert_sent_count(1);
    http.assert_sent(|request| {
        request.method() == Method::POST
            && request.url() == ENDPOINT
            && request.has_header("authorization", "Key os_v2_app_test_key")
            && request.header("accept") == Some("application/json")
            && request
                .header("content-type")
                .is_some_and(|kind| kind.starts_with("application/json"))
    });
    http.assert_sent(|request| {
        request.data()
            == json!({
                "app_id": APP_ID,
                "include_aliases": { "external_id": ["42"] },
                "target_channel": "push",
                "contents": { "en": "Welcome aboard, Taylor." },
                "headings": { "en": "Your account was approved!" },
                "url": "https://example.com/account",
                "buttons": [{ "id": "open", "text": "Open" }],
                "web_buttons": [{
                    "id": "link-1",
                    "text": "Click here",
                    "icon": "https://example.com/icon.png",
                    "url": "https://example.com/account",
                }],
                "data": { "user_id": 42 },
            })
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn each_kind_of_target_is_routed_its_own_way(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(ENDPOINT, accepted());

    for target in [
        Target::external_ids([42, 43]),
        Target::subscriptions(["1dd608f2-c6a1-11e3-851d-000c2940e62c"]),
        Target::segment("Subscribed Users"),
        Target::tag("plan", "pro"),
        Target::alias("onesignal_id", ["9f3e"]),
    ] {
        notification::to(&user(Some(target)))
            .send(OrderShipped)
            .await?;
    }

    http.assert_sent_count(5);
    http.assert_sent(|request| {
        request.data()["include_aliases"] == json!({ "external_id": ["42", "43"] })
            && request.data()["target_channel"] == "push"
    });
    http.assert_sent(|request| {
        request.data()["include_subscription_ids"]
            == json!(["1dd608f2-c6a1-11e3-851d-000c2940e62c"])
            && request.data().get("target_channel").is_none()
    });
    http.assert_sent(|request| request.data()["included_segments"] == json!(["Subscribed Users"]));
    http.assert_sent(|request| {
        request.data()["filters"]
            == json!([{ "field": "tag", "key": "plan", "relation": "=", "value": "pro" }])
    });
    http.assert_sent(|request| {
        request.data()["include_aliases"] == json!({ "onesignal_id": ["9f3e"] })
    });
    http.assert_sent(|request| {
        request.data()["contents"] == json!({ "en": "Your order is on its way." })
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn a_notifiable_without_a_target_is_skipped(_app: Application) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests();

    notification::to(&user(None)).send(AccountApproved).await?;

    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = create)]
async fn an_invalid_message_fails_before_anything_is_sent(_app: Application) {
    let http = client::fake().prevent_stray_requests();

    let error = notification::to(&taylor())
        .send(Broken)
        .await
        .expect_err("the message has no body")
        .to_string();

    assert!(
        error.contains("A OneSignal message needs a body."),
        "{error}"
    );

    // Queueing checks the message too, so a broken one never reaches a worker.
    let error = notification::to(&taylor())
        .queue(Broken)
        .await
        .expect_err("the message has no body")
        .to_string();

    assert!(
        error.contains("A OneSignal message needs a body."),
        "{error}"
    );

    let error = send(Target::external_ids(Vec::<String>::new()), "Hello")
        .await
        .expect_err("the target names nobody")
        .to_string();

    assert_eq!(
        error,
        "The OneSignal route is empty: it names nobody to notify."
    );
    http.assert_nothing_sent();
}

#[laravel::test(app = create)]
async fn sending_directly_returns_what_onesignal_answered(
    _app: Application,
) -> laravel::Result<()> {
    let _http = client::fake()
        .prevent_stray_requests()
        .with(ENDPOINT, accepted());

    let receipt = send(Target::segment("Subscribed Users"), "We're back online.").await?;

    assert!(receipt.was_sent());
    assert_eq!(receipt.id(), Some(NOTIFICATION_ID));
    assert!(receipt.errors().is_empty());
    assert_eq!(receipt.answer()["external_id"], json!(null));

    Ok(())
}

#[laravel::test(app = create)]
async fn a_user_nobody_can_reach_is_not_an_error(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with(
        ENDPOINT,
        client::response().json(json!({
            "id": "",
            "errors": ["All included players are not subscribed"],
        })),
    );

    // Through the channel, the notification simply goes nowhere.
    notification::to(&taylor()).send(OrderShipped).await?;

    // Sent directly, the receipt says so.
    let receipt = send(Target::external_id(42), "Hello").await?;

    assert!(!receipt.was_sent());
    assert_eq!(
        receipt.errors(),
        ["All included players are not subscribed"]
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn ids_onesignal_doesnt_know_are_reported_on_the_receipt(
    _app: Application,
) -> laravel::Result<()> {
    let _http = client::fake().with(
        ENDPOINT,
        client::response().json(json!({
            "id": NOTIFICATION_ID,
            "errors": { "invalid_aliases": { "external_id": ["43"] } },
        })),
    );

    let receipt = send(Target::external_ids([42, 43]), "Hello").await?;

    assert!(receipt.was_sent());
    assert_eq!(
        receipt.errors(),
        [r#"invalid_aliases: {"external_id":["43"]}"#]
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn a_refused_request_is_an_error_that_says_why(_app: Application) {
    let _http = client::fake().with(
        ENDPOINT,
        client::response().status(400).json(
            json!({ "errors": ["Message Notifications must have English language content"] }),
        ),
    );

    let error = send(Target::external_id(42), "Hello")
        .await
        .expect_err("OneSignal refused the request");

    assert_eq!(
        error.to_string(),
        "OneSignal refused the notification with HTTP 400. Message Notifications must have English language content"
    );
    assert!(!format!("{error:?}").contains(API_KEY), "{error:?}");
}

#[laravel::test(app = create)]
async fn other_failures_have_their_own_errors(_app: Application) {
    let _http = client::fake().with(
        ENDPOINT,
        client::response().status(403).json(json!({
            "errors": ["This API is not available for applications on your plan."],
        })),
    );
    let error = send(Target::external_id(42), "Hello")
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        error,
        "OneSignal refused the notification with HTTP 403. This API is not available for applications on your plan."
    );
    drop(_http);

    let _http = client::fake().with(
        ENDPOINT,
        client::response()
            .status(503)
            .body("Service temporarily unavailable."),
    );
    let error = send(Target::external_id(42), "Hello")
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        error,
        "OneSignal refused the notification with HTTP 503. Service temporarily unavailable."
    );
    drop(_http);

    let _http = client::fake().with(ENDPOINT, client::failed_connection());
    let error = send(Target::external_id(42), "Hello").await.unwrap_err();
    assert_eq!(error.to_string(), Error::Unreachable.to_string());
    assert!(!format!("{error:?}").contains(API_KEY), "{error:?}");
    drop(_http);

    let _http = client::fake().with(
        ENDPOINT,
        client::response().body("<html>A proxy's page</html>"),
    );
    let error = send(Target::external_id(42), "Hello")
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(error, "OneSignal's answer couldn't be read.");
}

#[laravel::test]
async fn sending_needs_an_app_and_a_key() {
    let without_app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(OneSignalServiceProvider);
        })
        .with_env("ONESIGNAL_REST_API_KEY", API_KEY)
        .create();

    // An application without credentials still starts, so tests and local work don't need them.
    without_app
        .boot()
        .await
        .expect("missing credentials don't stop the application");

    without_app
        .scope(async || {
            let http = client::fake().prevent_stray_requests();

            let error = send(Target::external_id(42), "Hello")
                .await
                .unwrap_err()
                .to_string();

            assert_eq!(
                error,
                "No OneSignal app is configured. Set `ONESIGNAL_APP_ID`."
            );
            http.assert_nothing_sent();
        })
        .await;

    let without_key = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(OneSignalServiceProvider);
        })
        .with_env("ONESIGNAL_APP_ID", APP_ID)
        .with_env("ONESIGNAL_REST_API_KEY", "  ")
        .create();

    without_key
        .scope(async || {
            let error = send(Target::external_id(42), "Hello")
                .await
                .unwrap_err()
                .to_string();

            assert_eq!(
                error,
                "No OneSignal API key is configured. Set `ONESIGNAL_REST_API_KEY`."
            );
        })
        .await;

    let without_provider = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create();

    without_provider
        .scope(async || {
            let error = send(Target::external_id(42), "Hello").await.unwrap_err().to_string();

            assert_eq!(
                error,
                "The OneSignal configuration isn't loaded. Add `OneSignalServiceProvider` in `with_providers`."
            );
        })
        .await;
}

#[laravel::test]
async fn the_environment_and_the_application_set_the_configuration() {
    let app = configure()
        .with_env("ONESIGNAL_REST_API_URL", "http://localhost:9000/")
        .with_env("ONESIGNAL_TIMEOUT", "3")
        .create();

    {
        let config = app.config();
        let onesignal = config.section::<OneSignalConfig>();

        assert_eq!(onesignal.app_id.as_deref(), Some(APP_ID));
        assert_eq!(onesignal.api_key.as_deref(), Some(API_KEY));
        assert_eq!(onesignal.api_url, "http://localhost:9000/");
        assert_eq!(
            onesignal.endpoint(),
            "http://localhost:9000/notifications?c=push"
        );
        assert_eq!(std::time::Duration::from(onesignal.timeout).as_secs(), 3);
    }

    app.scope(async || {
        let http = client::fake()
            .prevent_stray_requests()
            .with("http://localhost:9000/notifications?c=push", accepted());

        send(Target::external_id(42), "Hello").await.unwrap();

        http.assert_sent_count(1);
    })
    .await;

    // What the application sets in code wins over the environment.
    let app = configure()
        .with_config(|config, _| {
            let onesignal = config.section_mut::<OneSignalConfig>();

            onesignal.app_id = Some("another-app".into());
            onesignal.api_key = Some("another-key".into());
        })
        .create();

    app.scope(async || {
        let http = client::fake()
            .prevent_stray_requests()
            .with(ENDPOINT, accepted());

        send(Target::external_id(42), "Hello").await.unwrap();

        http.assert_sent(|request| {
            request.data()["app_id"] == "another-app"
                && request.has_header("authorization", "Key another-key")
        });
    })
    .await;
}

#[laravel::test]
async fn an_api_url_that_isnt_a_url_stops_the_application_from_booting() {
    let error = configure()
        .with_env("ONESIGNAL_REST_API_URL", "api.onesignal.com")
        .create()
        .boot()
        .await
        .expect_err("the URL has no scheme")
        .to_string();

    assert!(
        error.ends_with("The OneSignal API URL `api.onesignal.com` must be an http or https URL."),
        "{error}"
    );

    create()
        .boot()
        .await
        .expect("the default configuration is valid");
}

#[laravel::test(app = create)]
async fn a_queued_notification_is_delivered_from_the_queue(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(ENDPOINT, accepted());

    // The `sync` connection runs the queued job at once, through the same serialized
    // target and message a worker would read.
    notification::to(&taylor())
        .queue(AccountApproved)
        .on_connection("sync")
        .await?;

    http.assert_sent_count(1);
    http.assert_sent(|request| {
        request.data()["include_aliases"] == json!({ "external_id": ["42"] })
            && request.data()["headings"]["en"] == "Your account was approved!"
            && request.data()["web_buttons"][0]["url"] == "https://example.com/account"
            && request.data()["data"]["user_id"] == 42
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn the_notification_fake_records_the_built_message(_app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();
    let http = client::fake().prevent_stray_requests();

    notification::to(&taylor()).send(AccountApproved).await?;
    notification::to(&taylor()).queue(OrderShipped).await?;

    notifications.assert_sent::<AccountApproved>();
    notifications.assert_sent_where::<AccountApproved>(|sent| {
        sent.message::<OneSignal>().is_some_and(|message| {
            let payload = message.to_payload(APP_ID, &Target::external_id(42));

            payload["headings"]["en"] == "Your account was approved!"
                && payload["contents"]["en"] == "Welcome aboard, Taylor."
        })
    });
    notifications.assert_sent_where::<OrderShipped>(|sent| {
        sent.queued() && sent.message::<OneSignal>().is_some()
    });
    http.assert_nothing_sent();

    Ok(())
}
