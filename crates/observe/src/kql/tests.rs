//! What a query means.

use std::borrow::Cow;

use serde_json::{Map, Value, json};

use super::schema::{ERRORS, EXECUTIONS, LOGS, OPERATIONS, SCHEMAS, SPANS, STATEMENTS};
use super::sql::{Dialect, SQLITE_LIKE_COLUMNS};
use super::*;

const NOW: i64 = 1_797_330_600_000; // 2026-12-15 10:30:00 UTC

const UTC: Context = Context {
    now: NOW,
    offset_minutes: 0,
};

const DUBAI: Context = Context {
    now: NOW,
    offset_minutes: 240,
};

/// A row made of whatever a test gives it.
#[derive(Default)]
struct Row {
    fields: Vec<(&'static str, Datum<'static>)>,
    own: Option<Map<String, Value>>,
}

impl Row {
    fn text(mut self, name: &'static str, value: &'static str) -> Self {
        self.fields.push((name, Datum::Text(Cow::Borrowed(value))));
        self
    }

    fn number(mut self, name: &'static str, value: f64) -> Self {
        self.fields.push((name, Datum::Number(value)));
        self
    }

    fn flag(mut self, name: &'static str, value: bool) -> Self {
        self.fields.push((name, Datum::Bool(value)));
        self
    }

    fn texts(mut self, name: &'static str, values: &[&'static str]) -> Self {
        self.fields.push((
            name,
            Datum::Texts(values.iter().map(|value| Cow::Borrowed(*value)).collect()),
        ));
        self
    }

    fn own(mut self, own: Value) -> Self {
        self.own = own.as_object().cloned();
        self
    }
}

impl Record for Row {
    fn field(&self, name: &str) -> Datum<'_> {
        self.fields
            .iter()
            .find(|(field, _)| *field == name)
            .map_or(Datum::Missing, |(_, datum)| datum.clone())
    }

    fn own(&self) -> Option<&Map<String, Value>> {
        self.own.as_ref()
    }
}

fn plan(text: &str, schema: &'static Schema) -> Plan {
    compile(Some(text), schema, UTC)
        .unwrap_or_else(|error| panic!("`{text}` should be a query: {}", error.message))
        .unwrap_or_else(|| panic!("`{text}` should not be empty"))
}

fn error(text: &str, schema: &'static Schema) -> KqlError {
    match compile(Some(text), schema, UTC) {
        Err(error) => error,
        Ok(_) => panic!("`{text}` should be refused"),
    }
}

/// The part of the query an error points at.
fn pointed(text: &str, error: &KqlError) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    String::from_utf16_lossy(&units[error.at.start..error.at.end])
}

fn checkout() -> Row {
    Row::default()
        .text("kind", "request")
        .text("name", "/checkout/{order}/pay")
        .text("method", "POST")
        .text("path", "/checkout/349/pay")
        .number("status", 500.0)
        .flag("failed", true)
        .number("duration", 356_000.0)
        .number("started", 1_797_330_000_000.0) // 10:20:00 UTC
        .text("user", "carol@globex.example")
        .text("error", "the payment gateway timed out")
        .text("trace", "4515b5d39f5e48cfb15727727d2f7604")
        .text("id", "01KDE2XV7R5M0Q4T8ZB3N6WJ9A")
        .number("spans", 6.0)
}

fn job() -> Row {
    Row::default()
        .text("kind", "job")
        .text("name", "app::jobs::SendOrderConfirmation")
        .flag("failed", false)
        .number("duration", 124_000.0)
        .number("started", 1_797_326_400_000.0) // 09:20:00 UTC
        .text("trace", "aeb45e0d5c6248d4bc8a35c5a2622ba7")
        .text("id", "01KDE2XV7R5M0Q4T8ZB3N6WJ9B")
        .number("spans", 1.0)
}

fn matches(text: &str, schema: &'static Schema, row: &Row) -> bool {
    plan(text, schema).matches(row)
}

#[test]
fn nothing_but_spaces_is_no_query() {
    assert!(compile(None, &EXECUTIONS, UTC).unwrap().is_none());
    assert!(compile(Some(""), &EXECUTIONS, UTC).unwrap().is_none());
    assert!(compile(Some("  \t "), &EXECUTIONS, UTC).unwrap().is_none());
}

#[test]
fn a_field_and_a_value_are_read_as_kibana_reads_them() {
    let query = parse("status: 500").unwrap().unwrap();

    let Query::Match {
        field: Some(field),
        values: Values::One(value),
    } = query
    else {
        panic!("expected one field and one value");
    };

    assert_eq!(field.text, "status");
    assert_eq!(value.text(), "500");
    assert!(!value.quoted);

    // No space is needed around the colon, and any amount is fine.
    for text in [
        "status:500",
        "status :500",
        "status  :   500",
        " status: 500 ",
    ] {
        assert!(
            matches(text, &EXECUTIONS, &checkout()),
            "`{text}` should match"
        );
    }
}

