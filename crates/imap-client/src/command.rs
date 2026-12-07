//! The `imap:idle` command.

use std::time::Duration;

use laravel::console::{Console, command};

use crate::message::Message;

/// Wait for new messages in a folder with IMAP IDLE, and dispatch `MessageNew` for each.
///
/// Ctrl+C and SIGTERM stop it, after it signs out. It starts IDLE again after
/// IMAP_IDLE_TIMEOUT, and connects again when the connection is lost.
#[command("imap:idle", long_running)]
pub async fn idle(
    /// The folder to watch, by path or name
    #[arg(default_value = "INBOX")]
    folder: String,
    /// The account to watch, instead of IMAP_DEFAULT_ACCOUNT
    #[arg(long, value_name = "NAME")]
    account: Option<String>,
    /// Start IDLE again after this many seconds without news, instead of IMAP_IDLE_TIMEOUT
    #[arg(long, value_name = "SECONDS")]
    timeout: Option<u64>,
    /// Stop after this many new messages
    #[arg(long, value_name = "COUNT")]
    max_messages: Option<u64>,
    console: &mut Console,
) -> laravel::Result<()> {
    let client = match &account {
        Some(name) => crate::account(name)?,
        None => crate::client()?,
    };
    let watched = client.folder(&folder).await?;
    let shutdown = console.trap_shutdown()?;

    let (sender, mut arrived) = tokio::sync::mpsc::unbounded_channel::<String>();
    let mut idle = watched.idle(move |message: Message| {
        let sender = sender.clone();
        async move {
            let _ = sender.send(message.subject().to_owned());
            Ok(())
        }
    });
    if let Some(seconds) = timeout {
        idle = idle.timeout(Duration::from_secs(seconds));
    }
    if let Some(max) = max_messages {
        idle = idle.max_messages(max);
    }
    let idle = idle.until(async move { shutdown.wait().await });

    console.info(format!(
        "Waiting for new messages in `{}` of the account `{}`. Press Ctrl+C to stop.",
        watched.full_name(),
        client.name()
    ));

    let run = std::future::IntoFuture::into_future(idle);
    tokio::pin!(run);
    let result = loop {
        tokio::select! {
            result = &mut run => break result,
            Some(subject) = arrived.recv() => report(console, &subject),
        }
    };
    while let Ok(subject) = arrived.try_recv() {
        report(console, &subject);
    }
    result?;

    console.info("Stopped.");
    Ok(())
}

/// One line for each message, as the PHP command's `onNewMessage` writes it.
fn report(console: &mut Console, subject: &str) {
    if !console.is_quiet() {
        console.success(format!("New message received: {subject}"));
    }
}
