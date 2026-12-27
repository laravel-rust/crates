use std::fmt;
use std::path::Path;
use std::sync::Arc;

use laravel::event::Event;
use laravel::http::client::Client;
use laravel::notification;
use laravel::stream::{StreamExt as _, TryStreamExt as _, iter};
use serde_json::Value;

use crate::devices::is_device_token;
use crate::token::Signer;
use crate::{ApnConfig, ApnMessage, Devices, Error, PushType};

/// How many devices are sent to at once. The requests share one connection, as HTTP/2 allows.
const CONCURRENCY: usize = 16;

/// The reasons APNs gives when the trouble is one device's token and nothing else, so the
/// notification can still reach the user's other devices.
const DEVICE_REASONS: [&str; 5] = [
    "BadDeviceToken",
    "DeviceTokenNotForTopic",
    "ExpiredToken",
    "TooManyRequests",
    "Unregistered",
];

/// The reasons that mean a token will never work again and should be deleted. APNs sends
/// both with status 410. `BadDeviceToken` and `DeviceTokenNotForTopic` aren't among them:
/// APNs also answers with those when the server, and not the token, is wrong, such as a
/// sandbox token sent to the production server.
const DEAD_TOKEN_REASONS: [&str; 2] = ["ExpiredToken", "Unregistered"];

/// The Apple Push Notification service channel.
///
/// Mark a notification's method with `#[via(Apn)]`, and implement
/// [`Receives<Apn>`](laravel::notification::Receives) on the notifiable to say which
/// [`Devices`] its notifications go to.
#[derive(Debug, Clone, Copy)]
pub struct Apn;

#[notification::channel(name = "apn")]
impl Apn {
    async fn send(devices: Devices, message: ApnMessage) -> laravel::Result<()> {
        notify(devices, message, false).await
    }

    fn check(message: &ApnMessage) -> laravel::Result<()> {
        Ok(message.validate()?)
    }
}

/// The channel for VoIP notifications, which announce an incoming call through PushKit.
///
/// It takes the same [`ApnMessage`] as [`Apn`] and sends it with the `voip` push type. A
/// device has a separate token for VoIP, so the notifiable implements
/// [`Receives<ApnVoip>`](laravel::notification::Receives) to return those.
#[derive(Debug, Clone, Copy)]
pub struct ApnVoip;

#[notification::channel(name = "apn-voip")]
impl ApnVoip {
    async fn send(devices: Devices, message: ApnMessage) -> laravel::Result<()> {
        notify(devices, message.push_type(PushType::Voip), true).await
    }

    fn check(message: &ApnMessage) -> laravel::Result<()> {
        Ok(message.clone().push_type(PushType::Voip).validate()?)
    }
}

/// A notification APNs accepted for a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    /// The device's token.
    pub token: String,
    /// The ID APNs gave the notification, or the one the message set.
    pub apns_id: Option<String>,
}

/// A notification APNs refused for one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// The device's token.
    pub token: String,
    /// The HTTP status of APNs's answer.
    pub status: u16,
    /// APNs's reason, such as `Unregistered` or `BadDeviceToken`.
    pub reason: String,
    /// The ID APNs gave the notification.
    pub apns_id: Option<String>,
    /// When APNs last found the token to be invalid, in milliseconds since 1970. APNs sends
    /// it with `Unregistered` and `ExpiredToken`.
    pub timestamp: Option<i64>,
}

impl Failure {
    /// Whether the token will never work again and should be deleted: APNs answered
    /// `Unregistered` or `ExpiredToken`, which it does when the app was removed from the
    /// device or the token was replaced.
    ///
    /// `BadDeviceToken` doesn't count. APNs gives that reason for a token that was never
    /// valid, and also for a good token sent to the wrong server, sandbox or production.
    #[must_use]
    pub fn is_unregistered(&self) -> bool {
        DEAD_TOKEN_REASONS.contains(&self.reason.as_str())
    }
}

/// What happened to a notification on each device it was sent to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    delivered: Vec<Delivery>,
    failed: Vec<Failure>,
}

