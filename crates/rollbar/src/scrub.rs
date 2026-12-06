//! Keeping secrets out of what is sent.

use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

/// What a scrubbed value is replaced with, as the PHP SDK writes it.
pub(crate) const SCRUBBED: &str = "********";

/// A query parameter inside a text: after the start of the text, a `?` or a `&`.
static PARAMETER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(^|[?&])([^=&#?\s]+)=([^&#\s]*)").expect("the pattern is valid"));

/// One entry of `scrub_fields`: a field name, or a regular expression written between slashes,
/// as in `/^card_/i`.
#[derive(Debug, Clone)]
pub(crate) enum Matcher {
    /// A whole field name, in lower case.
    Name(String),
    /// A regular expression.
    Pattern(Regex),
}

impl Matcher {
    /// Read one entry. An entry between slashes that isn't a valid regular expression is taken
    /// as a name.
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

        Self::Name(entry.to_lowercase())
    }

    /// Whether a field name is this entry, in any letter case, or matches its pattern.
    pub(crate) fn matches(&self, name: &str) -> bool {
        match self {
            Self::Name(wanted) => !wanted.is_empty() && name.to_lowercase() == *wanted,
            Self::Pattern(regex) => regex.is_match(name),
        }
    }
}

/// Replaces the values of fields that hold secrets.
#[derive(Debug, Clone, Default)]
pub(crate) struct Scrubber {
    fields: Vec<Matcher>,
    safelist: Vec<String>,
}

impl Scrubber {
    pub(crate) fn new(fields: &[String], safelist: &[String]) -> Self {
        Self {
            fields: fields
                .iter()
                .filter(|field| !field.trim().is_empty())
                .map(|field| Matcher::parse(field))
                .collect(),
            safelist: safelist.iter().map(|path| path.trim().to_owned()).collect(),
        }
    }

    /// Whether a field's value must not be sent.
    pub(crate) fn hides(&self, name: &str) -> bool {
        self.fields.iter().any(|field| field.matches(name))
    }

    /// Whether the field at this path is one that is never scrubbed.
    fn spares(&self, path: &str) -> bool {
        self.safelist.iter().any(|safe| safe == path)
    }

    /// Scrub every field of an object, however deep, found at `path` in the item.
    pub(crate) fn scrub_map(&self, map: &mut Map<String, Value>, path: &str) {
        for (key, value) in map.iter_mut() {
            let here = join(path, key);

            if self.spares(&here) {
                continue;
            }
            if self.hides(key) {
                *value = Value::from(SCRUBBED);
            } else {
                self.scrub_value(value, &here);
            }
        }
    }

    /// Scrub a value found at `path` in the item.
    pub(crate) fn scrub_value(&self, value: &mut Value, path: &str) {
        match value {
            Value::Object(map) => self.scrub_map(map, path),
            Value::Array(items) => {
                for (index, item) in items.iter_mut().enumerate() {
                    self.scrub_value(item, &join(path, &index.to_string()));
                }
            }
            Value::String(text) => {
                if let Some(scrubbed) = self.scrub_text(text) {
                    *text = scrubbed;
                }
            }
            _ => {}
        }
    }

    /// A text with the values of its secret query parameters replaced, as in a URL, a referer
    /// or a query string. `None` when nothing in it needed scrubbing.
    pub(crate) fn scrub_text(&self, text: &str) -> Option<String> {
        if !text.contains('=') || self.fields.is_empty() {
            return None;
        }

        let mut changed = false;
        let scrubbed = PARAMETER.replace_all(text, |found: &regex::Captures<'_>| {
            let (lead, name, value) = (&found[1], &found[2], &found[3]);

            if self.hides(&decode(name)) && value != SCRUBBED {
                changed = true;
                format!("{lead}{name}={SCRUBBED}")
            } else {
                found[0].to_owned()
            }
        });

        changed.then(|| scrubbed.into_owned())
    }

    /// Scrub a text in place.
    pub(crate) fn scrub_string(&self, text: &mut String) {
        if let Some(scrubbed) = self.scrub_text(text) {
            *text = scrubbed;
        }
    }
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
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

    fn scrubber(fields: &[&str], safelist: &[&str]) -> Scrubber {
        let owned = |list: &[&str]| {
            list.iter()
                .map(|entry| (*entry).to_owned())
                .collect::<Vec<_>>()
        };

        Scrubber::new(&owned(fields), &owned(safelist))
    }

    #[test]
    fn a_name_matches_a_whole_field_in_any_letter_case() {
        let scrubber = scrubber(&["password", "authorization"], &[]);

        assert!(scrubber.hides("password"));
        assert!(scrubber.hides("PASSWORD"));
        assert!(scrubber.hides("Authorization"));
        assert!(!scrubber.hides("password_hint"));
        assert!(!scrubber.hides("email"));
    }

    #[test]
    fn entries_between_slashes_are_regular_expressions() {
        let scrubber = scrubber(&["/^card_(number|cvc)$/", "/token/i"], &[]);

        assert!(scrubber.hides("card_number"));
        assert!(scrubber.hides("card_cvc"));
        assert!(!scrubber.hides("card_brand"));
        assert!(scrubber.hides("X-CSRF-TOKEN"));
        assert!(scrubber.hides("api_token"));
    }

    #[test]
    fn a_broken_regular_expression_is_taken_as_a_name() {
        let matcher = Matcher::parse("/(unclosed/");

        assert!(matches!(matcher, Matcher::Name(_)));
        assert!(matcher.matches("/(unclosed/"));
    }

    #[test]
    fn values_are_replaced_however_deep() {
        let scrubber = scrubber(&["password", "authorization"], &[]);
        let mut value = json!({
            "email": "sara@example.com",
            "password": "hunter2",
            "nested": { "Authorization": "Bearer abc", "ok": 1 },
            "list": [{ "password": "x" }, "kept"],
        });
        let Value::Object(map) = &mut value else {
            unreachable!()
        };

        scrubber.scrub_map(map, "custom");

        assert_eq!(
            value,
            json!({
                "email": "sara@example.com",
                "password": "********",
                "nested": { "Authorization": "********", "ok": 1 },
                "list": [{ "password": "********" }, "kept"],
            })
        );
    }

    #[test]
    fn a_safelisted_path_is_left_alone() {
        let scrubber = scrubber(&["password"], &["custom.policy.password"]);
        let mut map = Map::new();
        map.insert(
            "policy".to_owned(),
            json!({ "password": "at least 12 characters" }),
        );
        map.insert("password".to_owned(), json!("hunter2"));

        scrubber.scrub_map(&mut map, "custom");

        assert_eq!(map["policy"]["password"], "at least 12 characters");
        assert_eq!(map["password"], "********");
    }

    #[test]
    fn secret_query_parameters_are_replaced_in_any_text() {
        let scrubber = scrubber(&["token", "password", "api_key"], &[]);

        assert_eq!(
            scrubber
                .scrub_text("https://example.com/reset?email=a%40b.c&token=abc123&x=1#top")
                .as_deref(),
            Some("https://example.com/reset?email=a%40b.c&token=********&x=1#top")
        );
        assert_eq!(
            scrubber
                .scrub_text("https://example.com/reset?api%5Fkey=abc")
                .as_deref(),
            Some("https://example.com/reset?api%5Fkey=********")
        );
        assert_eq!(
            scrubber
                .scrub_text("password=hunter2&remember=1")
                .as_deref(),
            Some("password=********&remember=1")
        );
        assert_eq!(
            scrubber
                .scrub_text("GET https://rates.example.com/latest?token=t0k failed: timed out")
                .as_deref(),
            Some("GET https://rates.example.com/latest?token=******** failed: timed out")
        );
        assert_eq!(scrubber.scrub_text("https://example.com/plain"), None);
        assert_eq!(scrubber.scrub_text("the total is a=b"), None);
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
}