#[test]
fn and_binds_tighter_than_or() {
    let query = parse("kind: job or kind: request and failed: true")
        .unwrap()
        .unwrap();

    let Query::Or(parts) = query else {
        panic!("expected an or at the top");
    };
    assert_eq!(parts.len(), 2);
    assert!(matches!(parts[1], Query::And(_)));

    // The job passes on the first part alone.
    assert!(matches(
        "kind: job or kind: request and failed: false",
        &EXECUTIONS,
        &job()
    ));
    assert!(!matches(
        "(kind: job or kind: request) and failed: true",
        &EXECUTIONS,
        &job()
    ));
}

#[test]
fn keywords_are_read_in_any_case_and_only_as_whole_words() {
    assert!(matches(
        "kind: request AND failed: true",
        &EXECUTIONS,
        &checkout()
    ));
    assert!(matches(
        "kind: job Or failed: true",
        &EXECUTIONS,
        &checkout()
    ));
    assert!(matches("NOT kind: job", &EXECUTIONS, &checkout()));

    // `order`, `android` and `nothing` hold the keywords without being them.
    let row = Row::default().text("name", "android order nothing");
    assert!(matches("name: android*", &OPERATIONS, &row));
    assert!(matches("name: *order*", &OPERATIONS, &row));
    assert!(matches("name: *nothing", &OPERATIONS, &row));
}

#[test]
fn not_takes_the_part_after_it_only() {
    assert!(matches(
        "not kind: job and failed: true",
        &EXECUTIONS,
        &checkout()
    ));
    assert!(!matches(
        "not (kind: request and failed: true)",
        &EXECUTIONS,
        &checkout()
    ));
    assert!(matches("not not kind: request", &EXECUTIONS, &checkout()));
    assert!(matches(
        "kind: request and not status: 200",
        &EXECUTIONS,
        &checkout()
    ));
}

#[test]
fn a_field_takes_several_values_in_parentheses() {
    assert!(matches("status: (500 or 502)", &EXECUTIONS, &checkout()));
    assert!(!matches("status: (200 or 404)", &EXECUTIONS, &checkout()));
    assert!(matches(
        "status: (5xx and not 502)",
        &EXECUTIONS,
        &checkout()
    ));
    assert!(matches("kind: (job or request)", &EXECUTIONS, &job()));
    assert!(matches(
        "error: (payment and (gateway or bank))",
        &EXECUTIONS,
        &checkout()
    ));
}

#[test]
fn a_keyword_field_matches_its_whole_value() {
    let row = checkout();

    assert!(matches("name: /checkout/{order}/pay", &EXECUTIONS, &row));
    assert!(!matches("name: /checkout", &EXECUTIONS, &row));
    assert!(matches("name: /checkout*", &EXECUTIONS, &row));
    assert!(matches("name: */pay", &EXECUTIONS, &row));
    assert!(matches("name: /checkout/*/pay", &EXECUTIONS, &row));
    assert!(matches("name: *order*", &EXECUTIONS, &row));
    assert!(!matches("name: *orders*", &EXECUTIONS, &row));
    // Case is ignored, for the field's name and for the value.
    assert!(matches("METHOD: post", &EXECUTIONS, &row));
    assert!(matches("Name: /CHECKOUT/*", &EXECUTIONS, &row));
    // An alias is the same field.
    assert!(matches("route: /checkout*", &EXECUTIONS, &row));
    assert!(matches("job: *SendOrder*", &EXECUTIONS, &job()));
}

#[test]
fn a_wildcard_matches_any_characters_and_none() {
    for (query, name, expected) in [
        ("name: a*", "a", true),
        ("name: a*", "ab", true),
        ("name: a*", "ba", false),
        ("name: *a", "ba", true),
        ("name: *a", "ab", false),
        ("name: a*a", "a", false),
        ("name: a*a", "aa", true),
        ("name: a*a", "aba", true),
        ("name: ab*ba", "aba", false),
        ("name: ab*ba", "abba", true),
        ("name: a*b*c", "a-b-c", true),
        ("name: a*b*c", "a-c-b", false),
        ("name: *b*", "abc", true),
        ("name: a**b", "ab", true),
        ("name: *", "anything", true),
    ] {
        let row = Row::default().text("name", name);
        assert_eq!(
            matches(query, &OPERATIONS, &row),
            expected,
            "`{query}` against `{name}`"
        );
    }
}

#[test]
fn a_text_field_matches_every_word_in_any_order() {
    let row = checkout();

    assert!(matches("error: timed", &EXECUTIONS, &row));
    assert!(matches("error: gateway payment", &EXECUTIONS, &row));
    assert!(!matches("error: gateway refused", &EXECUTIONS, &row));
    // In quotes, the words must follow each other.
    assert!(matches("error: \"payment gateway\"", &EXECUTIONS, &row));
    assert!(!matches("error: \"gateway payment\"", &EXECUTIONS, &row));
    // A word matches inside a longer one, as the filters did before.
    assert!(matches("error: pay", &EXECUTIONS, &row));
    assert!(matches("error: TIMED", &EXECUTIONS, &row));
    // A wildcard belongs to its word.
    assert!(matches("error: gate*y out", &EXECUTIONS, &row));
    assert!(!matches("error: gate*x out", &EXECUTIONS, &row));
}

