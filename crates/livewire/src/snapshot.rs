//! Snapshots: a component's state as the browser holds it between requests, signed so that the
//! browser can't change it.

use std::fmt::Write as _;

use hmac::{Hmac, KeyInit, Mac};
use indexmap::IndexMap;
use serde_json::{Map, Value};
use sha2::Sha256;

/// The longest component ID the server accepts. Livewire's are 20 characters.
const MAX_ID_BYTES: usize = 64;

/// The keys that sign snapshots, derived from the application's key and its previous keys.
#[derive(Clone)]
pub(crate) struct Keys {
    current: [u8; 32],
    previous: Vec<[u8; 32]>,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keys").finish_non_exhaustive()
    }
}

impl Keys {
    /// The keys of an application whose key is `key`, served at `url`. A snapshot is signed with a
    /// key of its own, derived from the application's key and its URL, so that a signature can't
    /// be mistaken for one made for something else with the same key, or by another deployment
    /// of the application, such as staging, that shares the key but not the URL.
    pub(crate) fn new(key: &str, previous: &[String], url: &str) -> Self {
        let url = url.trim().trim_end_matches('/');
        Self {
            current: derive(key, url),
            previous: previous.iter().map(|key| derive(key, url)).collect(),
        }
    }

    /// The keys of the current application.
    ///
    /// # Errors
    ///
    /// Fails when the application has no `APP_KEY`.
    pub(crate) fn current() -> laravel::Result<Self> {
        let config = laravel::config();
        let key = config
            .app
            .key
            .as_deref()
            .filter(|key| !key.trim().is_empty())
            .ok_or_else(|| {
                laravel::Error::msg(
                    "Livewire signs component snapshots with APP_KEY, which isn't set",
                )
            })?;
        Ok(Self::new(key, &config.app.previous_keys, &config.app.url))
    }

    fn mac(key: &[u8; 32]) -> Hmac<Sha256> {
        <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes a key of any length")
    }

    /// A digest of `value` for `purpose`, such as `session`, with the current key: hex
    /// HMAC-SHA256 of the purpose and the value, which can't be mistaken for a checksum.
    pub(crate) fn digest(&self, purpose: &str, value: &[u8]) -> String {
        hex::encode(Self::digest_with(&self.current, purpose, value))
    }

    /// Whether `expected` is the [`digest`](Self::digest) of `value` for `purpose`, with the
    /// current key or a previous one, compared in constant time.
    pub(crate) fn verify_digest(&self, purpose: &str, value: &[u8], expected: &str) -> bool {
        let Ok(expected) = hex::decode(expected) else {
            return false;
        };
        std::iter::once(&self.current)
            .chain(&self.previous)
            .any(|key| {
                let mut mac = Self::mac(key);
                mac.update(&Self::framed(purpose, value));
                mac.verify_slice(&expected).is_ok()
            })
    }

    fn digest_with(key: &[u8; 32], purpose: &str, value: &[u8]) -> Vec<u8> {
        let mut mac = Self::mac(key);
        mac.update(&Self::framed(purpose, value));
        mac.finalize().into_bytes().to_vec()
    }

    /// `\0digest\0<purpose>\0<value>`: a checksum signs JSON, which never starts with `\0`.
    fn framed(purpose: &str, value: &[u8]) -> Vec<u8> {
        let mut framed = Vec::with_capacity(purpose.len() + value.len() + 9);
        framed.extend_from_slice(b"\0digest\0");
        framed.extend_from_slice(purpose.as_bytes());
        framed.push(0);
        framed.extend_from_slice(value);
        framed
    }

    /// The hex HMAC-SHA256 of `message`.
    pub(crate) fn sign(&self, message: &[u8]) -> String {
        let mut mac = Self::mac(&self.current);
        mac.update(message);
        hex::encode(mac.finalize().into_bytes())
    }

    /// Whether `checksum` is the signature of `message` with the current key or a previous one,
    /// compared in constant time.
    pub(crate) fn verify(&self, message: &[u8], checksum: &str) -> bool {
        let Ok(expected) = hex::decode(checksum) else {
            return false;
        };
        std::iter::once(&self.current)
            .chain(&self.previous)
            .any(|key| {
                let mut mac = Self::mac(key);
                mac.update(message);
                mac.verify_slice(&expected).is_ok()
            })
    }
}

fn derive(key: &str, url: &str) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key.as_bytes())
        .expect("HMAC takes a key of any length");
    mac.update(b"laravel-livewire snapshot checksum\0");
    mac.update(url.as_bytes());
    mac.finalize().into_bytes().into()
}

