//! The crate inside a booted application, against the fake mailboxes: configuration,
//! folders, queries, flags, moves, threads, IDLE, the command, and handlers over HTTP.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use laravel::container::Inject;
use laravel::event;
use laravel::foundation::ApplicationBuilder;
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel_imap_client::events::{
    FlagDeleted, FlagNew, FolderDeleted, FolderMoved, FolderNew, MessageCopied, MessageDeleted,
    MessageMoved, MessageNew, MessageRestored,
};
use laravel_imap_client::{
    AccountConfig, Client, Error, FetchOrder, Imap, ImapConfig, ImapServiceProvider, Mail, Message,
    MessageCollection, Sequence,
};
use serde_json::json;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

async fn inbox(imap: Inject<Imap>) -> laravel::Result<Json<MessageCollection>> {
    let inbox = imap.default_account()?.folder("INBOX").await?;
    Ok(Json(
        inbox
            .query()
            .where_unseen()
            .fetch_order_desc()
            .get()
            .await?,
    ))
}

async fn folder_messages(
    Params(folder): Params<String>,
) -> laravel::Result<Json<laravel::pagination::Paginator<Message>>> {
    let folder = laravel_imap_client::client()?.folder(&folder).await?;
    Ok(Json(folder.query().paginate(2).await?))
}

async fn archive(Params(uid): Params<u32>) -> laravel::Result<Json<Message>> {
    let inbox = laravel_imap_client::client()?.folder("INBOX").await?;
    let mut message = inbox.query().get_message_by_uid(uid).await?;
    message.set_flag("Seen").await?;
    Ok(Json(message.move_to("Archive").await?))
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("IMAP_HOST", "imap.example.com"),
            ("IMAP_USERNAME", "jane@example.com"),
            ("IMAP_PASSWORD", "secret"),
            ("IMAP_ACCOUNTS", "support"),
            ("IMAP_SUPPORT_USERNAME", "support@example.com"),
            ("IMAP_SENT_FOLDER", "Sent"),
            ("IMAP_TRASH_FOLDER", "Trash"),
        ])
        .with_providers(|providers| {
            providers.add(ImapServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.get("/inbox", inbox);
                route.get("/folders/{folder}", folder_messages);
                route.post("/messages/{uid}/archive", archive);
            });
        })
}

fn create() -> Application {
    configure().create()
}

fn subjects(messages: &MessageCollection) -> Vec<&str> {
    messages.iter().map(Message::subject).collect()
}

#[laravel::test(app = create)]
async fn the_provider_reads_the_accounts_from_the_environment(
    app: Application,
) -> laravel::Result<()> {
    let imap = app.resolve::<Imap>().await;
    assert_eq!(imap.config().default, "default");

    let default = laravel_imap_client::client()?;
    assert_eq!(default.name(), "default");
    assert_eq!(default.config().host, "imap.example.com");
    assert_eq!(default.config().port, 993);

    let support = laravel_imap_client::account("support")?;
    assert_eq!(support.config().username, "support@example.com");
    assert_eq!(
        support.config().password,
        "secret",
        "taken from the default account"
    );

    assert_eq!(
        laravel_imap_client::account("archive").unwrap_err(),
        Error::UnknownAccount("archive".to_owned())
    );
    Ok(())
}

#[laravel::test]
async fn with_config_changes_the_configuration() -> laravel::Result<()> {
    let app = configure()
        .with_config(|config, _| {
            let imap = config.section_mut::<ImapConfig>();
            imap.accounts.insert(
                "archive".to_owned(),
                AccountConfig::new("archive.example.com", "archive@example.com", "secret")
                    .port(1993),
            );
            imap.options.fetch_order = FetchOrder::Desc;
        })
        .create();

    app.scope(async || -> laravel::Result<()> {
        let archive = laravel_imap_client::account("archive")?;
        assert_eq!(archive.config().port, 1993);
        assert_eq!(
            Imap::current().unwrap().config().options.fetch_order,
            FetchOrder::Desc
        );
        Ok(())
    })
    .await
}

