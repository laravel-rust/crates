//! Delivery: sending items and deploy notifications to Rollbar.

use std::fmt;
use std::str::FromStr;
use std::sync::PoisonError;
use std::sync::atomic::Ordering;

use laravel::context::Context;
use laravel::http::client::{Backoff, Client, Error as ClientError, Response};
use laravel::time::ToSpan;
use serde_json::{Value, json};

use crate::client::Rollbar;
use crate::error::Error;
use crate::item::Item;

/// Rollbar's SDKs keep a payload under 128 KB.
pub(crate) const PAYLOAD_LIMIT: usize = 128 * 1024;

/// How long the first retry waits. Each one after it waits twice as long.
const RETRY_AFTER_MILLISECONDS: i64 = 500;

/// How many frames are kept at each end of a stack that is too large.
const FRAMES_KEPT: usize = 10;

/// The longest text kept in an item that is too large, then the next tries.
const TEXT_LIMITS: [usize; 3] = [1024, 512, 256];

tokio::task_local! {
    /// Set while this crate itself talks to Rollbar.
    static DELIVERING: ();
}

/// Whether the current task is this crate talking to Rollbar. What it logs and requests then
/// isn't part of the application's trail.
pub(crate) fn is_delivering() -> bool {
    DELIVERING.try_with(|()| ()).is_ok()
}

/// How a deploy went, for Rollbar's deploy list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeployStatus {
    /// The deploy has begun.
    Started,
    /// The deploy is done. Rollbar takes this when no status is given.
    Succeeded,
    /// The deploy failed.
    Failed,
    /// The deploy took too long.
    TimedOut,
}

impl DeployStatus {
    /// The status as Rollbar writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
        }
    }
}

impl fmt::Display for DeployStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Text that isn't a deploy status.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("use started, succeeded, failed or timed_out")]
pub struct UnknownDeployStatus;

impl FromStr for DeployStatus {
    type Err = UnknownDeployStatus;

    fn from_str(status: &str) -> Result<Self, Self::Err> {
        match status.trim().to_lowercase().as_str() {
            "started" => Ok(Self::Started),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "timed_out" => Ok(Self::TimedOut),
            _ => Err(UnknownDeployStatus),
        }
    }
}

/// What a deploy notification says, besides the environment.
///
/// ```
/// use laravel_rollbar::{Deploy, DeployStatus};
///
/// let deploy = Deploy::new()
///     .revision("4f9c2e1")
///     .comment("Checkout in one page")
///     .rollbar_username("sara")
///     .status(DeployStatus::Succeeded);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Deploy {
    /// The revision that was deployed, such as a git SHA. Left unset, it is
    /// `ROLLBAR_CODE_VERSION`.
    pub revision: Option<String>,
    /// The environment it was deployed to. Left unset, it is the application's.
    pub environment: Option<String>,
    /// What the deploy is about.
    pub comment: Option<String>,
    /// The Rollbar user who deployed.
    pub rollbar_username: Option<String>,
    /// The user on the machine who deployed. Left unset, it is the user the process runs as.
    pub local_username: Option<String>,
    /// How the deploy went.
    pub status: Option<DeployStatus>,
}

impl Deploy {
    /// A deploy with nothing said about it yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The revision that was deployed.
    #[must_use]
    pub fn revision(mut self, revision: impl Into<String>) -> Self {
        self.revision = Some(revision.into());
        self
    }

    /// The environment it was deployed to.
    #[must_use]
    pub fn environment(mut self, environment: impl Into<String>) -> Self {
        self.environment = Some(environment.into());
        self
    }

    /// What the deploy is about.
    #[must_use]
    pub fn comment(mut self, comment: impl Into<String>) -> Self {
        self.comment = Some(comment.into());
        self
    }

    /// The Rollbar user who deployed.
    #[must_use]
    pub fn rollbar_username(mut self, username: impl Into<String>) -> Self {
        self.rollbar_username = Some(username.into());
        self
    }

    /// The user on the machine who deployed.
    #[must_use]
    pub fn local_username(mut self, username: impl Into<String>) -> Self {
        self.local_username = Some(username.into());
        self
    }

    /// How the deploy went.
    #[must_use]
    pub const fn status(mut self, status: DeployStatus) -> Self {
        self.status = Some(status);
        self
    }
}

impl Rollbar {
    /// Wait until everything reported so far has been sent, or given up on.
    ///
    /// The application does this by itself: items are sent in the background, and the server,
    /// queue workers and commands wait for that when they stop. Outside an application's
    /// context there is nothing to send with, and this returns at once.
    pub async fn flush(&self) {
        crate::client::settle();

        if Context::current().is_some() {
            self.deliver().await;
        }
    }

