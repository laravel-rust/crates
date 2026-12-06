//! Working with JSON: merging options, and printing a value as JavaScript that is safe inside
//! a `<script>`.

use serde_json::{Map, Value};

use crate::{Error, raw};

/// Merges `from` into `into`. Objects merge key by key, at any depth. Everything else,
/// including a list and a raw value, replaces what was there.
pub(crate) fn merge(into: &mut Map<String, Value>, from: Map<String, Value>) {
    for (key, value) in from {
        let both_objects = matches!(
            (&value, into.get(&key)),
            (Value::Object(incoming), Some(Value::Object(existing)))
                if !raw::has_shape(incoming) && !raw::has_shape(existing)
        );

        match (value, into.get_mut(&key)) {
            (Value::Object(incoming), Some(Value::Object(existing))) if both_objects => {
                merge(existing, incoming)
            }
            (value, _) => {
                into.insert(key, value);
            }
        }
    }
}

/// Sets the value at a dotted path such as `plugins.legend.display`, making the objects on
/// the way.
pub(crate) fn set(into: &mut Map<String, Value>, path: &str, value: Value) {
    let Some((head, rest)) = path.split_once('.') else {
        into.insert(path.to_owned(), value);
        return;
    };

    let entry = into
        .entry(head.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));

    if !matches!(entry, Value::Object(map) if !raw::has_shape(map)) {
        *entry = Value::Object(Map::new());
    }

    if let Value::Object(map) = entry {
        set(map, rest, value);
    }
}

/// The value at a dotted path.
pub(crate) fn get<'a>(from: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    match path.split_once('.') {
        None => from.get(path),
        Some((head, rest)) => match from.get(head) {
            Some(Value::Object(map)) => get(map, rest),
            _ => None,
        },
    }
}

/// What a JSON value is, for a message.
pub(crate) const fn describe(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// The path of the first raw JavaScript value inside `value`, if there is one.
pub(crate) fn find_raw(value: &Value, path: &str) -> Option<String> {
    if raw::code(value).is_some() {
        return Some(path.to_owned());
    }

    match value {
        Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(index, item)| find_raw(item, &join(path, &index.to_string()))),
        Value::Object(map) => map
            .iter()
            .find_map(|(key, item)| find_raw(item, &join(path, key))),
        _ => None,
    }
}

/// Prints a value as a JavaScript expression that can sit inside a `<script>`.
///
/// Every string is escaped so that nothing in it can end the script or the string: `<`, `>`,
/// `&`, both quotes and the line separators are written as `\uXXXX`. A raw value is printed as
/// the code it holds.
pub(crate) fn script(value: &Value, path: &str) -> Result<String, Error> {
    let mut out = String::new();
    write(&mut out, value, path)?;
    Ok(out)
}

fn write(out: &mut String, value: &Value, path: &str) -> Result<(), Error> {
    if let Some(code) = raw::code(value) {
        let lowercase = code.to_ascii_lowercase();
        if lowercase.contains("</script") || lowercase.contains("<!--") {
            return Err(Error::UnsafeRawJavaScript(path.to_owned()));
        }

        // The line ends here, so a `//` comment at the end of the code can't swallow what follows.
        out.push_str(code);
        out.push('\n');
        return Ok(());
    }

    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&number.to_string()),
        Value::String(text) => string(out, text),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write(out, item, &join(path, &index.to_string()))?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                string(out, key);
                out.push(':');
                write(out, item, &join(path, key))?;
            }
            out.push('}');
        }
    }

    Ok(())
}