#[laravel::test(app = create)]
async fn folders_are_created_renamed_and_deleted(_app: Application) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    let events = event::fake();
    let client = laravel_imap_client::client()?;

    let projects = client.create_folder("Projects").await?;
    let drafts = client.create_folder("Projects/Entwürfe").await?;
    assert_eq!(drafts.path(), "Projects/Entw&APw-rfe");
    assert_eq!(drafts.name(), "Entwürfe");
    mail.assert_folder_exists("Projects/Entwürfe");
    events.assert_dispatched_times::<FolderNew>(2);

    let tree = client.folders().await?;
    let listed: Vec<&str> = tree.iter().map(|folder| folder.name()).collect();
    assert_eq!(listed, ["INBOX", "Projects"]);
    assert_eq!(tree[1].children()[0].full_name(), "Projects/Entwürfe");
    assert_eq!(client.folders().flat().await?.len(), 3);
    assert_eq!(client.folders().under("Projects").await?.len(), 1);
    assert_eq!(client.folder("Entwürfe").await?.path(), drafts.path());

    drafts.subscribe().await?;
    assert_eq!(mail.subscribed(), ["Projects/Entwürfe"]);
    drafts.unsubscribe().await?;
    assert!(mail.subscribed().is_empty());

    let renamed = projects.rename("Clients").await?;
    assert_eq!(renamed.path(), "Clients");
    mail.assert_folder_exists("Clients/Entwürfe")
        .assert_folder_missing("Projects");
    events.assert_dispatched_where::<FolderMoved>(|event| event.new_folder.path() == "Clients");

    client.delete_folder("Clients/Entwürfe").await?;
    mail.assert_folder_missing("Clients/Entwürfe");
    events.assert_dispatched::<FolderDeleted>();

    let error = client.folder("Nowhere").await.unwrap_err();
    assert!(matches!(error, Error::FolderNotFound { .. }), "{error}");
    let error = client.create_folder("Clients").await.unwrap_err();
    assert!(error.to_string().contains("ALREADYEXISTS"), "{error}");
    Ok(())
}

#[laravel::test(app = create)]
async fn queries_find_messages_by_every_criterion(_app: Application) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    for name in [
        "plain.eml",
        "alternative.eml",
        "attachments.eml",
        "gbk.eml",
        "thread-1.eml",
        "thread-2.eml",
    ] {
        mail.append("INBOX", fixture(name));
    }
    mail.append_with_flags(
        "INBOX",
        Mail::new()
            .from("boss@example.com")
            .subject("Read me")
            .text("Urgent"),
        &["Seen", "Flagged", "$Important"],
    );
    let inbox = laravel_imap_client::client()?.folder("INBOX").await?;
    let count = async |query: laravel_imap_client::Query| query.count().await.unwrap();

    assert_eq!(count(inbox.query()).await, 7);
    assert_eq!(count(inbox.query().where_subject("kickoff")).await, 2);
    assert_eq!(count(inbox.query().where_subject("Café")).await, 1);
    assert_eq!(count(inbox.query().where_subject("中文")).await, 1);
    assert_eq!(
        count(inbox.query().where_from("renee@example.test")).await,
        1
    );
    assert_eq!(
        count(inbox.query().where_to("support@example.test")).await,
        2
    );
    assert_eq!(count(inbox.query().where_cc("john@example.test")).await, 1);
    assert_eq!(count(inbox.query().where_body("Le café est prêt")).await, 1);
    assert_eq!(count(inbox.query().where_text("croissants")).await, 1);
    assert_eq!(count(inbox.query().where_seen()).await, 1);
    assert_eq!(count(inbox.query().where_unseen()).await, 6);
    assert_eq!(count(inbox.query().where_flagged()).await, 1);
    assert_eq!(count(inbox.query().where_keyword("$Important")).await, 1);
    assert_eq!(count(inbox.query().where_unkeyword("$Important")).await, 6);
    assert_eq!(count(inbox.query().where_no_x_spam()).await, 1);
    assert_eq!(count(inbox.query().where_language("fr")).await, 1);
    assert_eq!(
        count(inbox.query().where_message_id("plain-1@example.test")).await,
        1
    );
    assert_eq!(
        count(
            inbox
                .query()
                .where_in_reply_to("<thread-root@example.test>")
        )
        .await,
        1
    );
    assert_eq!(count(inbox.query().where_uid_in([1, 3])).await, 2);
    assert_eq!(count(inbox.query().where_since(laravel::now())).await, 7);
    assert_eq!(count(inbox.query().where_before("2020-01-01")).await, 0);
    assert_eq!(
        count(inbox.query().where_not(|query| query.where_seen())).await,
        6
    );
    assert_eq!(
        count(
            inbox
                .query()
                .or_where(|query| query.where_flagged().where_subject("Invoice"))
        )
        .await,
        2
    );
    assert_eq!(
        count(inbox.query().where_raw("OR SEEN SUBJECT \"Invoice\"")).await,
        2
    );
    assert_eq!(
        count(
            inbox
                .query()
                .where_criteria("FROM", Some("boss@example.com"))
        )
        .await,
        1
    );

    let error = inbox
        .query()
        .where_raw("X-GM-RAW \"has:attachment\"")
        .get()
        .await
        .unwrap_err();
    assert!(error.to_string().contains("X-GM-RAW"), "{error}");
    assert_eq!(
        inbox
            .query()
            .where_unseen()
            .where_from("jane@example.test")
            .to_imap(),
        r#"UNSEEN FROM "jane@example.test""#
    );
    Ok(())
}