#[test]
fn a_value_without_a_field_searches_the_usual_fields() {
    let row = checkout();

    assert!(matches("checkout", &EXECUTIONS, &row));
    assert!(matches("gateway", &EXECUTIONS, &row));
    assert!(matches("carol", &EXECUTIONS, &row));
    assert!(matches("4515b5d3", &EXECUTIONS, &row));
    // Every word must be somewhere, each where it likes.
    assert!(matches("checkout gateway carol", &EXECUTIONS, &row));
    assert!(!matches("checkout refused", &EXECUTIONS, &row));
    assert!(matches("\"gateway timed out\"", &EXECUTIONS, &row));
    assert!(!matches("\"timed out gateway\"", &EXECUTIONS, &row));
    assert!(matches("checkout and not refused", &EXECUTIONS, &row));
    assert!(matches("*", &EXECUTIONS, &row));
    // A status is not one of the usual fields: it has to be named.
    assert!(!matches("500", &EXECUTIONS, &row));
}

#[test]
fn numbers_and_statuses_compare() {
    let row = checkout();

    assert!(matches("status: 500", &EXECUTIONS, &row));
    assert!(matches("status >= 500", &EXECUTIONS, &row));
    assert!(!matches("status > 500", &EXECUTIONS, &row));
    assert!(matches("status > 499", &EXECUTIONS, &row));
    assert!(matches("status <= 500", &EXECUTIONS, &row));
    assert!(!matches("status < 500", &EXECUTIONS, &row));
    assert!(matches("status: 5xx", &EXECUTIONS, &row));
    assert!(matches("status: 5XX", &EXECUTIONS, &row));
    assert!(!matches("status: 4xx", &EXECUTIONS, &row));
    assert!(matches("status: 5*", &EXECUTIONS, &row));
    assert!(matches("status: 50*", &EXECUTIONS, &row));
    assert!(!matches("status: 51*", &EXECUTIONS, &row));
    assert!(matches("status >= 400 and status < 600", &EXECUTIONS, &row));
    assert!(matches("spans: 6", &EXECUTIONS, &row));
    assert!(matches("spans > 5 and spans < 7", &EXECUTIONS, &row));
    // No space is needed around a comparison.
    assert!(matches("status>=500", &EXECUTIONS, &row));
    // A job has no status: no status test holds for it, and `not` turns that around.
    assert!(!matches("status: 500", &EXECUTIONS, &job()));
    assert!(!matches("status < 500", &EXECUTIONS, &job()));
    assert!(matches("not status: 500", &EXECUTIONS, &job()));
}

#[test]
fn durations_take_units() {
    let row = checkout(); // 356 ms

    assert!(matches("duration > 300ms", &EXECUTIONS, &row));
    assert!(matches("duration > 300", &EXECUTIONS, &row));
    assert!(matches("duration < 1s", &EXECUTIONS, &row));
    assert!(matches("duration >= 0.356s", &EXECUTIONS, &row));
    assert!(!matches("duration > 0.356s", &EXECUTIONS, &row));
    assert!(matches("duration > 300000us", &EXECUTIONS, &row));
    assert!(matches("duration < 1m", &EXECUTIONS, &row));
    assert!(matches("took >= 356 ms", &EXECUTIONS, &row));
    // Written without a comparison, a duration matches down to its last digit.
    assert!(matches("duration: 356ms", &EXECUTIONS, &row));
    assert!(matches("duration: 0.3s", &EXECUTIONS, &row));
    assert!(!matches("duration: 0.4s", &EXECUTIONS, &row));
    assert!(!matches("duration: 355ms", &EXECUTIONS, &row));
}

#[test]
fn moments_are_dates_times_and_distances_from_now() {
    let row = checkout(); // started 10:20 UTC on 2026-12-15, ten minutes before now

    assert!(matches("started > now-15m", &EXECUTIONS, &row));
    assert!(!matches("started > now-5m", &EXECUTIONS, &row));
    assert!(matches("started < now-5m", &EXECUTIONS, &row));
    assert!(matches(
        "started >= now-1h and started <= now",
        &EXECUTIONS,
        &row
    ));
    assert!(matches("started: 2026-12-15", &EXECUTIONS, &row));
    assert!(!matches("started: 2026-12-14", &EXECUTIONS, &row));
    assert!(matches("started >= 2026-12-15", &EXECUTIONS, &row));
    // After a day is after its end.
    assert!(!matches("started > 2026-12-15", &EXECUTIONS, &row));
    assert!(matches("started > 2026-12-14", &EXECUTIONS, &row));
    assert!(matches("started <= 2026-12-15", &EXECUTIONS, &row));
    assert!(!matches("started < 2026-12-15", &EXECUTIONS, &row));
    // A time has a colon in it, so it goes in quotes or behind backslashes.
    assert!(matches("started: \"2026-12-15 10:20\"", &EXECUTIONS, &row));
    assert!(matches("started: 2026-12-15T10\\:20", &EXECUTIONS, &row));
    assert!(matches(
        "started >= \"2026-12-15T10:20:00Z\"",
        &EXECUTIONS,
        &row
    ));
    assert!(matches(
        "started < \"2026-12-15T10:20:00.001Z\"",
        &EXECUTIONS,
        &row
    ));
    assert!(matches("started: \"10:20\"", &EXECUTIONS, &row));
    assert!(!matches("started: \"10:21\"", &EXECUTIONS, &row));
    assert!(matches("time > now-15m", &EXECUTIONS, &row));
    assert!(matches("@timestamp > now-15m", &EXECUTIONS, &row));
}

