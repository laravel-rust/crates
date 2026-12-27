//! How a log message looks in the terminal.

use laravel::console::escape_markup;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use serde_json::{Map, Value};

use crate::record::{Record, plain};

/// How much of a message to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Detail {
    /// The message and where it came from.
    Normal,
    /// Its fields and the context too. `-v`.
    Verbose,
    /// Its place in the source and its spans as well. `-vv`.
    VeryVerbose,
}

/// What follows the first line is indented to start under the time.
const INDENT: &str = "        ";

/// The starts of span fields that say again, for OpenTelemetry or for Sentry, what another
/// field says. Laravel Rust 0.4 adds the `sentry.` ones to its spans. The `messaging.` ones are
/// on a job's span, beside its `connection`, `queue` and `id`, and `process.exit.code` is on a
/// command's, beside the `exit_code` of the line that says the command has finished.
const REPEATED: [&str; 10] = [
    "otel.",
    "sentry.",
    "http.",
    "url.",
    "network.",
    "server.",
    "client.",
    "user_agent.",
    "messaging.",
    "process.",
];

/// The lines to print for a message, as console markup.
pub(crate) fn render(record: &Record, detail: Detail, zone: &TimeZone) -> Vec<String> {
    let mut lines = Vec::new();
    let mut message = record.message.lines();

    lines.push(format!(
        "{} <fg=gray>{}</> {}",
        badge(&record.level),
        time(record.time, zone),
        escape_markup(message.next().unwrap_or_default()),
    ));

    // A message of several lines, such as a panic, keeps its shape.
    for line in message {
        lines.push(format!("{INDENT}{}", escape_markup(line)));
    }

    let mut about = Vec::new();
    if !record.target.is_empty() {
        about.push(record.target.clone());
    }
    if let Some(origin) = record.origin() {
        about.push(origin);
    }
    if let Some(user) = record.user() {
        about.push(format!("user {user}"));
    }
    if !about.is_empty() {
        lines.push(format!(
            "{INDENT}<fg=gray>{}</>",
            escape_markup(about.join(" · "))
        ));
    }

    if detail >= Detail::Verbose {
        for values in [&record.fields, &record.context] {
            if !values.is_empty() {
                lines.push(format!("{INDENT}{}", pairs(values)));
            }
        }
    }

    if detail >= Detail::VeryVerbose {
        if let Some(place) = place(record) {
            lines.push(format!("{INDENT}<fg=gray>at {}</>", escape_markup(&place)));
        }

        for span in &record.spans {
            // Laravel's own spans repeat their fields under OpenTelemetry's names, such as
            // `http.request.method` next to `method`. Once is enough for a person.
            let shown: Map<String, Value> = span
                .fields
                .iter()
                .filter(|(key, _)| !REPEATED.iter().any(|prefix| key.starts_with(prefix)))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();

            let fields = if shown.is_empty() {
                String::new()
            } else {
                format!(" {}", pairs(&shown))
            };

            lines.push(format!(
                "{INDENT}<fg=gray>in {}</>{fields}",
                escape_markup(&span.name)
            ));
        }
    }

    lines
}

/// Where in the source a message comes from.
///
/// An error that Laravel reported was logged from inside Laravel, so the place the error
/// itself was made, which Laravel records as `location`, is the one worth showing.
fn place(record: &Record) -> Option<String> {
    if let Some(Value::String(location)) = record.fields.get("location") {
        return Some(location.clone());
    }

    let file = record.file.as_deref()?;

    // A dependency's file is somewhere under Cargo's registry. The crate and the path inside
    // it say enough.
    let file = file
        .split_once("/.cargo/registry/src/")
        .and_then(|(_, rest)| rest.split_once('/'))
        .map_or(file, |(_, inside)| inside);

    Some(
        record
            .line
            .map_or_else(|| file.to_owned(), |line| format!("{file}:{line}")),
    )
}

/// The level as a colored label, the same width for every level.
fn badge(level: &str) -> String {
    let (style, label) = match level.to_ascii_uppercase().as_str() {
        "ERROR" => ("fg=white;bg=red;options=bold", " ERROR "),
        "WARN" => ("fg=black;bg=yellow;options=bold", " WARN  "),
        "INFO" => ("fg=white;bg=blue;options=bold", " INFO  "),
        "DEBUG" => ("fg=white;bg=gray", " DEBUG "),
        "TRACE" => ("fg=gray", " TRACE "),
        _ => ("fg=gray", "   ?   "),
    };

    format!("<{style}>{label}</>")
}

/// `key=value` for each value, with the keys dimmed. Text with spaces in it is quoted.
fn pairs(values: &Map<String, Value>) -> String {
    values
        .iter()
        .map(|(key, value)| {
            let text = match value {
                Value::String(text) if text.is_empty() || text.contains(char::is_whitespace) => {
                    format!("{text:?}")
                }
                other => plain(other),
            };

            format!(
                "<fg=gray>{}=</>{}",
                escape_markup(key),
                escape_markup(&text)
            )
        })
        .collect::<Vec<_>>()
        .join("  ")
}