/// A component's snapshot: its public properties as `data`, what the server remembers about it
/// as `memo`, and the `checksum` that signs both.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Snapshot {
    pub data: Map<String, Value>,
    pub memo: Map<String, Value>,
    pub checksum: String,
}

/// Why a snapshot from the browser was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SnapshotError {
    /// It isn't a snapshot: not JSON, or missing a part.
    Malformed(&'static str),
}

impl Snapshot {
    /// Signs `data` and `memo`.
    pub(crate) fn sign(data: Map<String, Value>, memo: Map<String, Value>, keys: &Keys) -> Self {
        let checksum = keys.sign(signed_text(&data, &memo).as_bytes());
        Self {
            data,
            memo,
            checksum,
        }
    }

    /// Whether the checksum signs the data and the memo, except for the memo's `children`, which
    /// the browser rewrites.
    pub(crate) fn verify(&self, keys: &Keys) -> bool {
        keys.verify(
            signed_text(&self.data, &self.memo).as_bytes(),
            &self.checksum,
        )
    }

    /// Reads a snapshot the browser sent back and checks its shape. It doesn't check the
    /// checksum: call [`verify`](Self::verify).
    pub(crate) fn parse(text: &str) -> Result<Self, SnapshotError> {
        let value: Value =
            serde_json::from_str(text).map_err(|_| SnapshotError::Malformed("not JSON"))?;
        let Value::Object(mut snapshot) = value else {
            return Err(SnapshotError::Malformed("not an object"));
        };
        let Some(Value::Object(data)) = snapshot.remove("data") else {
            return Err(SnapshotError::Malformed("no data"));
        };
        let Some(Value::Object(memo)) = snapshot.remove("memo") else {
            return Err(SnapshotError::Malformed("no memo"));
        };
        let Some(Value::String(checksum)) = snapshot.remove("checksum") else {
            return Err(SnapshotError::Malformed("no checksum"));
        };
        if !snapshot.is_empty() {
            return Err(SnapshotError::Malformed("unknown parts"));
        }
        let snapshot = Self {
            data,
            memo,
            checksum,
        };
        if !snapshot.id().is_some_and(is_id) {
            return Err(SnapshotError::Malformed("no id"));
        }
        if snapshot.name().is_none() {
            return Err(SnapshotError::Malformed("no name"));
        }
        snapshot
            .children()
            .ok_or(SnapshotError::Malformed("children"))?;
        Ok(snapshot)
    }