#[test]
fn a_date_without_a_zone_is_in_the_readers_own() {
    // 22:30 UTC on the 14th is 02:30 on the 15th in Dubai.
    let late = Row::default().number("started", 1_797_287_400_000.0);
    let in_dubai = |text: &str| {
        compile(Some(text), &EXECUTIONS, DUBAI)
            .unwrap()
            .unwrap()
            .matches(&late)
    };

    assert!(in_dubai("started: 2026-12-15"));
    assert!(!in_dubai("started: 2026-12-14"));
    assert!(matches("started: 2026-12-14", &EXECUTIONS, &late));
    assert!(in_dubai("started: \"02:30\"") || in_dubai("started: \"2026-12-15 02:30\""));
    assert!(in_dubai("started: \"2026-12-15 02:30\""));
    // A zone in the value wins.
    assert!(in_dubai("started: \"2026-12-14T22:30Z\""));
    assert!(in_dubai("started: \"2026-12-15T02:30+04:00\""));
}

#[test]
fn true_and_false() {
    assert!(matches("failed: true", &EXECUTIONS, &checkout()));
    assert!(matches("failed: false", &EXECUTIONS, &job()));
    assert!(matches("not failed: true", &EXECUTIONS, &job()));
    assert!(matches("failed: TRUE", &EXECUTIONS, &checkout()));
}

#[test]
fn levels_compare_by_how_much_they_matter() {
    let line = |level: f64| Row::default().number("level", level).text("message", "x");
    let (error, warn, info, debug) = (line(1.0), line(2.0), line(3.0), line(4.0));

    assert!(matches("level: error", &LOGS, &error));
    assert!(!matches("level: error", &LOGS, &warn));
    assert!(matches("level: warning", &LOGS, &warn));
    assert!(matches("level >= warn", &LOGS, &error));
    assert!(matches("level >= warn", &LOGS, &warn));
    assert!(!matches("level >= warn", &LOGS, &info));
    assert!(matches("level > warn", &LOGS, &error));
    assert!(!matches("level > warn", &LOGS, &warn));
    assert!(matches("level < info", &LOGS, &debug));
    assert!(!matches("level < info", &LOGS, &info));
    assert!(matches("level <= info", &LOGS, &info));
    assert!(matches("level: (error or warn)", &LOGS, &warn));
}

#[test]
fn any_value_means_the_field_has_one() {
    assert!(matches("error: *", &EXECUTIONS, &checkout()));
    assert!(!matches("error: *", &EXECUTIONS, &job()));
    assert!(matches("not error: *", &EXECUTIONS, &job()));
    assert!(matches("status: *", &EXECUTIONS, &checkout()));
    assert!(!matches("user: *", &EXECUTIONS, &job()));
}

#[test]
fn a_rows_own_fields_are_searched_by_key() {
    let line = Row::default()
        .number("level", 3.0)
        .text("message", "Sent the order confirmation")
        .text("target", "app::jobs")
        .own(json!({
            "order": 349,
            "customer": "mia@acme.example",
            "amount": "129.50",
            "retry": false,
            "ratio": 0.25,
        }));

    assert!(matches("fields.order: 349", &LOGS, &line));
    assert!(!matches("fields.order: 34", &LOGS, &line));
    assert!(matches("fields.order: 34*", &LOGS, &line));
    assert!(matches(
        "fields.order > 300 and fields.order <= 349",
        &LOGS,
        &line
    ));
    assert!(matches("fields.customer: mia@acme.example", &LOGS, &line));
    assert!(matches("fields.customer: *@acme.example", &LOGS, &line));
    assert!(matches("fields.customer: MIA@ACME.EXAMPLE", &LOGS, &line));
    assert!(!matches("fields.customer: mia", &LOGS, &line));
    // A number logged as text still compares as a number.
    assert!(matches("fields.amount > 100", &LOGS, &line));
    assert!(matches("fields.amount: 129.50", &LOGS, &line));
    assert!(matches("fields.retry: false", &LOGS, &line));
    assert!(!matches("fields.retry: true", &LOGS, &line));
    assert!(matches("fields.ratio: 0.25", &LOGS, &line));
    assert!(matches("fields.ratio < 0.5", &LOGS, &line));
    assert!(matches("fields.order: *", &LOGS, &line));
    assert!(!matches("fields.missing: *", &LOGS, &line));
    assert!(matches("not fields.missing: *", &LOGS, &line));
    // The key's case doesn't matter.
    assert!(matches("fields.Order: 349", &LOGS, &line));
    // A wildcard in the key looks in every field it matches.
    assert!(matches("fields.*: 349", &LOGS, &line));
    assert!(matches("fields.cust*: *acme*", &LOGS, &line));
    assert!(!matches("fields.*: nothing", &LOGS, &line));
}

