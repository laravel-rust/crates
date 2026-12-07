//! The crate against a real Dovecot server.
//!
//! These tests run when `LARAVEL_IMAP_DOVECOT` names a server as `host:port`, for plain IMAP
//! and STARTTLS, set up with `tests/dovecot/dovecot.conf` and the users of
//! `tests/dovecot/passwd`. More variables add more tests:
//!
//! - `LARAVEL_IMAP_DOVECOT_TLS`: `host:port` of implicit TLS, with a certificate signed by
//!   the CA in `LARAVEL_IMAP_DOVECOT_CA`;
//! - `LARAVEL_IMAP_DOVECOT_SELF_SIGNED`: `host:port` of implicit TLS with a self-signed
//!   certificate;
//! - `LARAVEL_IMAP_DOVECOT_OTHER_CA`: a CA that signed nothing the server uses;
//! - `LARAVEL_IMAP_DOVECOT_TOKEN`: an OAuth token the server accepts for `oauth@example.test`;
//! - `LARAVEL_IMAP_DOVECOT_CONFIG`: the server's `dovecot.conf`, for `doveadm kick`;
//! - `LARAVEL_IMAP_DOVECOT_MINIMAL`: `host:port` of plain IMAP announcing only `IMAP4rev1`
//!   and `IDLE`, without `LITERAL+`, `MOVE`, `UIDPLUS`, `ID` or `QUOTA`.
//!
//! Without `LARAVEL_IMAP_DOVECOT`, every test passes without doing anything. Each test works
//! in folders of its own, and deletes them.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use laravel::event;
use laravel::foundation::ApplicationBuilder;
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel_imap_client::events::{
    FlagDeleted, FlagNew, FolderDeleted, FolderMoved, FolderNew, MessageCopied, MessageDeleted,
    MessageMoved, MessageNew, MessageRestored,
};
use laravel_imap_client::{
    AccountConfig, Client, Encryption, Error, Folder, ImapServiceProvider, Mail, Message, Sequence,
};

struct Server {
    host: String,
    port: String,
    tls: Option<(String, String)>,
    self_signed: Option<(String, String)>,
    ca: Option<String>,
    other_ca: Option<String>,
    token: Option<String>,
    config: Option<String>,
    minimal: Option<(String, String)>,
}

fn address(variable: &str) -> Option<(String, String)> {
    let value = std::env::var(variable).ok()?;
    let (host, port) = value.rsplit_once(':')?;
    Some((host.to_owned(), port.to_owned()))
}

fn server() -> Option<Server> {
    let (host, port) = address("LARAVEL_IMAP_DOVECOT")?;
    Some(Server {
        host,
        port,
        tls: address("LARAVEL_IMAP_DOVECOT_TLS"),
        self_signed: address("LARAVEL_IMAP_DOVECOT_SELF_SIGNED"),
        ca: std::env::var("LARAVEL_IMAP_DOVECOT_CA").ok(),
        other_ca: std::env::var("LARAVEL_IMAP_DOVECOT_OTHER_CA").ok(),
        token: std::env::var("LARAVEL_IMAP_DOVECOT_TOKEN").ok(),
        config: std::env::var("LARAVEL_IMAP_DOVECOT_CONFIG").ok(),
        minimal: address("LARAVEL_IMAP_DOVECOT_MINIMAL"),
    })
}

/// An application signed in to the server as jane@example.test, over plain IMAP, plus these
/// variables.
fn configure(server: &Server, vars: &[(&str, &str)]) -> ApplicationBuilder {
    let mut builder = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("IMAP_HOST", server.host.as_str()),
            ("IMAP_PORT", server.port.as_str()),
            ("IMAP_ENCRYPTION", "none"),
            ("IMAP_USERNAME", "jane@example.test"),
            ("IMAP_PASSWORD", "secret"),
            ("IMAP_SENT_FOLDER", "Sent"),
            ("IMAP_TRASH_FOLDER", "Trash"),
            ("IMAP_TIMEOUT", "10"),
        ]);
    for (key, value) in vars {
        builder = builder.with_env(*key, *value);
    }
    builder.with_providers(|providers| {
        providers.add(ImapServiceProvider);
    })
}

fn application(vars: &[(&str, &str)]) -> Option<(Server, Application)> {
    let server = server()?;
    let app = configure(&server, vars).create();
    Some((server, app))
}

/// A name no other run uses.
fn unique(prefix: &str) -> String {
    format!(
        "{prefix}-{}",
        &laravel::str::uuid().simple().to_string()[..8]
    )
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap_or_else(|error| panic!("the fixture {name} can't be read: {error}"))
}

const FIXTURES: [&str; 13] = [
    "plain.eml",
    "alternative.eml",
    "attachments.eml",
    "inline-image.eml",
    "latin1.eml",
    "gbk.eml",
    "iso-2022-jp.eml",
    "windows-1252.eml",
    "thread-1.eml",
    "thread-2.eml",
    "thread-3.eml",
    "forwarded.eml",
    "spoofed.eml",
];

/// A folder of the test's own, with every fixture in it.
async fn seeded(client: &Client, prefix: &str) -> Folder {
    let folder = client.create_folder(&unique(prefix)).await.unwrap();
    for name in FIXTURES {
        folder.append(fixture(name)).await.unwrap();
    }
    folder
}

fn subjects(messages: &laravel_imap_client::MessageCollection) -> Vec<String> {
    messages
        .iter()
        .map(|message| message.subject().to_owned())
        .collect()
}

