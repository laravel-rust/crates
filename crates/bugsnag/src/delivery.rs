//! Delivery: sending events, session counts and build notifications to Bugsnag.

use std::collections::BTreeMap;
use std::sync::PoisonError;
use std::sync::atomic::Ordering;

use laravel::context::Context;
use laravel::http::client::{Backoff, Client, Error as ClientError, Response};
use laravel::time::ToSpan;
use serde_json::{Value, json};

use crate::client::{Bugsnag, BuildInfo, process_type};
use crate::error::Error;
use crate::event::Event;
use crate::{pending, time};

/// Bugsnag refuses payloads larger than a megabyte. This leaves a little room.
const PAYLOAD_LIMIT: usize = 1_000_000;

/// The most events sent in one payload.
const BATCH: usize = 25;

/// The version of the event payload this crate writes.
const EVENT_PAYLOAD_VERSION: &str = "5";

/// The version of the session payload this crate writes.
const SESSION_PAYLOAD_VERSION: &str = "1.0";

/// How long the first retry waits. Each one after it waits twice as long.
const RETRY_AFTER_MILLISECONDS: i64 = 500;

tokio::task_local! {
    /// Set while this crate itself talks to Bugsnag.
    static DELIVERING: ();
}

/// Whether the current task is this crate talking to Bugsnag. What it logs and requests then
/// isn't part of the application's trail.
pub(crate) fn is_delivering() -> bool {
    DELIVERING.try_with(|()| ()).is_ok()
}

/// Who is sending: this crate.
fn notifier() -> Value {
    json!({
        "name": "Laravel Rust Bugsnag",
        "version": env!("CARGO_PKG_VERSION"),
        "url": "https://github.com/laravel-rust/crates",
    })
}

impl Bugsnag {
    /// Wait until everything reported so far has been sent, or given up on, session counts
    /// included.
    ///
    /// The application does this by itself: events are sent in the background, and the server,
    /// queue workers and commands wait for that when they stop. Outside an application's
    /// context there is nothing to send with, and this returns at once.
    pub async fn flush(&self) {
        pending::settle();

        if Context::current().is_some() {
            self.deliver(true).await;
        }
    }

    /// Send what is waiting. One delivery runs at a time, and a second one waits for the
    /// first and then sends what has arrived since.
    pub(crate) async fn deliver(&self, sessions_too: bool) {
        if self.recorder().is_some() {
            self.0.scheduled.store(false, Ordering::SeqCst);
            return;
        }

        DELIVERING
            .scope((), async {
                let _one_at_a_time = self.0.delivering.lock().await;
                // Anything reported from here on asks for a delivery of its own.
                self.0.scheduled.store(false, Ordering::SeqCst);

                loop {
                    let batch = self.next_batch();
                    if batch.is_empty() {
                        break;
                    }

                    self.send_events(batch).await;
                }

                if sessions_too || self.0.sessions.due() {
                    self.send_sessions().await;
                }

                let dropped = self.0.dropped.swap(0, Ordering::Relaxed);
                if dropped > 0 {
                    tracing::warn!(
                        target: "laravel_bugsnag",
                        dropped,
                        queue_size = self.0.config.queue_size,
                        "Events were dropped because too many were waiting to be sent to Bugsnag"
                    );
                }
            })
            .await;
    }

    fn next_batch(&self) -> Vec<Event> {
        let mut queue = self.0.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let take = queue.len().min(BATCH);

        queue.drain(..take).collect()
    }

    async fn send_events(&self, events: Vec<Event>) {
        let count = events.len();
        let mut payloads = Vec::new();
        self.pack(events, &mut payloads);

        for payload in payloads {
            if let Err(error) = self
                .post(
                    &self.0.config.endpoint,
                    Some(EVENT_PAYLOAD_VERSION),
                    payload,
                )
                .await
            {
                tracing::warn!(
                    target: "laravel_bugsnag",
                    events = count,
                    "Errors couldn't be reported to Bugsnag: {error}"
                );
            }
        }
    }