#[test]
fn a_spans_attributes_need_no_prefix_when_their_name_has_a_dot() {
    let span = Row::default()
        .text("kind", "cache")
        .text("name", "cache.get")
        .number("duration", 190.0)
        .flag("failed", false)
        .own(json!({
            "cache.key": "user:42:profile",
            "cache.hit": false,
            "context": { "tenant": "acme" },
        }));

    assert!(matches("cache.hit: false", &SPANS, &span));
    assert!(matches("attrs.cache.hit: false", &SPANS, &span));
    assert!(matches("cache.key: user\\:42*", &SPANS, &span));
    assert!(matches("cache.key: \"user:42:profile\"", &SPANS, &span));
    assert!(matches("context.tenant: acme", &SPANS, &span));
    assert!(matches("kind: cache and duration < 1ms", &SPANS, &span));
    assert!(!matches("cache.hit: true", &SPANS, &span));
}

#[test]
fn several_values_in_one_field_match_when_one_does() {
    let statement = Row::default()
        .text("statement", "select * from orders where customer = ?")
        .texts("why", &["slow", "repeated"])
        .texts("table", &["orders"]);
    let schema = &STATEMENTS;

    assert!(matches("why: repeated", schema, &statement));
    assert!(matches("why: slow and why: repeated", schema, &statement));
    assert!(!matches("why: heavy", schema, &statement));
    assert!(matches("table: orders", schema, &statement));
    assert!(matches("not table: customers", schema, &statement));
}

#[test]
fn a_backslash_keeps_a_character_as_it_is() {
    let row = Row::default().text("name", "a:b (c) \"d\" * and");

    assert!(matches("name: a\\:b*", &OPERATIONS, &row));
    assert!(matches("name: *\\(c\\)*", &OPERATIONS, &row));
    assert!(matches("name: *\\\"d\\\"*", &OPERATIONS, &row));
    // An escaped star is a star, not a wildcard.
    assert!(matches("name: *\\* \\and", &OPERATIONS, &row));
    assert!(!matches("name: a\\*", &OPERATIONS, &row));
    // An escaped keyword is a word.
    assert!(matches("name: *\\and", &OPERATIONS, &row));
    // In quotes, everything but a quote and a backslash is as written.
    assert!(matches(
        "name: \"a:b (c) \\\"d\\\" * and\"",
        &OPERATIONS,
        &row
    ));
}

#[test]
fn quotes_keep_wildcards_and_keywords_as_text() {
    let star = Row::default().text("name", "SELECT * FROM orders");

    assert!(matches(
        "name: \"select * from orders\"",
        &OPERATIONS,
        &star
    ));
    assert!(!matches("name: \"select * from\"", &OPERATIONS, &star));
    assert!(matches("\"* from\"", &OPERATIONS, &star));

    let words = Row::default().text("detail", "salt and pepper or not");
    assert!(matches(
        "detail: \"and pepper or not\"",
        &OPERATIONS,
        &words
    ));
}

#[test]
fn an_old_filter_is_a_phrase_in_the_usual_fields() {
    let plan = Plan::phrase("payment gateway", &EXECUTIONS);

    assert!(plan.matches(&checkout()));
    assert!(!Plan::phrase("gateway payment", &EXECUTIONS).matches(&checkout()));
    // What used to be typed into the filter is never read as a query.
    assert!(
        Plan::phrase("status: 500 (", &EXECUTIONS)
            .matches(&Row::default().text("error", "bad status: 500 (upstream)"))
    );
}

#[test]
fn a_query_longer_than_the_limit_is_refused_whole() {
    // Cut short it would be another search: the `not` at its end would go, and with it
    // the reason it was written.
    let filler = "status: 500 or ".repeat(LIMIT / 15);
    let query = format!("{filler}status: 500 and not kind: job");
    let failure = error(&query, &EXECUTIONS);

    assert_eq!(
        failure.message,
        format!(
            "A search can be 2000 characters long at most. This one is {}.",
            query.chars().count()
        )
    );
    assert_eq!(pointed(&query, &failure), &query[LIMIT..]);

    // A query of exactly the limit is read.
    let exact = format!("name: {}", "a".repeat(LIMIT - 6));
    assert_eq!(exact.chars().count(), LIMIT);
    assert!(compile(Some(&exact), &EXECUTIONS, UTC).is_ok());
    assert!(compile(Some(&format!("{exact}a")), &EXECUTIONS, UTC).is_err());

    // The limit counts characters, and what is over it is pointed at in the units a
    // browser counts in: this fire takes two of them.
    let fires = format!("name: {}", "🔥".repeat(LIMIT));
    let failure = error(&fires, &EXECUTIONS);
    assert_eq!(failure.at.start, 6 + (LIMIT - 6) * 2);
    assert_eq!(failure.at.end, 6 + LIMIT * 2);
    assert_eq!(pointed(&fires, &failure), "🔥".repeat(6));
}

#[test]
fn a_plan_knows_the_fields_it_names() {
    let errors = &ERRORS;

    assert!(plan("state: resolved and message: timeout", errors).mentions("state"));
    assert!(plan("not (count > 3 or state: open)", errors).mentions("state"));
    assert!(!plan("message: state", errors).mentions("state"));
}

