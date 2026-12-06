//! Raw JavaScript, and the seal that tells it from data.

use std::sync::OnceLock;

use hmac::{Hmac, KeyInit, Mac};
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};
use sha2::Sha256;

/// The key that holds the code of a raw value.
const CODE: &str = "$js";

/// The key that holds its seal.
const SEAL: &str = "$seal";

/// JavaScript that is printed as code, not as a string: a callback, or the name of a variable.
///
/// Options are data, and data can't hold a function. Where a library wants one, such as a
/// tooltip formatter or a click handler, wrap the JavaScript in `Raw`:
///
/// ```
/// use laravel_charts::Raw;
/// use laravel_charts::chartjs::{Chart, Dataset};
/// use serde_json::json;
///
/// let chart = Chart::new()
///     .id("sales")
///     .labels(["Jan", "Feb"])
///     .dataset(Dataset::new("Revenue", "bar", [120, 90]))
///     .options(json!({
///         "plugins": { "tooltip": { "callbacks": {
///             "label": Raw::new("(item) => item.formattedValue + ' EUR'"),
///         } } },
///     }));
///
/// let script = chart.script()?.into_string();
/// assert!(script.contains("\"label\":(item) => item.formattedValue + ' EUR'"));
/// # Ok::<(), laravel_charts::Error>(())
/// ```
///
/// # Security
///
/// A raw value runs in your visitors' browsers with the page's privileges. Keep it a constant
/// you wrote. Never build it from a request, from a database value or from anything else that
/// somebody outside your team can change: pass such values as normal options, which are
/// escaped.
///
/// A raw value is sealed with a key that only the running application has, so data can never
/// be mistaken for one: a JSON object that merely looks like a raw value is printed as data.
/// For the same reason a raw value only works in the process that made it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Raw(String);

impl Raw {
    /// Marks JavaScript as code.
    pub fn new(javascript: impl Into<String>) -> Self {
        Self(javascript.into())
    }

    /// The JavaScript.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A raw value serializes to its sealed form, so it can sit inside `json!` and inside the data
/// of a view.
impl Serialize for Raw {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry(CODE, &self.0)?;
        map.serialize_entry(SEAL, &seal(&self.0))?;
        map.end()
    }
}

impl From<Raw> for Value {
    fn from(raw: Raw) -> Self {
        let mut map = Map::with_capacity(2);
        let seal = seal(&raw.0);
        map.insert(CODE.to_owned(), Self::String(raw.0));
        map.insert(SEAL.to_owned(), Self::String(seal));
        Self::Object(map)
    }
}

/// The JavaScript of a sealed raw value, or `None` for everything else, including an object
/// that has the shape of one and a seal this process didn't make.
pub(crate) fn code(value: &Value) -> Option<&str> {
    let Value::Object(map) = value else {
        return None;
    };

    if !has_shape(map) {
        return None;
    }

    match (map.get(CODE), map.get(SEAL)) {
        (Some(Value::String(code)), Some(Value::String(seal))) if verify(code, seal) => Some(code),
        _ => None,
    }
}

/// Whether the object could be a raw value. Such an object is never merged into.
pub(crate) fn has_shape(map: &Map<String, Value>) -> bool {
    map.len() == 2 && map.contains_key(CODE) && map.contains_key(SEAL)
}

fn key() -> &'static [u8] {
    static KEY: OnceLock<String> = OnceLock::new();

    KEY.get_or_init(|| laravel::str::random(64)).as_bytes()
}

fn mac(code: &str) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key()).expect("HMAC accepts keys of any length");
    mac.update(code.as_bytes());
    mac
}

fn seal(code: &str) -> String {
    use std::fmt::Write as _;

    let mut seal = String::with_capacity(64);
    for byte in mac(code).finalize().into_bytes() {
        let _ = write!(seal, "{byte:02x}");
    }
    seal
}

fn verify(code: &str, seal: &str) -> bool {
    if seal.len() != 64 || !seal.is_ascii() {
        return false;
    }

    let mut bytes = [0_u8; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        match u8::from_str_radix(&seal[index * 2..index * 2 + 2], 16) {
            Ok(value) => *byte = value,
            Err(_) => return false,
        }
    }

    mac(code).verify_slice(&bytes).is_ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_raw_value_is_recognized_whichever_way_it_became_json() {
        let converted = Value::from(Raw::new("() => 1"));
        let serialized = serde_json::to_value(Raw::new("() => 1")).unwrap();

        assert_eq!(code(&converted), Some("() => 1"));
        assert_eq!(code(&serialized), Some("() => 1"));
        assert_eq!(converted, serialized);
    }

    #[test]
    fn data_that_looks_like_a_raw_value_is_not_one() {
        let sealed = Value::from(Raw::new("() => 1"));
        let seal = sealed["$seal"].as_str().unwrap().to_owned();

        // No seal, a seal that isn't one, and the real seal of other code.
        assert_eq!(code(&json!({ "$js": "alert(1)" })), None);
        assert_eq!(
            code(&json!({ "$js": "alert(1)", "$seal": "0".repeat(64) })),
            None
        );
        assert_eq!(
            code(&json!({ "$js": "alert(1)", "$seal": "not a seal" })),
            None
        );
        assert_eq!(code(&json!({ "$js": "alert(1)", "$seal": seal })), None);
        assert_eq!(code(&json!({ "$js": 1, "$seal": seal })), None);

        // The real pair with one more key is data too.
        assert_eq!(
            code(&json!({ "$js": "() => 1", "$seal": seal, "more": true })),
            None
        );
        assert_eq!(code(&json!("() => 1")), None);
    }

    #[test]
    fn a_seal_is_64_lowercase_hex_digits() {
        let seal = seal("x");

        assert_eq!(seal.len(), 64);
        assert!(
            seal.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert!(verify("x", &seal));
        assert!(!verify("y", &seal));
        assert!(!verify("x", &seal[..62]));
        assert!(!verify("x", &format!("{}zz", &seal[..62])));
    }
}