    /// The snapshot as the browser keeps it, in `wire:snapshot` and in responses. The memo comes
    /// first, with its children first, so that the first `"children":{` in the text is always the
    /// memo's: livewire.js rewrites that object with a regular expression that stops at the first
    /// `}`, so the children's own strings carry `}` (and `$`) escaped.
    pub(crate) fn encode(&self) -> String {
        let mut text = String::from("{\"memo\":{\"children\":");
        let children = self
            .memo
            .get("children")
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        text.push_str(&escape_braces(
            &serde_json::to_string(&children).unwrap_or_else(|_| "{}".to_owned()),
        ));
        for (key, value) in &self.memo {
            if key == "children" {
                continue;
            }
            text.push(',');
            text.push_str(&serde_json::to_string(key).unwrap_or_default());
            text.push(':');
            text.push_str(&serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned()));
        }
        text.push_str("},\"data\":");
        text.push_str(&serde_json::to_string(&self.data).unwrap_or_else(|_| "{}".to_owned()));
        text.push_str(",\"checksum\":");
        text.push_str(&serde_json::to_string(&self.checksum).unwrap_or_default());
        text.push('}');
        text
    }

    /// The component's ID.
    pub(crate) fn id(&self) -> Option<&str> {
        self.memo.get("id").and_then(Value::as_str)
    }

    /// The component's name.
    pub(crate) fn name(&self) -> Option<&str> {
        self.memo.get("name").and_then(Value::as_str)
    }

    /// The memo's string at `key`.
    pub(crate) fn memo_str(&self, key: &str) -> Option<&str> {
        self.memo.get(key).and_then(Value::as_str)
    }

    /// The memo's whole number at `key`.
    pub(crate) fn memo_u64(&self, key: &str) -> Option<u64> {
        self.memo.get(key).and_then(Value::as_u64)
    }

    /// The digests of the parameters the component mounted each of its children with, by key.
    pub(crate) fn mounts(&self) -> IndexMap<String, String> {
        let mut mounts = IndexMap::new();
        if let Some(Value::Object(entries)) = self.memo.get("mounts") {
            for (key, digest) in entries {
                if let Value::String(digest) = digest {
                    mounts.insert(key.clone(), digest.clone());
                }
            }
        }
        mounts
    }

    /// The child components the last render left in place, by key: their tag and ID. `None` when
    /// the browser sent something else, such as a tag that isn't a tag name.
    pub(crate) fn children(&self) -> Option<IndexMap<String, (String, String)>> {
        let mut children = IndexMap::new();
        match self.memo.get("children") {
            None | Some(Value::Null) => {}
            // PHP encodes an empty map as a list...
            Some(Value::Array(items)) if items.is_empty() => {}
            Some(Value::Object(entries)) => {
                for (key, child) in entries {
                    let [Value::String(tag), Value::String(id)] = child.as_array()?.as_slice()
                    else {
                        return None;
                    };
                    if !is_tag(tag) || !is_id(id) || !is_child_key(key) {
                        return None;
                    }
                    children.insert(key.clone(), (tag.clone(), id.clone()));
                }
            }
            Some(_) => return None,
        }
        Some(children)
    }

    /// The validation errors the snapshot carries, by field.
    pub(crate) fn errors(&self) -> IndexMap<String, Vec<String>> {
        let mut errors = IndexMap::new();
        if let Some(Value::Object(entries)) = self.memo.get("errors") {
            for (field, messages) in entries {
                let messages: Vec<String> = messages
                    .as_array()
                    .map(|messages| {
                        messages
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                errors.insert(field.clone(), messages);
            }
        }
        errors
    }

    /// The parent the component was mounted by, and the key it was mounted under.
    pub(crate) fn parent(&self) -> Option<(String, String)> {
        match self.memo.get("parent")?.as_array()?.as_slice() {
            [Value::String(id), Value::String(key)] => Some((id.clone(), key.clone())),
            _ => None,
        }
    }
}

/// The text the checksum signs: data and memo without children, as canonical JSON.
fn signed_text(data: &Map<String, Value>, memo: &Map<String, Value>) -> String {
    let mut text = String::with_capacity(256);
    text.push_str("{\"data\":");
    canonical(&mut text, &Value::Object(data.clone()));
    text.push_str(",\"memo\":{");
    let mut keys: Vec<&String> = memo.keys().filter(|key| *key != "children").collect();
    keys.sort();
    for (index, key) in keys.into_iter().enumerate() {
        if index > 0 {
            text.push(',');
        }
        canonical(&mut text, &Value::String(key.clone()));
        text.push(':');
        canonical(&mut text, &memo[key]);
    }
    text.push_str("}}");
    text
}

/// JSON with object keys in sorted order, whatever order the map keeps them in.
pub(crate) fn canonical(text: &mut String, value: &Value) {
    match value {
        Value::Object(entries) => {
            text.push('{');
            let mut keys: Vec<&String> = entries.keys().collect();
            keys.sort();
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    text.push(',');
                }
                let _ = write!(text, "{}", Value::String(key.clone()));
                text.push(':');
                canonical(text, &entries[key]);
            }
            text.push('}');
        }
        Value::Array(items) => {
            text.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    text.push(',');
                }
                canonical(text, item);
            }
            text.push(']');
        }
        primitive => {
            let _ = write!(text, "{primitive}");
        }
    }
}

/// Escapes `}` and `$` inside JSON strings, which JSON allows as `}` and `$`.
fn escape_braces(json: &str) -> String {
    let mut escaped = String::with_capacity(json.len());
    let mut in_string = false;
    let mut backslash = false;
    for character in json.chars() {
        if in_string {
            if backslash {
                backslash = false;
                escaped.push(character);
                continue;
            }
            match character {
                '\\' => {
                    backslash = true;
                    escaped.push(character);
                }
                '"' => {
                    in_string = false;
                    escaped.push(character);
                }
                '}' => escaped.push_str("\\u007d"),
                '$' => escaped.push_str("\\u0024"),
                other => escaped.push(other),
            }
        } else {
            if character == '"' {
                in_string = true;
            }
            escaped.push(character);
        }
    }
    escaped
}

/// Whether `id` can be a component ID: ASCII letters, digits, `-` and `_`.
/// The longest key a template may give a child, in bytes, before it is encoded.
pub(crate) const MAX_CHILD_KEY_BYTES: usize = 255;

/// A child's key as the snapshot keeps it: letters, digits, `-`, `_`, `.` and `:` stay, and every
/// other byte becomes `%` and two hex digits. livewire.js writes the children back into the
/// snapshot with `String.replace`, whose replacement treats `$&`, `$'` and the like as patterns,
/// so a key must never carry a `$`, and the browser's regular expression stops at the first `}`.
pub(crate) fn encode_child_key(key: &str) -> String {
    let mut encoded = String::with_capacity(key.len());
    for byte in key.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':') {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

/// Whether `key` is a child's key as [`encode_child_key`] writes it.
pub(crate) fn is_child_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_CHILD_KEY_BYTES * 3
        && key.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':' | b'%')
        })
}