    /// Write events as payloads that Bugsnag accepts: halve a payload that is too large, and
    /// take the bulkiest parts off an event that is too large by itself.
    fn pack(&self, mut events: Vec<Event>, payloads: &mut Vec<String>) {
        if events.is_empty() {
            return;
        }

        let payload = self.event_payload(&events);
        if payload.len() <= PAYLOAD_LIMIT {
            payloads.push(payload);
            return;
        }

        if events.len() > 1 {
            let rest = events.split_off(events.len() / 2);
            self.pack(events, payloads);
            self.pack(rest, payloads);
            return;
        }

        let Some(mut event) = events.pop() else {
            return;
        };
        while event.shrink() {
            let payload = self.event_payload(std::slice::from_ref(&event));

            if payload.len() <= PAYLOAD_LIMIT {
                payloads.push(payload);
                return;
            }
        }

        tracing::warn!(
            target: "laravel_bugsnag",
            error_class = event.error_class(),
            "An error wasn't reported to Bugsnag because it is larger than Bugsnag accepts"
        );
    }

    pub(crate) fn event_payload(&self, events: &[Event]) -> String {
        json!({
            "apiKey": self.0.config.api_key,
            "payloadVersion": EVENT_PAYLOAD_VERSION,
            "notifier": notifier(),
            "events": events,
        })
        .to_string()
    }

    async fn send_sessions(&self) {
        let counts = self.0.sessions.take();
        if counts.is_empty() {
            return;
        }

        let payload = self.session_payload(&counts);
        if let Err(error) = self
            .post(
                &self.0.config.session_endpoint,
                Some(SESSION_PAYLOAD_VERSION),
                payload,
            )
            .await
        {
            // They are tried again with the next ones.
            self.0.sessions.put_back(counts);
            tracing::warn!(target: "laravel_bugsnag", "Sessions couldn't be reported to Bugsnag: {error}");
        }
    }

    pub(crate) fn session_payload(&self, counts: &BTreeMap<String, u64>) -> String {
        let counts: Vec<Value> = counts
            .iter()
            .map(|(minute, sessions)| json!({ "startedAt": minute, "sessionsStarted": sessions }))
            .collect();

        let mut app = json!({ "releaseStage": self.0.release_stage });
        // The server counts requests and a queue worker counts jobs, so the process says
        // what kind of sessions these are.
        let kind = self
            .0
            .config
            .app_type
            .clone()
            .or_else(|| process_type().map(str::to_owned));
        if let Some(kind) = kind {
            app["type"] = Value::from(kind);
        }
        if let Some(version) = &self.0.config.app_version {
            app["version"] = Value::from(version.as_str());
        }

        let mut device = json!({ "osName": std::env::consts::OS });
        if let Some(hostname) = &self.0.hostname {
            device["hostname"] = Value::from(hostname.as_str());
        }

        json!({
            "notifier": notifier(),
            "app": app,
            "device": device,
            "sessionCounts": counts,
        })
        .to_string()
    }

    /// Tell Bugsnag that a version of the application was built, so that it can tie errors to
    /// releases and link stack traces to your source code. The `bugsnag:deploy` command does
    /// this from your deploy script.
    ///
    /// # Errors
    ///
    /// Fails when there is no API key or no `app_version`, when the release stage doesn't
    /// report, and when Bugsnag can't be reached or refuses the notification.
    ///
    /// ```no_run
    /// use laravel_bugsnag::{Bugsnag, BuildInfo};
    ///
    /// # async fn example(bugsnag: Bugsnag) -> Result<(), laravel_bugsnag::Error> {
    /// bugsnag
    ///     .build(
    ///         BuildInfo::new()
    ///             .repository("https://github.com/acme/shop")
    ///             .revision("4f9c2e1"),
    ///     )
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn build(&self, build: BuildInfo) -> Result<(), Error> {
        if let Some(recorder) = self.recorder() {
            recorder.build(build);
            return Ok(());
        }
        if self.0.config.api_key.is_none() {
            return Err(Error::MissingApiKey);
        }
        if !self.stage_notifies() {
            return Err(Error::StageDoesNotNotify {
                stage: self.0.release_stage.clone(),
            });
        }

        let payload = self.build_payload(&build)?;

        DELIVERING
            .scope((), self.post(&self.0.config.build_endpoint, None, payload))
            .await
    }