#[test]
fn a_plan_knows_when_it_names_the_very_rows_it_wants() {
    let executions = &EXECUTIONS;

    for query in [
        "trace: 4bf92f3577b34da6a3ce929d0e0e4736",
        "trace: 4bf92f3577b34da6a3ce929d0e0e4736 and kind: job",
        "kind: job and (trace: abc and failed: true)",
        "trace: (abc or def)",
        "trace: abc or trace: def",
        "trace_id: abc",
    ] {
        assert!(plan(query, executions).pins("trace"), "{query}");
    }

    for query in [
        "trace: 4bf9*",
        "trace: *",
        "not trace: abc",
        "trace: abc or kind: job",
        "kind: job",
        "abc",
        "id: abc",
        "not (not trace: abc)",
    ] {
        assert!(!plan(query, executions).pins("trace"), "{query}");
    }

    assert!(plan("id: 01M9WQNZ7K00560R1NBN75P6GV", executions).pins("id"));
    assert!(plan("execution: 01M9WQNZ7K00560R1NBN75P6GV", executions).pins("id"));
}

#[test]
fn what_is_wrong_is_said_and_pointed_at() {
    for (text, schema, part, sentence) in [
        ("status: ", &EXECUTIONS, "status:", "needs a value"),
        (
            "status: 500 and",
            &EXECUTIONS,
            "and",
            "`and` needs something after it",
        ),
        (
            "or status: 500",
            &EXECUTIONS,
            "or",
            "`or` needs something before it",
        ),
        (
            "status: 500 or",
            &EXECUTIONS,
            "or",
            "`or` needs something after it",
        ),
        ("not", &EXECUTIONS, "not", "`not` needs something after it"),
        ("(status: 500", &EXECUTIONS, "(", "never closed"),
        ("status: 500)", &EXECUTIONS, ")", "closes nothing"),
        ("status: (500 or 502", &EXECUTIONS, "(", "never closed"),
        ("()", &EXECUTIONS, "()", "empty"),
        ("error: \"timed out", &EXECUTIONS, "\"", "never closed"),
        (": 500", &EXECUTIONS, ":", "field's name is missing"),
        ("> 500", &EXECUTIONS, ">", "field's name is missing"),
        ("status > ", &EXECUTIONS, ">", "needs a value"),
        (
            "stauts: 500",
            &EXECUTIONS,
            "stauts",
            "Did you mean `status`?",
        ),
        (
            "colour: red",
            &EXECUTIONS,
            "colour",
            "The fields are: kind, name",
        ),
        ("status: abc", &EXECUTIONS, "abc", "is an HTTP status"),
        ("status: 5*0", &EXECUTIONS, "5*0", "first digits and `*`"),
        ("spans: many", &EXECUTIONS, "many", "is a number"),
        ("spans: 1*", &EXECUTIONS, "1*", "can't stand for part of it"),
        ("duration > fast", &EXECUTIONS, "fast", "is a duration"),
        (
            "duration > 5 parsecs",
            &EXECUTIONS,
            "5 parsecs",
            "is a duration",
        ),
        (
            "started > yesterdayish",
            &EXECUTIONS,
            "yesterdayish",
            "is a date and time",
        ),
        (
            "started: 2026-13-01",
            &EXECUTIONS,
            "2026-13-01",
            "is a date and time",
        ),
        ("failed: maybe", &EXECUTIONS, "maybe", "is true or false"),
        (
            "failed > true",
            &EXECUTIONS,
            "failed > true",
            "can't be compared",
        ),
        ("name > a", &EXECUTIONS, "name > a", "can't be compared"),
        ("status > 5*", &EXECUTIONS, "5*", "needs one value"),
        ("level: loud", &LOGS, "loud", "is one of error, warn"),
        (
            "fields.order > many",
            &LOGS,
            "many",
            "can be compared with a number",
        ),
        (
            "checkout status: 500",
            &EXECUTIONS,
            "checkout status",
            "Put `and` or `or` between",
        ),
        (
            "status: 500 not failed: true",
            &EXECUTIONS,
            "not",
            "`and not` or `or not`",
        ),
        (
            "status: not 500",
            &EXECUTIONS,
            "not",
            "write `not status: value`",
        ),
        (
            "kind: job failed: true",
            &EXECUTIONS,
            "job failed",
            "Put `and` or `or` between `job` and the field `failed`",
        ),
        (
            "kind: job duration > 1s",
            &EXECUTIONS,
            "job duration",
            "Put `and` or `or` between `job` and the field `duration`",
        ),
        (
            "\"checkout\": 500: 502",
            &EXECUTIONS,
            "\"checkout\"",
            "no field `checkout`",
        ),
        (
            "checkout \"timed out\"",
            &EXECUTIONS,
            "\"timed out\"",
            "Join the parts with `and` or `or`",
        ),
        ("user: { id: 1 }", &EXECUTIONS, "{", "Nested queries"),
        ("zz*: 1", &EXECUTIONS, "zz*", "No field matches"),
        ("name: a\\", &EXECUTIONS, "\\", "backslash at the end"),
    ] {
        let error = error(text, schema);

        assert!(
            error.message.contains(sentence),
            "`{text}` should say \"{sentence}\", and says \"{}\"",
            error.message
        );
        assert_eq!(pointed(text, &error), part, "`{text}`: {}", error.message);
    }
}