#[laravel::test(app = create)]
async fn results_are_ordered_limited_chunked_and_marked_as_read(
    _app: Application,
) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    for number in 1..=5 {
        mail.append(
            "INBOX",
            Mail::new().subject(&format!("Message {number}")).text("x"),
        );
    }
    let inbox = laravel_imap_client::client()?.folder("INBOX").await?;

    let newest = inbox.query().fetch_order_desc().limit(2, 1).get().await?;
    assert_eq!(subjects(&newest), ["Message 5", "Message 4"]);
    assert_eq!(newest.total(), 5);
    let second = inbox.query().limit(2, 2).get().await?;
    assert_eq!(subjects(&second), ["Message 3", "Message 4"]);

    let page = inbox.query().paginate(2).page(3).await?;
    assert_eq!(page.items().len(), 1);
    assert_eq!(page.last_page(), 3);

    let chunks = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&chunks);
    inbox
        .query()
        .chunked(2, 1, move |messages, chunk| {
            let record = Arc::clone(&record);
            async move {
                record.lock().unwrap().push((chunk, messages.len()));
                Ok(())
            }
        })
        .await?;
    assert_eq!(*chunks.lock().unwrap(), [(1, 2), (2, 2), (3, 1)]);

    // Peeking leaves messages unread; marking as read doesn't.
    inbox.query().get().await?;
    mail.assert_not_flagged("INBOX", 1, "Seen");
    inbox.query().mark_as_read().limit(1, 1).get().await?;
    mail.assert_flagged("INBOX", 1, "Seen")
        .assert_not_flagged("INBOX", 2, "Seen");

    // Headers first, the body later.
    let mut light = inbox
        .query()
        .fetch_body(false)
        .get_message_by_uid(2)
        .await?;
    assert!(!light.has_body());
    assert_eq!(light.subject(), "Message 2");
    light.parse_body().await?;
    assert_eq!(light.text_body(), "x");

    // By sequence number.
    let numbered = inbox
        .query()
        .sequence(Sequence::Msgn)
        .get_message(4)
        .await?;
    assert_eq!(numbered.subject(), "Message 4");
    let missing = inbox.query().get_message(99).await.unwrap_err();
    assert!(
        matches!(missing, Error::MessageNotFound { id: 99, .. }),
        "{missing}"
    );
    Ok(())
}

#[laravel::test(app = create)]
async fn flags_moves_copies_deletes_and_restores_dispatch_events(
    _app: Application,
) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    let events = event::fake();
    mail.create_folder("Archive").create_folder("Trash");
    mail.append("INBOX", fixture("attachments.eml"));
    mail.append("INBOX", fixture("plain.eml"));
    let inbox = laravel_imap_client::client()?.folder("INBOX").await?;
    let messages = inbox.query().get().await?;

    let mut invoice = messages[0].clone();
    invoice.set_flags(["Flagged", "$Paid"]).await?;
    assert!(invoice.has_flag("flagged") && invoice.has_flag("$Paid"));
    mail.assert_flagged("INBOX", 1, "Flagged")
        .assert_flagged("INBOX", 1, "$Paid");
    events.assert_dispatched_times::<FlagNew>(2);
    invoice.unset_flag("Flagged").await?;
    mail.assert_not_flagged("INBOX", 1, "Flagged");
    events.assert_dispatched_where::<FlagDeleted>(|event| event.flag == "Flagged");

    let copy = invoice.copy("Archive").await?;
    assert_eq!(copy.folder_path(), "Archive");
    assert_eq!(copy.attachments().len(), 3);
    events.assert_dispatched::<MessageCopied>();

    let moved = messages[1].move_to("Archive").await?;
    assert_eq!(moved.uid(), 2);
    mail.assert_message_count("INBOX", 1)
        .assert_message_count("Archive", 2);
    events.assert_dispatched_where::<MessageMoved>(|event| {
        event.old_message.uid() == 2 && event.new_message.folder_path() == "Archive"
    });

    invoice.delete(false).await?;
    mail.assert_flagged("INBOX", 1, "Deleted")
        .assert_message_count("INBOX", 1);
    invoice.restore().await?;
    mail.assert_not_flagged("INBOX", 1, "Deleted");
    events.assert_dispatched::<MessageRestored>();
    invoice.delete(true).await?;
    mail.assert_message_count("INBOX", 0);
    events.assert_dispatched_times::<MessageDeleted>(2);

    moved.move_to_trash().await?;
    mail.assert_message_count("Trash", 1)
        .assert_has_message("Trash", |message| {
            message.subject() == "Hello from a plain message"
        });
    Ok(())
}

