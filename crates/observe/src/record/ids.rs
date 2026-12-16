//! Identifiers: for executions and traces, and the hash that tells operations apart.

use std::time::{SystemTime, UNIX_EPOCH};

/// The time in microseconds since the Unix epoch.
pub(crate) fn now_micros() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_micros()).ok())
        .unwrap_or_default()
}

/// An identifier for one execution: sortable by time, 26 characters, in uppercase.
///
/// The case is this crate's own. Laravel Rust 0.4 writes its ULIDs in lowercase, while the
/// identifiers that earlier versions stored are in uppercase, and the search compares an `id`
/// in the case it is kept in.
pub(crate) fn uid() -> String {
    laravel::str::ulid().to_string().to_uppercase()
}

/// A trace identifier in the W3C trace context shape: 32 lowercase hexadecimal characters.
pub(crate) fn trace_id() -> String {
    laravel::str::uuid().simple().to_string()
}

/// A stable 128-bit hash of some text, as 32 hexadecimal characters.
///
/// Two FNV-1a passes with different starting values. The result must be the same in every
/// process and every release of the application, because it is what finds an operation's
/// row again, so it can't rely on the standard library's hasher.
pub(crate) fn hash(parts: &[&str]) -> String {
    let mut low: u64 = 0xcbf2_9ce4_8422_2325;
    let mut high: u64 = 0x8422_2325_cbf2_9ce4;

    for part in parts {
        for byte in part.bytes().chain([0]) {
            low ^= u64::from(byte);
            low = low.wrapping_mul(0x0000_0100_0000_01b3);
            high ^= u64::from(byte).rotate_left(17) ^ 0x9e37_79b9;
            high = high.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    format!("{high:016x}{low:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_is_stable_and_tells_its_parts_apart() {
        assert_eq!(hash(&["request", "GET /"]), hash(&["request", "GET /"]));
        assert_eq!(hash(&["request", "GET /"]).len(), 32);
        assert_ne!(hash(&["request", "GET /"]), hash(&["request", "GET /a"]));
        assert_ne!(hash(&["ab", "c"]), hash(&["a", "bc"]));
    }

    #[test]
    fn identifiers_have_their_shapes() {
        assert_eq!(uid().len(), 26);
        assert!(uid().chars().all(|c| !c.is_ascii_lowercase()));
        assert_eq!(trace_id().len(), 32);
        assert!(
            trace_id()
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_ne!(uid(), uid());
    }
}