impl Report {
    /// The devices APNs accepted the notification for.
    #[must_use]
    pub fn delivered(&self) -> &[Delivery] {
        &self.delivered
    }

    /// The devices APNs refused the notification for.
    #[must_use]
    pub fn failed(&self) -> &[Failure] {
        &self.failed
    }

    /// Whether APNs accepted the notification for every device.
    #[must_use]
    pub fn all_delivered(&self) -> bool {
        self.failed.is_empty()
    }

    /// The tokens that will never work again, for you to delete.
    pub fn unregistered(&self) -> impl Iterator<Item = &str> {
        self.failed
            .iter()
            .filter(|failure| failure.is_unregistered())
            .map(|failure| failure.token.as_str())
    }
}

/// Dispatched by the [`Apn`] and [`ApnVoip`] channels for each device APNs refused a
/// notification for. Listen for it to delete tokens that no longer work:
///
/// ```ignore
/// use laravel::event::{Event, listener};
/// use laravel_apn::DeliveryFailed;
///
/// #[listener]
/// pub async fn forget_dead_tokens(event: Event<DeliveryFailed>) -> laravel::Result<()> {
///     if event.is_unregistered() {
///         // Delete `event.token` from your devices.
///     }
///
///     Ok(())
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Event)]
pub struct DeliveryFailed {
    /// The device's token.
    pub token: String,
    /// APNs's reason, such as `Unregistered` or `BadDeviceToken`.
    pub reason: String,
    /// The HTTP status of APNs's answer.
    pub status: u16,
    /// The ID APNs gave the notification.
    pub apns_id: Option<String>,
    /// When APNs last found the token to be invalid, in milliseconds since 1970.
    pub timestamp: Option<i64>,
    /// Whether the token is a VoIP token, from the [`ApnVoip`] channel.
    pub voip: bool,
}

impl DeliveryFailed {
    /// Whether the token will never work again and should be deleted: APNs answered
    /// `Unregistered` or `ExpiredToken`.
    #[must_use]
    pub fn is_unregistered(&self) -> bool {
        DEAD_TOKEN_REASONS.contains(&self.reason.as_str())
    }
}

/// Send a push notification now, without a notification class.
///
/// ```no_run
/// use laravel_apn::{ApnMessage, send};
///
/// # async fn example() -> laravel::Result<()> {
/// let report = send(
///     ["00fc13adff785122b4ad28809a3420982341241421348097878e577c991de8f0"],
///     ApnMessage::new().title("Account approved").body("Your account was approved!"),
/// )
/// .await?;
///
/// for token in report.unregistered() {
///     // Delete the token: the app is no longer on that device.
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns an error when the message is invalid, APNs isn't configured or can't be reached,
/// or APNs refuses the notification for a reason that isn't about one device, such as a
/// wrong key or topic. A refusal for one device is on the [`Report`] instead.
pub async fn send(
    devices: impl Into<Devices>,
    message: impl Into<ApnMessage>,
) -> laravel::Result<Report> {
    deliver(devices.into(), message.into()).await
}

/// Send through a channel: deliver, then tell the application about each device APNs refused.
async fn notify(devices: Devices, message: ApnMessage, voip: bool) -> laravel::Result<()> {
    let report = deliver(devices, message).await?;

    for failure in report.failed {
        let event = DeliveryFailed {
            token: failure.token,
            reason: failure.reason,
            status: failure.status,
            apns_id: failure.apns_id,
            timestamp: failure.timestamp,
            voip,
        };

        // A listener that fails shouldn't fail a notification that was sent.
        if let Err(error) = event.dispatch().await {
            laravel::report(error);
        }
    }

    Ok(())
}

