//! Reading the values that fill form fields: old input, a model, and what a field is given.

use serde_json::{Map, Value};

/// A field's name as the path of its value: `user[address][city]` is `user.address.city`.
///
/// A name without brackets is its own path, and an empty pair of brackets is left as it is.
pub(crate) fn path(name: &str) -> String {
    let mut path = String::with_capacity(name.len());
    let mut rest = name;

    while let Some(open) = rest.find('[') {
        match rest[open + 1..].find(']') {
            Some(length) if length > 0 => {
                path.push_str(&rest[..open]);
                path.push('.');
                path.push_str(&rest[open + 1..open + 1 + length]);
                rest = &rest[open + length + 2..];
            }
            _ => {
                path.push_str(&rest[..=open]);
                rest = &rest[open + 1..];
            }
        }
    }

    path.push_str(rest);
    path
}

/// The value at a dot-notation path. A number in the path reads an item of a list.
pub(crate) fn get<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(value, |value, segment| match value {
            Value::Object(fields) => fields.get(segment),
            Value::Array(items) => items.get(segment.parse::<usize>().ok()?),
            _ => None,
        })
        .filter(|value| !value.is_null())
}

/// What a form that came back sent for a field.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// The field was sent with this value.
    Value(Value),
    /// The field was sent with nothing in it, as an emptied text field is.
    Empty,
    /// The field wasn't sent.
    Nothing,
}

/// What a form sent at a dot-notation path of its input.
pub(crate) fn sent(input: &Map<String, Value>, path: &str) -> Sent {
    let mut segments = path.split('.');

    let Some(mut value) = segments.next().and_then(|first| input.get(first)) else {
        return Sent::Nothing;
    };

    for segment in segments {
        let next = match value {
            Value::Object(fields) => fields.get(segment),
            Value::Array(items) => segment
                .parse::<usize>()
                .ok()
                .and_then(|index| items.get(index)),
            _ => None,
        };

        match next {
            Some(next) => value = next,
            None => return Sent::Nothing,
        }
    }

    if value.is_null() {
        Sent::Empty
    } else {
        Sent::Value(value.clone())
    }
}

/// A value as the text of an attribute. `true` is `1` and `false` is empty, and a list or a
/// map has no text.
pub(crate) fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(true) => Some(String::from("1")),
        Value::Bool(false) => Some(String::new()),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

/// The texts of a value that may be one value or a list of them, as a select's selection is.
pub(crate) fn texts(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().filter_map(text).collect(),
        value => text(value).into_iter().collect(),
    }
}

/// Whether a value checks a checkbox: anything but nothing, `false`, zero, an empty text, the
/// text `0`, and an empty list or map.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(boolean) => *boolean,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

/// What a select's [`value`](crate::Select::value) and [`initial`](crate::Select::initial)
/// accept: one value, or several for a select that takes several.
///
/// ```
/// use laravel_html::Select;
///
/// let colors = [("r", "Red"), ("g", "Green"), ("b", "Blue")];
///
/// let one = Select::new().options(colors).value("g");
/// let several = Select::new().options(colors).multiple().value(["r", "b"]);
/// let none = Select::new().options(colors).value(None::<&str>);
///
/// assert!(one.to_string().contains(r#"<option value="g" selected="selected">"#));
/// assert_eq!(several.to_string().matches("selected=").count(), 2);
/// assert!(!none.to_string().contains("selected"));
/// ```
pub trait IntoValues {
    /// The values, as the texts of the options' `value` attributes.
    fn into_values(self) -> Vec<String>;
}

macro_rules! displayed_values {
    ($($ty:ty),* $(,)?) => {
        $(
            impl IntoValues for $ty {
                fn into_values(self) -> Vec<String> {
                    vec![self.to_string()]
                }
            }
        )*
    };
}

displayed_values!(
    &str, String, &String, char, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize,
    f32, f64
);

impl<T: IntoValues> IntoValues for Option<T> {
    fn into_values(self) -> Vec<String> {
        self.map(IntoValues::into_values).unwrap_or_default()
    }
}

impl<T: IntoValues> IntoValues for Vec<T> {
    fn into_values(self) -> Vec<String> {
        self.into_iter().flat_map(IntoValues::into_values).collect()
    }
}

impl<T: IntoValues, const N: usize> IntoValues for [T; N] {
    fn into_values(self) -> Vec<String> {
        self.into_iter().flat_map(IntoValues::into_values).collect()
    }
}

impl<T: IntoValues + Clone> IntoValues for &[T] {
    fn into_values(self) -> Vec<String> {
        self.iter()
            .cloned()
            .flat_map(IntoValues::into_values)
            .collect()
    }
}

impl IntoValues for &Value {
    fn into_values(self) -> Vec<String> {
        texts(self)
    }
}

