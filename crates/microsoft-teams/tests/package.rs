//! The channel inside a booted application: routing, delivery, fakes, and boot checks.

use laravel::foundation::ApplicationBuilder;
use laravel::http::Method;
use laravel::http::client;
use laravel::notification;
use laravel::notification::Receives;
use laravel::testing::prelude::*;
use laravel_microsoft_teams::{
    Error, Teams, TeamsConfig, TeamsMessage, TeamsServiceProvider, Tone, Webhook, send,
};
use serde_json::json;

const DEFAULT_URL: &str = "https://teams.example.com/workflows/default";
const OPS_URL: &str = "https://teams.example.com/workflows/ops";

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(TeamsServiceProvider);
        })
        .with_env("TEAMS_WEBHOOK_URL", DEFAULT_URL)
        .with_config(|config, _| {
            config.section_mut::<TeamsConfig>().webhook("ops", OPS_URL);
        })
}

fn create() -> Application {
    configure().create()
}

/// A notifiable, as an application's `Team` model would be.
struct Team {
    name: &'static str,
    webhook: Option<Webhook>,
}

impl Receives<Teams> for Team {
    fn route(&self) -> Option<Webhook> {
        self.webhook.clone()
    }
}

struct DeployFailed {
    service: &'static str,
}

#[notification]
impl DeployFailed {
    #[via(Teams)]
    fn teams(&self, team: &Team) -> TeamsMessage {
        TeamsMessage::new()
            .tone(Tone::Error)
            .title(format!("{} deploy failed", self.service))
            .text(format!("Heads up, {}.", team.name))
            .fact("Service", self.service)
            .button("Open logs", "https://example.com/logs")
    }
}

/// A notification whose Teams method returns plain text.
struct ImportFinished;

#[notification]
impl ImportFinished {
    #[via(Teams)]
    fn teams(&self, _team: &Team) -> String {
        "The nightly import finished.".to_owned()
    }
}

/// A notification that builds a message Teams would refuse.
struct Broken;

#[notification]
impl Broken {
    #[via(Teams)]
    fn teams(&self, _team: &Team) -> TeamsMessage {
        TeamsMessage::new()
    }
}

fn team(webhook: Option<Webhook>) -> Team {
    Team {
        name: "Platform",
        webhook,
    }
}