async fn deliver(devices: Devices, message: ApnMessage) -> laravel::Result<Report> {
    message.validate()?;

    if devices.is_empty() {
        return Ok(Report::default());
    }

    let registered = laravel::config().get::<ApnConfig>().is_some();
    if !registered {
        return Err(Error::ProviderNotRegistered.into());
    }

    let gateway: Arc<Gateway> = laravel::resolve::<Gateway>().await?.into();
    let push = Arc::new(Push {
        topic: message.topic_for(&gateway.bundle_id),
        headers: message.headers(),
        payload: message.to_payload(),
    });

    // Every request owns what it needs, so that the future of a handler that awaits this one
    // stays `Send`.
    let outcomes: Vec<Result<Delivery, Failure>> = iter(devices.tokens().to_vec())
        .map(move |token| {
            let gateway = Arc::clone(&gateway);
            let push = Arc::clone(&push);

            async move { gateway.push(token, &push).await }
        })
        .buffered(CONCURRENCY)
        .try_collect()
        .await?;

    let mut report = Report::default();

    for outcome in outcomes {
        match outcome {
            Ok(delivery) => report.delivered.push(delivery),
            Err(failure) => report.failed.push(failure),
        }
    }

    Ok(report)
}

/// What every request for one notification has in common.
struct Push {
    topic: String,
    headers: Vec<(&'static str, String)>,
    payload: Value,
}

/// The connection to APNs: a client that speaks only HTTP/2, and the key that signs tokens.
/// One is built the first time a notification is sent and kept for the application's life,
/// so requests share a connection and a token.
pub(crate) struct Gateway {
    http: Client,
    signer: Signer,
    url: String,
    bundle_id: String,
}

impl Gateway {
    pub(crate) fn connect(config: &ApnConfig, base_path: &Path) -> Result<Self, Error> {
        config.validate(base_path)?;

        let (signer, bundle_id) = config.credentials(base_path)?;
        // Laravel's HTTP client has HTTP/2 since Laravel Rust 0.7. The method only exists with
        // it, so without it this crate would fail to compile rather than fail to connect.
        let http = Client::new()
            .timeout(config.timeout)
            .configure_transport(|transport| transport.http2_prior_knowledge());

        Ok(Self {
            http,
            signer,
            url: config.url().to_owned(),
            bundle_id,
        })
    }

    /// Send one notification to one device. A refusal that is only about that device is the
    /// inner error. Anything else fails the whole send.
    async fn push(&self, token: String, push: &Push) -> laravel::Result<Result<Delivery, Failure>> {
        if !is_device_token(&token) {
            return Ok(Err(Failure {
                token,
                status: 400,
                reason: "BadDeviceToken".to_owned(),
                apns_id: None,
                timestamp: None,
            }));
        }

        let mut fresh_token = false;

        loop {
            let provider_token = self.signer.token(laravel::now().timestamp().as_second())?;

            let mut request = self
                .http
                .post(format!("{}/3/device/{token}", self.url))
                .header("authorization", format!("bearer {provider_token}"))
                .header("apns-topic", push.topic.clone());

            for (name, value) in &push.headers {
                request = request.header(name, value.clone());
            }

            let response = request.json(push.payload.clone()).await.map_err(|error| {
                if error.is_timeout() {
                    Error::TimedOut
                } else {
                    Error::Unreachable
                }
            })?;

            let apns_id = response.header("apns-id").map(str::to_owned);

            if response.successful() {
                return Ok(Ok(Delivery { token, apns_id }));
            }

            let status = response.status().as_u16();
            let answer: Value = serde_json::from_str(&response.text()).unwrap_or_default();
            let reason = answer["reason"]
                .as_str()
                .unwrap_or("no reason given")
                .to_owned();

            // APNs says the token is too old, which a clock that jumped can cause. A new one
            // is signed and the request is tried once more.
            if reason == "ExpiredProviderToken" && !fresh_token {
                self.signer.forget();
                fresh_token = true;
                continue;
            }

            if DEVICE_REASONS.contains(&reason.as_str()) {
                return Ok(Err(Failure {
                    token,
                    status,
                    reason,
                    apns_id,
                    timestamp: answer["timestamp"].as_i64(),
                }));
            }

            return Err(Error::Refused { status, reason }.into());
        }
    }
}

/// The key and the token are never printed.
impl fmt::Debug for Gateway {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Gateway")
            .field("url", &self.url)
            .field("bundle_id", &self.bundle_id)
            .field("signer", &self.signer)
            .finish_non_exhaustive()
    }
}
