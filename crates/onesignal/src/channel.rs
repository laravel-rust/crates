use laravel::http::client;
use laravel::notification;
use serde_json::Value;

use crate::{Error, OneSignalConfig, OneSignalMessage, Target};

/// The OneSignal notification channel.
///
/// Mark a notification's OneSignal method with `#[via(OneSignal)]`, and implement
/// [`Receives<OneSignal>`](laravel::notification::Receives) on the notifiable to say which
/// [`Target`] its notifications go to.
#[derive(Debug, Clone, Copy)]
pub struct OneSignal;

#[notification::channel(name = "onesignal")]
impl OneSignal {
    async fn send(target: Target, message: OneSignalMessage) -> laravel::Result<()> {
        send(target, message).await?;

        Ok(())
    }

    fn check(message: &OneSignalMessage) -> laravel::Result<()> {
        Ok(message.validate()?)
    }
}

/// What OneSignal answered when it accepted a request.
///
/// Accepting a request isn't the same as delivering a notification. When nobody in the
/// target can be reached, such as a user who never allowed notifications, OneSignal answers
/// without an ID and says why in [`errors`](Self::errors). That is an everyday outcome, so
/// it isn't an error here.
#[derive(Debug, Clone, PartialEq)]
pub struct Receipt {
    id: Option<String>,
    errors: Vec<String>,
    answer: Value,
}

impl Receipt {
    /// The notification's ID, when one was created.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Whether OneSignal created a notification to deliver.
    #[must_use]
    pub fn was_sent(&self) -> bool {
        self.id.is_some()
    }

    /// What OneSignal reported: why nothing was sent, or which of the IDs it didn't know.
    #[must_use]
    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    /// OneSignal's whole answer.
    #[must_use]
    pub fn answer(&self) -> &Value {
        &self.answer
    }

