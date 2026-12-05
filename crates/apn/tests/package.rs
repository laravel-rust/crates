//! The channels inside a booted application: routing, the requests APNs receives, the token
//! that signs them, APNs's answers, the failure event, fakes, and boot checks.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use laravel::event::{self, Event};
use laravel::foundation::ApplicationBuilder;
use laravel::http::Method;
use laravel::http::client;
use laravel::notification;
use laravel::notification::Receives;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use laravel_apn::{
    Apn, ApnConfig, ApnMessage, ApnServiceProvider, ApnVoip, DeliveryFailed, Devices, Error,
    InterruptionLevel, Priority, PushType, send,
};
use ring::rand::SystemRandom;
use ring::signature::{
    ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair,
    UnparsedPublicKey,
};
use serde_json::{Value, json};

const KEY_ID: &str = "ABC123DEFG";
const TEAM_ID: &str = "DEF123GHIJ";
const BUNDLE_ID: &str = "com.example.App";

const IPHONE: &str = "00fc13adff785122b4ad28809a3420982341241421348097878e577c991de8f0";
const IPAD: &str = "5ab3f1c0e2d4968770fc13adff785122b4ad28809a342098234124142134809a";
const WATCH: &str = "9d0ee2a1b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e";
const VOIP_TOKEN: &str = "c1d2e3f405162738495a6b7c8d9e0f102132435465768798a9bacbdcedfe0f1a";

const APNS_ID: &str = "eabeae54-14a8-11e5-b60b-1697f925ec7b";

/// A key as Apple issues one, made for this test run: its PEM text, and its public half.
fn key() -> &'static (String, Vec<u8>) {
    static KEY: OnceLock<(String, Vec<u8>)> = OnceLock::new();

    KEY.get_or_init(|| {
        let random = SystemRandom::new();
        let document =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).unwrap();
        let pair =
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, document.as_ref(), &random)
                .unwrap();

        let encoded = STANDARD.encode(document.as_ref());
        let lines: Vec<&str> = encoded
            .as_bytes()
            .chunks(64)
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            lines.join("\n")
        );

        (pem, pair.public_key().as_ref().to_vec())
    })
}

/// The key on one line, the way it is kept in an environment variable.
fn key_on_one_line() -> String {
    key().0.trim_end().replace('\n', "\\n")
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ApnServiceProvider);
        })
        .with_env("APN_KEY_ID", KEY_ID)
        .with_env("APN_TEAM_ID", TEAM_ID)
        .with_env("APN_BUNDLE_ID", BUNDLE_ID)
        .with_env("APN_PRIVATE_KEY", key_on_one_line())
}

fn create() -> Application {
    configure().create()
}

fn endpoint(token: &str) -> String {
    format!("https://api.push.apple.com/3/device/{token}")
}

/// APNs's answer to a notification it accepted.
fn accepted() -> client::FakeResponse {
    client::response().header("apns-id", APNS_ID)
}

/// APNs's answer to a notification it refused.
fn refused(status: u16, reason: &str) -> client::FakeResponse {
    client::response()
        .status(status)
        .header("apns-id", APNS_ID)
        .json(json!({ "reason": reason }))
}

/// The claims of the provider token on a request, after checking that the token is signed
/// with the configured key.
fn verified_claims(request: &client::Request) -> Value {
    let token = request
        .header("authorization")
        .and_then(|value| value.strip_prefix("bearer "))
        .expect("the request carries a bearer token");
    let parts: Vec<&str> = token.split('.').collect();
    assert_eq!(parts.len(), 3, "a JWT has three parts");

    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
    assert_eq!(header, json!({ "alg": "ES256", "kid": KEY_ID }));

    let signed = format!("{}.{}", parts[0], parts[1]);
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &key().1)
        .verify(
            signed.as_bytes(),
            &URL_SAFE_NO_PAD.decode(parts[2]).unwrap(),
        )
        .expect("the token is signed with the configured key");

    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap()
}

fn bearer(request: &client::Request) -> String {
    request.header("authorization").unwrap().to_owned()
}

/// A notifiable, as an application's `User` model would be.
struct User {
    name: &'static str,
    devices: Option<Devices>,
    voip: Option<Devices>,
}