#[laravel::test(app = create)]
async fn a_thread_spans_the_folder_and_the_sent_folder(_app: Application) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    mail.append("Sent", fixture("thread-1.eml"));
    mail.append("INBOX", fixture("thread-2.eml"));
    mail.append("Sent", fixture("thread-3.eml"));
    mail.append("INBOX", fixture("plain.eml"));

    let inbox = laravel_imap_client::client()?.folder("INBOX").await?;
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
    Ok(())
}

#[laravel::test(app = create)]
async fn idle_hands_new_messages_to_the_callback(_app: Application) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    let events = event::fake();
    mail.append("INBOX", Mail::new().subject("Already there"));
    let inbox = laravel_imap_client::client()?.folder("INBOX").await?;

    let received = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&received);
    let watching = inbox
        .idle(move |message: Message| {
            let record = Arc::clone(&record);
            async move {
                record.lock().unwrap().push(message.subject().to_owned());
                Ok(())
            }
        })
        .max_messages(2);
    let delivery = async {
        mail.wait_for_idle().await;
        mail.append("INBOX", Mail::new().subject("First"));
        mail.append("Elsewhere", Mail::new().subject("Not watched"));
        tokio::time::sleep(Duration::from_millis(20)).await;
        mail.append("INBOX", Mail::new().subject("Second"));
    };
    let (watched, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(watching, delivery)
    })
    .await
    .expect("IDLE saw the messages");
    watched?;

    assert_eq!(*received.lock().unwrap(), ["First", "Second"]);
    events.assert_dispatched_times::<MessageNew>(2);
    Ok(())
}

#[laravel::test(app = create)]
async fn idle_stops_when_told(_app: Application) -> laravel::Result<()> {
    let _mail = laravel_imap_client::fake();
    let inbox = laravel_imap_client::client()?.folder("INBOX").await?;

    let watching = inbox
        .idle(|_message: Message| async { Ok(()) })
        .until(tokio::time::sleep(Duration::from_millis(100)));
    tokio::time::timeout(Duration::from_secs(5), watching)
        .await
        .expect("IDLE stopped")?;
    Ok(())
}

#[laravel::test(app = create)]
async fn idle_stops_when_told_while_messages_keep_coming(_app: Application) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    let inbox = laravel_imap_client::client()?.folder("INBOX").await?;

    // Each message brings another, so the folder never goes quiet.
    let watching = inbox
        .idle(|_message: Message| async {
            let inbox = laravel_imap_client::client()?.folder("INBOX").await?;
            inbox
                .append(Vec::from(Mail::new().subject("Another")))
                .await?;
            Ok(())
        })
        .until(tokio::time::sleep(Duration::from_millis(200)));
    let delivery = async {
        mail.wait_for_idle().await;
        mail.append("INBOX", Mail::new().subject("First"));
    };
    let (watched, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(watching, delivery)
    })
    .await
    .expect("IDLE stopped while messages kept coming");
    watched?;

    assert!(mail.messages("INBOX").len() > 2);
    Ok(())
}