fn string(out: &mut String, text: &str) {
    use std::fmt::Write as _;

    out.push('"');
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '"' | '\'' | '<' | '>' | '&' | '`' | '\u{2028}' | '\u{2029}' => {
                let _ = write!(out, "\\u{:04X}", u32::from(character));
            }
            character if u32::from(character) < 0x20 || character == '\u{7f}' => {
                let _ = write!(out, "\\u{:04X}", u32::from(character));
            }
            character => out.push(character),
        }
    }
    out.push('"');
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::Raw;

    fn object(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            other => panic!("{other} is not an object"),
        }
    }

    #[test]
    fn objects_merge_at_any_depth_and_everything_else_replaces() {
        let mut options = object(json!({
            "plugins": { "legend": { "display": true, "position": "top" } },
            "ticks": [1, 2, 3],
            "kept": 1,
        }));

        merge(
            &mut options,
            object(json!({
                "plugins": { "legend": { "position": "bottom" }, "title": { "text": "Sales" } },
                "ticks": [9],
                "added": null,
            })),
        );

        assert_eq!(
            Value::Object(options),
            json!({
                "plugins": { "legend": { "display": true, "position": "bottom" }, "title": { "text": "Sales" } },
                "ticks": [9],
                "kept": 1,
                "added": null,
            })
        );
    }

    #[test]
    fn a_raw_value_is_replaced_and_never_merged_into() {
        let mut options = object(json!({ "onClick": Raw::new("a") }));
        merge(&mut options, object(json!({ "onClick": { "x": 1 } })));
        assert_eq!(
            Value::Object(options.clone()),
            json!({ "onClick": { "x": 1 } })
        );

        merge(&mut options, object(json!({ "onClick": Raw::new("b") })));
        assert_eq!(raw::code(&options["onClick"]), Some("b"));

        set(&mut options, "onClick.deep", json!(1));
        assert_eq!(Value::Object(options), json!({ "onClick": { "deep": 1 } }));
    }

    #[test]
    fn a_path_makes_the_objects_on_its_way() {
        let mut options = object(json!({ "scales": { "y": { "beginAtZero": true } }, "flat": 1 }));

        set(&mut options, "scales.x.display", json!(false));
        set(&mut options, "flat.deeper", json!("x"));
        set(&mut options, "top", json!(2));

        assert_eq!(get(&options, "scales.y.beginAtZero"), Some(&json!(true)));
        assert_eq!(get(&options, "scales.x.display"), Some(&json!(false)));
        assert_eq!(get(&options, "flat.deeper"), Some(&json!("x")));
        assert_eq!(get(&options, "top"), Some(&json!(2)));
        assert_eq!(get(&options, "top.nothing"), None);
        assert_eq!(get(&options, "missing"), None);
    }

    #[test]
    fn strings_cannot_end_the_script_or_the_string() {
        let value = json!({
            "</script><script>alert(1)</script>": "<!-- \"double\" 'single' `tick` & \\ \n\u{2028}\u{2029}\u{0}",
        });

        let printed = script(&value, "").unwrap();

        assert_eq!(
            printed,
            concat!(
                r#"{"\u003C/script\u003E\u003Cscript\u003Ealert(1)\u003C/script\u003E":"#,
                r#""\u003C!-- \u0022double\u0022 \u0027single\u0027 \u0060tick\u0060 \u0026 \\ \n\u2028\u2029\u0000"}"#,
            )
        );
        for forbidden in ['<', '>', '&', '\'', '`'] {
            assert!(!printed.contains(forbidden), "{forbidden} in {printed}");
        }
        // The only double quotes left are the ones around the two strings.
        assert_eq!(printed.matches('"').count(), 4);
    }

    #[test]
    fn what_is_printed_is_still_the_same_json() {
        let value = json!({
            "text": "</script> \"q\" 'a' & é 😀 \\ / \u{7f}",
            "numbers": [1, -2, 3.5, 1e21, 0.1],
            "nothing": null,
            "flags": [true, false],
            "nested": { "empty": {}, "list": [] },
        });

        let printed = script(&value, "").unwrap();

        assert_eq!(serde_json::from_str::<Value>(&printed).unwrap(), value);
    }

    #[test]
    fn raw_javascript_is_printed_as_code_on_a_line_of_its_own() {
        let value = json!({ "callbacks": [Raw::new("(x) => x // twice"), 1] });

        assert_eq!(
            script(&value, "").unwrap(),
            "{\"callbacks\":[(x) => x // twice\n,1]}"
        );
        assert_eq!(
            find_raw(&value, "options"),
            Some("options.callbacks.0".to_owned())
        );
        assert_eq!(find_raw(&json!({ "a": [1, { "b": "c" }] }), ""), None);
    }

    #[test]
    fn raw_javascript_that_would_end_the_script_is_refused() {
        for code in ["'</script>'", "'</SCRIPT '", "x <!-- y"] {
            let value = json!({ "plugins": { "tooltip": Raw::new(code) } });

            assert_eq!(
                script(&value, "options"),
                Err(Error::UnsafeRawJavaScript(
                    "options.plugins.tooltip".to_owned()
                ))
            );
        }
    }

    #[test]
    fn data_shaped_like_raw_javascript_is_printed_as_data() {
        let value = json!({ "$js": "alert(1)", "$seal": "0".repeat(64) });

        let printed = script(&value, "").unwrap();

        assert!(
            printed.starts_with(r#"{"$js":"alert(1)","$seal":"0000"#),
            "{printed}"
        );
        assert_eq!(find_raw(&value, ""), None);
    }
}