impl Receives<Apn> for User {
    fn route(&self) -> Option<Devices> {
        self.devices.clone()
    }
}

impl Receives<ApnVoip> for User {
    fn route(&self) -> Option<Devices> {
        self.voip.clone()
    }
}

fn user(devices: impl Into<Devices>) -> User {
    User {
        name: "Taylor",
        devices: Some(devices.into()),
        voip: Some(VOIP_TOKEN.into()),
    }
}

struct AccountApproved;

#[notification]
impl AccountApproved {
    #[via(Apn)]
    fn apn(&self, user: &User) -> ApnMessage {
        ApnMessage::new()
            .badge(1)
            .title("Account approved")
            .body(format!("Welcome aboard, {}.", user.name))
            .sound("default")
            .custom("account_id", 42)
    }
}

/// A notification whose APNs method returns plain text.
struct OrderShipped;

#[notification]
impl OrderShipped {
    #[via(Apn)]
    fn apn(&self, _user: &User) -> String {
        "Your order is on its way.".to_owned()
    }
}

/// A notification that only wakes the app.
struct SyncOrders;

#[notification]
impl SyncOrders {
    #[via(Apn)]
    fn apn(&self, _user: &User) -> ApnMessage {
        ApnMessage::new()
            .content_available()
            .custom("sync", "orders")
    }
}

struct IncomingCall {
    caller: &'static str,
}

#[notification]
impl IncomingCall {
    #[via(ApnVoip)]
    fn voip(&self, _user: &User) -> ApnMessage {
        ApnMessage::new()
            .custom("caller", self.caller)
            .custom("call_id", 7)
            .deliver_once()
    }
}

/// A notification that builds a message APNs would refuse.
struct Empty;

#[notification]
impl Empty {
    #[via(Apn)]
    fn apn(&self, _user: &User) -> ApnMessage {
        ApnMessage::new()
    }
}