#[test]
fn a_position_counts_the_way_a_browser_does() {
    // Each of the two emoji is two UTF-16 units, and one character.
    let text = "name: \"🚚🚚\" and stauts: 500";
    let error = error(text, &EXECUTIONS);

    assert_eq!(pointed(text, &error), "stauts");
    assert_eq!(error.at.start, 17);
}

#[test]
fn a_query_is_read_however_long_or_odd_it_is() {
    // None of these may panic, whatever they mean.
    for text in [
        "((((((((((",
        "))))",
        "\"",
        "\\",
        "a\\",
        ":::",
        "<<>>",
        "a:b:c:d",
        "not not not",
        "and and",
        "* * *",
        "field: (a or (b and (c or not d)))",
        "💥: 💥",
        "a: \"\\u00e9\\u12\"",
        "a\u{0}b",
        "\u{feff}status: 500",
        "status:\u{a0}500",
    ] {
        let _ = compile(Some(text), &EXECUTIONS, UTC);
        let _ = compile(Some(text), &LOGS, UTC);
    }

    let long = "status: 500 or ".repeat(400);
    let _ = compile(Some(&long), &EXECUTIONS, UTC);
    let deep = format!("{}status: 500{}", "(".repeat(300), ")".repeat(300));
    let _ = compile(Some(&deep), &EXECUTIONS, UTC);
}

#[test]
fn every_list_describes_its_fields() {
    for schema in SCHEMAS {
        let described = schema.to_json();
        let fields = described["fields"].as_array().unwrap();

        assert_eq!(fields.len(), schema.fields.len());
        assert!(
            schema.fields.iter().any(|field| field.bare),
            "{} needs a field for words without one",
            schema.name
        );

        // No name or alias stands for two fields.
        let mut names: Vec<&str> = schema
            .fields
            .iter()
            .flat_map(|field| std::iter::once(field.name).chain(field.aliases.iter().copied()))
            .collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "{} names a field twice", schema.name);

        // Every example is a query the list takes.
        for example in schema.examples {
            compile(Some(example), schema, UTC)
                .unwrap_or_else(|error| panic!("{}: `{example}`: {}", schema.name, error.message));
        }
    }
}

#[test]
fn the_database_is_asked_exactly_unless_a_rows_own_fields_are() {
    for dialect in [Dialect::Sqlite, Dialect::Backslash] {
        for text in [
            "status >= 500 and path: /checkout*",
            "not user: 42 or error: *",
            "name: a_b% and trace: ABCDEF",
            "checkout and \"timed out\"",
            "started > now-15m and duration: 1.5s",
        ] {
            assert!(
                plan(text, &EXECUTIONS).to_sql(dialect).exact,
                "`{text}` on {dialect:?}"
            );
        }

        assert!(
            plan("level >= warn and message: 100%", &LOGS)
                .to_sql(dialect)
                .exact
        );
        assert!(!plan("fields.order: 349", &LOGS).to_sql(dialect).exact);
        assert!(
            !plan("message: sent and not fields.retry: true", &LOGS)
                .to_sql(dialect)
                .exact
        );
        assert!(!plan("fields.*: 349", &LOGS).to_sql(dialect).exact);
    }
}

#[test]
fn every_text_column_can_be_searched_for_an_underscore_on_sqlite() {
    // The two lists the database answers a search for.
    for schema in [&EXECUTIONS, &LOGS] {
        for field in schema.fields {
            // Where a process runs is no column of the row: such a test is settled to the
            // row's instance before the database is asked.
            if !field.placed
                && matches!(
                    field.kind,
                    schema::FieldType::Text | schema::FieldType::Keyword
                )
            {
                assert!(
                    SQLITE_LIKE_COLUMNS.contains(&field.column),
                    "{}.{} is missing from sqlite_like",
                    schema.name,
                    field.column
                );
            }
        }
    }
}