    /// Send what is waiting. One delivery runs at a time, and a second one waits for the first
    /// and then sends what has arrived since.
    pub(crate) async fn deliver(&self) {
        if self.recorder().is_some() {
            self.0.scheduled.store(false, Ordering::SeqCst);
            return;
        }

        DELIVERING
            .scope((), async {
                let _one_at_a_time = self.0.delivering.lock().await;
                // Anything reported from here on asks for a delivery of its own.
                self.0.scheduled.store(false, Ordering::SeqCst);

                while let Some(item) = self.next_item() {
                    if let Err(error) = self.send_item(&item).await {
                        if matches!(error, Error::Rejected { status: 429, .. }) {
                            // Rollbar drops what it is sent while the project is over its rate
                            // limit, so what waits is dropped here instead of being sent.
                            let waiting = self.take_all();
                            tracing::warn!(
                                target: "laravel_rollbar",
                                dropped = waiting + 1,
                                "Rollbar is over its rate limit for this project, so items were dropped"
                            );
                            continue;
                        }

                        tracing::warn!(
                            target: "laravel_rollbar",
                            uuid = %item.uuid,
                            "An item couldn't be reported to Rollbar: {error}"
                        );
                    }
                }

                let dropped = self.0.dropped.swap(0, Ordering::Relaxed);
                if dropped > 0 {
                    tracing::warn!(
                        target: "laravel_rollbar",
                        dropped,
                        queue_size = self.0.config.queue_size,
                        "Items were dropped because too many were waiting to be sent to Rollbar"
                    );
                }
            })
            .await;
    }

    fn next_item(&self) -> Option<Item> {
        self.0
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
    }

    /// Empty the queue. Returns how many items were in it.
    fn take_all(&self) -> usize {
        let mut queue = self.0.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let count = queue.len();
        queue.clear();

        count
    }

    async fn send_item(&self, item: &Item) -> Result<(), Error> {
        let Some(payload) = self.item_payload(item) else {
            tracing::warn!(
                target: "laravel_rollbar",
                uuid = %item.uuid,
                "An item wasn't reported to Rollbar because it is larger than Rollbar accepts"
            );
            return Ok(());
        };

        self.post("item/", payload).await.map(|_| ())
    }

    /// The payload Rollbar's item API receives for an item, made small enough to be accepted.
    pub(crate) fn item_payload(&self, item: &Item) -> Option<String> {
        let mut payload = json!({
            "access_token": self.0.config.access_token,
            "data": item.to_json(),
        });

        fit(&mut payload)
    }

    /// Tell Rollbar that a revision of the application was deployed, so that it can show which
    /// deploy an item first appeared after. The `rollbar:deploy` command does this from your
    /// deploy script. Returns the deploy's ID, when Rollbar gives one.
    ///
    /// # Errors
    ///
    /// Fails when there is no access token or no revision, and when Rollbar can't be reached
    /// or refuses the notification.
    ///
    /// ```no_run
    /// use laravel_rollbar::{Deploy, Rollbar};
    ///
    /// # async fn example(rollbar: Rollbar) -> Result<(), laravel_rollbar::Error> {
    /// rollbar
    ///     .deploy(Deploy::new().revision("4f9c2e1").comment("Checkout in one page"))
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn deploy(&self, deploy: Deploy) -> Result<Option<u64>, Error> {
        if let Some(recorder) = self.recorder() {
            recorder.deploy(deploy);
            return Ok(None);
        }
        if self.0.config.access_token.is_none() {
            return Err(Error::MissingAccessToken);
        }

        let payload = self.deploy_payload(&deploy)?;
        let answer = DELIVERING.scope((), self.post("deploy/", payload)).await?;

        Ok(answer["data"]["deploy_id"].as_u64())
    }

    pub(crate) fn deploy_payload(&self, deploy: &Deploy) -> Result<String, Error> {
        let revision = deploy
            .revision
            .clone()
            .or_else(|| self.0.config.code_version.clone())
            .filter(|revision| !revision.trim().is_empty())
            .ok_or(Error::MissingRevision)?;

        let mut payload = json!({
            "access_token": self.0.config.access_token,
            "environment": deploy.environment.as_deref().unwrap_or(self.environment()),
            "revision": revision,
            "local_username": deploy.local_username.clone().unwrap_or_else(local_username),
        });
        if let Some(username) = &deploy.rollbar_username {
            payload["rollbar_username"] = Value::from(username.as_str());
        }
        if let Some(comment) = &deploy.comment {
            payload["comment"] = Value::from(comment.as_str());
        }
        if let Some(status) = deploy.status {
            payload["status"] = Value::from(status.as_str());
        }

        Ok(payload.to_string())
    }

