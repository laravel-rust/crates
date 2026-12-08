//! A component's validation errors, and the errors the update endpoint answers with.

use std::fmt;

use indexmap::IndexMap;
use laravel::validation::InvalidInput;
use serde::{Deserialize, Serialize};

/// A component's validation errors: a list of messages for each field, in the order they were
/// added. Templates get it as `errors`, so `error("email")` shows a field's first message.
///
/// ```
/// use laravel_livewire::ErrorBag;
///
/// let mut errors = ErrorBag::new();
/// errors.add("email", "The email field is required.");
///
/// assert!(errors.has("email"));
/// assert_eq!(errors.first("email"), Some("The email field is required."));
/// assert!(errors.get("name").is_empty());
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ErrorBag(IndexMap<String, Vec<String>>);

impl ErrorBag {
    /// An empty bag.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a message for a field.
    pub fn add(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.0.entry(field.into()).or_default().push(message.into());
    }

    /// Whether the field has a message.
    #[must_use]
    pub fn has(&self, field: &str) -> bool {
        self.0
            .get(field)
            .is_some_and(|messages| !messages.is_empty())
    }

    /// The field's first message.
    #[must_use]
    pub fn first(&self, field: &str) -> Option<&str> {
        self.0
            .get(field)
            .and_then(|messages| messages.first())
            .map(String::as_str)
    }

    /// The field's messages.
    #[must_use]
    pub fn get(&self, field: &str) -> &[String] {
        self.0.get(field).map_or(&[], Vec::as_slice)
    }

    /// Whether there are no messages.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.values().all(Vec::is_empty)
    }

    /// The fields that have messages.
    pub fn fields(&self) -> impl Iterator<Item = &str> {
        self.0
            .iter()
            .filter(|(_, messages)| !messages.is_empty())
            .map(|(field, _)| field.as_str())
    }

    /// Each field with its messages.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.0
            .iter()
            .map(|(field, messages)| (field.as_str(), messages.as_slice()))
    }

    /// Removes a field's messages. A `*` in `field` matches any one segment, so `items.*.name`
    /// removes the messages of every item's name.
    pub fn forget(&mut self, field: &str) {
        self.0.retain(|key, _| !matches(field, key));
    }

    /// Removes the messages of the fields that `names` picks, such as those `within` a field:
    /// `form` and `form.email`.
    pub(crate) fn forget_where(&mut self, names: impl Fn(&str) -> bool) {
        self.0.retain(|key, _| !names(key));
    }

    /// Only the messages of fields whose first segment passes `keep`.
    pub(crate) fn retain_fields(&mut self, keep: impl Fn(&str) -> bool) {
        self.0
            .retain(|key, _| keep(key.split('.').next().unwrap_or_default()));
    }

    pub(crate) fn from_invalid(invalid: &InvalidInput) -> Self {
        Self(invalid.errors().clone())
    }

    /// The same messages, with every field's name passed through `rename`. Messages of fields
    /// that come to one name follow each other.
    pub(crate) fn renamed(self, rename: impl Fn(&str) -> String) -> Self {
        let mut renamed = Self::new();
        for (field, messages) in self.0 {
            renamed
                .0
                .entry(rename(&field))
                .or_default()
                .extend(messages);
        }
        renamed
    }

    pub(crate) fn from_map(errors: IndexMap<String, Vec<String>>) -> Self {
        Self(errors)
    }

    pub(crate) fn to_invalid(&self) -> InvalidInput {
        let mut invalid = InvalidInput::new();
        for (field, messages) in &self.0 {
            for message in messages {
                invalid.add(field.clone(), message.clone());
            }
        }
        invalid
    }

    pub(crate) fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(&self.0).unwrap_or_default()
    }
}

/// Whether `field` names `key`: equal, with `*` matching one segment.
fn matches(field: &str, key: &str) -> bool {
    if !field.contains('*') {
        return field == key;
    }
    let pattern: Vec<&str> = field.split('.').collect();
    let segments: Vec<&str> = key.split('.').collect();
    pattern.len() == segments.len()
        && pattern
            .iter()
            .zip(&segments)
            .all(|(pattern, segment)| *pattern == "*" || pattern == segment)
}

