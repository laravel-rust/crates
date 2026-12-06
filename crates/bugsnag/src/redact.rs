//! Keeping secrets out of what is sent.

use regex::{Regex, RegexBuilder};
use serde_json::Value;

/// What a redacted value is replaced with. Bugsnag's own notifiers write the same.
pub(crate) const FILTERED: &str = "[FILTERED]";

/// One entry of `redacted_keys` or `discard_classes`: plain text, or a regular expression
/// written between slashes, as in `/token$/i`.
#[derive(Debug, Clone)]
pub(crate) enum Matcher {
    /// Plain text, in lower case.
    Text(String),
    /// A regular expression.
    Pattern(Regex),
}

impl Matcher {
    /// Read one entry. An entry between slashes that isn't a valid regular expression is
    /// taken as plain text.
    pub(crate) fn parse(entry: &str) -> Self {
        let entry = entry.trim();

        if let Some(rest) = entry.strip_prefix('/')
            && let Some(end) = rest.rfind('/')
        {
            let (pattern, flags) = (&rest[..end], &rest[end + 1..]);

            if !pattern.is_empty()
                && flags.chars().all(|flag| flag.is_ascii_alphabetic())
                && let Ok(regex) = RegexBuilder::new(pattern)
                    .case_insensitive(flags.contains('i'))
                    .multi_line(flags.contains('m'))
                    .dot_matches_new_line(flags.contains('s'))
                    .ignore_whitespace(flags.contains('x'))
                    .build()
            {
                return Self::Pattern(regex);
            }
        }

        Self::Text(entry.to_lowercase())
    }

    /// Whether the text contains this entry, whatever its letter case.
    pub(crate) fn found_in(&self, text: &str) -> bool {
        match self {
            Self::Text(needle) => !needle.is_empty() && text.to_lowercase().contains(needle),
            Self::Pattern(regex) => regex.is_match(text),
        }
    }

    /// Whether the text is exactly this entry.
    pub(crate) fn is(&self, text: &str) -> bool {
        match self {
            Self::Text(wanted) => text.to_lowercase() == *wanted,
            Self::Pattern(regex) => regex.is_match(text),
        }
    }
}

/// Replaces the values of keys that hold secrets.
#[derive(Debug, Clone, Default)]
pub(crate) struct Redactor {
    keys: Vec<Matcher>,
}

impl Redactor {
    pub(crate) fn new(keys: &[String]) -> Self {
        Self {
            keys: keys
                .iter()
                .filter(|key| !key.trim().is_empty())
                .map(|key| Matcher::parse(key))
                .collect(),
        }
    }

    /// Whether a key's value must not be sent.
    pub(crate) fn hides(&self, key: &str) -> bool {
        self.keys.iter().any(|matcher| matcher.found_in(key))
    }

    /// Replace the value of every hidden key, however deep it is.
    pub(crate) fn redact(&self, value: &mut Value) {
        match value {
            Value::Object(object) => {
                for (key, value) in object.iter_mut() {
                    if self.hides(key) {
                        *value = Value::from(FILTERED);
                    } else {
                        self.redact(value);
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.redact(item);
                }
            }
            _ => {}
        }
    }

    /// A URL with the values of its hidden query parameters replaced.
    pub(crate) fn redact_url(&self, url: &str) -> String {
        let (before, fragment) = match url.split_once('#') {
            Some((before, fragment)) => (before, Some(fragment)),
            None => (url, None),
        };
        let Some((path, query)) = before.split_once('?') else {
            return url.to_owned();
        };

        let query: Vec<String> = query
            .split('&')
            .map(|pair| match pair.split_once('=') {
                Some((name, _)) if self.hides(&decode(name)) => format!("{name}={FILTERED}"),
                _ => pair.to_owned(),
            })
            .collect();

        let mut redacted = format!("{path}?{}", query.join("&"));
        if let Some(fragment) = fragment {
            redacted.push('#');
            redacted.push_str(fragment);
        }

        redacted
    }
}

/// A query string's names and values, decoded.
pub(crate) fn query_pairs(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));

            (decode(name), decode(value))
        })
        .collect()
}