#[laravel::test(app = create)]
async fn a_notification_is_posted_to_apns_for_each_device(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("api.push.apple.com/3/device/*", accepted());
    let before = laravel::now().timestamp().as_second();

    notification::to(&user([IPHONE, IPAD]))
        .send(AccountApproved)
        .await?;

    http.assert_sent_count(2);

    for token in [IPHONE, IPAD] {
        http.assert_sent(|request| {
            request.method() == Method::POST
                && request.url() == endpoint(token)
                && request.has_header("apns-topic", BUNDLE_ID)
                && request.has_header("apns-push-type", "alert")
                && request.header("apns-priority").is_none()
                && request.header("apns-expiration").is_none()
                && request.header("apns-collapse-id").is_none()
                && request
                    .header("content-type")
                    .is_some_and(|kind| kind.starts_with("application/json"))
        });
        http.assert_sent(|request| {
            request.url() == endpoint(token)
                && request.data()
                    == json!({
                        "aps": {
                            "alert": { "title": "Account approved", "body": "Welcome aboard, Taylor." },
                            "badge": 1,
                            "sound": "default",
                        },
                        "account_id": 42,
                    })
        });
    }

    for (request, _) in http.recorded() {
        let claims = verified_claims(&request);

        assert_eq!(claims["iss"], TEAM_ID);
        let issued_at = claims["iat"]
            .as_i64()
            .expect("`iat` is a number of seconds");
        assert!((before..=before + 5).contains(&issued_at), "{issued_at}");
        assert_eq!(claims.as_object().unwrap().len(), 2);
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn plain_text_becomes_the_alerts_body(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("api.push.apple.com/*", accepted());

    notification::to(&user(IPHONE)).send(OrderShipped).await?;

    http.assert_sent_count(1);
    http.assert_sent(|request| {
        request.data() == json!({ "aps": { "alert": { "body": "Your order is on its way." } } })
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn one_token_signs_every_request_until_it_is_fifty_minutes_old(
    app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("api.push.apple.com/*", accepted());

    app.freeze_time();
    let start = laravel::now().timestamp().as_second();

    send([IPHONE, IPAD, WATCH], "One").await?;
    app.travel(49.minutes());
    send(IPHONE, "Two").await?;

    let recorded = http.recorded();
    let first = bearer(&recorded[0].0);

    assert_eq!(recorded.len(), 4);
    assert!(recorded.iter().all(|(request, _)| bearer(request) == first));
    assert_eq!(verified_claims(&recorded[0].0)["iat"], start);

    // APNs refuses a token older than an hour, so a new one is signed in good time.
    app.travel(2.minutes());
    send(IPHONE, "Three").await?;

    let recorded = http.recorded();
    let renewed = &recorded[4].0;

    assert_ne!(bearer(renewed), first);
    assert_eq!(verified_claims(renewed)["iat"], start + 51 * 60);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_notifiable_without_devices_is_skipped(_app: Application) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests();

    let nobody = User {
        name: "Taylor",
        devices: None,
        voip: None,
    };
    notification::to(&nobody).send(AccountApproved).await?;
    notification::to(&nobody)
        .send(IncomingCall { caller: "Abigail" })
        .await?;

    // A user who has no devices yet has an empty list, which isn't an error either.
    notification::to(&user(Vec::<String>::new()))
        .send(AccountApproved)
        .await?;

    let report = send(Vec::<String>::new(), "Hello").await?;
    assert!(report.all_delivered());
    assert!(report.delivered().is_empty());

    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = create)]
async fn an_invalid_message_fails_before_anything_is_sent(_app: Application) {
    let http = client::fake().prevent_stray_requests();

    let error = notification::to(&user(IPHONE))
        .send(Empty)
        .await
        .expect_err("the message is empty")
        .to_string();
    assert!(error.contains(&Error::EmptyMessage.to_string()), "{error}");

    // Queueing checks the message too, so a broken one never reaches a worker.
    let error = notification::to(&user(IPHONE))
        .queue(Empty)
        .await
        .expect_err("the message is empty")
        .to_string();
    assert!(error.contains(&Error::EmptyMessage.to_string()), "{error}");

    let error = send(IPHONE, ApnMessage::new().body("a".repeat(5000)))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        error,
        "The APNs payload is 5029 bytes, and APNs accepts at most 4096."
    );

    let error = send(
        IPHONE,
        ApnMessage::new().body("Hi").collapse_id("x".repeat(65)),
    )
    .await
    .unwrap_err()
    .to_string();
    assert_eq!(
        error,
        "The APNs collapse ID is 65 bytes long, and APNs allows 64."
    );

    http.assert_nothing_sent();
}

#[laravel::test(app = create)]
async fn sending_directly_reports_what_happened_on_each_device(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(&endpoint(IPHONE), accepted())
        .with(
            &endpoint(IPAD),
            client::response()
                .status(410)
                .header("apns-id", "0e2f1b4c-14a8-11e5-b60b-1697f925ec7b")
                .json(json!({ "reason": "Unregistered", "timestamp": 1_796_000_000_000_i64 })),
        )
        .with(&endpoint(WATCH), refused(400, "BadDeviceToken"));

    let report = send(
        [IPHONE, IPAD, "not a token", WATCH],
        ApnMessage::new().title("Account approved").body("Welcome!"),
    )
    .await?;

    assert!(!report.all_delivered());

    assert_eq!(report.delivered().len(), 1);
    assert_eq!(report.delivered()[0].token, IPHONE);
    assert_eq!(report.delivered()[0].apns_id.as_deref(), Some(APNS_ID));

    // The failures come in the order of the devices.
    let failed = report.failed();
    assert_eq!(failed.len(), 3);

    assert_eq!(failed[0].token, IPAD);
    assert_eq!(failed[0].status, 410);
    assert_eq!(failed[0].reason, "Unregistered");
    assert_eq!(failed[0].timestamp, Some(1_796_000_000_000));
    assert_eq!(
        failed[0].apns_id.as_deref(),
        Some("0e2f1b4c-14a8-11e5-b60b-1697f925ec7b")
    );
    assert!(failed[0].is_unregistered());

    // A token that isn't hexadecimal can't be a device token, so APNs isn't asked.
    assert_eq!(failed[1].token, "not a token");
    assert_eq!(failed[1].status, 400);
    assert_eq!(failed[1].reason, "BadDeviceToken");
    assert_eq!(failed[1].apns_id, None);

    assert_eq!(failed[2].token, WATCH);
    assert_eq!(failed[2].reason, "BadDeviceToken");
    assert_eq!(failed[2].timestamp, None);

    // Only the token APNs says is gone is one to delete. `BadDeviceToken` can also mean a
    // good token was sent to the wrong server.
    assert!(!failed[1].is_unregistered());
    assert!(!failed[2].is_unregistered());
    assert_eq!(report.unregistered().collect::<Vec<_>>(), [IPAD]);
    http.assert_sent_count(3);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_busy_device_fails_without_being_called_unregistered(
    _app: Application,
) -> laravel::Result<()> {
    let _http = client::fake()
        .prevent_stray_requests()
        .with("api.push.apple.com/*", refused(429, "TooManyRequests"));

    let report = send(IPHONE, "Hello").await?;

    assert_eq!(report.failed().len(), 1);
    assert_eq!(report.failed()[0].reason, "TooManyRequests");
    assert_eq!(report.failed()[0].status, 429);
    assert!(!report.failed()[0].is_unregistered());
    assert_eq!(report.unregistered().count(), 0);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_notification_reaches_many_devices_in_order(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("api.push.apple.com/*", accepted());

    let tokens: Vec<String> = (0..60).map(|index| format!("{index:064x}")).collect();
    let report = send(tokens.clone(), "Hello, everyone.").await?;

    assert!(report.all_delivered());
    assert_eq!(
        report
            .delivered()
            .iter()
            .map(|delivery| delivery.token.clone())
            .collect::<Vec<_>>(),
        tokens
    );
    http.assert_sent_count(60);

    Ok(())
}

#[laravel::test(app = create)]
async fn the_channel_dispatches_an_event_for_each_device_apns_refused(
    _app: Application,
) -> laravel::Result<()> {
    let events = event::fake();
    let _http = client::fake()
        .prevent_stray_requests()
        .with(&endpoint(IPHONE), accepted())
        .with(
            &endpoint(IPAD),
            client::response()
                .status(410)
                .header("apns-id", APNS_ID)
                .json(json!({ "reason": "Unregistered", "timestamp": 1_796_000_000_000_i64 })),
        )
        .with(&endpoint(WATCH), refused(400, "DeviceTokenNotForTopic"))
        .with(&endpoint(VOIP_TOKEN), refused(410, "ExpiredToken"));

    // The notification itself succeeds: it reached the device it could reach.
    notification::to(&user([IPHONE, IPAD, WATCH]))
        .send(AccountApproved)
        .await?;

    events.assert_dispatched_times::<DeliveryFailed>(2);
    events.assert_dispatched_where::<DeliveryFailed>(|event| {
        *event
            == DeliveryFailed {
                token: IPAD.to_owned(),
                reason: "Unregistered".to_owned(),
                status: 410,
                apns_id: Some(APNS_ID.to_owned()),
                timestamp: Some(1_796_000_000_000),
                voip: false,
            }
            && event.is_unregistered()
    });
    events.assert_dispatched_where::<DeliveryFailed>(|event| {
        event.token == WATCH
            && event.reason == "DeviceTokenNotForTopic"
            && !event.voip
            && !event.is_unregistered()
    });

    // A VoIP token is a different token, and the event says which kind failed.
    notification::to(&user(IPHONE))
        .send(IncomingCall { caller: "Abigail" })
        .await?;

    events.assert_dispatched_times::<DeliveryFailed>(3);
    events.assert_dispatched_where::<DeliveryFailed>(|event| {
        event.token == VOIP_TOKEN
            && event.reason == "ExpiredToken"
            && event.voip
            && event.is_unregistered()
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn nothing_is_dispatched_when_every_device_took_the_notification(
    _app: Application,
) -> laravel::Result<()> {
    let events = event::fake();
    let _http = client::fake()
        .prevent_stray_requests()
        .with("api.push.apple.com/*", accepted());

    notification::to(&user([IPHONE, IPAD]))
        .send(AccountApproved)
        .await?;

    events.assert_not_dispatched::<DeliveryFailed>();

    Ok(())
}

static HEARD: AtomicUsize = AtomicUsize::new(0);

#[laravel::test]
async fn a_listener_that_fails_doesnt_fail_the_notification() -> laravel::Result<()> {
    let app = configure()
        .with_events(|events, _config| {
            events.listen(
                async |event: Event<DeliveryFailed>| -> laravel::Result<()> {
                    HEARD.fetch_add(1, Ordering::SeqCst);

                    Err(laravel::Error::msg(format!(
                        "couldn't delete {}",
                        event.token
                    )))
                },
            );
        })
        .create();

    app.scope(async || {
        let _http = client::fake()
            .prevent_stray_requests()
            .with("api.push.apple.com/*", refused(410, "Unregistered"));

        notification::to(&user([IPHONE, IPAD]))
            .send(AccountApproved)
            .await
            .expect("the notification was sent, whatever a listener did afterwards");
    })
    .await;

    assert_eq!(HEARD.load(Ordering::SeqCst), 2);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_refusal_that_isnt_about_a_device_is_an_error(_app: Application) {
    for (status, reason, message) in [
        (
            403,
            "InvalidProviderToken",
            "APNs refused the notification with HTTP 403: InvalidProviderToken.",
        ),
        (
            400,
            "TopicDisallowed",
            "APNs refused the notification with HTTP 400: TopicDisallowed.",
        ),
        (
            400,
            "BadCertificateEnvironment",
            "APNs refused the notification with HTTP 400: BadCertificateEnvironment.",
        ),
        (
            503,
            "ServiceUnavailable",
            "APNs refused the notification with HTTP 503: ServiceUnavailable.",
        ),
    ] {
        let events = event::fake();
        let http = client::fake()
            .prevent_stray_requests()
            .with("api.push.apple.com/*", refused(status, reason));

        let error = send(IPHONE, "Hello").await.unwrap_err();
        assert_eq!(error.to_string(), message);

        let error = notification::to(&user(IPHONE))
            .send(AccountApproved)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(message), "{error}");

        events.assert_not_dispatched::<DeliveryFailed>();
        http.assert_sent_count(2);
    }

    // An answer that isn't APNs's JSON, such as a proxy's error page.
    let _http = client::fake().prevent_stray_requests().with(
        "api.push.apple.com/*",
        client::response()
            .status(502)
            .body("<html>Bad gateway</html>"),
    );
    let error = send(IPHONE, "Hello").await.unwrap_err().to_string();
    assert_eq!(
        error,
        "APNs refused the notification with HTTP 502: no reason given."
    );
}

#[laravel::test(app = create)]
async fn an_expired_provider_token_is_signed_again_once(app: Application) -> laravel::Result<()> {
    app.freeze_time();

    let http = client::fake().prevent_stray_requests().with(
        "api.push.apple.com/*",
        client::sequence()
            .push(accepted())
            .push(refused(403, "ExpiredProviderToken"))
            .push(accepted())
            .when_empty(refused(403, "ExpiredProviderToken")),
    );

    send(IPHONE, "One").await?;
    app.travel(5.minutes());

    // APNs says the token is too old. A new one is signed and the request is sent again.
    let report = send(IPHONE, "Two").await?;
    assert!(report.all_delivered());

    let recorded = http.recorded();
    assert_eq!(recorded.len(), 3);
    assert_eq!(bearer(&recorded[0].0), bearer(&recorded[1].0));
    assert_ne!(bearer(&recorded[1].0), bearer(&recorded[2].0));
    assert_eq!(
        verified_claims(&recorded[2].0)["iat"],
        verified_claims(&recorded[0].0)["iat"].as_i64().unwrap() + 300
    );

    // If APNs still says so, the clock or the key is wrong, and trying again won't help.
    let error = send(IPHONE, "Three").await.unwrap_err().to_string();
    assert_eq!(
        error,
        "APNs refused the notification with HTTP 403: ExpiredProviderToken."
    );
    http.assert_sent_count(5);

    Ok(())
}

#[laravel::test(app = create)]
async fn an_unreachable_server_is_an_error_without_the_token(_app: Application) {
    let _http = client::fake().with("api.push.apple.com/*", client::failed_connection());

    let error = send(IPHONE, "Hello").await.unwrap_err();

    assert_eq!(error.to_string(), Error::Unreachable.to_string());
    assert!(!format!("{error:?}").contains("bearer"), "{error:?}");
    assert!(!format!("{error:?}").contains("eyJ"), "{error:?}");
}

#[laravel::test(app = create)]
async fn a_voip_notification_goes_to_the_voip_topic_and_tokens(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("api.push.apple.com/*", accepted());

    notification::to(&user(IPHONE))
        .send(IncomingCall { caller: "Abigail" })
        .await?;

    http.assert_sent_count(1);
    http.assert_sent(|request| {
        request.url() == endpoint(VOIP_TOKEN)
            && request.has_header("apns-topic", "com.example.App.voip")
            && request.has_header("apns-push-type", "voip")
            && request.has_header("apns-expiration", "0")
            && request.data() == json!({ "aps": {}, "caller": "Abigail", "call_id": 7 })
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn a_background_notification_is_sent_as_one(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("api.push.apple.com/*", accepted());

    notification::to(&user(IPHONE)).send(SyncOrders).await?;

    http.assert_sent(|request| {
        request.has_header("apns-push-type", "background")
            && request.has_header("apns-priority", "5")
            && request.has_header("apns-topic", BUNDLE_ID)
            && request.data() == json!({ "aps": { "content-available": 1 }, "sync": "orders" })
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn delivery_options_and_other_push_types_are_sent_as_headers(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("api.push.apple.com/*", accepted());

    send(
        IPHONE,
        ApnMessage::new()
            .title("Order 1042")
            .body("Out for delivery")
            .priority(Priority::Low)
            .expires_at(Timestamp::from_second(1_800_000_000).unwrap())
            .collapse_id("order-1042")
            .apns_id("123e4567-e89b-12d3-a456-4266554400a0")
            .interruption_level(InterruptionLevel::TimeSensitive)
            .thread_id("orders"),
    )
    .await?;

    http.assert_sent(|request| {
        request.has_header("apns-push-type", "alert")
            && request.has_header("apns-priority", "5")
            && request.has_header("apns-expiration", "1800000000")
            && request.has_header("apns-collapse-id", "order-1042")
            && request.has_header("apns-id", "123e4567-e89b-12d3-a456-4266554400a0")
            && request.data()["aps"]["interruption-level"] == "time-sensitive"
            && request.data()["aps"]["thread-id"] == "orders"
    });

    send(
        IPHONE,
        ApnMessage::live_activity()
            .event("update")
            .timestamp(Timestamp::from_second(1_796_500_000).unwrap())
            .content_state(json!({ "driver": "Anne", "eta": 12 })),
    )
    .await?;

    // A moment from the application's clock is a timestamp too.
    let later = laravel::now() + 1.hours();
    let message = ApnMessage::new().body("Hi").expires_at(&later);
    assert!(message.validate().is_ok());

    http.assert_sent(|request| {
        request.has_header("apns-push-type", "liveactivity")
            && request.has_header("apns-topic", "com.example.App.push-type.liveactivity")
            && request.data()
                == json!({ "aps": {
                    "timestamp": 1_796_500_000,
                    "event": "update",
                    "content-state": { "driver": "Anne", "eta": 12 },
                } })
    });

    // A topic of your own replaces the bundle ID and its suffix.
    send(
        IPHONE,
        ApnMessage::new()
            .body("Hello")
            .topic("com.example.App.Clip"),
    )
    .await?;

    http.assert_sent(|request| request.has_header("apns-topic", "com.example.App.Clip"));

    Ok(())
}

#[laravel::test]
async fn the_sandbox_server_is_used_outside_production() -> laravel::Result<()> {
    let app = configure().with_env("APN_PRODUCTION", "false").create();

    app.scope(async || {
        let http = client::fake()
            .prevent_stray_requests()
            .with("api.sandbox.push.apple.com/3/device/*", accepted());

        send(IPHONE, "Hello").await.expect("the sandbox accepts it");

        http.assert_sent(|request| {
            request.url() == format!("https://api.sandbox.push.apple.com/3/device/{IPHONE}")
        });
    })
    .await;

    Ok(())
}

#[laravel::test]
async fn sending_needs_the_key_and_the_ids() {
    // An application with none of the settings still starts, so tests and local work don't
    // need them.
    let unconfigured = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ApnServiceProvider);
        })
        .create();

    unconfigured
        .boot()
        .await
        .expect("missing credentials don't stop the application");

    unconfigured
        .scope(async || {
            let http = client::fake().prevent_stray_requests();

            let error = send(IPHONE, "Hello").await.unwrap_err().to_string();

            assert!(
                error.ends_with("APNs isn't configured: set `APN_KEY_ID`."),
                "{error}"
            );
            http.assert_nothing_sent();
        })
        .await;

    // Once some of them are there, a missing one is a mistake, and the application says so
    // when it starts.
    for (missing, variable) in [
        ("APN_KEY_ID", "APN_KEY_ID"),
        ("APN_TEAM_ID", "APN_TEAM_ID"),
        ("APN_BUNDLE_ID", "APN_BUNDLE_ID"),
        ("APN_PRIVATE_KEY", "APN_PRIVATE_KEY"),
    ] {
        let app = configure().with_env(missing, "  ").create();
        let error = app.boot().await.unwrap_err().to_string();

        assert!(
            error.ends_with(&format!("APNs isn't configured: set `{variable}`.")),
            "{error}"
        );
    }

    let without_provider = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create();

    without_provider
        .scope(async || {
            let error = send(IPHONE, "Hello").await.unwrap_err().to_string();

            assert_eq!(
                error,
                "The APNs configuration isn't loaded. Add `ApnServiceProvider` in `with_providers`."
            );
        })
        .await;
}

#[laravel::test]
async fn the_key_may_be_a_file() -> laravel::Result<()> {
    let directory = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("apn-keys");
    std::fs::create_dir_all(&directory)?;
    let path = directory.join("AuthKey_ABC123DEFG.p8");
    std::fs::write(&path, &key().0)?;

    // An absolute path.
    let app = configure()
        .with_env("APN_PRIVATE_KEY", path.to_str().unwrap())
        .create();
    app.boot().await?;

    app.scope(async || {
        let http = client::fake()
            .prevent_stray_requests()
            .with("api.push.apple.com/*", accepted());

        send(IPHONE, "Hello")
            .await
            .expect("the key in the file signs the token");

        let recorded = http.recorded();
        assert_eq!(verified_claims(&recorded[0].0)["iss"], TEAM_ID);
    })
    .await;

    // A relative path starts at the application's base path.
    let app = Application::configure()
        .for_testing(directory.to_str().unwrap())
        .with_providers(|providers| {
            providers.add(ApnServiceProvider);
        })
        .with_env("APN_KEY_ID", KEY_ID)
        .with_env("APN_TEAM_ID", TEAM_ID)
        .with_env("APN_BUNDLE_ID", BUNDLE_ID)
        .with_env("APN_PRIVATE_KEY", "AuthKey_ABC123DEFG.p8")
        .create();
    app.boot().await?;

    app.scope(async || {
        let _http = client::fake()
            .prevent_stray_requests()
            .with("api.push.apple.com/*", accepted());

        send(IPHONE, "Hello")
            .await
            .expect("the key is found from the base path");
    })
    .await;

    Ok(())
}

#[laravel::test]
async fn a_key_that_cant_be_used_stops_the_application_from_booting() {
    let missing = configure()
        .with_env("APN_PRIVATE_KEY", "storage/keys/missing.p8")
        .create();
    let error = missing.boot().await.unwrap_err().to_string();
    assert!(
        error.ends_with("The APNs key file `storage/keys/missing.p8` can't be read."),
        "{error}"
    );

    let invalid = configure()
        .with_env(
            "APN_PRIVATE_KEY",
            "-----BEGIN PRIVATE KEY-----\\nAAAA\\n-----END PRIVATE KEY-----",
        )
        .create();
    let error = invalid.boot().await.unwrap_err().to_string();
    assert!(error.ends_with(&Error::InvalidKey.to_string()), "{error}");
    assert!(!error.contains("AAAA"), "{error}");
}

#[laravel::test]
async fn the_environment_and_the_application_set_the_configuration() {
    let app = configure()
        .with_env("APN_PRODUCTION", "false")
        .with_env("APN_TIMEOUT", "3")
        .create();

    let config = app.config();
    let apn = config.section::<ApnConfig>();

    assert_eq!(apn.key_id.as_deref(), Some(KEY_ID));
    assert_eq!(apn.team_id.as_deref(), Some(TEAM_ID));
    assert_eq!(apn.bundle_id.as_deref(), Some(BUNDLE_ID));
    assert!(!apn.production);
    assert_eq!(apn.url(), "https://api.sandbox.push.apple.com");
    assert_eq!(apn.timeout, std::time::Duration::from_secs(3));

    let printed = format!("{apn:?}");
    assert!(printed.contains("[redacted]"), "{printed}");
    assert!(!printed.contains("PRIVATE KEY"), "{printed}");

    let defaults = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ApnServiceProvider);
        })
        .create();
    let config = defaults.config();
    let apn = config.section::<ApnConfig>();

    assert!(apn.production);
    assert_eq!(apn.url(), "https://api.push.apple.com");
    assert_eq!(apn.timeout, std::time::Duration::from_secs(10));
    assert_eq!(apn.key_id, None);

    // The application's own callback runs after the provider and wins.
    let app = configure()
        .with_env("APN_URL", "http://localhost:2197/")
        .with_config(|config, _env| {
            let apn = config.section_mut::<ApnConfig>();

            apn.bundle_id = Some("com.example.Other".to_owned());
            apn.timeout = std::time::Duration::from_secs(2).into();
        })
        .create();

    app.scope(async || {
        let http = client::fake()
            .prevent_stray_requests()
            .with("localhost:2197/3/device/*", accepted());

        send(IPHONE, "Hello")
            .await
            .expect("the other server accepts it");

        http.assert_sent(|request| {
            request.url() == format!("http://localhost:2197/3/device/{IPHONE}")
                && request.has_header("apns-topic", "com.example.Other")
        });
    })
    .await;
}

#[laravel::test]
async fn a_url_that_isnt_a_url_stops_the_application_from_booting() {
    for url in ["api.push.apple.com", "ftp://example.com", "https://"] {
        let app = configure().with_env("APN_URL", url).create();
        let error = app.boot().await.unwrap_err().to_string();

        assert!(
            error.ends_with(&format!(
                "The APNs URL `{url}` must be an http or https URL."
            )),
            "{error}"
        );
    }
}

#[laravel::test(app = create)]
async fn a_queued_notification_is_delivered_from_the_queue(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with("api.push.apple.com/*", accepted());

    // The `sync` connection runs the queued job at once, through the same serialized devices
    // and message a worker would read.
    notification::to(&user([IPHONE, IPAD]))
        .queue(AccountApproved)
        .on_connection("sync")
        .await?;
    notification::to(&user(IPHONE))
        .queue(IncomingCall { caller: "Abigail" })
        .on_connection("sync")
        .await?;

    http.assert_sent_count(3);
    http.assert_sent(|request| {
        request.url() == endpoint(IPAD)
            && request.data()["aps"]["alert"]["body"] == "Welcome aboard, Taylor."
            && request.data()["account_id"] == 42
    });
    http.assert_sent(|request| {
        request.url() == endpoint(VOIP_TOKEN)
            && request.has_header("apns-push-type", "voip")
            && request.has_header("apns-expiration", "0")
            && request.data()["caller"] == "Abigail"
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn the_notification_fake_records_the_built_message(_app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();
    let http = client::fake().prevent_stray_requests();

    notification::to(&user(IPHONE))
        .send(AccountApproved)
        .await?;
    notification::to(&user(IPHONE)).queue(OrderShipped).await?;

    notifications.assert_sent::<AccountApproved>();
    notifications.assert_sent_where::<AccountApproved>(|sent| {
        sent.message::<Apn>().is_some_and(|message| {
            let payload = message.to_payload();

            payload["aps"]["alert"]["title"] == "Account approved"
                && payload["aps"]["badge"] == 1
                && message.resolved_push_type() == PushType::Alert
        })
    });
    notifications
        .assert_sent_where::<OrderShipped>(|sent| sent.queued() && sent.message::<Apn>().is_some());
    http.assert_nothing_sent();

    Ok(())
}