#[laravel::test]
async fn plain_imap_signs_in_and_lists_the_folders() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;

        client.connect().await?;
        assert!(client.is_connected());
        let capabilities = client.capabilities().await?;
        assert!(
            capabilities.iter().any(|capability| capability == "IDLE"),
            "{capabilities:?}"
        );

        let folders = client.folders().await?;
        let names: Vec<&str> = folders.iter().map(Folder::name).collect();
        for expected in ["INBOX", "Sent", "Trash"] {
            assert!(names.contains(&expected), "{names:?}");
        }
        let sent = client.folder("Sent").await?;
        assert_eq!(sent.special_use(), Some("\\Sent"));
        assert_eq!(sent.delimiter(), "/");

        client.disconnect().await?;
        assert!(!client.is_connected());
        Ok(())
    })
    .await
}

#[laravel::test]
async fn starttls_with_the_ca_signs_in() -> laravel::Result<()> {
    let Some(server) = server() else {
        return Ok(());
    };
    let Some(ca) = &server.ca else { return Ok(()) };
    let app = configure(
        &server,
        &[("IMAP_ENCRYPTION", "starttls"), ("IMAP_CA_FILE", ca)],
    )
    .create();
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        assert_eq!(client.config().encryption, Encryption::StartTls);
        client.connect().await?;
        assert!(client.folder("INBOX").await.is_ok());
        Ok(())
    })
    .await
}