impl IntoValues for Value {
    fn into_values(self) -> Vec<String> {
        texts(&self)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn brackets_in_a_name_become_dots() {
        assert_eq!(path("name"), "name");
        assert_eq!(path("name[first_name]"), "name.first_name");
        assert_eq!(
            path("relation[name][first_name]"),
            "relation.name.first_name"
        );
        assert_eq!(path("name[1][a]"), "name.1.a");
        assert_eq!(path("address.city"), "address.city");
    }

    #[test]
    fn empty_and_unclosed_brackets_are_left_as_they_are() {
        assert_eq!(path("roles[]"), "roles[]");
        assert_eq!(path("a[]b[c]"), "a[]b.c");
        assert_eq!(path("a[b"), "a[b");
        assert_eq!(path(""), "");
    }

    #[test]
    fn a_path_reads_maps_and_lists() {
        let value = json!({
            "name": "Sebastian",
            "contact": { "email": "s@example.com", "phones": ["1", "2"] },
            "nothing": null,
            "zero": 0
        });

        assert_eq!(get(&value, "name"), Some(&json!("Sebastian")));
        assert_eq!(get(&value, "contact.email"), Some(&json!("s@example.com")));
        assert_eq!(get(&value, "contact.phones.1"), Some(&json!("2")));
        assert_eq!(get(&value, "zero"), Some(&json!(0)));
        assert_eq!(get(&value, "contact.phones.9"), None);
        assert_eq!(get(&value, "contact.phones.x"), None);
        assert_eq!(get(&value, "name.first"), None);
        assert_eq!(get(&value, "missing"), None);
        assert_eq!(get(&value, "nothing"), None);
    }

    #[test]
    fn what_was_sent_is_a_value_nothing_in_it_or_not_sent() {
        let Value::Object(input) = json!({
            "name": "Taylor",
            "bio": null,
            "address": { "city": "Dubai", "street": null },
            "tags": ["a", null],
            "zero": 0,
            "empty": ""
        }) else {
            unreachable!()
        };

        assert_eq!(sent(&input, "name"), Sent::Value(json!("Taylor")));
        assert_eq!(sent(&input, "zero"), Sent::Value(json!(0)));
        assert_eq!(sent(&input, "empty"), Sent::Value(json!("")));
        assert_eq!(sent(&input, "address.city"), Sent::Value(json!("Dubai")));
        assert_eq!(sent(&input, "tags"), Sent::Value(json!(["a", null])));
        assert_eq!(sent(&input, "tags.0"), Sent::Value(json!("a")));

        assert_eq!(sent(&input, "bio"), Sent::Empty);
        assert_eq!(sent(&input, "address.street"), Sent::Empty);
        assert_eq!(sent(&input, "tags.1"), Sent::Empty);

        assert_eq!(sent(&input, "missing"), Sent::Nothing);
        assert_eq!(sent(&input, "address.country"), Sent::Nothing);
        assert_eq!(sent(&input, "name.first"), Sent::Nothing);
        assert_eq!(sent(&input, "bio.line"), Sent::Nothing);
        assert_eq!(sent(&input, "tags.9"), Sent::Nothing);
        assert_eq!(sent(&input, "tags.x"), Sent::Nothing);
        assert_eq!(sent(&input, ""), Sent::Nothing);
    }

    #[test]
    fn values_become_the_text_of_an_attribute() {
        assert_eq!(text(&json!("a")).as_deref(), Some("a"));
        assert_eq!(text(&json!(0)).as_deref(), Some("0"));
        assert_eq!(text(&json!(1.5)).as_deref(), Some("1.5"));
        assert_eq!(text(&json!(true)).as_deref(), Some("1"));
        assert_eq!(text(&json!(false)).as_deref(), Some(""));
        assert_eq!(text(&json!(null)), None);
        assert_eq!(text(&json!([1])), None);
        assert_eq!(text(&json!({"a": 1})), None);
    }

    #[test]
    fn one_value_or_a_list_becomes_a_list_of_texts() {
        assert_eq!(texts(&json!("a")), ["a"]);
        assert_eq!(texts(&json!(["a", 2, null, ["x"]])), ["a", "2"]);
        assert!(texts(&json!(null)).is_empty());
        assert_eq!(json!(["a", "b"]).into_values(), ["a", "b"]);
        assert_eq!((&json!(3)).into_values(), ["3"]);
    }

    #[test]
    fn truthiness_follows_what_a_form_sends() {
        for value in [
            json!(true),
            json!(1),
            json!("1"),
            json!("on"),
            json!("false"),
            json!([0]),
            json!({"a": 1}),
        ] {
            assert!(truthy(&value), "{value}");
        }

        for value in [
            json!(null),
            json!(false),
            json!(0),
            json!(0.0),
            json!(""),
            json!("0"),
            json!([]),
            json!({}),
        ] {
            assert!(!truthy(&value), "{value}");
        }
    }

    #[test]
    fn values_come_from_single_values_options_and_lists() {
        assert_eq!("a".into_values(), ["a"]);
        assert_eq!(String::from("a").into_values(), ["a"]);
        assert_eq!(7.into_values(), ["7"]);
        assert!(None::<&str>.into_values().is_empty());
        assert_eq!(Some(1).into_values(), ["1"]);
        assert_eq!(vec!["a", "b"].into_values(), ["a", "b"]);
        assert_eq!([1, 2].into_values(), ["1", "2"]);
        assert_eq!(["a", "b"].as_slice().into_values(), ["a", "b"]);
    }
}