#[laravel::test(app = create)]
async fn a_notification_posts_an_adaptive_card_to_the_default_webhook(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(DEFAULT_URL, 202);

    notification::to(&team(Some(Webhook::Default)))
        .send(DeployFailed { service: "api" })
        .await?;

    http.assert_sent_count(1);
    http.assert_sent(|request| {
        let card = &request.data()["attachments"][0]["content"];

        request.method() == Method::POST
            && request.url() == DEFAULT_URL
            && request.data()["type"] == "message"
            && request.data()["attachments"][0]["contentType"]
                == "application/vnd.microsoft.card.adaptive"
            && card["type"] == "AdaptiveCard"
            && card["body"][0]["text"] == "api deploy failed"
            && card["body"][0]["color"] == "Attention"
            && card["body"][1]["text"] == "Heads up, Platform."
            && card["body"][2]["facts"] == json!([{ "title": "Service", "value": "api" }])
            && card["actions"][0]["url"] == "https://example.com/logs"
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn named_and_literal_routes_post_to_their_own_webhooks(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests().with("*", 202);

    notification::to(&team(Some(Webhook::named("ops"))))
        .send(ImportFinished)
        .await?;
    notification::to(&team(Some(Webhook::url("https://custom.example.com/hook"))))
        .send(ImportFinished)
        .await?;

    http.assert_sent_count(2);
    http.assert_sent(|request| {
        request.url() == OPS_URL
            && request.data()["attachments"][0]["content"]["body"][0]["text"]
                == "The nightly import finished."
    });
    http.assert_sent(|request| request.url() == "https://custom.example.com/hook");

    Ok(())
}

#[laravel::test(app = create)]
async fn a_notifiable_without_a_route_is_skipped(_app: Application) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests();

    notification::to(&team(None)).send(ImportFinished).await?;

    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = create)]
async fn an_invalid_message_fails_before_anything_is_sent(_app: Application) {
    let http = client::fake().prevent_stray_requests();

    let error = notification::to(&team(Some(Webhook::Default)))
        .send(Broken)
        .await
        .expect_err("an empty message shouldn't send")
        .to_string();

    assert!(error.contains("needs at least one"), "{error}");
    http.assert_nothing_sent();
}

#[laravel::test(app = create)]
async fn a_refused_message_is_an_error_without_the_webhook_url(_app: Application) {
    let _http = client::fake().with(
        DEFAULT_URL,
        client::response().status(400).body("The card is invalid."),
    );

    let error = send(Webhook::Default, "Hello")
        .await
        .expect_err("Teams refused the message");

    assert_eq!(
        error.to_string(),
        "Teams refused the message with HTTP 400. The card is invalid."
    );
    assert!(
        !format!("{error:?}").contains("teams.example.com"),
        "{error:?}"
    );
}

#[laravel::test(app = create)]
async fn an_unreachable_webhook_is_an_error_without_the_webhook_url(_app: Application) {
    let _http = client::fake().with(DEFAULT_URL, client::failed_connection());

    let error = send(Webhook::Default, "Hello")
        .await
        .expect_err("Teams can't be reached");

    assert_eq!(error.to_string(), Error::Unreachable.to_string());
    assert!(
        !format!("{error:?}").contains("teams.example.com"),
        "{error:?}"
    );
}

#[laravel::test(app = create)]
async fn a_failed_notification_reports_the_refusal(_app: Application) {
    let _http = client::fake().with(DEFAULT_URL, 503);

    let error = notification::to(&team(Some(Webhook::Default)))
        .send(ImportFinished)
        .await
        .expect_err("Teams is unavailable")
        .to_string();

    assert!(error.contains("HTTP 503"), "{error}");
    assert!(!error.contains("teams.example.com"), "{error}");
}

#[laravel::test]
async fn named_webhooks_can_come_from_the_environment() {
    let app = configure()
        .with_env(
            "TEAMS_SALES_WEBHOOK_URL",
            "https://teams.example.com/workflows/sales",
        )
        .with_config(|config, env| {
            if let Some(url) = env.get::<String>("TEAMS_SALES_WEBHOOK_URL") {
                config.section_mut::<TeamsConfig>().webhook("sales", url);
            }
        })
        .create();

    app.scope(async || {
        let http = client::fake().prevent_stray_requests().with("*", 202);

        send("sales", "A new order arrived.")
            .await
            .expect("`sales` is configured");
        send("ops", "Still here.")
            .await
            .expect("`ops` is still configured");

        http.assert_sent(|request| request.url() == "https://teams.example.com/workflows/sales");
        http.assert_sent(|request| request.url() == OPS_URL);
    })
    .await;
}

#[laravel::test(app = create)]
async fn send_posts_without_a_notification(_app: Application) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests().with("*", 202);

    send(Webhook::Default, "The nightly import finished.").await?;
    send(
        "ops",
        TeamsMessage::new()
            .title("Disk almost full")
            .fact("Host", "db-1"),
    )
    .await?;

    http.assert_sent_count(2);
    http.assert_sent(|request| request.url() == DEFAULT_URL);
    http.assert_sent(|request| {
        request.url() == OPS_URL
            && request.data()["attachments"][0]["content"]["body"][0]["text"] == "Disk almost full"
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn an_unknown_webhook_is_named_in_the_error(_app: Application) {
    let http = client::fake().prevent_stray_requests();

    let error = send("billing", "Hello")
        .await
        .expect_err("`billing` isn't configured")
        .to_string();

    assert_eq!(error, Error::UnknownWebhook("billing".into()).to_string());
    http.assert_nothing_sent();
}

#[laravel::test(app = create)]
async fn the_notification_fake_records_the_built_message(_app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();
    let http = client::fake().prevent_stray_requests();
    let platform = team(Some(Webhook::Default));

    notification::to(&platform)
        .send(DeployFailed { service: "api" })
        .await?;

    notifications.assert_sent::<DeployFailed>();
    notifications.assert_sent_where::<DeployFailed>(|sent| {
        sent.message::<Teams>()
            .is_some_and(|message| message.to_card()["body"][0]["text"] == "api deploy failed")
    });
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = create)]
async fn a_queued_notification_is_delivered_from_the_queue(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests().with(OPS_URL, 202);

    // The `sync` connection runs the queued job at once, through the same serialized
    // route and message a worker would read.
    notification::to(&team(Some(Webhook::named("ops"))))
        .queue(DeployFailed { service: "worker" })
        .on_connection("sync")
        .await?;

    http.assert_sent_count(1);
    http.assert_sent(|request| {
        request.url() == OPS_URL
            && request.data()["attachments"][0]["content"]["body"][0]["text"]
                == "worker deploy failed"
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn the_notification_fake_knows_a_notification_was_queued(
    _app: Application,
) -> laravel::Result<()> {
    let notifications = notification::fake();

    notification::to(&team(Some(Webhook::Default)))
        .queue(ImportFinished)
        .await?;

    notifications.assert_sent_where::<ImportFinished>(|sent| {
        sent.queued() && sent.message::<Teams>().is_some()
    });

    Ok(())
}

#[laravel::test]
async fn literal_urls_work_without_the_service_provider() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create();

    app.scope(async || {
        let http = client::fake().prevent_stray_requests().with("*", 202);

        send(Webhook::url("https://custom.example.com/hook"), "Hello")
            .await
            .expect("a literal URL needs no configuration");
        http.assert_sent(|request| request.url() == "https://custom.example.com/hook");

        let error = send(Webhook::Default, "Hello")
            .await
            .expect_err("the default webhook needs the provider")
            .to_string();
        assert_eq!(error, Error::ProviderNotRegistered.to_string());
    })
    .await;
}

#[laravel::test]
async fn the_timeout_comes_from_the_environment_and_can_be_changed_in_code() {
    use std::time::Duration;

    let app = configure().create();
    assert_eq!(
        app.config().section::<TeamsConfig>().timeout,
        Duration::from_secs(10)
    );

    let app = configure().with_env("TEAMS_TIMEOUT", "3").create();
    assert_eq!(
        app.config().section::<TeamsConfig>().timeout,
        Duration::from_secs(3)
    );

    let app = configure()
        .with_config(|config, _| {
            config.section_mut::<TeamsConfig>().timeout = Duration::from_secs(5).into();
        })
        .create();
    assert_eq!(
        app.config().section::<TeamsConfig>().timeout,
        Duration::from_secs(5)
    );
}

#[laravel::test]
async fn the_default_webhook_is_optional() -> laravel::Result<()> {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(TeamsServiceProvider);
        })
        .create();

    app.boot().await?;

    Ok(())
}

#[laravel::test]
async fn an_invalid_webhook_stops_the_application_from_booting() {
    let error = configure()
        .with_env("TEAMS_WEBHOOK_URL", "not-a-url")
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();

    assert!(error.contains("must be an http or https URL"), "{error}");
    assert!(!error.contains("not-a-url"), "{error}");
}
