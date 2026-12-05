/// A push notification couldn't be built or sent.
///
/// The API key is sent in a header, so no message here includes it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// No app ID is configured.
    #[error("No OneSignal app is configured. Set `ONESIGNAL_APP_ID`.")]
    MissingAppId,

    /// No API key is configured.
    #[error("No OneSignal API key is configured. Set `ONESIGNAL_REST_API_KEY`.")]
    MissingApiKey,

    /// The service provider isn't registered, so there is no configuration to send with.
    #[error(
        "The OneSignal configuration isn't loaded. Add `OneSignalServiceProvider` in `with_providers`."
    )]
    ProviderNotRegistered,

    /// `ONESIGNAL_REST_API_URL` isn't an `http` or `https` URL.
    #[error("The OneSignal API URL `{0}` must be an http or https URL.")]
    InvalidApiUrl(String),

    /// OneSignal didn't answer: the connection failed.
    #[error("OneSignal couldn't be reached.")]
    Unreachable,

    /// OneSignal didn't answer before the request timed out.
    #[error("OneSignal didn't answer in time.")]
    TimedOut,

    /// OneSignal answered with an error status. `reason` is what it said.
    #[error("OneSignal refused the notification with HTTP {status}. {reason}")]
    Refused {
        /// The HTTP status of OneSignal's answer.
        status: u16,
        /// The errors OneSignal listed, or the start of the response body.
        reason: String,
    },

    /// OneSignal answered with something that isn't the JSON it documents.
    #[error("OneSignal's answer couldn't be read.")]
    UnreadableAnswer,

    /// The message has no body, and isn't a template or a silent notification either.
    #[error(
        "A OneSignal message needs a body. Call `body(..)`, or use `template(..)` or `silent()`."
    )]
    EmptyMessage,

    /// The message has text, but none of it in English, which OneSignal requires.
    #[error(
        "OneSignal needs every message to have English text. Call `body(..)` as well as `body_in(..)`."
    )]
    MissingEnglish,

    /// The route holds no IDs, segments or filters, so nobody would be notified.
    #[error("The OneSignal route is empty: it names nobody to notify.")]
    EmptyTarget,

    /// A button has no text, or a web button has no text or no URL.
    #[error("The button `{0}` isn't complete. A button needs text, and a web button a URL too.")]
    IncompleteButton(String),

    /// A link points somewhere a browser can't open.
    #[error("`{0}` must be an http or https URL.")]
    InvalidUrl(String),
}