#[laravel::test(app = create)]
async fn a_message_moved_to_its_own_folder_stays_there(_app: Application) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    let events = event::fake();
    mail.create_folder("INBOX/Orders");
    let orders = laravel_imap_client::client()?
        .folder("INBOX/Orders")
        .await?;

    // Watch the folder that the callback files orders in, as the README's listener does
    // under `imap:idle INBOX/Orders`: each order is handed over once.
    let received = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&received);
    let watching = orders
        .idle(move |message: Message| {
            let record = Arc::clone(&record);
            async move {
                let filed = message.move_to("INBOX/Orders").await?;
                record.lock().unwrap().push((
                    message.uid(),
                    filed.uid(),
                    message.subject().to_owned(),
                ));
                Ok(())
            }
        })
        .max_messages(2);
    let delivery = async {
        mail.wait_for_idle().await;
        mail.append("INBOX/Orders", Mail::new().subject("Order 1"));
        tokio::time::sleep(Duration::from_millis(50)).await;
        mail.append("INBOX/Orders", Mail::new().subject("Order 2"));
    };
    let (watched, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(watching, delivery)
    })
    .await
    .expect("IDLE saw both orders");
    watched?;

    assert_eq!(
        *received.lock().unwrap(),
        [(1, 1, "Order 1".to_owned()), (2, 2, "Order 2".to_owned())]
    );
    mail.assert_message_count("INBOX/Orders", 2);
    events.assert_not_dispatched::<MessageMoved>();
    Ok(())
}

#[laravel::test(app = create)]
async fn a_failing_callback_stops_idle_with_its_error(_app: Application) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    let inbox = laravel_imap_client::client()?.folder("INBOX").await?;

    let watching =
        inbox.idle(|_message: Message| async { Err(laravel::Error::msg("the handler broke")) });
    let delivery = async {
        mail.wait_for_idle().await;
        mail.append("INBOX", Mail::new().subject("Boom"));
    };
    let (watched, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(watching, delivery)
    })
    .await
    .expect("IDLE stopped");
    assert!(
        watched
            .unwrap_err()
            .to_string()
            .contains("the handler broke")
    );
    Ok(())
}

#[laravel::test(app = create)]
async fn the_idle_command_prints_new_messages(app: Application) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    let events = event::fake();

    let delivery = async {
        mail.wait_for_idle().await;
        mail.append("INBOX", Mail::new().subject("Order #1042"));
    };
    let (result, ()) = tokio::join!(app.command("imap:idle --max-messages 1"), delivery);
    result
        .assert_successful()
        .assert_error_output_contains(
            "Waiting for new messages in `INBOX` of the account `default`",
        )
        .assert_error_output_contains("New message received: Order #1042");
    events.assert_dispatched_where::<MessageNew>(|event| event.message.subject() == "Order #1042");

    let support = mail.account("support");
    support.create_folder("Tickets");
    let delivery = async {
        support.wait_for_idle().await;
        support.append("Tickets", Mail::new().subject("Help"));
    };
    let (result, ()) = tokio::join!(
        app.command("imap:idle Tickets --account support --max-messages 1"),
        delivery
    );
    result
        .assert_successful()
        .assert_error_output_contains("New message received: Help");

    app.command("imap:idle Nowhere").await.assert_failed();
    app.command("imap:idle --account nobody")
        .await
        .assert_failed();
    Ok(())
}

#[laravel::test(app = create)]
async fn handlers_return_messages_as_json(app: Application) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    mail.create_folder("Archive");
    mail.append("INBOX", fixture("alternative.eml"));
    mail.append_with_flags("INBOX", fixture("plain.eml"), &["Seen"]);
    mail.append("INBOX", fixture("attachments.eml"));

    let response = app.get("/api/inbox").await;
    response.assert_ok();
    let json: serde_json::Value = response.json();
    assert_eq!(json.as_array().unwrap().len(), 2);
    assert_eq!(json[0]["subject"], "Invoice March 2026");
    assert_eq!(json[0]["attachments"][0]["name"], "Rechnung März 2026.pdf");
    assert_eq!(json[1]["from"][0]["personal"], "Renée Dupont");
    assert_eq!(json[1]["flags"], json!(["Recent"]));

    let page = app.get("/api/folders/INBOX?page=2").await;
    page.assert_ok();
    let page: serde_json::Value = page.json();
    assert_eq!(page["total"], 3);
    assert_eq!(page["data"][0]["subject"], "Invoice March 2026");

    app.post("/api/messages/3/archive").await.assert_ok();
    mail.assert_message_count("Archive", 1)
        .assert_flagged("Archive", 1, "Seen")
        .assert_message_count("INBOX", 2);

    app.get("/api/folders/Nowhere").await.assert_not_found();
    app.post("/api/messages/99/archive")
        .await
        .assert_not_found();
    Ok(())
}