    /// Send one payload to a path of the API, trying again after a failure that may pass, and
    /// return what Rollbar answered.
    async fn post(&self, path: &str, body: String) -> Result<Value, Error> {
        let token = self
            .0
            .config
            .access_token
            .as_deref()
            .ok_or(Error::MissingAccessToken)?;
        let url = format!("{}{path}", self.0.config.endpoint);
        let http = self.0.http.get_or_init(|| {
            Client::new().user_agent(concat!("laravel-rollbar/", env!("CARGO_PKG_VERSION")))
        });
        let timeout = i64::try_from(self.0.config.timeout.as_millis()).unwrap_or(i64::MAX);

        let mut request = http
            .post(&url)
            .body(body, "application/json")
            .header("X-Rollbar-Access-Token", token)
            .timeout(timeout.milliseconds());

        if self.0.config.tries > 1 {
            request = request
                .retry(
                    self.0.config.tries,
                    Backoff::exponential(RETRY_AFTER_MILLISECONDS.milliseconds()),
                )
                .retry_when(|error, _attempt| may_pass(error));
        }

        match request.await {
            Ok(response) if response.successful() => {
                let answer: Value = serde_json::from_str(&response.text()).unwrap_or(Value::Null);

                match answer.get("err").and_then(Value::as_i64) {
                    Some(err) if err != 0 => Err(Error::Rejected {
                        url,
                        status: response.status().as_u16(),
                        message: answer["message"].as_str().unwrap_or_default().to_owned(),
                    }),
                    _ => Ok(answer),
                }
            }
            Ok(response) => Err(rejected(url, &response)),
            Err(ClientError::Status(response)) => Err(rejected(url, &response)),
            Err(error) => Err(Error::Unreachable {
                url,
                reason: error.to_string(),
            }),
        }
    }
}

/// Whether trying again might work: Rollbar didn't answer, or failed. An answer that says the
/// project is over its rate limit isn't tried again: Rollbar drops what arrives meanwhile.
fn may_pass(error: &ClientError) -> bool {
    match error {
        ClientError::Connection(_) => true,
        ClientError::Status(response) => {
            let status = response.status().as_u16();

            status == 408 || status >= 500
        }
        _ => false,
    }
}

fn rejected(url: String, response: &Response) -> Error {
    let body = response.text();
    // Rollbar's errors say what is wrong in `message`.
    let message = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|answer| answer["message"].as_str().map(str::to_owned))
        .unwrap_or_else(|| crate::item::clip(body.trim(), 200));

    Error::Rejected {
        url,
        status: response.status().as_u16(),
        message,
    }
}