/// Undo the percent-encoding of a query string's name or value.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;

    while at < bytes.len() {
        match bytes[at] {
            b'+' => decoded.push(b' '),
            b'%' if at + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[at + 1..at + 3])
                    .ok()
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok());

                if let Some(byte) = hex {
                    decoded.push(byte);
                    at += 2;
                } else {
                    decoded.push(b'%');
                }
            }
            byte => decoded.push(byte),
        }
        at += 1;
    }

    String::from_utf8_lossy(&decoded).into_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn redactor(keys: &[&str]) -> Redactor {
        Redactor::new(&keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn plain_entries_match_anywhere_in_a_key_in_any_case() {
        let redactor = redactor(&["password", "token"]);

        assert!(redactor.hides("password"));
        assert!(redactor.hides("Password_Confirmation"));
        assert!(redactor.hides("X-CSRF-TOKEN"));
        assert!(!redactor.hides("email"));
    }

    #[test]
    fn entries_between_slashes_are_regular_expressions() {
        let redactor = redactor(&["/^card_(number|cvc)$/", "/secret/i"]);

        assert!(redactor.hides("card_number"));
        assert!(redactor.hides("card_cvc"));
        assert!(!redactor.hides("card_brand"));
        assert!(redactor.hides("CLIENT_SECRET"));
    }

    #[test]
    fn a_broken_regular_expression_is_taken_as_text() {
        let matcher = Matcher::parse("/(unclosed/");

        assert!(matches!(matcher, Matcher::Text(_)));
        assert!(matcher.found_in("a /(unclosed/ b"));
    }

    #[test]
    fn hidden_values_are_replaced_however_deep() {
        let redactor = redactor(&["password", "authorization"]);
        let mut value = json!({
            "email": "sara@example.com",
            "password": "hunter2",
            "nested": { "Authorization": "Bearer abc", "ok": 1 },
            "list": [{ "old_password": "x" }, "kept"],
        });

        redactor.redact(&mut value);

        assert_eq!(
            value,
            json!({
                "email": "sara@example.com",
                "password": "[FILTERED]",
                "nested": { "Authorization": "[FILTERED]", "ok": 1 },
                "list": [{ "old_password": "[FILTERED]" }, "kept"],
            })
        );
    }

    #[test]
    fn hidden_query_parameters_are_replaced_in_a_url() {
        let redactor = redactor(&["token", "password"]);

        assert_eq!(
            redactor.redact_url("https://example.com/reset?email=a%40b.c&token=abc123&x=1#top"),
            "https://example.com/reset?email=a%40b.c&token=[FILTERED]&x=1#top"
        );
        assert_eq!(
            redactor.redact_url("https://example.com/reset?api%5Ftoken=abc"),
            "https://example.com/reset?api%5Ftoken=[FILTERED]"
        );
        assert_eq!(
            redactor.redact_url("https://example.com/plain"),
            "https://example.com/plain"
        );
    }

    #[test]
    fn a_query_string_is_read_into_names_and_values() {
        assert_eq!(
            query_pairs("name=Sara+Lee&city=K%C3%B8benhavn&flag&bad=%zz"),
            vec![
                ("name".to_owned(), "Sara Lee".to_owned()),
                ("city".to_owned(), "København".to_owned()),
                ("flag".to_owned(), String::new()),
                ("bad".to_owned(), "%zz".to_owned()),
            ]
        );
    }

    #[test]
    fn classes_match_exactly_or_by_regular_expression() {
        assert!(Matcher::parse("app::PaymentError").is("app::PaymentError"));
        assert!(!Matcher::parse("app::PaymentError").is("app::PaymentErrors"));
        assert!(Matcher::parse("/Timeout$/").is("reqwest::Timeout"));
    }
}
