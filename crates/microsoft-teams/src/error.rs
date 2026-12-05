/// A Teams message couldn't be built or routed.
///
/// Webhook URLs are secrets, so no message here includes one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The route was the default webhook, but none is configured.
    #[error(
        "No default Teams webhook is configured. Set `TEAMS_WEBHOOK_URL`, or route to a named webhook or a URL."
    )]
    MissingDefaultWebhook,

    /// The route named a webhook that the configuration doesn't hold.
    #[error("No Teams webhook named `{0}` is configured.")]
    UnknownWebhook(String),

    /// A webhook's URL isn't an `http` or `https` URL.
    #[error("The Teams webhook `{0}` must be an http or https URL.")]
    InvalidWebhook(String),

    /// The route needs the configuration, but the service provider isn't registered.
    #[error(
        "The Teams configuration isn't loaded. Add `TeamsServiceProvider` in `with_providers`, or route to `Webhook::url(..)`."
    )]
    ProviderNotRegistered,

    /// Teams didn't answer: the connection failed.
    #[error("Teams couldn't be reached.")]
    Unreachable,

    /// Teams didn't answer before the request timed out.
    #[error("Teams didn't answer in time.")]
    TimedOut,

    /// Teams answered with an error status. `reason` is the start of what it said.
    #[error("Teams refused the message with HTTP {status}. {reason}")]
    Refused {
        /// The HTTP status of Teams' answer.
        status: u16,
        /// The start of the response body, or a note that there was none.
        reason: String,
    },

    /// The message has no title, text, fact, image, or element.
    #[error("A Teams message needs at least one title, text, fact, image, or element.")]
    EmptyMessage,

    /// A button or an image points somewhere Teams can't open.
    #[error("`{0}` must be an http or https URL.")]
    InvalidUrl(String),

    /// A mention was added, but no title or text contains its `<at>` tag.
    #[error("The mention of `{0}` isn't shown. Add `<at>{0}</at>` to a title or text.")]
    UnusedMention(String),
}
