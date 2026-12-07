//! Waiting for new messages with `IDLE`.

use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::task::{Context, Waker};
use std::time::Duration;

use crate::config::Fetch;
use crate::connection::{Conn, Content, Idled, Ids, Items};
use crate::error::Error;
use crate::events::{self, MessageNew};
use crate::folder::Folder;
use crate::message::{Fetching, Message};

type Stop = Pin<Box<dyn Future<Output = ()> + Send>>;

/// A folder being watched for new messages: set the timeout or a stop, then await it.
///
/// Made by [`Folder::idle`].
#[must_use = "nothing is watched until the idle is awaited"]
pub struct Idle<F> {
    folder: Folder,
    callback: F,
    timeout: Duration,
    stop: Option<Stop>,
    max_messages: Option<u64>,
    /// Whether the stop has completed, once seen.
    stopped: bool,
}

impl<F> fmt::Debug for Idle<F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Idle")
            .field("folder", &self.folder.path())
            .field("timeout", &self.timeout)
            .field("stops", &self.stop.is_some())
            .field("max_messages", &self.max_messages)
            .finish_non_exhaustive()
    }
}

impl<F, Fut> Idle<F>
where
    F: FnMut(Message) -> Fut + Send + 'static,
    Fut: Future<Output = laravel::Result<()>> + Send + 'static,
{
    pub(crate) fn new(folder: Folder, callback: F, timeout: Duration) -> Self {
        Self {
            folder,
            callback,
            timeout,
            stop: None,
            max_messages: None,
            stopped: false,
        }
    }

    /// Start `IDLE` again after this long without news, instead of `IMAP_IDLE_TIMEOUT`.
    /// Servers end `IDLE` after 30 minutes at least, so keep it below that.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout.max(Duration::from_secs(1));
        self
    }

    /// Stop cleanly, signing out, when `stop` completes, such as on Ctrl+C.
    pub fn until(mut self, stop: impl Future<Output = ()> + Send + 'static) -> Self {
        self.stop = Some(Box::pin(stop));
        self
    }

    /// Stop after this many new messages.
    pub fn max_messages(mut self, max: u64) -> Self {
        self.max_messages = Some(max);
        self
    }

    async fn run(mut self) -> laravel::Result<()> {
        let client = self.folder.client().clone();
        let path = self.folder.path().to_owned();
        let mut stop: Stop = self
            .stop
            .take()
            .unwrap_or_else(|| Box::pin(std::future::pending()));
        let fetching = Fetching {
            client: client.clone(),
            folder: path.clone(),
            sequence: client.options().sequence,
            fetch: Fetch::Peek,
            has_body: true,
        };

        let mut handled: u64 = 0;
        let mut attempt: u32 = 0;
        // The UID new messages start at, and the folder's UID validity.
        let mut next_uid: Option<(u32, u32)> = None;

        loop {
            let mut conn = match client.dedicated().await {
                Ok(conn) => conn,
                Err(error) if error.is_connection_error() => {
                    tracing::warn!(folder = %path, error = %error, "IMAP IDLE couldn't connect, trying again");
                    if wait_or_stop(backoff(attempt), &mut stop).await {
                        return Ok(());
                    }
                    attempt += 1;
                    continue;
                }
                Err(error) => return Err(error.into()),
            };

            match self
                .watch(&mut conn, &fetching, &mut next_uid, &mut stop, &mut handled)
                .await
            {
                Ok(()) => {
                    conn.logout().await;
                    return Ok(());
                }
                Err(Failure::Callback(error)) => {
                    conn.logout().await;
                    return Err(error);
                }
                Err(Failure::Imap(error)) if error.is_connection_error() => {
                    tracing::warn!(folder = %path, error = %error, "IMAP IDLE lost its connection, connecting again");
                    attempt = 0;
                    if wait_or_stop(backoff(attempt), &mut stop).await {
                        return Ok(());
                    }
                }
                Err(Failure::Imap(error)) => return Err(error.into()),
            }
        }
    }

    /// Watch on one connection until told to stop, or something fails.
    async fn watch(
        &mut self,
        conn: &mut Conn,
        fetching: &Fetching,
        next_uid: &mut Option<(u32, u32)>,
        stop: &mut Stop,
        handled: &mut u64,
    ) -> Result<(), Failure> {
        let path = fetching.folder.clone();
        let status = conn.select(&path).await?;
        let validity = status.uid_validity.unwrap_or_default();
        let start = match status.uid_next {
            Some(uid_next) => uid_next,
            // UIDNEXT is optional in SELECT's answer: then new messages start after the last.
            None => conn
                .search(&[crate::search::Criterion::All], true)
                .await?
                .last()
                .map_or(1, |uid| uid + 1),
        };
        match *next_uid {
            // Pick up where the last connection stopped, unless the UIDs changed meanwhile.
            Some((uid, known)) if known == validity => {
                self.deliver(conn, fetching, uid, next_uid, validity, stop, handled)
                    .await?;
            }
            _ => *next_uid = Some((start, validity)),
        }

        loop {
            if self.max_messages.is_some_and(|max| *handled >= max) || self.stopped(stop) {
                return Ok(());
            }
            // A message announced during the last fetch won't be announced again in IDLE.
            if !conn.take_exists() {
                match conn.idle(self.timeout, stop).await? {
                    Idled::Stopped => return Ok(()),
                    Idled::Timeout => {
                        // Keep the connection alive, and notice when it's gone.
                        conn.noop().await?;
                    }
                    Idled::Exists(_) => {}
                }
            }
            let uid = next_uid.map_or(start, |(uid, _)| uid);
            self.deliver(conn, fetching, uid, next_uid, validity, stop, handled)
                .await?;
        }
    }

    /// Whether `stop` has completed, without waiting for it. Messages can keep coming without
    /// a pause in `IDLE`, so watching asks between them too.
    fn stopped(&mut self, stop: &mut Stop) -> bool {
        if !self.stopped {
            let mut context = Context::from_waker(Waker::noop());
            self.stopped = stop.as_mut().poll(&mut context).is_ready();
        }
        self.stopped
    }

    /// Fetch the messages from `uid` on, and hand them over, until told to stop.
    #[expect(clippy::too_many_arguments, reason = "the state of one watch")]
    async fn deliver(
        &mut self,
        conn: &mut Conn,
        fetching: &Fetching,
        mut uid: u32,
        next_uid: &mut Option<(u32, u32)>,
        validity: u32,
        stop: &mut Stop,
        handled: &mut u64,
    ) -> Result<(), Failure> {
        loop {
            // `UID n:*` always names the last message, even below n.
            let found: Vec<u32> = conn
                .search(&[crate::search::Criterion::Uid(format!("{uid}:*"))], true)
                .await?
                .into_iter()
                .filter(|found| *found >= uid)
                .collect();
            if found.is_empty() {
                return Ok(());
            }
            let mut fetched = conn
                .fetch(
                    Ids {
                        numbers: &found,
                        uid: true,
                    },
                    Items {
                        content: Content::Full,
                        mark_as_read: false,
                        flags: true,
                    },
                )
                .await?;
            fetched.sort_by_key(|message| message.uid);
            for message in fetched {
                // Give the runtime a turn, so that the timers and signals a stop waits on can
                // fire even when every step here finishes at once.
                tokio::task::yield_now().await;
                if self.stopped(stop) {
                    return Ok(());
                }
                uid = uid.max(message.uid + 1);
                *next_uid = Some((uid, validity));
                let message = match Message::from_fetched(fetching, message, 0) {
                    Ok(message) => message,
                    Err(error) => {
                        tracing::warn!(error = %error, "IMAP IDLE skipped a message it couldn't read");
                        continue;
                    }
                };
                (self.callback)(message.clone())
                    .await
                    .map_err(Failure::Callback)?;
                events::dispatch(|| MessageNew { message }).await;
                *handled += 1;
                if self.max_messages.is_some_and(|max| *handled >= max) {
                    return Ok(());
                }
            }
        }
    }
}

/// Why watching stopped.
enum Failure {
    Imap(Error),
    Callback(laravel::Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Imap(error)
    }
}

/// How long to wait before connecting again after a lost connection, doubling up to a
/// minute.
fn backoff(attempt: u32) -> Duration {
    Duration::from_secs((1u64 << attempt.min(6)).min(60))
}

/// Wait, unless `stop` completes first. Whether it did.
async fn wait_or_stop(duration: Duration, stop: &mut Stop) -> bool {
    tokio::select! {
        () = tokio::time::sleep(duration) => false,
        () = stop.as_mut() => true,
    }
}

impl<F, Fut> IntoFuture for Idle<F>
where
    F: FnMut(Message) -> Fut + Send + 'static,
    Fut: Future<Output = laravel::Result<()>> + Send + 'static,
{
    type Output = laravel::Result<()>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pause_before_connecting_again_doubles_up_to_a_minute() {
        let pauses: Vec<u64> = (0..8).map(|attempt| backoff(attempt).as_secs()).collect();
        assert_eq!(pauses, [1, 2, 4, 8, 16, 32, 60, 60]);
    }
}
