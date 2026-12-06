//! Breadcrumbs: the short trail of things that happened before an error.

use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::{Map, Value};

/// The most a breadcrumb's metadata may weigh as JSON. Bugsnag's own notifiers use the same
/// limit.
const METADATA_LIMIT: usize = 4096;

/// The longest text kept in one metadata value of a breadcrumb the crate leaves itself.
pub(crate) const TEXT_LIMIT: usize = 1000;

/// What kind of thing a breadcrumb records. Bugsnag shows each kind with its own icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BreadcrumbType {
    /// Moving from one place to another, such as a request arriving.
    Navigation,
    /// A request sent to another service, and its answer.
    Request,
    /// Heavier work, such as a database query.
    Process,
    /// A message the application logged.
    Log,
    /// Something the user did.
    User,
    /// A change of state, such as a job starting.
    State,
    /// An error that was reported earlier.
    Error,
    /// A breadcrumb your own code left. The default.
    Manual,
}

/// One step on the trail that led to an error.
///
/// ```
/// use laravel_bugsnag::{Breadcrumb, BreadcrumbType};
///
/// let breadcrumb = Breadcrumb::new("Cart updated", BreadcrumbType::State).with("items", 3);
///
/// assert_eq!(breadcrumb.name, "Cart updated");
/// assert_eq!(breadcrumb.metadata["items"], 3);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Breadcrumb {
    /// When it happened, as an ISO 8601 time in UTC.
    pub timestamp: String,
    /// A short description of what happened.
    pub name: String,
    /// What kind of thing happened.
    #[serde(rename = "type")]
    pub kind: BreadcrumbType,
    /// Anything else worth knowing, as keys and values.
    #[serde(rename = "metaData", skip_serializing_if = "Map::is_empty")]
    pub metadata: Map<String, Value>,
}

impl Breadcrumb {
    /// A breadcrumb left now.
    #[must_use]
    pub fn new(name: impl Into<String>, kind: BreadcrumbType) -> Self {
        let mut name = name.into();
        if name.trim().is_empty() {
            "<no name>".clone_into(&mut name);
        }

        Self {
            timestamp: crate::time::iso(Timestamp::now()),
            name,
            kind,
            metadata: Map::new(),
        }
    }

    /// Add one key and value to the breadcrumb's metadata.
    #[must_use]
    pub fn with(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.metadata.insert(key.into(), value.into());
        self
    }

    /// Replace the breadcrumb's metadata.
    #[must_use]
    pub fn metadata(mut self, metadata: Map<String, Value>) -> Self {
        self.metadata = metadata;
        self
    }

    /// The breadcrumb as it is kept: metadata that is too large is left out, with a note
    /// saying so.
    pub(crate) fn fitted(mut self) -> Self {
        let size = serde_json::to_string(&self.metadata).map_or(0, |json| json.len());

        if size > METADATA_LIMIT {
            self.metadata = Map::new();
            self.metadata.insert(
                "BreadcrumbError".to_owned(),
                Value::from(format!(
                    "The metadata was left out because it was larger than {METADATA_LIMIT} bytes"
                )),
            );
        }

        self
    }
}

/// A text cut to the length a breadcrumb keeps.
pub(crate) fn clip(text: &str) -> String {
    if text.len() <= TEXT_LIMIT {
        return text.to_owned();
    }

    let mut end = TEXT_LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }

    format!("{}…", &text[..end])
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_breadcrumb_is_written_the_way_bugsnag_reads_it() {
        let breadcrumb = Breadcrumb::new("Query executed", BreadcrumbType::Process)
            .with("sql", "select * from users where id = ?")
            .with("time", "1.2ms");
        let written = serde_json::to_value(&breadcrumb).unwrap();

        assert_eq!(written["name"], "Query executed");
        assert_eq!(written["type"], "process");
        assert_eq!(
            written["metaData"],
            json!({ "sql": "select * from users where id = ?", "time": "1.2ms" })
        );
        // 2026-12-06T02:41:07.123Z
        let timestamp = written["timestamp"].as_str().unwrap();
        assert_eq!(timestamp.len(), 24);
        assert!(timestamp.ends_with('Z'));
        assert_eq!(&timestamp[10..11], "T");
    }

    #[test]
    fn a_breadcrumb_without_metadata_leaves_the_key_out() {
        let written =
            serde_json::to_value(Breadcrumb::new("Paid", BreadcrumbType::Manual)).unwrap();

        assert!(written.get("metaData").is_none());
        assert_eq!(written["type"], "manual");
    }

    #[test]
    fn an_empty_name_is_replaced() {
        assert_eq!(
            Breadcrumb::new("  ", BreadcrumbType::Manual).name,
            "<no name>"
        );
    }

    #[test]
    fn metadata_that_is_too_large_is_left_out() {
        let breadcrumb = Breadcrumb::new("Imported", BreadcrumbType::Manual)
            .with("rows", "x".repeat(5000))
            .fitted();

        assert_eq!(breadcrumb.metadata.len(), 1);
        assert!(breadcrumb.metadata.contains_key("BreadcrumbError"));

        let small = Breadcrumb::new("Imported", BreadcrumbType::Manual)
            .with("rows", 12)
            .fitted();
        assert_eq!(small.metadata["rows"], 12);
    }

    #[test]
    fn long_text_is_cut_on_a_character_boundary() {
        let text = "é".repeat(TEXT_LIMIT);
        let clipped = clip(&text);

        assert!(clipped.ends_with('…'));
        assert!(clipped.len() <= TEXT_LIMIT + '…'.len_utf8());
        assert_eq!(clip("short"), "short");
    }
}
