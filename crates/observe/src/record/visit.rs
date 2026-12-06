//! Reading the fields of a span or an event.

use std::fmt::Debug;

use serde_json::{Map, Value};
use tracing::field::{Field, Visit};

/// Text longer than this is cut, so one field can't fill the store.
pub(crate) const TEXT_LIMIT: usize = 4_000;

/// Gathers the fields of a span or an event as JSON values.
#[derive(Default)]
pub(crate) struct Collect {
    pub(crate) message: Option<String>,
    pub(crate) fields: Map<String, Value>,
}

impl Collect {
    fn put(&mut self, field: &Field, value: Value) {
        if field.name() == "message" {
            self.message = Some(match value {
                Value::String(text) => text,
                other => other.to_string(),
            });
        } else {
            self.fields.insert(field.name().to_owned(), value);
        }
    }
}

/// Cut text to the limit, on a character boundary.
pub(crate) fn clip(text: &str) -> &str {
    if text.len() <= TEXT_LIMIT {
        return text;
    }

    let mut end = TEXT_LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }

    &text[..end]
}

impl Visit for Collect {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, Value::from(clip(value)));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, Value::from(value));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, Value::from(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, Value::from(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.put(field, Value::from(value));
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        let mut text = value.to_string();
        let mut source = value.source();

        while let Some(cause) = source {
            text.push_str(": ");
            text.push_str(&cause.to_string());
            source = cause.source();
        }

        self.put(field, Value::from(clip(&text)));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        let text = format!("{value:?}");
        self.put(field, Value::from(clip(&text)));
    }
}

/// A field as text, whatever type it was recorded with.
pub(crate) fn text(fields: &Map<String, Value>, name: &str) -> Option<String> {
    match fields.get(name)? {
        Value::String(text) => Some(text.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

/// A field as a whole number.
pub(crate) fn number(fields: &Map<String, Value>, name: &str) -> Option<i64> {
    match fields.get(name)? {
        Value::Number(number) => number.as_i64().or_else(|| {
            #[expect(clippy::cast_possible_truncation)]
            number.as_f64().map(|value| value as i64)
        }),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

/// A field as a number with a fraction.
pub(crate) fn float(fields: &Map<String, Value>, name: &str) -> Option<f64> {
    match fields.get(name)? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn long_text_is_cut_on_a_character_boundary() {
        let long = "é".repeat(TEXT_LIMIT);

        assert!(clip(&long).len() <= TEXT_LIMIT);
        assert!(clip(&long).chars().all(|character| character == 'é'));
        assert_eq!(clip("short"), "short");
    }

    #[test]
    fn fields_are_read_as_the_type_that_is_asked_for() {
        let fields = json!({ "status": 404, "duration_ms": 1.75, "route": "/users/{user}", "code": "17", "none": null });
        let fields = fields.as_object().expect("an object");

        assert_eq!(number(fields, "status"), Some(404));
        assert_eq!(number(fields, "code"), Some(17));
        assert_eq!(number(fields, "duration_ms"), Some(1));
        assert_eq!(float(fields, "duration_ms"), Some(1.75));
        assert_eq!(text(fields, "route").as_deref(), Some("/users/{user}"));
        assert_eq!(text(fields, "status").as_deref(), Some("404"));
        assert_eq!(text(fields, "none"), None);
        assert_eq!(text(fields, "missing"), None);
    }
}
