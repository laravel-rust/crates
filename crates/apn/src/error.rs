/// A push notification couldn't be built or sent.
///
/// No message here includes the private key or the token signed with it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// A setting APNs needs isn't there. The field names the environment variable.
    #[error("APNs isn't configured: set `{0}`.")]
    MissingCredential(&'static str),

    /// The service provider isn't registered, so there is no configuration to send with.
    #[error("The APNs configuration isn't loaded. Add `ApnServiceProvider` in `with_providers`.")]
    ProviderNotRegistered,

    /// `APN_PRIVATE_KEY` names a file that can't be read.
    #[error("The APNs key file `{0}` can't be read.")]
    UnreadableKey(String),

    /// The private key isn't the kind Apple issues: a PKCS#8 file holding a P-256 key.
    #[error(
        "The APNs private key can't be used. It must be the `.p8` file from your Apple Developer account, unchanged: a PKCS#8 key that starts with `-----BEGIN PRIVATE KEY-----`."
    )]
    InvalidKey,

    /// `APN_URL` isn't an `http` or `https` URL.
    #[error("The APNs URL `{0}` must be an http or https URL.")]
    InvalidUrl(String),

    /// APNs didn't answer: the connection failed.
    #[error("APNs couldn't be reached.")]
    Unreachable,

    /// APNs didn't answer before the request timed out.
    #[error("APNs didn't answer in time.")]
    TimedOut,

    /// APNs refused the notification for a reason that isn't about one device, such as a
    /// wrong key or topic. `reason` is APNs's own word for it.
    #[error("APNs refused the notification with HTTP {status}: {reason}.")]
    Refused {
        /// The HTTP status of APNs's answer.
        status: u16,
        /// The reason APNs gave, such as `InvalidProviderToken` or `TopicDisallowed`.
        reason: String,
    },

    /// The message has nothing in it: no alert, badge, sound, flag or data.
    #[error(
        "An APNs message needs something to deliver: a title or body, a badge, a sound, or data."
    )]
    EmptyMessage,

    /// The message is bigger than APNs accepts.
    #[error("The APNs payload is {bytes} bytes, and APNs accepts at most {limit}.")]
    PayloadTooLarge {
        /// The size of the payload as JSON.
        bytes: usize,
        /// The limit for the message's push type.
        limit: usize,
    },

    /// The collapse ID is longer than the 64 bytes APNs allows.
    #[error("The APNs collapse ID is {0} bytes long, and APNs allows 64.")]
    CollapseIdTooLong(usize),
}