    fn read(body: &str) -> Result<Self, Error> {
        let answer: Value = serde_json::from_str(body).map_err(|_| Error::UnreadableAnswer)?;

        if !answer.is_object() {
            return Err(Error::UnreadableAnswer);
        }

        Ok(Self {
            id: answer["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
            errors: errors_in(&answer),
            answer,
        })
    }
}

/// Send a push notification now, without a notification class.
///
/// ```no_run
/// use laravel_onesignal_channel::{OneSignalMessage, Target, send};
///
/// # async fn example() -> laravel::Result<()> {
/// send(Target::segment("Subscribed Users"), "We're back online.").await?;
///
/// let receipt = send(
///     Target::external_id(42),
///     OneSignalMessage::new().subject("Order shipped").body("It's on its way."),
/// )
/// .await?;
///
/// if !receipt.was_sent() {
///     // The user has no device that takes notifications.
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns an error when the message or the target is invalid, the app ID or the key isn't
/// configured, or OneSignal can't be reached or refuses the request.
pub async fn send(
    target: Target,
    message: impl Into<OneSignalMessage>,
) -> laravel::Result<Receipt> {
    let message = message.into();

    message.validate()?;

    if target.is_empty() {
        return Err(Error::EmptyTarget.into());
    }

    let (endpoint, app_id, api_key, timeout) = {
        let config = laravel::config();
        let onesignal = config
            .get::<OneSignalConfig>()
            .ok_or(Error::ProviderNotRegistered)?;

        onesignal.validate()?;

        (
            onesignal.endpoint(),
            onesignal.app_id.clone().ok_or(Error::MissingAppId)?,
            onesignal.api_key.clone().ok_or(Error::MissingApiKey)?,
            onesignal.timeout,
        )
    };

    let response = client::post(endpoint)
        .timeout(timeout)
        .header("authorization", format!("Key {api_key}"))
        .accept_json()
        .json(message.to_payload(&app_id, &target))
        .await
        .map_err(|error| {
            if error.is_timeout() {
                Error::TimedOut
            } else {
                Error::Unreachable
            }
        })?;

    let body = response.text();

    if !response.successful() {
        return Err(Error::Refused {
            status: response.status().as_u16(),
            reason: reason(&body),
        }
        .into());
    }

    Ok(Receipt::read(&body)?)
}

/// The errors in an answer, each as a line of text. OneSignal lists them as an array of
/// messages, or as an object that groups the IDs it didn't know by kind.
fn errors_in(answer: &Value) -> Vec<String> {
    match &answer["errors"] {
        Value::Array(errors) => errors
            .iter()
            .map(|error| {
                error
                    .as_str()
                    .map_or_else(|| error.to_string(), str::to_owned)
            })
            .collect(),
        Value::Object(errors) => errors
            .iter()
            .map(|(kind, detail)| format!("{kind}: {detail}"))
            .collect(),
        Value::String(error) => vec![error.clone()],
        _ => Vec::new(),
    }
}

/// Why OneSignal refused a request: the errors it listed, or the start of what it said.
fn reason(body: &str) -> String {
    const LIMIT: usize = 300;

    let listed = serde_json::from_str::<Value>(body)
        .map(|answer| errors_in(&answer))
        .unwrap_or_default();
    let text = if listed.is_empty() {
        body.trim().to_owned()
    } else {
        listed.join(" ")
    };

    if text.is_empty() {
        return "The response had no body.".to_owned();
    }

    match text.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_receipt_tells_sent_from_accepted() {
        let sent =
            Receipt::read(r#"{"id":"b6b326a8-40aa-13e5-b91b-bf8bc3fa26f7","external_id":null}"#)
                .unwrap();
        assert!(sent.was_sent());
        assert_eq!(sent.id(), Some("b6b326a8-40aa-13e5-b91b-bf8bc3fa26f7"));
        assert!(sent.errors().is_empty());

        let nobody =
            Receipt::read(r#"{"id":"","errors":["All included players are not subscribed"]}"#)
                .unwrap();
        assert!(!nobody.was_sent());
        assert_eq!(nobody.id(), None);
        assert_eq!(nobody.errors(), ["All included players are not subscribed"]);

        let partly = Receipt::read(
            r#"{"id":"ae3093eb-3bda-41a3-b67d-b0281991a08b","errors":{"invalid_aliases":{"external_id":["7"]}}}"#,
        )
        .unwrap();
        assert!(partly.was_sent());
        assert_eq!(
            partly.errors(),
            [r#"invalid_aliases: {"external_id":["7"]}"#]
        );
        assert_eq!(
            partly.answer()["errors"]["invalid_aliases"]["external_id"],
            json!(["7"])
        );
    }

    #[test]
    fn an_answer_that_isnt_a_json_object_cant_be_read() {
        assert_eq!(
            Receipt::read("<html>Bad gateway</html>"),
            Err(Error::UnreadableAnswer)
        );
        assert_eq!(Receipt::read("[]"), Err(Error::UnreadableAnswer));
        assert_eq!(Receipt::read(""), Err(Error::UnreadableAnswer));
    }

    #[test]
    fn a_reason_is_the_listed_errors_or_the_start_of_the_body() {
        assert_eq!(
            reason(r#"{"errors":["Message Notifications must have English language content"]}"#),
            "Message Notifications must have English language content"
        );
        assert_eq!(
            reason(r#"{"errors":["First problem.","Second problem."]}"#),
            "First problem. Second problem."
        );
        assert_eq!(
            reason(r#"{"errors":"API rate limit exceeded."}"#),
            "API rate limit exceeded."
        );
        assert_eq!(
            reason(" Service temporarily unavailable. \n"),
            "Service temporarily unavailable."
        );
        assert_eq!(reason(""), "The response had no body.");

        let cut = reason(&"é".repeat(400));
        assert_eq!(cut.chars().count(), 303);
        assert!(cut.ends_with("..."));
    }
}
