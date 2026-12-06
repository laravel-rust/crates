//! One log message as it travels from the application to a `pail` command.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The keys under which an application may record who is signed in.
const USER_KEYS: [&str; 4] = ["user.id", "user_id", "auth.id", "auth_id"];

/// A log message with everything that was known when it was written.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Record {
    /// When it was written, in milliseconds since 1970.
    pub(crate) time: i64,
    /// `ERROR`, `WARN`, `INFO`, `DEBUG` or `TRACE`.
    pub(crate) level: String,
    /// Where it was written, usually a module path such as `app::billing`.
    pub(crate) target: String,
    pub(crate) message: String,
    /// The message's own fields.
    pub(crate) fields: Map<String, Value>,
    /// The spans the message was written in, outermost first.
    pub(crate) spans: Vec<SpanRecord>,
    /// The values the application added to the context.
    pub(crate) context: Map<String, Value>,
    pub(crate) file: Option<String>,
    pub(crate) line: Option<u32>,
}

/// A span a message was written in, such as the request being handled.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SpanRecord {
    pub(crate) name: String,
    pub(crate) fields: Map<String, Value>,
}

impl Record {
    /// What the application was doing: the request, command, job or scheduled task the
    /// message belongs to.
    pub(crate) fn origin(&self) -> Option<String> {
        self.spans.iter().rev().find_map(|span| {
            let text = |key: &str| span.fields.get(key).map(plain);

            match span.name.as_str() {
                "request" => {
                    let method = text("method")?;
                    let path = text("path")?;

                    Some(format!("{method} {path}"))
                }
                "command" => Some(format!("command {}", text("command")?)),
                "job" => Some(format!("job {}", text("job").or_else(|| text("name"))?)),
                "scheduled_task" => Some(format!(
                    "scheduled {}",
                    text("task").or_else(|| text("name"))?
                )),
                _ => None,
            }
        })
    }

    /// The signed-in user's ID, when the application recorded one as `user.id`, `user_id`,
    /// `auth.id` or `auth_id` on the message, in the context or on a span.
    pub(crate) fn user(&self) -> Option<String> {
        let places = std::iter::once(&self.fields)
            .chain(std::iter::once(&self.context))
            .chain(self.spans.iter().rev().map(|span| &span.fields));

        for place in places {
            if let Some(value) = USER_KEYS.iter().find_map(|key| place.get(*key)) {
                return Some(plain(value));
            }
        }

        None
    }

    /// Everything about the message as one text, which `--filter` searches.
    pub(crate) fn searchable(&self) -> String {
        let mut text = format!("{} {} {}", self.level, self.target, self.message);

        let mut add = |values: &Map<String, Value>| {
            for (key, value) in values {
                text.push(' ');
                text.push_str(key);
                text.push('=');
                text.push_str(&plain(value));
            }
        };

        add(&self.fields);
        add(&self.context);
        for span in &self.spans {
            add(&span.fields);
        }

        if let Some(origin) = self.origin() {
            text.push(' ');
            text.push_str(&origin);
        }

        text
    }
}

/// A value as a person would write it: text without its quotes, anything else as JSON.
pub(crate) fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    pub(crate) fn map(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap_or_default()
    }

    pub(crate) fn request_record() -> Record {
        Record {
            time: 1_796_500_000_000,
            level: "ERROR".to_owned(),
            target: "app::billing".to_owned(),
            message: "Payment failed".to_owned(),
            fields: map(json!({ "order.id": 42, "reason": "card declined" })),
            spans: vec![SpanRecord {
                name: "request".to_owned(),
                fields: map(json!({
                    "id": "4bf92f3577b34da6",
                    "method": "POST",
                    "path": "/checkout",
                    "route": "/checkout",
                })),
            }],
            context: map(json!({ "user.id": 7, "tenant": "acme" })),
            file: Some("src/billing.rs".to_owned()),
            line: Some(88),
        }
    }

    #[test]
    fn the_origin_is_what_the_application_was_doing() {
        assert_eq!(request_record().origin().as_deref(), Some("POST /checkout"));

        let span = |name: &str, fields: Value| Record {
            spans: vec![SpanRecord {
                name: name.to_owned(),
                fields: map(fields),
            }],
            ..Record::default()
        };

        assert_eq!(
            span("command", json!({ "command": "reports:generate" }))
                .origin()
                .as_deref(),
            Some("command reports:generate")
        );
        assert_eq!(
            span("job", json!({ "job": "SendWelcomeEmail" }))
                .origin()
                .as_deref(),
            Some("job SendWelcomeEmail")
        );
        assert_eq!(
            span("scheduled_task", json!({ "task": "prune" }))
                .origin()
                .as_deref(),
            Some("scheduled prune")
        );
        assert_eq!(span("database", json!({ "table": "users" })).origin(), None);
        assert_eq!(Record::default().origin(), None);

        // The innermost span that says what was going on wins.
        let nested = Record {
            spans: vec![
                SpanRecord {
                    name: "request".to_owned(),
                    fields: map(json!({ "method": "GET", "path": "/" })),
                },
                SpanRecord {
                    name: "query".to_owned(),
                    fields: Map::new(),
                },
            ],
            ..Record::default()
        };
        assert_eq!(nested.origin().as_deref(), Some("GET /"));
    }

    #[test]
    fn the_user_is_found_wherever_the_application_recorded_it() {
        assert_eq!(request_record().user().as_deref(), Some("7"));

        let on_the_message = Record {
            fields: map(json!({ "user_id": "u-19" })),
            context: map(json!({ "user.id": 7 })),
            ..Record::default()
        };
        assert_eq!(on_the_message.user().as_deref(), Some("u-19"));

        let on_a_span = Record {
            spans: vec![SpanRecord {
                name: "request".to_owned(),
                fields: map(json!({ "auth.id": 3 })),
            }],
            ..Record::default()
        };
        assert_eq!(on_a_span.user().as_deref(), Some("3"));

        assert_eq!(Record::default().user(), None);
    }

    #[test]
    fn everything_about_a_message_can_be_searched() {
        let text = request_record().searchable();

        for part in [
            "ERROR",
            "app::billing",
            "Payment failed",
            "order.id=42",
            "reason=card declined",
            "tenant=acme",
            "id=4bf92f3577b34da6",
            "POST /checkout",
        ] {
            assert!(text.contains(part), "`{part}` is missing from `{text}`");
        }
    }

    #[test]
    fn a_record_survives_the_trip_through_a_file() {
        let record = request_record();
        let line = serde_json::to_string(&record).unwrap();

        assert!(!line.contains('\n'));
        assert_eq!(serde_json::from_str::<Record>(&line).unwrap(), record);

        // A line from a newer version with more in it, or an older one with less, still reads.
        let other: Record =
            serde_json::from_str(r#"{"message":"Hi","level":"INFO","something_new":true}"#)
                .unwrap();
        assert_eq!(other.message, "Hi");
        assert_eq!(other.target, "");
    }
}
