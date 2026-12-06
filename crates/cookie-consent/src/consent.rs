use laravel::http::Request;
use serde::{Deserialize, Serialize};

use crate::CookieConsentConfig;

/// What a visitor answered when asked about cookies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Consent {
    /// The visitor allowed cookies.
    Agreed,
    /// The visitor declined them.
    Refused,
    /// The visitor hasn't answered yet, or their answer has expired.
    Unanswered,
}

impl Consent {
    /// Whether the visitor allowed cookies. Only then may your application set the cookies
    /// and load the scripts that need consent.
    #[must_use]
    pub const fn is_agreed(self) -> bool {
        matches!(self, Self::Agreed)
    }

    /// Whether the visitor declined cookies.
    #[must_use]
    pub const fn is_refused(self) -> bool {
        matches!(self, Self::Refused)
    }

    /// Whether the visitor has answered either way, which is when the banner stops showing.
    #[must_use]
    pub const fn is_answered(self) -> bool {
        !matches!(self, Self::Unanswered)
    }

    /// The word for this answer in JSON and in events: `agreed`, `refused` or `unanswered`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Agreed => "agreed",
            Self::Refused => "refused",
            Self::Unanswered => "unanswered",
        }
    }

    /// What the consent cookie holds for this answer.
    pub(crate) const fn cookie_value(self) -> Option<&'static str> {
        match self {
            Self::Agreed => Some("1"),
            Self::Refused => Some("0"),
            Self::Unanswered => None,
        }
    }

    /// The answer a cookie's value stands for. Anything unexpected counts as no answer.
    pub(crate) fn from_cookie(value: Option<&str>) -> Self {
        match value {
            Some("1") => Self::Agreed,
            Some("0") => Self::Refused,
            _ => Self::Unanswered,
        }
    }
}

/// What the visitor who made this request answered.
///
/// ```no_run
/// use laravel::prelude::*;
/// use laravel_cookie_consent::consent;
///
/// pub async fn show(request: Request) -> &'static str {
///     if consent(&request).is_agreed() {
///         "with analytics"
///     } else {
///         "without analytics"
///     }
/// }
/// ```
///
/// The answer is [`Consent::Unanswered`] when the service provider isn't registered.
#[must_use]
pub fn consent(request: &Request) -> Consent {
    let config = laravel::config();

    config
        .get::<CookieConsentConfig>()
        .map_or(Consent::Unanswered, |config| config.consent(request))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_and_its_cookie_value_match() {
        for answer in [Consent::Agreed, Consent::Refused] {
            assert_eq!(Consent::from_cookie(answer.cookie_value()), answer);
        }

        assert_eq!(Consent::Unanswered.cookie_value(), None);
        for value in [None, Some(""), Some("yes"), Some("2"), Some("true")] {
            assert_eq!(
                Consent::from_cookie(value),
                Consent::Unanswered,
                "{value:?}"
            );
        }
    }

    #[test]
    fn an_answer_says_what_it_is() {
        assert!(Consent::Agreed.is_agreed() && Consent::Agreed.is_answered());
        assert!(Consent::Refused.is_refused() && Consent::Refused.is_answered());
        assert!(!Consent::Refused.is_agreed());
        assert!(!Consent::Unanswered.is_answered() && !Consent::Unanswered.is_agreed());

        assert_eq!(
            serde_json::to_string(&Consent::Agreed).unwrap(),
            "\"agreed\""
        );
        assert_eq!(Consent::Refused.as_str(), "refused");
        assert_eq!(Consent::Unanswered.as_str(), "unanswered");
    }
}