/// Whether `key` is what `field` names or a path inside it, where a `*` in `field` matches any
/// one segment: `items.*.name` names `items.1.name` and `items.1.name.first`. For the field that
/// code gives `validate_only`; a path from the browser is matched with [`within`].
pub(crate) fn within_pattern(field: &str, key: &str) -> bool {
    if !field.split('.').any(|segment| segment == "*") {
        return within(field, key);
    }
    let pattern: Vec<&str> = field.split('.').collect();
    let segments: Vec<&str> = key.split('.').collect();
    segments.len() >= pattern.len()
        && pattern
            .iter()
            .zip(&segments)
            .all(|(pattern, segment)| *pattern == "*" || pattern == segment)
}

/// Whether `key` is `field` or a path inside it.
pub(crate) fn within(field: &str, key: &str) -> bool {
    key == field
        || key
            .strip_prefix(field)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// What a request asked for that Livewire refuses to do. The status tells the browser how:
/// `419` makes livewire.js offer to reload an expired page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refused(pub(crate) String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// A refused request, as a framework error with its status.
#[track_caller]
pub(crate) fn refused(status: u16, message: impl Into<String>) -> laravel::Error {
    laravel::Error::new(status, Refused(message.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_forgotten_by_name_pattern_or_prefix() {
        let mut errors = ErrorBag::new();
        errors.add("form.email", "a");
        errors.add("form.name", "b");
        errors.add("items.0.name", "c");
        errors.add("items.1.name", "d");
        errors.add("formula", "e");

        errors.forget("items.*.name");
        assert_eq!(
            errors.fields().collect::<Vec<_>>(),
            ["form.email", "form.name", "formula"]
        );

        errors.forget_where(|key| within("form", key));
        assert_eq!(errors.fields().collect::<Vec<_>>(), ["formula"]);
    }

    #[test]
    fn a_star_in_a_field_to_check_matches_one_segment() {
        assert!(within_pattern("items.*.baz", "items.1.baz"));
        assert!(within_pattern("items.*.baz", "items.1.baz.first"));
        assert!(within_pattern(
            "sections.*.lines.0.product",
            "sections.1.lines.0.product"
        ));
        assert!(!within_pattern(
            "sections.*.lines.0.product",
            "sections.1.lines.1.product"
        ));
        assert!(!within_pattern("items.*.baz", "items.baz"));
        assert!(!within_pattern("items.*.baz", "items.1.foo"));
        // Without a star, as `within`; and a star inside a segment is text.
        assert!(within_pattern("form", "form.email"));
        assert!(!within_pattern("form", "formula"));
        assert!(!within_pattern("items.a*", "items.ab"));

        let mut errors = ErrorBag::new();
        errors.add("items.0.baz", "a");
        errors.add("items.1.baz", "b");
        errors.add("items.1.foo", "c");
        errors.add("items.*", "d");
        errors.forget_where(|key| within_pattern("items.*.baz", key));
        assert_eq!(
            errors.fields().collect::<Vec<_>>(),
            ["items.1.foo", "items.*"]
        );
        // Where the browser names a key `*`, it is that key.
        errors.forget_where(|key| within("items.*", key));
        assert_eq!(errors.fields().collect::<Vec<_>>(), ["items.1.foo"]);
    }

    #[test]
    fn fields_are_renamed_and_their_messages_kept_together() {
        let mut errors = ErrorBag::new();
        errors.add("table_search", "a");
        errors.add("other", "b");
        errors.add("tableSearch", "c");

        let renamed = errors.renamed(|field| field.replace("table_search", "tableSearch"));
        assert_eq!(
            renamed.fields().collect::<Vec<_>>(),
            ["tableSearch", "other"]
        );
        assert_eq!(renamed.get("tableSearch"), ["a", "c"]);
    }
}