/// Who is running the deploy, when nobody said: the user the process runs as.
fn local_username() -> String {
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

/// Make a payload small enough for Rollbar, the way its SDKs do: drop the middle of long
/// stacks, then the oldest telemetry, then cut long texts, then keep only the essentials.
/// Returns the payload as text, or `None` when even that is too large.
pub(crate) fn fit(payload: &mut Value) -> Option<String> {
    let text = payload.to_string();
    if text.len() <= PAYLOAD_LIMIT {
        return Some(text);
    }

    let steps: [&dyn Fn(&mut Value); 6] = [
        &|data| for_each_trace(data, |trace| keep_ends(&mut trace["frames"], FRAMES_KEPT)),
        &keep_newest_telemetry,
        &|data| clip_texts(data, TEXT_LIMITS[0]),
        &|data| clip_texts(data, TEXT_LIMITS[1]),
        &|data| clip_texts(data, TEXT_LIMITS[2]),
        &minimal,
    ];

    for step in steps {
        step(&mut payload["data"]);

        let text = payload.to_string();
        if text.len() <= PAYLOAD_LIMIT {
            return Some(text);
        }
    }

    None
}

fn for_each_trace(data: &mut Value, mut change: impl FnMut(&mut Value)) {
    let body = &mut data["body"];

    if let Some(trace) = body.get_mut("trace") {
        change(trace);
    }
    if let Some(Value::Array(chain)) = body.get_mut("trace_chain") {
        for trace in chain {
            change(trace);
        }
    }
}

/// Keep `keep` frames at each end of a stack, as Rollbar's SDKs do.
fn keep_ends(frames: &mut Value, keep: usize) {
    if let Value::Array(frames) = frames
        && frames.len() > keep * 2
    {
        frames.drain(keep..frames.len() - keep);
    }
}

/// Keep the newer half of the telemetry, or none of it once there is little left.
fn keep_newest_telemetry(data: &mut Value) {
    let body = &mut data["body"];

    if let Some(Value::Array(events)) = body.get_mut("telemetry") {
        let keep = events.len() / 2;
        events.drain(..events.len() - keep);
    }
    if let Some(object) = body.as_object_mut()
        && object
            .get("telemetry")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
    {
        object.remove("telemetry");
    }
}

/// Cut every text in the item to `limit` bytes.
fn clip_texts(value: &mut Value, limit: usize) {
    match value {
        Value::String(text) if text.len() > limit => {
            *text = crate::item::clip(text, limit);
        }
        Value::Array(items) => {
            for item in items {
                clip_texts(item, limit);
            }
        }
        Value::Object(object) => {
            for (_, item) in object.iter_mut() {
                clip_texts(item, limit);
            }
        }
        _ => {}
    }
}

/// Keep only what Rollbar needs to show the item: the error or message, one frame at each end
/// of each stack, and no telemetry, custom data or request.
fn minimal(data: &mut Value) {
    for_each_trace(data, |trace| {
        keep_ends(&mut trace["frames"], 1);
        if let Some(exception) = trace.get_mut("exception").and_then(Value::as_object_mut) {
            exception.remove("description");
        }
    });

    if let Some(body) = data["body"].as_object_mut() {
        body.remove("telemetry");
        if let Some(Value::Object(message)) = body.get_mut("message") {
            message.retain(|key, _| key == "body");
        }
    }
    if let Some(object) = data.as_object_mut() {
        object.remove("custom");
        object.remove("request");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(data: Value) -> Value {
        json!({ "access_token": "abc", "data": data })
    }

    #[test]
    fn a_small_payload_is_sent_as_it_is() {
        let mut small = payload(json!({ "body": { "message": { "body": "hello" } } }));

        let text = fit(&mut small).unwrap();
        assert!(text.contains("hello"));
    }

    #[test]
    fn a_long_stack_loses_its_middle_first() {
        let frames: Vec<Value> = (0..2_000)
            .map(|index| json!({ "filename": format!("src/frame_{index}.rs"), "lineno": index, "method": "x".repeat(40) }))
            .collect();
        let mut large = payload(json!({
            "body": { "trace": { "frames": frames, "exception": { "class": "E", "message": "m" } } },
        }));

        let text = fit(&mut large).unwrap();
        let fitted: Value = serde_json::from_str(&text).unwrap();
        let frames = fitted["data"]["body"]["trace"]["frames"]
            .as_array()
            .unwrap();

        assert_eq!(frames.len(), FRAMES_KEPT * 2);
        assert_eq!(frames[0]["filename"], "src/frame_0.rs");
        assert_eq!(frames[FRAMES_KEPT * 2 - 1]["filename"], "src/frame_1999.rs");
    }

    #[test]
    fn long_texts_are_cut_and_the_item_is_kept() {
        let mut large = payload(json!({
            "body": { "message": { "body": "hello", "rows": "x".repeat(200_000) } },
            "custom": { "import": "y".repeat(100_000) },
        }));

        let text = fit(&mut large).unwrap();
        assert!(text.len() <= PAYLOAD_LIMIT);
        let fitted: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(fitted["data"]["body"]["message"]["body"], "hello");
        assert_eq!(
            fitted["data"]["body"]["message"]["rows"]
                .as_str()
                .unwrap()
                .len(),
            1024
        );
    }

    #[test]
    fn telemetry_goes_before_texts_are_cut() {
        let events: Vec<Value> = (0..100)
            .map(|index| json!({ "type": "log", "body": { "message": format!("{index}{}", "z".repeat(1_300)) } }))
            .collect();
        let mut large = payload(json!({
            "body": { "message": { "body": "m".repeat(2_000) }, "telemetry": events },
        }));

        let text = fit(&mut large).unwrap();
        let fitted: Value = serde_json::from_str(&text).unwrap();
        let kept = fitted["data"]["body"]["telemetry"].as_array().unwrap();

        // The newest ones stay, and the message is whole.
        assert!(kept.len() < 100);
        assert!(
            kept.last().unwrap()["body"]["message"]
                .as_str()
                .unwrap()
                .starts_with("99")
        );
        assert_eq!(
            fitted["data"]["body"]["message"]["body"]
                .as_str()
                .unwrap()
                .len(),
            2_000
        );
    }

    #[test]
    fn a_status_is_read_as_rollbar_writes_it() {
        assert_eq!("started".parse(), Ok(DeployStatus::Started));
        assert_eq!("Succeeded".parse(), Ok(DeployStatus::Succeeded));
        assert_eq!("failed".parse(), Ok(DeployStatus::Failed));
        assert_eq!("timed_out".parse(), Ok(DeployStatus::TimedOut));
        assert_eq!("done".parse::<DeployStatus>(), Err(UnknownDeployStatus));
        assert_eq!(DeployStatus::TimedOut.to_string(), "timed_out");
    }
}