pub(crate) fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// Whether `tag` can be an element's tag name.
pub(crate) fn is_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 64
        && tag.as_bytes()[0].is_ascii_alphabetic()
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn keys() -> Keys {
        Keys::new(
            "base64:dGVzdC1rZXktZm9yLWxpdmV3aXJlLXNuYXBzaG90cyE=",
            &[],
            "https://example.com",
        )
    }

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    fn snapshot() -> Snapshot {
        Snapshot::sign(
            object(
                json!({"count": 1, "price": 0.1, "items": [["a", "b"], {"s": "arr"}], "title": "Ünïcode </script>"}),
            ),
            object(
                json!({"id": "abcdefghij0123456789", "name": "counter", "children": {"k": ["div", "child1"]}, "errors": {}}),
            ),
            &keys(),
        )
    }

    #[test]
    fn a_snapshot_survives_the_trip_through_the_browser() {
        let snapshot = snapshot();
        let text = snapshot.encode();

        assert!(text.starts_with("{\"memo\":{\"children\":{\"k\":[\"div\",\"child1\"]},"));
        let back = Snapshot::parse(&text).unwrap();
        assert!(back.verify(&keys()));
        assert_eq!(back, snapshot);
    }

    #[test]
    fn floats_keep_their_checksum() {
        for float in [
            0.1,
            1.0 / 3.0,
            1e-300,
            123_456.789_012_345_6,
            f64::MAX,
            5e-324,
        ] {
            let snapshot = Snapshot::sign(
                object(json!({"value": float})),
                object(json!({"id": "a", "name": "n"})),
                &keys(),
            );
            let back = Snapshot::parse(&snapshot.encode()).unwrap();
            assert!(back.verify(&keys()), "{float} changed its checksum");
        }
    }

    #[test]
    fn the_browser_may_rewrite_children_but_nothing_else() {
        let text = snapshot().encode();

        // What livewire.js does when a child is gone...
        let rewritten = text.replacen(
            "\"children\":{\"k\":[\"div\",\"child1\"]}",
            "\"children\":{}",
            1,
        );
        assert!(Snapshot::parse(&rewritten).unwrap().verify(&keys()));

        for (from, to) in [
            ("\"count\":1", "\"count\":2"),
            ("\"name\":\"counter\"", "\"name\":\"admin\""),
            (
                "\"id\":\"abcdefghij0123456789\"",
                "\"id\":\"abcdefghij0123456780\"",
            ),
            ("\"errors\":{}", "\"errors\":{\"x\":[\"y\"]}"),
            ("0.1", "0.2"),
        ] {
            let tampered = text.replacen(from, to, 1);
            assert_ne!(tampered, text, "{from} wasn't in the snapshot");
            let snapshot = Snapshot::parse(&tampered).unwrap();
            assert!(
                !snapshot.verify(&keys()),
                "changing {from} to {to} wasn't noticed"
            );
        }
    }

    #[test]
    fn a_checksum_made_with_another_key_is_refused() {
        let text = snapshot().encode();
        let other = Keys::new("base64:b3RoZXI=", &[], "https://example.com");
        assert!(!Snapshot::parse(&text).unwrap().verify(&other));

        // ...unless that key is one of the previous keys...
        let rotated = Keys::new(
            "base64:bmV3LWtleQ==",
            &["base64:dGVzdC1rZXktZm9yLWxpdmV3aXJlLXNuYXBzaG90cyE=".to_owned()],
            "https://example.com/",
        );
        assert!(Snapshot::parse(&text).unwrap().verify(&rotated));

        // ...and the application's URL is the same: another deployment with the same key, such
        // as staging, signs differently.
        let staging = Keys::new(
            "base64:dGVzdC1rZXktZm9yLWxpdmV3aXJlLXNuYXBzaG90cyE=",
            &[],
            "https://staging.example.com",
        );
        assert!(!Snapshot::parse(&text).unwrap().verify(&staging));
    }

    #[test]
    fn digests_are_bound_to_their_purpose_and_key() {
        let keys = keys();
        let digest = keys.digest("session", b"token");
        assert!(keys.verify_digest("session", b"token", &digest));
        assert!(!keys.verify_digest("session", b"other", &digest));
        assert!(!keys.verify_digest("mount", b"token", &digest));
        assert!(!keys.verify_digest("session", b"token", "zz"));
        let other = Keys::new("base64:b3RoZXI=", &[], "https://example.com");
        assert!(!other.verify_digest("session", b"token", &digest));
        // A digest is never a checksum of the same text...
        assert_ne!(keys.sign(b"token"), digest);
    }

    #[test]
    fn child_keys_are_kept_in_a_safe_alphabet() {
        assert_eq!(encode_child_key("post-7_a.b:c"), "post-7_a.b:c");
        assert_eq!(encode_child_key("a}b$&"), "a%7Db%24%26");
        assert_eq!(encode_child_key("ü"), "%C3%BC");
        assert_eq!(encode_child_key("%"), "%25");
        for key in ["post-7", "a%7Db%24%26", "%C3%BC"] {
            assert!(is_child_key(key), "{key}");
        }
        for key in ["", "a}b", "a$b", "a\"b", "a b", &"a".repeat(1000)] {
            assert!(!is_child_key(key), "{key}");
        }
    }

    #[test]
    fn checksums_of_any_shape_are_refused_without_panicking() {
        let snapshot = snapshot();
        for checksum in ["", "zz", "00", &"0".repeat(64), &"a".repeat(10_000)] {
            let mut forged = snapshot.clone();
            forged.checksum = checksum.to_owned();
            assert!(!forged.verify(&keys()));
        }
    }

    #[test]
    fn braces_in_child_keys_dont_confuse_the_browser() {
        let key = encode_child_key("a}b$&");
        let snapshot = Snapshot::sign(
            object(json!({"children": {"a": "data called children"}})),
            object(json!({"id": "x1", "name": "list", "children": {key.clone(): ["li", "c1"]}})),
            &keys(),
        );
        let text = snapshot.encode();

        // The regular expression livewire.js uses, written out: the first `"children":{` up to the
        // first `}` must be the whole children object of the memo, and the replacement livewire.js
        // writes there must have no `$`, which `String.replace` reads as a pattern.
        let start = text.find("\"children\":{").unwrap();
        let end = start + text[start..].find('}').unwrap();
        assert_eq!(
            &text[start..=end],
            "\"children\":{\"a%7Db%24%26\":[\"li\",\"c1\"]}"
        );
        assert!(!text[start..=end].contains('$'));
        let back = Snapshot::parse(&text).unwrap();
        assert!(back.verify(&keys()));
        assert_eq!(
            back.children().unwrap()[&key],
            ("li".to_owned(), "c1".to_owned())
        );

        // A key the browser writes outside that alphabet is refused...
        let mut raw = snapshot;
        raw.memo
            .insert("children".to_owned(), json!({"a}b$&": ["li", "c1"]}));
        assert!(Snapshot::parse(&raw.encode()).is_err());
    }

    #[test]
    fn malformed_snapshots_are_refused() {
        for text in [
            "",
            "[]",
            "{}",
            "{\"data\":{},\"memo\":{},\"checksum\":\"x\"}",
            "{\"data\":[],\"memo\":{\"id\":\"a\",\"name\":\"n\"},\"checksum\":\"x\"}",
            "{\"data\":{},\"memo\":{\"id\":\"a b\",\"name\":\"n\"},\"checksum\":\"x\"}",
            "{\"data\":{},\"memo\":{\"id\":\"a\",\"name\":\"n\"},\"checksum\":7}",
            "{\"data\":{},\"memo\":{\"id\":\"a\",\"name\":\"n\",\"children\":{\"k\":[\"div onclick=alert(1)\",\"c\"]}},\"checksum\":\"x\"}",
            "{\"data\":{},\"memo\":{\"id\":\"a\",\"name\":\"n\",\"children\":{\"k\":[\"div\",\"\\\" onclick=\\\"\"]}},\"checksum\":\"x\"}",
            "{\"data\":{},\"memo\":{\"id\":\"a\",\"name\":\"n\"},\"checksum\":\"x\",\"extra\":1}",
        ] {
            assert!(Snapshot::parse(text).is_err(), "{text} was accepted");
        }
        let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        assert!(
            Snapshot::parse(&format!(
                "{{\"data\":{{\"a\":{deep}}},\"memo\":{{}},\"checksum\":\"x\"}}"
            ))
            .is_err()
        );
    }

    #[test]
    fn canonical_json_sorts_keys() {
        let mut text = String::new();
        canonical(&mut text, &json!({"b": 1, "a": {"d": [1, "x"], "c": null}}));
        assert_eq!(text, r#"{"a":{"c":null,"d":[1,"x"]},"b":1}"#);
    }
}