/// The time of day a message was written, in the given time zone.
fn time(milliseconds: i64, zone: &TimeZone) -> String {
    Timestamp::from_millisecond(milliseconds).map_or_else(
        |_| "--:--:--".to_owned(),
        |moment| {
            moment
                .to_zoned_datetime(zone.clone())
                .strftime("%H:%M:%S")
                .to_string()
        },
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::record::SpanRecord;
    use crate::record::tests::{map, request_record};

    fn utc() -> TimeZone {
        TimeZone::UTC
    }

    #[test]
    fn a_message_shows_its_level_time_text_and_origin() {
        let lines = render(&request_record(), Detail::Normal, &utc());

        assert_eq!(
            lines,
            [
                "<fg=white;bg=red;options=bold> ERROR </> <fg=gray>19:46:40</> Payment failed",
                "        <fg=gray>app::billing · POST /checkout · user 7</>",
            ]
        );
    }

    #[test]
    fn the_time_is_shown_in_the_given_zone() {
        let dubai = TimeZone::get("Asia/Dubai").unwrap();
        let lines = render(&request_record(), Detail::Normal, &dubai);

        assert!(lines[0].contains("<fg=gray>23:46:40</>"), "{}", lines[0]);
    }

    #[test]
    fn verbose_adds_the_fields_and_the_context() {
        let lines = render(&request_record(), Detail::Verbose, &utc());

        assert_eq!(lines.len(), 4);
        assert_eq!(
            lines[2],
            "        <fg=gray>order.id=</>42  <fg=gray>reason=</>\"card declined\""
        );
        assert_eq!(
            lines[3],
            "        <fg=gray>user.id=</>7  <fg=gray>tenant=</>acme"
        );
    }

    #[test]
    fn very_verbose_adds_the_source_and_the_spans() {
        let lines = render(&request_record(), Detail::VeryVerbose, &utc());

        assert_eq!(lines.len(), 6);
        assert_eq!(lines[4], "        <fg=gray>at src/billing.rs:88</>");
        assert_eq!(
            lines[5],
            "        <fg=gray>in request</> <fg=gray>id=</>4bf92f3577b34da6  <fg=gray>method=</>POST  <fg=gray>path=</>/checkout  <fg=gray>route=</>/checkout"
        );
    }

    #[test]
    fn a_span_doesnt_say_things_twice() {
        let record = Record {
            level: "INFO".to_owned(),
            message: "Order stored".to_owned(),
            spans: vec![SpanRecord {
                name: "request".to_owned(),
                fields: map(json!({
                    "id": "4bf92f",
                    "method": "GET",
                    "path": "/orders",
                    "otel.name": "GET",
                    "otel.kind": "server",
                    "sentry.name": "GET /orders",
                    "sentry.op": "http.server",
                    "http.request.method": "GET",
                    "url.path": "/orders",
                    "url.scheme": "http",
                    "route": "/orders",
                    "http.route": "/orders",
                    "user_agent.original": "curl/8.5.0",
                    "tenant": "acme",
                })),
            }],
            ..Record::default()
        };

        let lines = render(&record, Detail::VeryVerbose, &utc());

        assert_eq!(
            lines.last().unwrap(),
            "        <fg=gray>in request</> <fg=gray>id=</>4bf92f  <fg=gray>method=</>GET  <fg=gray>path=</>/orders  <fg=gray>route=</>/orders  <fg=gray>tenant=</>acme"
        );
    }

    #[test]
    fn a_jobs_span_and_a_commands_dont_say_things_twice() {
        let record = Record {
            level: "INFO".to_owned(),
            message: "Invoice sent".to_owned(),
            spans: vec![
                SpanRecord {
                    name: "command".to_owned(),
                    fields: map(json!({ "command": "queue:work", "process.exit.code": 0 })),
                },
                SpanRecord {
                    name: "job".to_owned(),
                    fields: map(json!({
                        "id": "01KQ",
                        "job": "app::jobs::SendInvoice",
                        "connection": "database",
                        "queue": "default",
                        "attempt": 1,
                        "messaging.system": "database",
                        "messaging.operation.name": "process",
                        "messaging.operation.type": "process",
                        "messaging.destination.name": "default",
                        "messaging.message.id": "01KQ",
                    })),
                },
            ],
            ..Record::default()
        };

        let lines = render(&record, Detail::VeryVerbose, &utc());
        let spans: Vec<&String> = lines
            .iter()
            .filter(|line| line.contains("<fg=gray>in "))
            .collect();

        assert_eq!(spans.len(), 2);
        assert_eq!(
            spans[0],
            "        <fg=gray>in command</> <fg=gray>command=</>queue:work"
        );
        assert!(!spans[1].contains("messaging."), "{}", spans[1]);
        for field in ["id=", "job=", "connection=", "queue=", "attempt="] {
            assert!(spans[1].contains(field), "{field} in {}", spans[1]);
        }
    }

    #[test]
    fn the_source_is_the_place_worth_looking_at() {
        let at = |record: &Record| {
            render(record, Detail::VeryVerbose, &utc())
                .into_iter()
                .find(|line| line.contains("<fg=gray>at "))
        };

        // An error Laravel reported: where the error was made, not where Laravel logged it.
        let reported = Record {
            level: "ERROR".to_owned(),
            message: "the database went away".to_owned(),
            fields: map(json!({ "type": "laravel::error::Message", "location": "src/handlers.rs:31:9" })),
            file: Some("/root/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/laravel-rust-core-0.2.0/src/errors/report.rs".to_owned()),
            line: Some(53),
            ..Record::default()
        };
        assert_eq!(
            at(&reported).as_deref(),
            Some("        <fg=gray>at src/handlers.rs:31:9</>")
        );

        // A message from a dependency: the crate and the path inside it.
        let dependency = Record {
            file: Some("/home/me/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/sqlx-core-0.8.6/src/pool/mod.rs".to_owned()),
            line: Some(120),
            ..Record::default()
        };
        assert_eq!(
            at(&dependency).as_deref(),
            Some("        <fg=gray>at sqlx-core-0.8.6/src/pool/mod.rs:120</>")
        );

        // The application's own file, as it is.
        assert_eq!(
            at(&request_record()).as_deref(),
            Some("        <fg=gray>at src/billing.rs:88</>")
        );

        // A file without a line, and no file at all.
        let no_line = Record {
            file: Some("src/app.rs".to_owned()),
            ..Record::default()
        };
        assert_eq!(
            at(&no_line).as_deref(),
            Some("        <fg=gray>at src/app.rs</>")
        );
        assert_eq!(at(&Record::default()), None);
    }

    #[test]
    fn each_level_has_a_label_of_the_same_width() {
        for (level, label) in [
            ("ERROR", " ERROR "),
            ("WARN", " WARN  "),
            ("INFO", " INFO  "),
            ("DEBUG", " DEBUG "),
            ("TRACE", " TRACE "),
            ("info", " INFO  "),
            ("other", "   ?   "),
        ] {
            let badge = badge(level);
            assert!(badge.ends_with(&format!(">{label}</>")), "{badge}");
            assert_eq!(label.len(), 7);
        }
    }

    #[test]
    fn text_from_the_application_cant_style_the_output() {
        let record = Record {
            time: 0,
            level: "INFO".to_owned(),
            target: "app::<fg=red>".to_owned(),
            message: "Hello <fg=red>World</> <script>".to_owned(),
            fields: map(json!({ "html": "<b>bold</b>" })),
            spans: vec![SpanRecord {
                name: "request".to_owned(),
                fields: map(json!({ "method": "GET", "path": "/<bg=red>" })),
            }],
            ..Record::default()
        };

        let lines = render(&record, Detail::VeryVerbose, &utc());

        assert!(
            lines[0].ends_with(&escape_markup("Hello <fg=red>World</> <script>")),
            "{}",
            lines[0]
        );
        assert!(
            lines[1].contains(&escape_markup("app::<fg=red>")),
            "{}",
            lines[1]
        );
        assert!(
            lines[2].contains(&escape_markup("<b>bold</b>")),
            "{}",
            lines[2]
        );

        // Every tag that came from the application is escaped, wherever it ended up.
        for line in &lines {
            for tag in ["<fg=red>", "<bg=red>", "<b>", "<script>"] {
                for (at, _) in line.match_indices(tag) {
                    assert!(
                        line[..at].ends_with('\\'),
                        "`{tag}` is unescaped in `{line}`"
                    );
                }
            }
        }
    }

    #[test]
    fn a_message_of_several_lines_keeps_its_shape() {
        let record = Record {
            level: "ERROR".to_owned(),
            message: "thread panicked\n  at src/main.rs:4\n  note: run with RUST_BACKTRACE=1"
                .to_owned(),
            ..Record::default()
        };

        let lines = render(&record, Detail::Normal, &utc());

        assert_eq!(lines.len(), 3);
        assert!(lines[0].ends_with("thread panicked"));
        assert_eq!(lines[1], "          at src/main.rs:4");
        assert_eq!(lines[2], "          note: run with RUST_BACKTRACE=1");
    }

    #[test]
    fn a_bare_message_is_one_line() {
        let record = Record {
            time: 1_796_500_000_000,
            level: "DEBUG".to_owned(),
            message: "tick".to_owned(),
            ..Record::default()
        };

        assert_eq!(
            render(&record, Detail::VeryVerbose, &utc()),
            ["<fg=white;bg=gray> DEBUG </> <fg=gray>19:46:40</> tick"]
        );
    }

    #[test]
    fn values_with_spaces_are_quoted() {
        let values = map(
            json!({ "a": "one", "b": "two words", "c": "", "d": 3, "e": true, "f": null, "g": [1, 2] }),
        );

        assert_eq!(
            pairs(&values),
            "<fg=gray>a=</>one  <fg=gray>b=</>\"two words\"  <fg=gray>c=</>\"\"  <fg=gray>d=</>3  <fg=gray>e=</>true  <fg=gray>f=</>null  <fg=gray>g=</>[1,2]"
        );
    }
}
