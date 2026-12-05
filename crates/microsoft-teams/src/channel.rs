use laravel::http::client;
use laravel::notification;

use crate::{Error, TeamsConfig, TeamsMessage, Webhook};

/// The Microsoft Teams notification channel.
///
/// Mark a notification's Teams method with `#[via(Teams)]`, and implement
/// [`Receives<Teams>`](laravel::notification::Receives) on the notifiable to say which
/// [`Webhook`] it posts to.
#[derive(Debug, Clone, Copy)]
pub struct Teams;

#[notification::channel(name = "microsoft-teams")]
impl Teams {
    async fn send(webhook: Webhook, message: TeamsMessage) -> laravel::Result<()> {
        send(webhook, message).await
    }

    fn check(message: &TeamsMessage) -> laravel::Result<()> {
        Ok(message.validate()?)
    }
}

/// Post a message to a webhook now, without a notification.
///
/// ```no_run
/// use laravel_microsoft_teams::{TeamsMessage, Webhook, send};
///
/// # async fn example() -> laravel::Result<()> {
/// send(Webhook::Default, "The nightly import finished.").await?;
///
/// send("ops", TeamsMessage::new().title("Disk almost full").fact("Host", "db-1")).await?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns an error when the message is invalid, the webhook isn't configured, or Teams
/// can't be reached or refuses the message. No error includes the webhook's URL.
pub async fn send(
    webhook: impl Into<Webhook>,
    message: impl Into<TeamsMessage>,
) -> laravel::Result<()> {
    let webhook = webhook.into();
    let message = message.into();

    message.validate()?;

    let (url, timeout) = {
        let config = laravel::config();
        let teams = config.get::<TeamsConfig>();

        (
            resolve(teams, &webhook)?,
            teams.map_or_else(|| TeamsConfig::default().timeout, |teams| teams.timeout),
        )
    };

    // A webhook's URL is its secret, and the HTTP client's errors name the URL they called.
    // So none of them leaves this function: each becomes an error that says what happened
    // without saying where.
    let response = client::post(url)
        .timeout(timeout)
        .json(message.to_payload())
        .await
        .map_err(|error| {
            if error.is_timeout() {
                Error::TimedOut
            } else {
                Error::Unreachable
            }
        })?;

    if response.successful() {
        return Ok(());
    }

    Err(Error::Refused {
        status: response.status().as_u16(),
        reason: reason(&response.text()),
    }
    .into())
}

/// The start of an error response's body, short enough for a log line.
fn reason(body: &str) -> String {
    const LIMIT: usize = 300;

    let body = body.trim();

    if body.is_empty() {
        return "The response had no body.".to_owned();
    }

    match body.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}...", &body[..end]),
        None => body.to_owned(),
    }
}

/// The URL a route posts to. Only a literal URL resolves without the configuration.
fn resolve(config: Option<&TeamsConfig>, webhook: &Webhook) -> Result<String, Error> {
    match (config, webhook) {
        (Some(config), _) => config.resolve(webhook),
        (None, Webhook::Url(_)) => TeamsConfig::default().resolve(webhook),
        (None, Webhook::Default | Webhook::Named(_)) => Err(Error::ProviderNotRegistered),
    }
}

#[cfg(test)]
mod tests {
    use super::reason;

    #[test]
    fn a_reason_is_trimmed_and_cut_to_a_log_line() {
        assert_eq!(reason("  \n "), "The response had no body.");
        assert_eq!(reason(" Bad payload \n"), "Bad payload");

        let long = "é".repeat(400);
        let cut = reason(&long);

        assert_eq!(cut.chars().count(), 303);
        assert!(cut.ends_with("..."));
    }
}
