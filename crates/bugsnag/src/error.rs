/// Something Bugsnag was asked for that couldn't be done.
///
/// Reporting an error never fails: an event that can't be delivered is dropped with a warning
/// in the application's log. These are the failures of the things you ask for yourself, such
/// as a [build notification](crate::Bugsnag::build).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// `BUGSNAG_API_KEY` isn't set.
    #[error("Bugsnag has no API key. Set `BUGSNAG_API_KEY` to your project's notifier API key.")]
    MissingApiKey,

    /// A build notification needs the application's version.
    #[error(
        "Bugsnag ties a build to a version of the application, and none is set. Set `BUGSNAG_APP_VERSION`."
    )]
    MissingAppVersion,

    /// The service provider isn't registered.
    #[error("Bugsnag isn't set up. Add `BugsnagServiceProvider` in `with_providers`.")]
    NotRegistered,

    /// The release stage isn't one of `notify_release_stages`.
    #[error(
        "The release stage `{stage}` doesn't report to Bugsnag. Add it to `BUGSNAG_NOTIFY_RELEASE_STAGES`, or leave that variable unset."
    )]
    StageDoesNotNotify {
        /// The release stage the application runs in.
        stage: String,
    },

    /// Bugsnag couldn't be reached.
    #[error("Bugsnag couldn't be reached at {url}: {reason}")]
    Unreachable {
        /// The address that was tried.
        url: String,
        /// What went wrong.
        reason: String,
    },

    /// Bugsnag answered with a status that isn't a success.
    #[error("Bugsnag answered {status} at {url}{}", body_note(.body))]
    Rejected {
        /// The address that answered.
        url: String,
        /// The HTTP status of the answer.
        status: u16,
        /// The start of the answer's body.
        body: String,
    },
}

fn body_note(body: &str) -> String {
    if body.trim().is_empty() {
        String::new()
    } else {
        format!(": {}", body.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rejection_shows_what_bugsnag_said() {
        let with_body = Error::Rejected {
            url: "https://build.bugsnag.com".to_owned(),
            status: 400,
            body: " {\"errors\":[\"missing appVersion\"]} ".to_owned(),
        };
        assert_eq!(
            with_body.to_string(),
            "Bugsnag answered 400 at https://build.bugsnag.com: {\"errors\":[\"missing appVersion\"]}"
        );

        let without_body = Error::Rejected {
            url: "https://build.bugsnag.com".to_owned(),
            status: 401,
            body: String::new(),
        };
        assert_eq!(
            without_body.to_string(),
            "Bugsnag answered 401 at https://build.bugsnag.com"
        );
    }
}