#[test]
fn routes_paths_and_places_are_written_as_they_are() {
    // Braces are ordinary characters.
    assert!(matches(
        "name: /checkout/{order}/pay",
        &EXECUTIONS,
        &checkout()
    ));
    assert!(matches(
        "name: /checkout/{order}/*",
        &EXECUTIONS,
        &checkout()
    ));
    assert!(matches("/checkout/{order}/pay", &EXECUTIONS, &checkout()));

    // Two colons are part of a word anywhere; one colon is, inside a value's first word.
    assert!(matches(
        "name: app::jobs::SendOrderConfirmation",
        &EXECUTIONS,
        &job()
    ));
    assert!(matches("name: app::jobs::*", &EXECUTIONS, &job()));
    assert!(matches("app::jobs", &EXECUTIONS, &job()));

    let line = Row::default()
        .text("target", "app::handlers")
        .text("message", "error: the search index refused the update");
    assert!(matches("target: app::handlers", &LOGS, &line));
    assert!(matches("target: app::*", &LOGS, &line));
    assert!(matches("level >= trace or target: app::*", &LOGS, &line));
    assert!(matches("message: error: refused", &LOGS, &line));

    let span = Row::default()
        .text("kind", "outgoing")
        .text("url", "https://api.stripe.example/v1/charges")
        .own(json!({ "cache.key": "user:42:profile", "code.location": "src/handlers.rs:138:9" }));
    assert!(matches("url: https://api.stripe.example/*", &SPANS, &span));
    assert!(matches("cache.key: user:42:*", &SPANS, &span));
    assert!(matches(
        "code.location: src/handlers.rs:138*",
        &SPANS,
        &span
    ));

    // A time needs no quotes after its field.
    assert!(matches(
        "started >= 10:20 and started < 10:21",
        &EXECUTIONS,
        &checkout()
    ));
    assert!(matches(
        "started: 2026-12-15T10:20",
        &EXECUTIONS,
        &checkout()
    ));
    assert!(matches(
        "started > 2026-12-15T10:19:59Z",
        &EXECUTIONS,
        &checkout()
    ));
}

#[test]
fn a_test_of_where_a_process_runs_is_settled_to_the_instances_it_holds_for() {
    let pod = |name: &'static str, namespace: &'static str, cluster: &'static str, role| {
        Row::default()
            .text("pod", name)
            .text("namespace", namespace)
            .text("cluster", cluster)
            .text("role", role)
    };
    let pods = [
        ("checkout-a:1", pod("checkout-a", "shop", "eu-1", "server")),
        ("checkout-b:1", pod("checkout-b", "shop", "eu-1", "worker")),
        (
            "billing-0:1",
            pod("billing-0", "payments", "us-1", "server"),
        ),
        // A process outside Kubernetes says nothing about pods.
        ("laptop:4242", Row::default().text("role", "command")),
    ];
    let instances: Vec<(String, &dyn Record)> = pods
        .iter()
        .map(|(name, row)| ((*name).to_owned(), row as &dyn Record))
        .collect();
    let ran_on = |query: &str, instance: &'static str| {
        let asked = plan(query, &EXECUTIONS);
        assert!(asked.placed(), "`{query}` asks where a process runs");

        asked.settled(&instances).matches(
            &Row::default()
                .text("instance", instance)
                .number("status", 500.0),
        )
    };

    assert!(ran_on("namespace: shop", "checkout-a:1"));
    assert!(ran_on("ns: SHOP", "checkout-b:1"));
    assert!(!ran_on("namespace: shop", "billing-0:1"));
    assert!(ran_on("pod: checkout-*", "checkout-b:1"));
    assert!(!ran_on("pod: checkout-*", "billing-0:1"));
    assert!(ran_on(
        "cluster: (eu-1 or us-1) and role: server",
        "billing-0:1"
    ));
    assert!(!ran_on("cluster: eu-1 and role: server", "checkout-b:1"));
    assert!(ran_on("role: command", "laptop:4242"));
    assert!(ran_on("not namespace: shop", "billing-0:1"));
    assert!(!ran_on("not namespace: shop", "checkout-a:1"));

    // A process that names no pod has none, and one nobody has heard of is in no place.
    assert!(!ran_on("pod: *", "laptop:4242"));
    assert!(ran_on("not pod: *", "laptop:4242"));
    assert!(!ran_on("namespace: *", "gone:9"));
    assert!(ran_on("not namespace: payments", "gone:9"));

    // Where no process runs, nothing ran. The rest of the query still counts.
    assert!(!ran_on("namespace: staging", "checkout-a:1"));
    assert!(ran_on("namespace: staging or status: 500", "checkout-a:1"));
    assert!(!ran_on(
        "namespace: staging and status: 500",
        "checkout-a:1"
    ));

    // A process is named as before, and the lines of a log are found the same way.
    assert!(!plan("instance: checkout-a:1 and status: 500", &EXECUTIONS).placed());
    assert!(matches(
        "host: checkout-a:1",
        &EXECUTIONS,
        &Row::default().text("instance", "checkout-a:1")
    ));
    assert!(
        plan("container: app and level: error", &LOGS)
            .settled(&instances)
            .matches(
                &Row::default()
                    .text("instance", "checkout-a:1")
                    .number("level", 1.0)
            )
            .eq(&false),
        "no instance names its container, so no line was written in it"
    );
    assert!(
        plan("namespace: payments and level: error", &LOGS)
            .settled(&instances)
            .matches(
                &Row::default()
                    .text("instance", "billing-0:1")
                    .number("level", 1.0)
            )
    );

    // Once settled, a database answers the whole of it. Left unsettled, it finds nothing.
    for dialect in [Dialect::Sqlite, Dialect::Backslash] {
        assert!(
            plan("namespace: shop and not pod: checkout-b", &EXECUTIONS)
                .settled(&instances)
                .to_sql(dialect)
                .exact
        );
    }
    assert!(
        !plan("namespace: shop", &EXECUTIONS).matches(
            &Row::default()
                .text("instance", "checkout-a:1")
                .text("namespace", "payments")
        )
    );
}