#[laravel::test(app = create)]
async fn each_account_and_made_client_has_its_own_mailbox(
    _app: Application,
) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    mail.append("INBOX", Mail::new().subject("For Jane"));
    mail.account("support")
        .append("INBOX", Mail::new().subject("For support"));
    mail.user("bob@example.com")
        .append("INBOX", Mail::new().subject("For Bob"));

    let support = laravel_imap_client::account("support")?
        .folder("INBOX")
        .await?;
    assert_eq!(subjects(&support.query().get().await?), ["For support"]);
    let bob = Client::make(AccountConfig::new(
        "imap.example.org",
        "bob@example.com",
        "secret",
    ));
    let bobs = bob.folder("INBOX").await?.query().get().await?;
    assert_eq!(subjects(&bobs), ["For Bob"]);
    assert!(bob.is_connected());

    mail.user("bob@example.com").refuse_login();
    let error = bob.connect().await.unwrap_err();
    assert!(matches!(error, Error::AuthFailed { .. }), "{error}");
    mail.user("bob@example.com").accept_login();
    bob.connect().await?;
    Ok(())
}

#[laravel::test]
async fn a_spoofed_message_fails_the_query_unless_it_soft_fails() -> laravel::Result<()> {
    let app = configure()
        .with_env("IMAP_DETECT_SPOOFING_EXCEPTION", "true")
        .create();
    app.scope(async || -> laravel::Result<()> {
        let mail = laravel_imap_client::fake();
        mail.append("INBOX", fixture("plain.eml"));
        mail.append("INBOX", fixture("spoofed.eml"));
        let inbox = laravel_imap_client::client()?.folder("INBOX").await?;

        let error = inbox.query().get().await.unwrap_err();
        assert!(matches!(error, Error::Spoofed { .. }), "{error}");
        assert!(
            error.to_string().contains("ceo.office@example.net"),
            "{error}"
        );

        let messages = inbox.query().soft_fail(true).get().await?;
        assert_eq!(subjects(&messages), ["Hello from a plain message"]);
        assert_eq!(messages.errors().len(), 1);
        assert_eq!(messages.errors()[0].0, 2);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn results_are_keyed_as_configured() -> laravel::Result<()> {
    let app = configure().with_env("IMAP_MESSAGE_KEY", "id").create();
    app.scope(async || -> laravel::Result<()> {
        let mail = laravel_imap_client::fake();
        mail.append(
            "INBOX",
            Mail::new().message_id("a@example.com").subject("A"),
        );
        mail.append(
            "INBOX",
            Mail::new().message_id("b@example.com").subject("B"),
        );
        let inbox = laravel_imap_client::client()?.folder("INBOX").await?;

        let messages = inbox.query().get().await?;
        assert_eq!(messages.keys(), ["a@example.com", "b@example.com"]);
        assert_eq!(
            messages.get("b@example.com").map(Message::subject),
            Some("B")
        );
        let keyed: Vec<(&str, &str)> = messages
            .keyed()
            .map(|(key, message)| (key, message.subject()))
            .collect();
        assert_eq!(keyed, [("a@example.com", "A"), ("b@example.com", "B")]);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn without_the_provider_the_functions_say_so() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create();
    app.scope(async || {
        assert_eq!(
            laravel_imap_client::client().unwrap_err().to_string(),
            "IMAP isn't set up. Add `ImapServiceProvider` in `with_providers`."
        );
    })
    .await;
}

#[laravel::test(app = create)]
async fn messages_are_saved_to_files_and_read_back(_app: Application) -> laravel::Result<()> {
    let mail = laravel_imap_client::fake();
    mail.append("INBOX", fixture("alternative.eml"));
    mail.append("INBOX", fixture("plain.eml"));
    let client = laravel_imap_client::client()?;
    client.reconnect().await?;
    let inbox = client.folder("INBOX").await?;
    let messages = inbox.query().get().await?;

    let path = std::env::temp_dir().join(format!("imap-{}.eml", laravel::str::uuid().simple()));
    messages[0].save(&path).await?;
    let read = Message::from_file(&path).await?;
    std::fs::remove_file(&path)?;
    assert!(read.is(&Message::parse(fixture("alternative.eml"))));
    assert_eq!(read.subject(), "Café, crème & croissants ☕");
    assert_eq!(read.raw(), messages[0].raw());
    assert!(
        Message::from_file("/nonexistent/message.eml")
            .await
            .is_err()
    );

    // Flagged as deleted, the message stays until the folder is expunged.
    let mut plain = messages[1].clone();
    plain.delete(false).await?;
    mail.assert_message_count("INBOX", 2);
    inbox.expunge().await?;
    mail.assert_message_count("INBOX", 1)
        .assert_has_no_message("INBOX", |message| {
            message.subject() == "Hello from a plain message"
        });
    Ok(())
}
