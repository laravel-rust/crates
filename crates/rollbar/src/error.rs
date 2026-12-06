/// Something Rollbar was asked for that couldn't be done.
///
/// Reporting an error never fails: an item that can't be delivered is dropped with a warning in
/// the application's log. These are the failures of the things you ask for yourself, such as a
/// [deploy notification](crate::Rollbar::deploy).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// `ROLLBAR_TOKEN` isn't set.
    #[error(
        "Rollbar has no access token. Set `ROLLBAR_TOKEN` to a project access token with the `post_server_item` scope."
    )]
    MissingAccessToken,

    /// A deploy needs the revision that was deployed.
    #[error(
        "Rollbar needs the revision that was deployed. Pass `--revision`, or set `ROLLBAR_CODE_VERSION`."
    )]
    MissingRevision,

    /// The service provider isn't registered.
    #[error("Rollbar isn't set up. Add `RollbarServiceProvider` in `with_providers`.")]
    NotRegistered,

    /// Rollbar couldn't be reached.
    #[error("Rollbar couldn't be reached at {url}: {reason}")]
    Unreachable {
        /// The address that was tried.
        url: String,
        /// What went wrong.
        reason: String,
    },

    /// Rollbar answered with an error.
    #[error("Rollbar answered {status} at {url}{}", message_note(.message))]
    Rejected {
        /// The address that answered.
        url: String,
        /// The HTTP status of the answer.
        status: u16,
        /// What Rollbar said, or the start of the answer's body.
        message: String,
    },
}

fn message_note(message: &str) -> String {
    if message.trim().is_empty() {
        String::new()
    } else {
        format!(": {}", message.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rejection_shows_what_rollbar_said() {
        let with_message = Error::Rejected {
            url: "https://api.rollbar.com/api/1/deploy/".to_owned(),
            status: 401,
            message: " invalid access token ".to_owned(),
        };
        assert_eq!(
            with_message.to_string(),
            "Rollbar answered 401 at https://api.rollbar.com/api/1/deploy/: invalid access token"
        );

        let without_message = Error::Rejected {
            url: "https://api.rollbar.com/api/1/deploy/".to_owned(),
            status: 502,
            message: String::new(),
        };
        assert_eq!(
            without_message.to_string(),
            "Rollbar answered 502 at https://api.rollbar.com/api/1/deploy/"
        );
    }
}