#[laravel::test]
async fn tls_with_the_ca_signs_in() -> laravel::Result<()> {
    let Some(server) = server() else {
        return Ok(());
    };
    let (Some((host, port)), Some(ca)) = (&server.tls, &server.ca) else {
        return Ok(());
    };
    let app = configure(
        &server,
        &[
            ("IMAP_HOST", host),
            ("IMAP_PORT", port),
            ("IMAP_ENCRYPTION", "ssl"),
            ("IMAP_CA_FILE", ca),
        ],
    )
    .create();
    app.scope(async || -> laravel::Result<()> {
        laravel_imap_client::client()?.connect().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_self_signed_certificate_is_refused_unless_validation_is_off() -> laravel::Result<()> {
    let Some(server) = server() else {
        return Ok(());
    };
    let (Some((host, port)), Some(ca)) = (&server.self_signed, &server.ca) else {
        return Ok(());
    };

    let validating = configure(
        &server,
        &[
            ("IMAP_HOST", host),
            ("IMAP_PORT", port),
            ("IMAP_ENCRYPTION", "tls"),
            ("IMAP_CA_FILE", ca),
        ],
    )
    .create();
    validating
        .scope(async || -> laravel::Result<()> {
            let error = laravel_imap_client::client()?.connect().await.unwrap_err();
            assert!(matches!(error, Error::ConnectionFailed { .. }), "{error}");
            assert!(error.to_string().contains("certificate"), "{error}");
            Ok(())
        })
        .await?;

    let trusting = configure(
        &server,
        &[
            ("IMAP_HOST", host),
            ("IMAP_PORT", port),
            ("IMAP_ENCRYPTION", "tls"),
            ("IMAP_VALIDATE_CERT", "false"),
        ],
    )
    .create();
    trusting
        .scope(async || -> laravel::Result<()> {
            laravel_imap_client::client()?.connect().await?;
            Ok(())
        })
        .await
}

#[laravel::test]
async fn a_ca_that_signed_nothing_is_refused() -> laravel::Result<()> {
    let Some(server) = server() else {
        return Ok(());
    };
    let (Some((host, port)), Some(other)) = (&server.tls, &server.other_ca) else {
        return Ok(());
    };
    let app = configure(
        &server,
        &[
            ("IMAP_HOST", host),
            ("IMAP_PORT", port),
            ("IMAP_ENCRYPTION", "ssl"),
            ("IMAP_CA_FILE", other),
        ],
    )
    .create();
    app.scope(async || -> laravel::Result<()> {
        let error = laravel_imap_client::client()?.connect().await.unwrap_err();
        assert!(error.to_string().contains("UnknownIssuer"), "{error}");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_wrong_password_is_refused() -> laravel::Result<()> {
    let Some((_, app)) = application(&[("IMAP_PASSWORD", "wrong")]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let error = laravel_imap_client::client()?.connect().await.unwrap_err();
        assert!(matches!(error, Error::AuthFailed { .. }), "{error}");
        assert!(error.to_string().contains("jane@example.test"), "{error}");
        assert!(
            !error.to_string().contains("wrong"),
            "the password isn't in the error: {error}"
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn xoauth2_signs_in_with_a_token() -> laravel::Result<()> {
    let Some(server) = server() else {
        return Ok(());
    };
    let Some(token) = &server.token else {
        return Ok(());
    };
    let app = configure(
        &server,
        &[
            ("IMAP_USERNAME", "oauth@example.test"),
            ("IMAP_PASSWORD", token),
            ("IMAP_AUTHENTICATION", "oauth"),
        ],
    )
    .create();
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        client.connect().await?;
        assert!(client.folder("INBOX").await.is_ok());

        // A token the server didn't issue is refused.
        let forged = Client::make(
            AccountConfig::oauth(&server.host, "oauth@example.test", "not-a-token")
                .encryption(Encryption::None)
                .port(server.port.parse().unwrap()),
        );
        let error = forged.connect().await.unwrap_err();
        assert!(matches!(error, Error::AuthFailed { .. }), "{error}");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn folders_are_created_listed_renamed_subscribed_and_deleted() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let events = event::fake();
        let client = laravel_imap_client::client()?;
        let root = unique("folders");

        let parent = client.create_folder(&root).await?;
        let child = client
            .create_folder(&format!("{root}/Entwürfe & Notizen"))
            .await?;
        assert_eq!(child.name(), "Entwürfe & Notizen");
        assert_eq!(child.full_name(), format!("{root}/Entwürfe & Notizen"));
        assert_eq!(child.path(), format!("{root}/Entw&APw-rfe &- Notizen"));
        events.assert_dispatched_times::<FolderNew>(2);

        // The tree nests it, and both lookups find it.
        let tree = client.folders().await?;
        let listed = tree
            .iter()
            .find(|folder| folder.path() == parent.path())
            .unwrap();
        assert!(listed.has_children());
        assert_eq!(listed.children()[0].name(), "Entwürfe & Notizen");
        let under = client.folders().under(&root).await?;
        assert_eq!(under.len(), 1);
        assert_eq!(
            client
                .folder_by_path(&format!("{root}/Entwürfe & Notizen"))
                .await?
                .path(),
            child.path()
        );
        assert_eq!(
            client.folder("Entwürfe & Notizen").await?.path(),
            child.path()
        );
        let flat = client.folders().flat().with_status().await?;
        let counted = flat
            .iter()
            .find(|folder| folder.path() == child.path())
            .unwrap();
        assert_eq!(
            counted.loaded_status().map(|status| status.messages),
            Some(0)
        );

        child.append(fixture("plain.eml")).await?;
        let status = child.status().await?;
        assert_eq!(status.messages, 1);
        assert_eq!(status.unseen, Some(1));
        assert!(status.uid_validity.is_some());
        let examined = client
            .examine(&format!("{root}/Entwürfe & Notizen"))
            .await?;
        assert_eq!(examined.messages, 1);

        child.subscribe().await?;
        child.unsubscribe().await?;

        let renamed = child.rename(&format!("{root}/Archiv 2026")).await?;
        assert_eq!(renamed.name(), "Archiv 2026");
        assert_eq!(
            renamed.status().await?.messages,
            1,
            "the messages moved with it"
        );
        events.assert_dispatched_where::<FolderMoved>(|event| {
            event.old_folder.name() == "Entwürfe & Notizen"
                && event.new_folder.name() == "Archiv 2026"
        });

        renamed.delete().await?;
        client.delete_folder(&root).await?;
        events.assert_dispatched_times::<FolderDeleted>(2);
        let missing = client.folder(&root).await.unwrap_err();
        assert!(matches!(missing, Error::FolderNotFound { .. }), "{missing}");
        Ok(())
    })
    .await
}
#[laravel::test]
async fn real_world_messages_are_read() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        let folder = seeded(&client, "read").await;

        let messages = folder.query().get().await?;
        assert_eq!(messages.len(), FIXTURES.len());
        let by_id = |id: &str| -> Message {
            messages
                .iter()
                .find(|message| message.message_id() == Some(id))
                .unwrap_or_else(|| panic!("no message {id}"))
                .clone()
        };

        let plain = by_id("plain-1@example.test");
        assert_eq!(plain.subject(), "Hello from a plain message");
        assert_eq!(plain.from()[0].full, "Jane Doe <jane@example.test>");
        assert!(plain.text_body().contains("nothing more"));
        assert!(!plain.has_html_body());
        assert_eq!(plain.header("X-Spam-Flag"), Some("NO"));
        assert!(plain.raw_header().ends_with(b"\r\n\r\n"));
        assert!(plain.raw_body().starts_with(b"Hi there"));
        assert!(plain.size().unwrap() > 100);
        assert!(plain.internal_date().is_some());
        // New to this session, so the server reports it as recent.
        assert_eq!(plain.flags(), ["Recent"]);

        let alternative = by_id("CAF3x+alt-2@mail.example.test");
        assert_eq!(alternative.subject(), "Café, crème & croissants ☕");
        assert_eq!(alternative.from()[0].personal, "Renée Dupont");
        assert_eq!(alternative.to().len(), 2);
        assert_eq!(alternative.to()[1].personal, "Support Team");
        assert_eq!(alternative.cc()[0].mail, "john@example.test");
        assert!(alternative.text_body().contains("Le café est prêt à 10h."));
        assert!(alternative.html_body().contains("<p>Renée</p>"));
        assert_eq!(alternative.priority(), Some(1));
        assert_eq!(
            alternative.date().map(|date| date.to_string()).as_deref(),
            Some("2026-12-01T13:22:01Z")
        );

        let invoice = by_id("invoice-3@billing.example.test");
        let names: Vec<&str> = invoice
            .attachments()
            .iter()
            .map(|attachment| attachment.name())
            .collect();
        assert_eq!(
            names,
            [
                "Rechnung März 2026.pdf",
                "conditions.txt",
                "Übersicht 2026.xlsx"
            ]
        );
        let pdf = &invoice.attachments()[0];
        assert_eq!(pdf.content_type(), "application/pdf");
        assert_eq!(pdf.mime_type(), "application/pdf");
        assert_eq!(pdf.extension().as_deref(), Some("pdf"));
        assert!(pdf.content().starts_with(b"%PDF-1.4"));
        assert_eq!(pdf.disposition(), Some("attachment"));
        // An attachment keeps its bytes: a Latin-1 text file stays Latin-1.
        assert_eq!(
            invoice.attachments()[1].content(),
            b"Conditions g\xe9n\xe9rales"
        );
        assert_eq!(
            invoice.text_body().trim(),
            "Your invoice and the terms are attached."
        );

        let logo = by_id("logo-4@example.test");
        assert_eq!(logo.attachments().len(), 1);
        let image = &logo.attachments()[0];
        assert_eq!(image.id(), "image001.png@01DB4F2A.12345670");
        assert!(image.is_inline());
        assert_eq!(image.kind(), "image");
        assert_eq!(image.mime_type(), "image/png");
        let embedded = logo.html_body_with_embedded_images();
        assert!(
            embedded.contains("src=\"data:image/png;base64,iVBORw0KGgo"),
            "{embedded}"
        );

        let latin1 = by_id("latin1-5@example.test");
        assert_eq!(latin1.subject(), "Bericht für Q4");
        assert_eq!(latin1.from()[0].personal, "Jürgen Müller");
        assert!(latin1.text_body().starts_with("Grüße aus München"));

        let gbk = by_id("gbk-6@example.test");
        assert_eq!(gbk.subject(), "中文邮件测试");
        assert_eq!(gbk.from()[0].personal, "王小明");
        assert!(
            gbk.text_body().contains("这是一封用 GBK 编码的邮件"),
            "{}",
            gbk.text_body()
        );

        let japanese = by_id("jp-7@example.test");
        assert_eq!(japanese.subject(), "会議のお知らせ");
        assert!(
            japanese.text_body().contains("会議は明日です"),
            "{}",
            japanese.text_body()
        );

        let windows = by_id("cp1252-8@example.test");
        assert_eq!(windows.subject(), "“Quoted” news – today");
        assert_eq!(windows.text_body().trim(), "It’s “smart” – and costs €5.");

        let reply = by_id("thread-reply-2@example.test");
        assert_eq!(reply.in_reply_to(), ["thread-reply-1@example.test"]);
        assert_eq!(
            reply.references(),
            ["thread-root@example.test", "thread-reply-1@example.test"]
        );

        let forwarded = by_id("forward-9@example.test");
        let attached = forwarded.attachments()[0].as_message().unwrap();
        assert_eq!(attached.subject(), "The original");
        assert_eq!(attached.text_body().trim(), "The original body.");

        let spoofed = by_id("spoof-10@example.net");
        assert!(spoofed.is_spoofed());
        assert!(
            !plain.is_spoofed(),
            "the same address in From and Return-Path is fine"
        );

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn every_criterion_finds_what_it_should() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        let folder = seeded(&client, "criteria").await;
        let query = || folder.query();
        let count = async |query: laravel_imap_client::Query| query.count().await.unwrap();

        assert_eq!(count(query()).await, FIXTURES.len());
        assert_eq!(count(query().where_all()).await, FIXTURES.len());
        assert_eq!(count(query().where_subject("project kickoff")).await, 3);
        assert_eq!(count(query().where_from("john@example.test")).await, 1);
        assert_eq!(count(query().where_to("support@example.test")).await, 3);
        assert_eq!(count(query().where_cc("john@example.test")).await, 1);
        assert_eq!(count(query().where_bcc("nobody@example.test")).await, 0);
        assert_eq!(count(query().where_body("Wednesday works")).await, 1);
        assert_eq!(count(query().where_text("croissants")).await, 1);
        assert_eq!(count(query().where_header("X-Spam-Flag", "NO")).await, 1);
        assert_eq!(count(query().where_no_x_spam()).await, 1);
        assert_eq!(count(query().where_is_x_spam()).await, 0);
        assert_eq!(count(query().where_language("fr")).await, 1);
        assert_eq!(
            count(query().where_message_id("<plain-1@example.test>")).await,
            1
        );
        assert_eq!(
            count(query().where_in_reply_to("thread-root@example.test")).await,
            1
        );
        // A string outside ASCII goes as a literal, with CHARSET UTF-8.
        assert_eq!(count(query().where_subject("Café")).await, 1);
        assert_eq!(count(query().where_subject("会議")).await, 1);
        assert_eq!(
            count(query().where_criteria("SUBJECT", Some("kickoff"))).await,
            3
        );
        assert_eq!(
            count(query().where_criteria("CUSTOM SUBJECT \"kickoff\"", None)).await,
            3
        );
        assert_eq!(
            count(query().where_raw("LARGER 600")).await,
            query().where_raw("LARGER 600").ids().await?.len()
        );
        assert_eq!(
            count(query().where_not(|query| query.where_subject("kickoff"))).await,
            FIXTURES.len() - 3
        );
        assert_eq!(
            count(query().or_where(|query| {
                query
                    .where_from("john@example.test")
                    .where_from("renee@example.test")
            }))
            .await,
            2
        );
        assert_eq!(
            count(query().or_where(|query| {
                query
                    .and_where(|query| {
                        query
                            .where_subject("kickoff")
                            .where_from("jane@example.test")
                    })
                    .where_subject("Invoice")
            }))
            .await,
            3
        );

        // Dates are the server's arrival dates; the fixtures arrived today.
        let today = laravel::now().date();
        assert_eq!(count(query().where_on(today)).await, FIXTURES.len());
        assert_eq!(count(query().where_since(today)).await, FIXTURES.len());
        assert_eq!(count(query().where_before(today)).await, 0);
        assert_eq!(
            count(query().where_since("01-Jan-2020")).await,
            FIXTURES.len()
        );
        let error = query().where_since("someday").get().await.unwrap_err();
        assert!(matches!(error, Error::InvalidCriteria(_)), "{error}");
        let error = query()
            .where_criteria("SOMETIMES", None)
            .get()
            .await
            .unwrap_err();
        assert!(error.to_string().contains("SOMETIMES"), "{error}");

        // Flags.
        let ids = query().ids().await?;
        let mut first = query().get_message_by_uid(ids[0]).await?;
        first
            .set_flags(["Seen", "Flagged", "Answered", "$Important"])
            .await?;
        assert_eq!(count(query().where_seen()).await, 1);
        assert_eq!(count(query().where_unseen()).await, FIXTURES.len() - 1);
        assert_eq!(count(query().where_flagged()).await, 1);
        assert_eq!(count(query().where_unflagged()).await, FIXTURES.len() - 1);
        assert_eq!(count(query().where_answered()).await, 1);
        assert_eq!(count(query().where_unanswered()).await, FIXTURES.len() - 1);
        assert_eq!(count(query().where_keyword("$Important")).await, 1);
        assert_eq!(
            count(query().where_unkeyword("$Important")).await,
            FIXTURES.len() - 1
        );
        assert_eq!(count(query().where_deleted()).await, 0);
        assert_eq!(count(query().where_undeleted()).await, FIXTURES.len());
        assert_eq!(count(query().where_uid(ids[1])).await, 1);
        assert_eq!(
            count(query().where_uid_in([ids[0], ids[2], ids[4]])).await,
            3
        );
        assert_eq!(count(query().where_uid_in([])).await, 0);
        // This session opened the folder after the messages arrived, so none is recent to it.
        let recent = count(query().where_recent()).await;
        assert_eq!(count(query().where_old()).await, FIXTURES.len() - recent);
        assert!(count(query().where_new()).await <= recent);

        let when = query()
            .when(true, |query| query.where_seen())
            .unless(true, |query| query.where_unseen());
        assert_eq!(count(when).await, 1);

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn results_are_ordered_paged_chunked_and_keyed() -> laravel::Result<()> {
    let Some((_, app)) = application(&[("IMAP_MESSAGE_KEY", "id")]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        let folder = seeded(&client, "paging").await;
        let uids = folder.query().ids().await?;

        let oldest = folder.query().limit(2, 1).get().await?;
        assert_eq!(
            oldest.iter().map(Message::uid).collect::<Vec<_>>(),
            uids[..2]
        );
        assert_eq!(oldest.total(), FIXTURES.len());
        assert_eq!(
            oldest.keys(),
            ["plain-1@example.test", "CAF3x+alt-2@mail.example.test"]
        );
        assert_eq!(
            oldest.get("plain-1@example.test").map(Message::uid),
            Some(uids[0])
        );
        assert_eq!(oldest[1].msglist(), 1);

        let newest = folder.query().fetch_order_desc().limit(3, 2).get().await?;
        let expected: Vec<u32> = uids.iter().rev().skip(3).take(3).copied().collect();
        assert_eq!(
            newest.iter().map(Message::uid).collect::<Vec<_>>(),
            expected
        );

        let page = folder.query().paginate(5).page(3).await?;
        assert_eq!(page.items().len(), FIXTURES.len() - 10);
        assert_eq!(page.last_page(), 3);
        assert!(!page.has_more_pages());

        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        folder
            .query()
            .chunked(4, 2, move |messages, chunk| {
                let record = Arc::clone(&record);
                async move {
                    record
                        .lock()
                        .unwrap()
                        .push((chunk, messages.len(), messages.total()));
                    Ok(())
                }
            })
            .await?;
        assert_eq!(*seen.lock().unwrap(), [(2, 4, 13), (3, 4, 13), (4, 1, 13)]);

        let filtered = folder.query().get_by_uid_greater(uids[10]).await?;
        assert_eq!(filtered.len(), 2);
        assert_eq!(
            folder
                .query()
                .get_by_uid_lower_or_equal(uids[1])
                .await?
                .len(),
            2
        );

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn messages_stay_unread_unless_told_and_bodies_can_wait() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        let folder = client.create_folder(&unique("unread")).await?;
        folder.append(fixture("alternative.eml")).await?;
        folder.append(fixture("plain.eml")).await?;

        let peeked = folder.query().get().await?;
        assert!(peeked.iter().all(|message| !message.is_seen()));
        assert_eq!(folder.query().where_unseen().count().await?, 2);

        // Headers only, then the body on demand.
        let mut light = folder
            .query()
            .fetch_body(false)
            .where_subject("Café")
            .get()
            .await?
            .into_vec()
            .remove(0);
        assert!(!light.has_body());
        assert_eq!(light.subject(), "Café, crème & croissants ☕");
        assert_eq!(light.text_body(), "");
        light.parse_body().await?;
        assert!(light.has_body());
        assert!(light.text_body().contains("Le café est prêt"));
        assert_eq!(
            folder.query().where_unseen().count().await?,
            2,
            "parse_body peeks too"
        );

        let read = folder
            .query()
            .mark_as_read()
            .where_subject("plain")
            .get()
            .await?;
        assert_eq!(read.len(), 1);
        assert_eq!(folder.query().where_seen().count().await?, 1);
        assert_eq!(
            folder.query().where_seen().get().await?[0].subject(),
            "Hello from a plain message"
        );

        // Without flags.
        let flagless = folder.query().fetch_flags(false).where_seen().get().await?;
        assert!(flagless[0].flags().is_empty());

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn sequence_numbers_work_as_uids_do() -> laravel::Result<()> {
    let Some((_, app)) = application(&[("IMAP_SEQUENCE", "msgn"), ("IMAP_MESSAGE_KEY", "number")])
    else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        let folder = client.create_folder(&unique("msgn")).await?;
        for name in ["plain.eml", "thread-1.eml", "thread-2.eml"] {
            folder.append(fixture(name)).await?;
        }

        assert_eq!(folder.query().ids().await?, [1, 2, 3]);
        let messages = folder.query().get().await?;
        assert_eq!(messages.keys(), ["1", "2", "3"]);
        let mut second = folder.query().get_message(2).await?;
        assert_eq!(second.subject(), "Project kickoff");
        assert_eq!(second.sequence_id(), 2);
        second.set_flag("Flagged").await?;
        assert!(second.has_flag("Flagged"));
        assert_eq!(
            folder.query().get_message_by_msgn(3).await?.subject(),
            "Re: Project kickoff"
        );
        assert_eq!(
            folder
                .query()
                .sequence(Sequence::Uid)
                .get_message(second.uid())
                .await?
                .subject(),
            "Project kickoff"
        );
        let missing = folder.query().get_message(9).await.unwrap_err();
        assert!(
            matches!(missing, Error::MessageNotFound { id: 9, .. }),
            "{missing}"
        );

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn flags_are_set_and_unset() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let events = event::fake();
        let client = laravel_imap_client::client()?;
        let folder = client.create_folder(&unique("flags")).await?;
        folder.append(fixture("plain.eml")).await?;
        let mut message = folder.query().get().await?.into_vec().remove(0);

        message.set_flag("Flagged").await?;
        message.add_flag("$Forwarded").await?;
        assert!(message.has_flag("flagged"));
        assert!(message.has_flag("\\Flagged"));
        assert!(message.has_flag("$Forwarded"));
        events.assert_dispatched_where::<FlagNew>(|event| {
            event.flag == "Flagged" && event.message.has_flag("Flagged")
        });

        message.unset_flag("Flagged").await?;
        message.remove_flag("$Forwarded").await?;
        assert!(!message.has_flag("Flagged"));
        assert!(!message.has_flag("$Forwarded"));
        events.assert_dispatched_times::<FlagDeleted>(2);

        let fresh = folder.query().get_message_by_uid(message.uid()).await?;
        assert!(
            !fresh.has_flag("Flagged") && !fresh.has_flag("$Forwarded"),
            "{:?}",
            fresh.flags()
        );

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn messages_are_copied_moved_deleted_and_restored() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let events = event::fake();
        let client = laravel_imap_client::client()?;
        let inbox = client.create_folder(&unique("source")).await?;
        let archive = client.create_folder(&unique("Archiv März")).await?;
        inbox.append(fixture("attachments.eml")).await?;
        inbox.append(fixture("plain.eml")).await?;
        let messages = inbox.query().get().await?;

        let copy = messages[0].copy(archive.full_name()).await?;
        assert_eq!(copy.folder_path(), archive.path());
        assert_eq!(copy.subject(), "Invoice March 2026");
        assert_eq!(copy.attachments().len(), 3);
        assert_eq!(inbox.query().count().await?, 2);
        events.assert_dispatched_where::<MessageCopied>(|event| {
            event.new_message.uid() == copy.uid()
        });

        let moved = messages[1].move_to(archive.full_name()).await?;
        assert_eq!(moved.subject(), "Hello from a plain message");
        assert_eq!(inbox.query().count().await?, 1);
        assert_eq!(archive.query().count().await?, 2);
        events.assert_dispatched::<MessageMoved>();

        // Deleted without expunging: flagged, still there, and restored.
        let mut original = inbox.query().get().await?.into_vec().remove(0);
        original.delete(false).await?;
        assert!(original.has_flag("Deleted"));
        assert_eq!(inbox.query().where_deleted().count().await?, 1);
        original.restore().await?;
        assert!(!original.has_flag("Deleted"));
        assert_eq!(inbox.query().where_deleted().count().await?, 0);
        events.assert_dispatched::<MessageRestored>();

        // Deleted with expunging: gone.
        original.delete(true).await?;
        assert_eq!(inbox.query().count().await?, 0);
        events.assert_dispatched_times::<MessageDeleted>(2);

        // The trash is IMAP_TRASH_FOLDER.
        let mut trashed = moved.move_to_trash().await?;
        assert_eq!(trashed.folder_path(), "Trash");
        trashed.delete(true).await?;

        let error = copy.copy("No Such Folder").await.unwrap_err();
        assert!(matches!(error, Error::FolderNotFound { .. }), "{error}");

        inbox.delete().await?;
        archive.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_message_moved_to_its_own_folder_stays_there() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let events = event::fake();
        let client = laravel_imap_client::client()?;
        let folder = client.create_folder(&unique("Bestellungen")).await?;
        folder.append(fixture("plain.eml")).await?;
        let before = folder.status().await?;
        let message = folder.query().get().await?.into_vec().remove(0);

        // Dovecot would give it a new UID in the same folder.
        let moved = message.move_to(folder.full_name()).await?;
        assert_eq!(moved.uid(), message.uid());
        assert_eq!(moved.folder_path(), folder.path());
        let after = folder.status().await?;
        assert_eq!(after.messages, 1);
        assert_eq!(after.uid_next, before.uid_next);
        events.assert_not_dispatched::<MessageMoved>();

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn the_readme_folder_example_runs_on_a_fresh_mailbox() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        // The README's steps, under a parent of the test's own.
        let projects = unique("INBOX/Projects");
        client.create_folder(&projects).await?;
        let folder = client.create_folder(&format!("{projects}/2026")).await?;

        let renamed = folder.rename(&format!("{projects}/2025")).await?;
        renamed.subscribe().await?;
        renamed.unsubscribe().await?;

        renamed.delete().await?;
        client.delete_folder(&projects).await?;

        let gone = client.folder_by_path(&projects).await.unwrap_err();
        assert!(matches!(gone, Error::FolderNotFound { .. }), "{gone}");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_thread_is_found_in_its_folder_and_the_sent_folder() -> laravel::Result<()> {
    let Some(server) = server() else {
        return Ok(());
    };
    let sent = unique("sent");
    let app = configure(&server, &[("IMAP_SENT_FOLDER", &sent)]).create();
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        let inbox = client.create_folder(&unique("thread")).await?;
        let sent_folder = client.create_folder(&sent).await?;
        inbox.append(fixture("thread-2.eml")).await?;
        inbox.append(fixture("plain.eml")).await?;
        sent_folder.append(fixture("thread-1.eml")).await?;
        sent_folder.append(fixture("thread-3.eml")).await?;

        let reply = inbox
            .query()
            .where_subject("Re: Project")
            .get()
            .await?
            .into_vec()
            .remove(0);
        let thread = reply.thread().await?;
        assert_eq!(
            subjects(&thread),
            [
                "Project kickoff",
                "Re: Project kickoff",
                "Re: Re: Project kickoff"
            ]
        );
        assert_eq!(thread[0].folder_path(), sent_folder.path());

        let alone = inbox
            .query()
            .where_subject("plain")
            .get()
            .await?
            .into_vec()
            .remove(0);
        assert_eq!(alone.thread().await?.len(), 1);

        inbox.delete().await?;
        sent_folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn attachments_are_saved_and_stored() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        let folder = client.create_folder(&unique("files")).await?;
        folder.append(fixture("attachments.eml")).await?;
        let message = folder.query().get().await?.into_vec().remove(0);
        let pdf = &message.attachments()[0];

        let directory = std::env::temp_dir().join(unique("imap-attachments"));
        std::fs::create_dir_all(&directory)?;
        let path = pdf.save(&directory).await?;
        assert_eq!(path.file_name().unwrap(), "Rechnung März 2026.pdf");
        assert_eq!(std::fs::read(&path)?, pdf.content());
        let renamed = pdf.save_as(&directory, "../invoice.pdf").await?;
        assert_eq!(
            renamed,
            directory.join("invoice.pdf"),
            "the name is sanitized"
        );
        std::fs::remove_dir_all(&directory)?;

        let disk = laravel::storage::fake("local")?;
        let stored = pdf
            .store(&laravel::storage::disk("local")?, "invoices")
            .await?;
        assert_eq!(stored, "invoices/Rechnung März 2026.pdf");
        disk.assert_exists(&stored).await;
        message
            .store_on(&laravel::storage::disk("local")?, "mail/invoice.eml")
            .await?;
        disk.assert_contents("mail/invoice.eml", message.raw())
            .await;

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn messages_are_appended_with_flags_and_dates() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        let folder = client.create_folder(&unique("append")).await?;
        let date: laravel::time::Timestamp = "2025-06-15T12:00:00Z".parse().unwrap();

        let raw = Mail::new()
            .from("Jane <jane@example.test>")
            .to("john@example.test")
            .subject("Sent from the app")
            .text("Kept in Sent")
            .to_bytes();
        let uid = folder
            .append(raw)
            .flags(["Seen", "$Sent"])
            .date(date)
            .await?;
        assert!(uid.is_some(), "Dovecot answers with APPENDUID");

        let message = folder.query().get_message_by_uid(uid.unwrap()).await?;
        assert_eq!(message.subject(), "Sent from the app");
        assert!(message.is_seen());
        assert!(message.has_flag("$Sent"));
        assert_eq!(message.internal_date(), Some(date));
        assert_eq!(folder.query().where_on("2025-06-15").count().await?, 1);
        assert_eq!(folder.query().where_before("2025-06-16").count().await?, 1);

        let overview = folder.overview("1:*").await?;
        assert_eq!(overview.len(), 1);
        assert_eq!(overview[0].subject, "Sent from the app");
        assert!(overview[0].seen);

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn idle_hands_over_new_messages_and_starts_again_after_its_timeout() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let events = event::fake();
        let client = laravel_imap_client::client()?;
        let folder = client.create_folder(&unique("idle")).await?;
        folder.append(fixture("plain.eml")).await?;

        let received = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&received);
        let watching = folder
            .idle(move |message: Message| {
                let record = Arc::clone(&record);
                async move {
                    record.lock().unwrap().push(message.subject().to_owned());
                    Ok(())
                }
            })
            .timeout(Duration::from_secs(1))
            .max_messages(2);

        let deliver = folder.clone();
        let delivery = async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            deliver.append(fixture("thread-1.eml")).await.unwrap();
            tokio::time::sleep(Duration::from_millis(2500)).await;
            deliver.append(fixture("thread-2.eml")).await.unwrap();
        };
        let (watched, ()) = tokio::time::timeout(Duration::from_secs(20), async {
            tokio::join!(watching, delivery)
        })
        .await
        .expect("IDLE saw both messages within 20 seconds");
        watched?;

        assert_eq!(
            *received.lock().unwrap(),
            ["Project kickoff", "Re: Project kickoff"]
        );
        events.assert_dispatched_times::<MessageNew>(2);
        events.assert_dispatched_where::<MessageNew>(|event| {
            event.message.subject() == "Project kickoff"
        });

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn idle_stops_when_told_while_messages_keep_coming() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        let folder = client.create_folder(&unique("busy")).await?;
        let path = folder.full_name().to_owned();

        // Each message brings another, so the folder never goes quiet.
        let watching = folder
            .idle(move |_message: Message| {
                let path = path.clone();
                async move {
                    let folder = laravel_imap_client::client()?.folder(&path).await?;
                    folder.append(fixture("plain.eml")).await?;
                    Ok(())
                }
            })
            .until(tokio::time::sleep(Duration::from_secs(3)));
        let deliver = folder.clone();
        let delivery = async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            deliver.append(fixture("thread-1.eml")).await.unwrap();
        };
        let (watched, ()) = tokio::time::timeout(Duration::from_secs(20), async {
            tokio::join!(watching, delivery)
        })
        .await
        .expect("IDLE stopped while messages kept coming");
        watched?;

        assert!(folder.query().count().await? > 2);
        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn idle_connects_again_when_the_server_drops_it() -> laravel::Result<()> {
    let Some(server) = server() else {
        return Ok(());
    };
    let Some(config) = server.config.clone() else {
        return Ok(());
    };
    let username = "john@example.test";
    let app = configure(
        &server,
        &[("IMAP_USERNAME", username), ("IMAP_PASSWORD", "hunter2")],
    )
    .create();
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        let folder = client.create_folder(&unique("kick")).await?;

        let received = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&received);
        let watching = folder
            .idle(move |message: Message| {
                let record = Arc::clone(&record);
                async move {
                    record.lock().unwrap().push(message.subject().to_owned());
                    Ok(())
                }
            })
            .max_messages(1);

        let deliver = folder.clone();
        let delivery = async move {
            tokio::time::sleep(Duration::from_millis(1000)).await;
            let kicked = std::process::Command::new("doveadm")
                .args(["-c", &config, "kick", username])
                .output()
                .expect("doveadm runs");
            assert!(
                kicked.status.success(),
                "{}",
                String::from_utf8_lossy(&kicked.stderr)
            );
            // The listener waits a second before it connects again.
            tokio::time::sleep(Duration::from_millis(500)).await;
            deliver.append(fixture("thread-1.eml")).await.unwrap();
        };
        let (watched, ()) = tokio::time::timeout(Duration::from_secs(30), async {
            tokio::join!(watching, delivery)
        })
        .await
        .expect("IDLE came back within 30 seconds");
        watched?;
        assert_eq!(*received.lock().unwrap(), ["Project kickoff"]);

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn the_idle_command_reports_new_messages() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let events = event::fake();
        let client = laravel_imap_client::client()?;
        let name = unique("command");
        let folder = client.create_folder(&name).await?;

        let deliver = folder.clone();
        let delivery = async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            deliver.append(fixture("alternative.eml")).await.unwrap();
        };
        let command = app.command_args([
            "imap:idle",
            name.as_str(),
            "--max-messages",
            "1",
            "--timeout",
            "5",
        ]);
        let (result, ()) = tokio::join!(command, delivery);
        result
            .assert_successful()
            .assert_error_output_contains("New message received: Café, crème & croissants ☕");
        events.assert_dispatched_times::<MessageNew>(1);

        let missing = app.command("imap:idle No/Such/Folder").await;
        missing.assert_failed();

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn quota_and_id_are_read() -> laravel::Result<()> {
    let Some((_, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;

        let quotas = client.quota_root("INBOX").await?;
        assert!(
            quotas
                .iter()
                .flat_map(|quota| &quota.resources)
                .any(|resource| resource.name == "STORAGE" && resource.limit == 102_400),
            "{quotas:?}"
        );

        let server = client.id([("name", "laravel-imap-client tests")]).await?;
        assert_eq!(server.get("name").map(String::as_str), Some("Dovecot"));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_client_made_at_runtime_works_on_its_own_mailbox() -> laravel::Result<()> {
    let Some((server, app)) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let john = Client::make(
            AccountConfig::new(&server.host, "john@example.test", "hunter2")
                .encryption(Encryption::None)
                .port(server.port.parse().unwrap()),
        );
        assert_eq!(john.name(), "john@example.test");

        let folder = john.create_folder(&unique("johns")).await?;
        folder.append(fixture("plain.eml")).await?;
        assert_eq!(folder.query().count().await?, 1);
        let janes = laravel_imap_client::client()?;
        assert!(
            janes.folder_by_path(folder.full_name()).await.is_err(),
            "it isn't Jane's"
        );
        folder.delete().await?;
        Ok(())
    })
    .await
}

async fn list_messages(
    Params(folder): Params<String>,
) -> laravel::Result<Json<laravel_imap_client::MessageCollection>> {
    let folder = laravel_imap_client::client()?.folder(&folder).await?;
    Ok(Json(
        folder
            .query()
            .where_unseen()
            .fetch_order_desc()
            .get()
            .await?,
    ))
}

#[laravel::test]
async fn handlers_return_messages_as_json_and_404_for_a_missing_folder() -> laravel::Result<()> {
    let Some(server) = server() else {
        return Ok(());
    };
    let app = configure(&server, &[])
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.get("/folders/{folder}/messages", list_messages);
            });
        })
        .create();
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        let name = unique("http");
        let folder = client.create_folder(&name).await?;
        folder.append(fixture("attachments.eml")).await?;

        let response = app.get(format!("/api/folders/{name}/messages")).await;
        response.assert_ok();
        let json: serde_json::Value = response.json();
        assert_eq!(json[0]["subject"], "Invoice March 2026");
        assert_eq!(json[0]["from"][0]["mail"], "billing@example.test");
        assert_eq!(json[0]["attachments"][0]["name"], "Rechnung März 2026.pdf");
        assert_eq!(json[0]["attachments"][0]["type"], "application");
        assert!(json[0]["attachments"][0].get("content").is_none());

        app.get("/api/folders/no-such-folder/messages")
            .await
            .assert_not_found();

        folder.delete().await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_minimal_server_gets_literals_one_at_a_time_and_moves_by_copying() -> laravel::Result<()>
{
    let Some(server) = server() else {
        return Ok(());
    };
    let Some((host, port)) = &server.minimal else {
        return Ok(());
    };
    let app = configure(&server, &[("IMAP_HOST", host), ("IMAP_PORT", port)]).create();
    app.scope(async || -> laravel::Result<()> {
        let client = laravel_imap_client::client()?;
        let capabilities = client.capabilities().await?;
        for missing in ["LITERAL+", "MOVE", "UIDPLUS", "ID", "QUOTA"] {
            assert!(
                !capabilities.iter().any(|capability| capability == missing),
                "{capabilities:?}"
            );
        }

        let source = client.create_folder(&unique("minimal Ünïcode")).await?;
        let target = client.create_folder(&unique("minimal target")).await?;
        // APPEND waits for the go-ahead. (Dovecot still answers with APPENDUID.)
        for name in ["alternative.eml", "plain.eml", "latin1.eml"] {
            source.append(fixture(name)).await?;
        }

        // Each literal waits for the go-ahead too, with CHARSET UTF-8.
        assert_eq!(source.query().where_subject("Café").count().await?, 1);
        assert_eq!(
            source
                .query()
                .where_subject("crème")
                .where_from("Renée")
                .count()
                .await?,
            1
        );
        assert_eq!(source.query().where_body("Grüße").count().await?, 1);

        let messages = source.query().get().await?;
        let copy = messages[0].copy(target.full_name()).await?;
        assert_eq!(copy.subject(), messages[0].subject());
        // Without MOVE: copy, flag as deleted, expunge.
        let moved = messages[1].move_to(target.full_name()).await?;
        assert_eq!(moved.subject(), "Hello from a plain message");
        assert_eq!(source.query().count().await?, 2);
        assert_eq!(target.query().count().await?, 2);

        let error = client.id([("name", "test")]).await.unwrap_err();
        assert!(matches!(error, Error::NotSupported { .. }), "{error}");
        let error = client.quota_root("INBOX").await.unwrap_err();
        assert!(matches!(error, Error::NotSupported { .. }), "{error}");

        source.delete().await?;
        target.delete().await?;
        Ok(())
    })
    .await
}