    pub(crate) fn build_payload(&self, build: &BuildInfo) -> Result<String, Error> {
        let version = self
            .0
            .config
            .app_version
            .as_deref()
            .ok_or(Error::MissingAppVersion)?;

        let mut payload = json!({
            "apiKey": self.0.config.api_key,
            "appVersion": version,
            "releaseStage": self.0.release_stage,
            "builderName": build.builder.clone().unwrap_or_else(builder_name),
        });

        // Bugsnag wants the repository and the revision together, or neither.
        if let (Some(repository), Some(revision)) = (&build.repository, &build.revision) {
            let mut source = json!({ "repository": repository, "revision": revision });
            if let Some(provider) = &build.provider {
                source["provider"] = Value::from(provider.as_str());
            }
            payload["sourceControl"] = source;
        }
        if !build.metadata.is_empty() {
            payload["metadata"] = json!(build.metadata);
        }
        if let Some(assign) = build.auto_assign_release {
            payload["autoAssignRelease"] = Value::from(assign);
        }

        Ok(payload.to_string())
    }

    /// Send one payload, trying again after a failure that may pass. Events and sessions say
    /// which version of their payload they are written in, and builds don't.
    async fn post(&self, url: &str, version: Option<&str>, body: String) -> Result<(), Error> {
        let key = self
            .0
            .config
            .api_key
            .as_deref()
            .ok_or(Error::MissingApiKey)?;
        let http = self.0.http.get_or_init(|| {
            Client::new().user_agent(concat!("laravel-bugsnag/", env!("CARGO_PKG_VERSION")))
        });
        let timeout = i64::try_from(self.0.config.timeout.as_millis()).unwrap_or(i64::MAX);

        let mut request = http
            .post(url)
            .body(body, "application/json")
            .timeout(timeout.milliseconds());

        if let Some(version) = version {
            request = request
                .header("Bugsnag-Api-Key", key)
                .header("Bugsnag-Payload-Version", version)
                .header("Bugsnag-Sent-At", time::iso(time::now()));
        }

        if self.0.config.tries > 1 {
            request = request
                .retry(
                    self.0.config.tries,
                    Backoff::exponential(RETRY_AFTER_MILLISECONDS.milliseconds()),
                )
                .retry_when(|error, _attempt| may_pass(error));
        }

        match request.await {
            Ok(response) if response.successful() => Ok(()),
            Ok(response) => Err(rejected(url, &response)),
            Err(ClientError::Status(response)) => Err(rejected(url, &response)),
            Err(error) => Err(Error::Unreachable {
                url: url.to_owned(),
                reason: error.to_string(),
            }),
        }
    }
}

/// Whether trying again might work: Bugsnag didn't answer, was too busy, or failed.
fn may_pass(error: &ClientError) -> bool {
    match error {
        ClientError::Connection(_) => true,
        ClientError::Status(response) => {
            let status = response.status().as_u16();

            status == 408 || status == 429 || status >= 500
        }
        _ => false,
    }
}

fn rejected(url: &str, response: &Response) -> Error {
    let body = response.text();
    let mut end = body.len().min(200);
    while !body.is_char_boundary(end) {
        end -= 1;
    }

    Error::Rejected {
        url: url.to_owned(),
        status: response.status().as_u16(),
        body: body[..end].to_owned(),
    }
}

/// Who is running the build, when nobody said: the user the process runs as.
fn builder_name() -> String {
    ["USER", "USERNAME", "LOGNAME"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|user| !user.is_empty()))
        .or_else(|| {
            // A deploy script often runs without those variables.
            let output = std::process::Command::new("whoami").output().ok()?;
            let user = String::from_utf8(output.stdout).ok()?.trim().to_owned();

            (output.status.success() && !user.is_empty()).then_some(user)
        })
        .unwrap_or_else(|| "unknown".to_owned())
}
