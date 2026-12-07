//! The test of the README's "Testing your application", with the handlers it calls, as they
//! are written there.

use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_imap_client::{ImapServiceProvider, Mail};

mod handlers {
    use laravel::prelude::*;
    use laravel_imap_client::{Message, MessageCollection};

    pub async fn unread() -> laravel::Result<Json<MessageCollection>> {
        let inbox = laravel_imap_client::client()?.folder("INBOX").await?;

        Ok(Json(
            inbox
                .query()
                .where_unseen()
                .fetch_order_desc()
                .get()
                .await?,
        ))
    }

    pub async fn resolve(Params(uid): Params<u32>) -> laravel::Result<Json<Message>> {
        let inbox = laravel_imap_client::client()?.folder("INBOX").await?;
        let mut message = inbox.query().get_message_by_uid(uid).await?;
        message.set_flag("Seen").await?;

        Ok(Json(message.move_to("Resolved").await?))
    }
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("IMAP_HOST", "imap.example.com"),
            ("IMAP_USERNAME", "support@example.com"),
            ("IMAP_PASSWORD", "secret"),
        ])
        .with_providers(|providers| {
            providers.add(ImapServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.get("/support/unread", handlers::unread);
                route.post("/support/{uid}/resolve", handlers::resolve);
            });
        })
}

fn create() -> Application {
    configure().create()
}

#[laravel::test(app = create)]
async fn unread_messages_are_listed_and_resolved(app: Application) {
    let mail = laravel_imap_client::fake();
    mail.create_folder("Resolved");
    let uid = mail.append(
        "INBOX",
        Mail::new()
            .from("Jane Doe <jane@example.com>")
            .subject("Where is my order?")
            .text("It hasn't arrived yet."),
    );
    mail.append_with_flags("INBOX", Mail::new().subject("Thank you!"), &["Seen"]);

    app.get("/api/support/unread")
        .await
        .assert_ok()
        .assert_json_count(1)
        .assert_json_path("0.subject", "Where is my order?")
        .assert_json_path("0.from.0.mail", "jane@example.com");

    app.post(format!("/api/support/{uid}/resolve"))
        .await
        .assert_ok();

    mail.assert_message_count("INBOX", 1)
        .assert_has_message("Resolved", |message| {
            message.subject() == "Where is my order?"
        })
        .assert_flagged("Resolved", 1, "Seen");
}
